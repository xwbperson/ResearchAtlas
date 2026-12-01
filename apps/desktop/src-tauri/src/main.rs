#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod pdf_preview;
mod window_state;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use research_core::{
    BackupPreview, BackupProgress, BibliographyFormat, Error, ExportFormat, ExportHistory,
    ExportProgress, ExportRequest, ExportScope, PackageLimits, RepairOptions, RepairPlan,
    RestoreDestination, Result, TrashPurgePreview, Workspace, WorkspaceInfo, WorkspaceRecoveryInfo,
    dispatch, dispatch_with_import_observer, preview_export_from_payload,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU8, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

#[derive(Default)]
struct Session {
    recent_updates: Mutex<()>,
    active: Mutex<Option<(Uuid, Workspace)>>,
    imports: Mutex<BTreeMap<Uuid, (Uuid, PathBuf)>>,
    exchange_jobs: Mutex<BTreeMap<Uuid, (Option<Uuid>, Arc<ExchangeJob>)>>,
    repairs: Mutex<BTreeMap<Uuid, RepairPlan>>,
    restore: Mutex<Option<RestoreGrant>>,
    watcher: Mutex<Option<RecommendedWatcher>>,
    attachment_drops: Mutex<AttachmentDrops>,
}

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const PUBLISHING: u8 = 2;

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
enum ExchangeKind {
    Import,
    Export,
    Backup,
    Restore,
}

struct ExchangeJob {
    kind: ExchangeKind,
    state: AtomicU8,
    in_use: AtomicBool,
}

impl ExchangeJob {
    fn new(kind: ExchangeKind) -> Self {
        Self {
            kind,
            state: AtomicU8::new(RUNNING),
            in_use: AtomicBool::new(false),
        }
    }

    fn busy_error(&self) -> Error {
        match self.kind {
            ExchangeKind::Import => Error::new("IMPORT_JOB_ACTIVE", "导入操作仍在进行"),
            ExchangeKind::Export => Error::new("EXPORT_JOB_ACTIVE", "导出操作仍在进行"),
            ExchangeKind::Backup => Error::new("BACKUP_JOB_ACTIVE", "备份操作仍在进行"),
            ExchangeKind::Restore => Error::new("RESTORE_JOB_ACTIVE", "恢复操作仍在进行"),
        }
    }

    fn request_cancel(&self) -> Result<bool> {
        match self
            .state
            .compare_exchange(RUNNING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) | Err(CANCELLED) => Ok(true),
            Err(PUBLISHING) => Ok(false),
            Err(_) => Err(session_error()),
        }
    }

    fn checkpoint(&self, committing: bool) -> Result<()> {
        let state = if committing {
            self.state
                .compare_exchange(RUNNING, PUBLISHING, Ordering::SeqCst, Ordering::SeqCst)
                .map(|_| RUNNING)
                .unwrap_or_else(|state| state)
        } else {
            self.state.load(Ordering::SeqCst)
        };
        match state {
            RUNNING => Ok(()),
            CANCELLED => Err(match self.kind {
                ExchangeKind::Import => {
                    Error::new("IMPORT_CANCELLED", "导入已取消，未提交本次变更")
                }
                ExchangeKind::Export => Error::new("EXPORT_CANCELLED", "导出已取消，未发布文件"),
                ExchangeKind::Backup => {
                    Error::new("BACKUP_CANCELLED", "备份已取消，未发布备份文件")
                }
                ExchangeKind::Restore => {
                    Error::new("RESTORE_CANCELLED", "恢复已取消，未发布工作区")
                }
            }),
            _ => Err(self.busy_error()),
        }
    }
}

struct ActiveExchangeCall(Arc<ExchangeJob>);

impl Drop for ActiveExchangeCall {
    fn drop(&mut self) {
        self.0.in_use.store(false, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct AttachmentDropTarget {
    token: Uuid,
    owner: Uuid,
    folder_id: Option<Uuid>,
}

#[derive(Default)]
struct AttachmentDrops {
    targets: Vec<(Uuid, Option<AttachmentDropTarget>)>,
    pending: Option<PendingAttachmentDrop>,
}

struct PendingAttachmentDrop {
    ticket: Uuid,
    registration: Uuid,
    target: AttachmentDropTarget,
    paths: Vec<PathBuf>,
}

#[derive(Serialize)]
struct ActiveWorkspace {
    token: Uuid,
    path: String,
    info: ActiveWorkspaceInfo,
    recovery_required: bool,
    schema_repair_required: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ActiveWorkspaceInfo {
    Ready(WorkspaceInfo),
    Recovery(WorkspaceRecoveryInfo),
}

#[derive(Clone, Deserialize, Serialize)]
struct RecentWorkspace {
    path: PathBuf,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_id: Option<Uuid>,
}

#[derive(Serialize)]
struct ImportSource {
    ticket: Uuid,
    name: String,
}

#[derive(Clone)]
struct RestoreGrant {
    ticket: Uuid,
    session: Option<Uuid>,
    source: PathBuf,
    preview: BackupPreview,
    destination: Option<RestoreDestination>,
    published_workspace_id: Option<Uuid>,
}

#[derive(Serialize)]
struct RestoreSource {
    ticket: Uuid,
    path: PathBuf,
    preview: BackupPreview,
}

impl Session {
    fn selected(&self, token: Uuid) -> Result<Workspace> {
        self.with_selected(token, |workspace| Ok(workspace.clone()))
    }

    fn with_selected<T>(
        &self,
        token: Uuid,
        action: impl FnOnce(&Workspace) -> Result<T>,
    ) -> Result<T> {
        let guard = self.active.lock().map_err(|_| session_error())?;
        let (_, workspace) = guard
            .as_ref()
            .filter(|(active, _)| *active == token)
            .ok_or_else(|| Error::new("SESSION_CHANGED", "工作区已切换，请重新打开操作页面"))?;
        action(workspace)
    }

    fn activate(
        &self,
        token: Uuid,
        workspace: Workspace,
        watcher: Option<RecommendedWatcher>,
    ) -> Result<()> {
        let mut active = self.active.lock().map_err(|_| session_error())?;
        self.imports.lock().map_err(|_| session_error())?.clear();
        self.exchange_jobs
            .lock()
            .map_err(|_| session_error())?
            .clear();
        self.repairs.lock().map_err(|_| session_error())?.clear();
        *self.restore.lock().map_err(|_| session_error())? = None;
        *self.attachment_drops.lock().map_err(|_| session_error())? = AttachmentDrops::default();
        *self.watcher.lock().map_err(|_| session_error())? = watcher;
        *active = Some((token, workspace));
        Ok(())
    }

    fn current_token(&self) -> Result<Option<Uuid>> {
        Ok(self
            .active
            .lock()
            .map_err(|_| session_error())?
            .as_ref()
            .map(|(token, _)| *token))
    }

    fn with_exchange_job<T>(
        &self,
        token: Option<Uuid>,
        id: Uuid,
        action: impl FnOnce(&Arc<ExchangeJob>) -> Result<T>,
    ) -> Result<T> {
        self.with_current(token, || {
            let jobs = self.exchange_jobs.lock().map_err(|_| session_error())?;
            let job = jobs
                .get(&id)
                .filter(|(session, _)| *session == token)
                .map(|(_, job)| job)
                .ok_or_else(|| Error::new("EXCHANGE_JOB_NOT_FOUND", "操作已结束，请重新开始"))?;
            action(job)
        })
    }

    fn with_current<T>(
        &self,
        token: Option<Uuid>,
        action: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let active = self.active.lock().map_err(|_| session_error())?;
        if active.as_ref().map(|(token, _)| *token) != token {
            return Err(Error::new(
                "SESSION_CHANGED",
                "工作区已切换，请重新打开操作页面",
            ));
        }
        action()
    }

    fn start_exchange(
        &self,
        token: Option<Uuid>,
        id: Uuid,
        kind: ExchangeKind,
    ) -> Result<ActiveExchangeCall> {
        self.with_exchange_job(token, id, |job| {
            if job.kind != kind {
                return Err(Error::new("INVALID_INPUT", "操作类型与请求不符"));
            }
            if job
                .in_use
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return Err(job.busy_error());
            }
            Ok(ActiveExchangeCall(job.clone()))
        })
    }

    fn save_restore(&self, grant: RestoreGrant, refresh: bool) -> Result<()> {
        let active = self.active.lock().map_err(|_| session_error())?;
        let mut restore = self.restore.lock().map_err(|_| session_error())?;
        if active.as_ref().map(|(token, _)| *token) != grant.session
            || refresh
                && restore
                    .as_ref()
                    .is_none_or(|previous| previous.ticket != grant.ticket)
        {
            return Err(Error::new(
                "SESSION_CHANGED",
                "工作区或备份选择已改变，请重新选择备份",
            ));
        }
        *restore = Some(grant);
        Ok(())
    }

    fn selected_restore(&self, ticket: Uuid) -> Result<RestoreGrant> {
        let active = self.active.lock().map_err(|_| session_error())?;
        let restore = self.restore.lock().map_err(|_| session_error())?;
        restore
            .as_ref()
            .filter(|grant| {
                grant.ticket == ticket && grant.session == active.as_ref().map(|(token, _)| *token)
            })
            .cloned()
            .ok_or_else(|| Error::new("INPUT_SELECTION_REQUIRED", "备份选择已失效，请重新选择备份"))
    }

    fn set_drop_target(
        &self,
        token: Uuid,
        registration: Uuid,
        owner: Option<Uuid>,
        folder_id: Option<Uuid>,
        release: bool,
    ) -> Result<()> {
        self.with_selected(token, |_| {
            let mut drops = self.attachment_drops.lock().map_err(|_| session_error())?;
            let previous = drops.targets.last().copied();
            if release {
                drops.targets.retain(|(id, _)| *id != registration);
            } else {
                let target = owner.map(|owner| AttachmentDropTarget {
                    token,
                    owner,
                    folder_id,
                });
                if let Some((_, current)) =
                    drops.targets.iter_mut().find(|(id, _)| *id == registration)
                {
                    *current = target;
                } else {
                    drops.targets.push((registration, target));
                }
            }
            if previous != drops.targets.last().copied() {
                drops.pending = None;
            }
            Ok(())
        })
    }

    #[cfg(test)]
    fn attachment_drop_target(&self) -> Option<AttachmentDropTarget> {
        self.attachment_drops.lock().ok()?.targets.last()?.1
    }

    fn offer_attachment_drop(
        &self,
        paths: Vec<PathBuf>,
    ) -> Option<(AttachmentDropTarget, Uuid, Uuid)> {
        let mut drops = self.attachment_drops.lock().ok()?;
        drops.pending = None;
        if paths.is_empty() {
            return None;
        }
        let &(registration, target) = drops.targets.last()?;
        let target = target?;
        let ticket = Uuid::new_v4();
        drops.pending = Some(PendingAttachmentDrop {
            ticket,
            registration,
            target,
            paths,
        });
        Some((target, registration, ticket))
    }

    fn accept_attachment_drop(
        &self,
        token: Uuid,
        registration: Uuid,
        ticket: Uuid,
    ) -> Result<Option<(Workspace, PendingAttachmentDrop)>> {
        self.with_selected(token, |workspace| {
            let mut drops = self.attachment_drops.lock().map_err(|_| session_error())?;
            let matches = drops.pending.as_ref().is_some_and(|pending| {
                pending.ticket == ticket
                    && pending.registration == registration
                    && pending.target.token == token
            });
            Ok(if matches {
                drops
                    .pending
                    .take()
                    .map(|pending| (workspace.clone(), pending))
            } else {
                None
            })
        })
    }
}

fn session_error() -> Error {
    Error::new("SESSION_ERROR", "应用暂时无法读取工作区会话")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn import_cancellation_and_commit_boundary_are_mutually_exclusive() {
        for _ in 0..32 {
            let job = Arc::new(ExchangeJob::new(ExchangeKind::Import));
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let (cancelled, committing) = std::thread::scope(|scope| {
                let a = job.clone();
                let a_barrier = barrier.clone();
                let cancel = scope.spawn(move || {
                    a_barrier.wait();
                    a.request_cancel().unwrap()
                });
                let b = job.clone();
                let commit = scope.spawn(move || {
                    barrier.wait();
                    b.checkpoint(true).is_ok()
                });
                (cancel.join().unwrap(), commit.join().unwrap())
            });
            assert_ne!(cancelled, committing);
            if cancelled {
                assert_eq!(job.checkpoint(false).unwrap_err().code, "IMPORT_CANCELLED");
            } else {
                assert!(!job.request_cancel().unwrap());
            }
        }
    }

    #[test]
    fn forgetting_one_recent_workspace_only_updates_the_saved_list() {
        let sandbox = tempfile::tempdir().unwrap();
        let parent = sandbox.path().join("ResearchAtlas");
        let nested = parent.join("ResearchAtlas");
        fs::create_dir_all(&nested).unwrap();
        fs::write(parent.join("workspace.json"), b"parent").unwrap();
        fs::write(nested.join("workspace.json"), b"nested").unwrap();
        let directory = sandbox.path().join("config");
        let config = directory.join("recent-workspaces.json");
        let previous = RecentWorkspace {
            path: parent.clone(),
            name: "ResearchAtlas".into(),
            workspace_id: Some(Uuid::new_v4()),
        };
        write_app_config(&directory.join("last-workspace.json"), &previous).unwrap();
        write_recents(
            &config,
            &[
                RecentWorkspace {
                    path: nested.clone(),
                    name: "ResearchAtlas".into(),
                    workspace_id: None,
                },
                previous.clone(),
            ],
        )
        .unwrap();
        forget_recent(&config, &parent).unwrap();
        forget_recent(&config, &parent).unwrap();
        let last: RecentWorkspace =
            serde_json::from_slice(&fs::read(directory.join("last-workspace.json")).unwrap())
                .unwrap();
        assert_eq!(last.path, parent);
        remember_open(&directory, last.clone(), WorkspaceOpen::Startup).unwrap();
        let rows = read_recents(&config).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, nested);
        let mut upgraded = rows[0].clone();
        upgraded.workspace_id = Some(Uuid::new_v4());
        remember_open(&directory, upgraded.clone(), WorkspaceOpen::Startup).unwrap();
        let rows = read_recents(&config).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].workspace_id, upgraded.workspace_id);
        assert_eq!(fs::read(parent.join("workspace.json")).unwrap(), b"parent");
        assert_eq!(fs::read(nested.join("workspace.json")).unwrap(), b"nested");
        remember_open(&directory, last, WorkspaceOpen::Explicit).unwrap();
        let rows = read_recents(&config).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].path, parent);
        assert_eq!(rows[1].path, nested);
    }

    #[cfg(windows)]
    #[test]
    fn recent_workspaces_treat_windows_path_prefixes_as_the_same_location() {
        let sandbox = tempfile::tempdir().unwrap();
        let full = sandbox.path().canonicalize().unwrap();
        let legacy = dunce::simplified(&full).to_path_buf();
        assert_ne!(full, legacy);
        let directory = sandbox.path().join("config");
        let file = directory.join("recent-workspaces.json");
        let last = RecentWorkspace {
            path: full.clone(),
            name: "当前工作区".into(),
            workspace_id: Some(Uuid::new_v4()),
        };
        let old = RecentWorkspace {
            path: legacy.clone(),
            workspace_id: None,
            ..last.clone()
        };
        let nested = RecentWorkspace {
            path: legacy.join("另一工作区"),
            ..old.clone()
        };
        write_recents(&file, &[last.clone(), old.clone(), nested.clone()]).unwrap();
        let rows = read_recents(&file).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].workspace_id, last.workspace_id);
        write_recents(&file, &[old, nested.clone()]).unwrap();
        remember_open(&directory, last.clone(), WorkspaceOpen::Startup).unwrap();
        assert_eq!(
            read_recents(&file).unwrap()[0].workspace_id,
            last.workspace_id
        );
        remember_open(&directory, last, WorkspaceOpen::Explicit).unwrap();
        assert_eq!(read_recents(&file).unwrap().len(), 2);
        forget_recent(&file, &legacy).unwrap();
        let rows = read_recents(&file).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, nested.path);
    }

    #[test]
    fn saved_locations_require_the_remembered_identity_but_legacy_entries_can_open() {
        let sandbox = tempfile::tempdir().unwrap();
        let source = Workspace::create(sandbox.path().join("原库"), "科研工作区").unwrap();
        let replacement = Workspace::create(sandbox.path().join("当前位置"), "科研工作区").unwrap();
        let mut entry: RecentWorkspace = serde_json::from_value(json!({
            "path":replacement.root(),"name":"科研工作区"
        }))
        .unwrap();
        assert!(inspect_saved_workspace(&entry).is_ok());
        let expected = source.info().unwrap().workspace_id;
        entry.workspace_id = Some(expected);
        let error = inspect_saved_workspace(&entry).unwrap_err();
        assert_eq!(error.code, "SAVED_WORKSPACE_MISMATCH");
        assert_eq!(error.details["expected_workspace_id"], json!(expected));
        entry.path = source.root().to_owned();
        assert!(inspect_saved_workspace(&entry).is_ok());
    }

    #[test]
    fn map_image_publication_keeps_existing_files_and_cleans_up_staging() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("科研图谱.svg");
        let bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>";
        write_new_export_file(&output, |file| file.write_all(bytes)).unwrap();
        assert_eq!(fs::read(&output).unwrap(), bytes);
        assert_eq!(
            write_new_export_file(&output, |file| file.write_all(b"different"))
                .unwrap_err()
                .code,
            "OUTPUT_EXISTS"
        );
        assert_eq!(fs::read(&output).unwrap(), bytes);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn interrupted_rescue_export_leaves_no_file_and_can_retry_with_the_same_name() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("科研草稿.md");
        let text = "# 内存中的草稿\r\n第一段\r\n第二段\r\n";
        let error = write_new_export_file(&output, |file| {
            file.write_all("# 内存中的草稿\r\n".as_bytes())?;
            Err(std::io::ErrorKind::StorageFull.into())
        })
        .unwrap_err();
        assert_eq!(error.code, "STORAGE_FULL");
        assert!(!output.exists());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);

        write_new_export_file(&output, |file| file.write_all(text.as_bytes())).unwrap();
        assert_eq!(fs::read(&output).unwrap(), text.as_bytes());
    }

    #[test]
    fn a_workspace_switch_keeps_in_flight_tasks_bound_and_invalidates_old_file_choices() {
        let temporary = tempfile::tempdir().unwrap();
        let first = Workspace::create(temporary.path().join("工作区甲"), "甲").unwrap();
        let second = Workspace::create(temporary.path().join("工作区乙"), "乙").unwrap();
        let owner = Uuid::new_v4();
        for workspace in [&first, &second] {
            workspace
                .apply_batch(
                    Uuid::new_v4(),
                    json!({"operations":[{"action":"create","id":owner,
                "kind":"category","fields":{"role":"direction","title":"同一对象标识"}}]}),
                )
                .unwrap();
        }
        let session = Session::default();
        let first_token = Uuid::new_v4();
        let second_token = Uuid::new_v4();
        let ticket = Uuid::new_v4();
        let page_target = Uuid::new_v4();
        session.activate(first_token, first.clone(), None).unwrap();
        session
            .imports
            .lock()
            .unwrap()
            .insert(ticket, (first_token, temporary.path().join("已选择的目录")));
        session
            .set_drop_target(first_token, page_target, Some(owner), None, false)
            .unwrap();

        let in_flight = session.selected(first_token).unwrap();
        let task = std::thread::scope(|scope| {
            let (resume, wait) = mpsc::channel();
            let work = scope.spawn(move || {
                wait.recv().unwrap();
                dispatch(
                    &in_flight,
                    "task create",
                    json!({"target_id":owner,"create_topics":true}),
                )
                .unwrap()
            });
            session
                .activate(second_token, second.clone(), None)
                .unwrap();
            resume.send(()).unwrap();
            work.join().unwrap()
        });
        assert_eq!(
            session.selected(first_token).unwrap_err().code,
            "SESSION_CHANGED"
        );
        assert_eq!(
            session.selected(second_token).unwrap().info().unwrap(),
            second.info().unwrap()
        );
        assert!(!session.imports.lock().unwrap().contains_key(&ticket));
        assert!(session.attachment_drop_target().is_none());
        session
            .set_drop_target(second_token, page_target, Some(owner), None, false)
            .unwrap();
        assert_eq!(
            session
                .set_drop_target(first_token, page_target, None, None, true)
                .unwrap_err()
                .code,
            "SESSION_CHANGED"
        );
        assert_eq!(
            session.attachment_drop_target().unwrap().token,
            second_token
        );
        let modal = Uuid::new_v4();
        let attachment_panel = Uuid::new_v4();
        let resource_owner = Uuid::new_v4();
        let original_folder = Uuid::new_v4();
        let dropped_paths = vec![temporary.path().join("拖入的文件")];
        let (_, _, previous_drop) = session
            .offer_attachment_drop(dropped_paths.clone())
            .unwrap();
        session
            .set_drop_target(second_token, modal, None, None, false)
            .unwrap();
        assert!(session.attachment_drop_target().is_none());
        assert!(
            session
                .accept_attachment_drop(second_token, page_target, previous_drop)
                .unwrap()
                .is_none()
        );
        assert!(
            session
                .offer_attachment_drop(dropped_paths.clone())
                .is_none()
        );
        session
            .set_drop_target(
                second_token,
                attachment_panel,
                Some(resource_owner),
                None,
                false,
            )
            .unwrap();
        session
            .set_drop_target(
                second_token,
                page_target,
                Some(owner),
                Some(original_folder),
                false,
            )
            .unwrap();
        assert_eq!(
            session.attachment_drop_target().unwrap().owner,
            resource_owner
        );
        session
            .set_drop_target(second_token, attachment_panel, None, None, true)
            .unwrap();
        assert!(session.attachment_drop_target().is_none());
        session
            .set_drop_target(second_token, modal, None, None, true)
            .unwrap();
        assert_eq!(
            session.attachment_drop_target().unwrap().folder_id,
            Some(original_folder)
        );
        let (_, registration, ticket) = session
            .offer_attachment_drop(dropped_paths.clone())
            .unwrap();
        assert!(
            session
                .accept_attachment_drop(second_token, modal, ticket)
                .unwrap()
                .is_none()
        );
        let (_, pending) = session
            .accept_attachment_drop(second_token, registration, ticket)
            .unwrap()
            .unwrap();
        assert_eq!(pending.target.folder_id, Some(original_folder));
        assert_eq!(pending.paths, dropped_paths);
        assert!(
            session
                .accept_attachment_drop(second_token, registration, ticket)
                .unwrap()
                .is_none()
        );
        let task_id = Uuid::parse_str(task["payload"]["task_id"].as_str().unwrap()).unwrap();
        assert_eq!(
            first.research_task(task_id).unwrap().payload.workspace_id,
            first.info().unwrap().workspace_id
        );
        assert_eq!(
            second.research_task(task_id).unwrap_err().code,
            "TASK_NOT_FOUND"
        );
    }
}

async fn worker<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| session_error())?
}

fn app_config_directory(app: &AppHandle) -> Result<PathBuf> {
    if let Some(directory) = std::env::var_os("RESEARCHATLAS_APP_CONFIG_DIR") {
        let path = PathBuf::from(directory);
        if !path.is_absolute() || !path.is_dir() {
            return Err(Error::new("APP_CONFIG", "应用配置目录必须是现有的绝对路径"));
        }
        return path.canonicalize().map_err(Into::into);
    }
    app.path()
        .app_config_dir()
        .map_err(|error| Error::new("APP_CONFIG", error.to_string()))
}

fn recent_file(app: &AppHandle) -> Result<PathBuf> {
    Ok(app_config_directory(app)?.join("recent-workspaces.json"))
}

fn last_workspace_file(app: &AppHandle) -> Result<PathBuf> {
    Ok(app_config_directory(app)?.join("last-workspace.json"))
}

fn read_recents(file: &Path) -> Result<Vec<RecentWorkspace>> {
    match fs::read(file) {
        Ok(bytes) => {
            let mut rows: Vec<RecentWorkspace> = serde_json::from_slice(&bytes)?;
            let mut seen = BTreeSet::new();
            rows.retain(|entry| seen.insert(dunce::simplified(&entry.path).to_path_buf()));
            Ok(rows)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

fn write_recents(file: &Path, rows: &[RecentWorkspace]) -> Result<()> {
    write_app_config(file, rows)
}

fn write_app_config<T: Serialize + ?Sized>(file: &Path, value: &T) -> Result<()> {
    let parent = file
        .parent()
        .ok_or_else(|| Error::new("APP_CONFIG", "找不到应用配置目录"))?;
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut temporary, value)?;
    temporary.as_file().sync_all()?;
    temporary.persist(file).map_err(|error| error.error)?;
    Ok(())
}

fn forget_recent(file: &Path, path: &Path) -> Result<()> {
    let mut recents = read_recents(file)?;
    let previous_len = recents.len();
    recents.retain(|entry| dunce::simplified(&entry.path) != dunce::simplified(path));
    if recents.len() != previous_len {
        write_recents(file, &recents)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum WorkspaceOpen {
    Explicit,
    Startup,
}

fn remember_open(directory: &Path, last: RecentWorkspace, opened: WorkspaceOpen) -> Result<()> {
    let last_file = directory.join("last-workspace.json");
    let location = dunce::simplified(&last.path);
    if matches!(opened, WorkspaceOpen::Startup) {
        write_app_config(&last_file, &last)?;
        let file = directory.join("recent-workspaces.json");
        let mut recents = read_recents(&file)?;
        if let Some(entry) = recents.iter_mut().find(|entry| {
            dunce::simplified(&entry.path) == location && entry.workspace_id.is_none()
        }) {
            entry.workspace_id = last.workspace_id;
            write_recents(&file, &recents)?;
        }
        return Ok(());
    }
    let file = directory.join("recent-workspaces.json");
    let mut recents = read_recents(&file).unwrap_or_default();
    recents.retain(|entry| dunce::simplified(&entry.path) != location);
    recents.insert(0, last.clone());
    recents.truncate(12);
    let recent_result = write_recents(&file, &recents);
    let last_result = write_app_config(&last_file, &last);
    recent_result.and(last_result)
}

fn inspect_saved_workspace(entry: &RecentWorkspace) -> Result<Workspace> {
    let (workspace, workspace_id) =
        Workspace::inspect_with_identity(&entry.path).map_err(|error| {
            Error::new(
                error.code,
                format!(
                    "无法打开「{}」的记录位置（{}）。{}",
                    entry.name,
                    entry.path.display(),
                    error.message
                ),
            )
            .with_details(serde_json::json!({"path":entry.path,"cause":error}))
        })?;
    if let Some(expected) = entry.workspace_id
        && workspace_id != expected
    {
        return Err(Error::new("SAVED_WORKSPACE_MISMATCH",
            format!("「{}」的原位置现在是另一个工作区。请手动打开要使用的目录。", entry.name))
            .with_details(serde_json::json!({"path":entry.path,"expected_workspace_id":expected,"actual_workspace_id":workspace_id})));
    }
    Ok(workspace)
}

fn activate(
    app: &AppHandle,
    workspace: Workspace,
    opened: WorkspaceOpen,
) -> Result<ActiveWorkspace> {
    let (info, blocked) = match workspace.info() {
        Ok(info) => (ActiveWorkspaceInfo::Ready(info), None),
        Err(error)
            if matches!(
                error.code,
                "RECOVERY_REQUIRED" | "WORKSPACE_SCHEMA_INCOMPLETE"
            ) =>
        {
            let code = error.code;
            let info = workspace.inspect_recovery_info().map_err(|_| error)?;
            (ActiveWorkspaceInfo::Recovery(info), Some(code))
        }
        Err(error) => return Err(error),
    };
    let recovery_required = blocked.is_some()
        || matches!(&info, ActiveWorkspaceInfo::Ready(info) if info.recovery_check_pending);
    let path = workspace.root().display().to_string();
    let token = Uuid::new_v4();
    let root = workspace.root().to_path_buf();
    let watcher = if recovery_required {
        None
    } else {
        record_watcher(app, token, workspace.clone()).ok()
    };
    app.state::<Session>().activate(token, workspace, watcher)?;
    let (name, workspace_id) = match &info {
        ActiveWorkspaceInfo::Ready(info) => (&info.name, info.workspace_id),
        ActiveWorkspaceInfo::Recovery(info) => (&info.name, info.workspace_id),
    };
    let last = RecentWorkspace {
        path: root,
        name: name.to_owned(),
        workspace_id: Some(workspace_id),
    };
    let remembered = (|| {
        let directory = app_config_directory(app)?;
        let session = app.state::<Session>();
        let _lock = session.recent_updates.lock().map_err(|_| session_error())?;
        remember_open(&directory, last, opened)
    })();
    if let Err(error) = remembered {
        eprintln!("{}", error.message);
    }
    Ok(ActiveWorkspace {
        token,
        path,
        info,
        recovery_required,
        schema_repair_required: blocked == Some("WORKSPACE_SCHEMA_INCOMPLETE"),
    })
}

#[tauri::command]
async fn synchronize_workspace(state: State<'_, Session>, token: Uuid) -> Result<usize> {
    let workspace = state.selected(token)?;
    worker(move || {
        for _ in 0..4 {
            match workspace.synchronize_markdown() {
                Err(error) if error.code == "WORKSPACE_LOCKED" => {
                    std::thread::sleep(Duration::from_millis(120))
                }
                result => return result,
            }
        }
        workspace.synchronize_markdown()
    })
    .await
}

fn record_watcher(
    app: &AppHandle,
    token: Uuid,
    workspace: Workspace,
) -> Result<RecommendedWatcher> {
    let (queue, events) = mpsc::channel::<Vec<PathBuf>>();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event {
            if event.kind.is_create() || event.kind.is_modify() || event.kind.is_remove() {
                let _ = queue.send(event.paths);
            }
        }
    })
    .map_err(|error| Error::new("FILE_WATCHER", error.to_string()))?;
    for folder in ["content", "prompts"] {
        watcher
            .watch(&workspace.root().join(folder), RecursiveMode::Recursive)
            .map_err(|error| Error::new("FILE_WATCHER", error.to_string()))?;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut paths = BTreeSet::new();
        while let Ok(first) = events.recv() {
            paths.extend(first);
            for _ in 0..20 {
                match events.recv_timeout(Duration::from_millis(100)) {
                    Ok(more) => paths.extend(more),
                    Err(_) => break,
                }
            }
            if app.state::<Session>().selected(token).is_err() {
                break;
            }
            let relative = std::mem::take(&mut paths)
                .into_iter()
                .filter_map(|path| {
                    let path = path.canonicalize().unwrap_or(path);
                    path.strip_prefix(workspace.root())
                        .ok()?
                        .to_str()
                        .map(|value| value.replace(std::path::MAIN_SEPARATOR, "/"))
                })
                .filter(|path| path.ends_with(".md"))
                .collect::<BTreeSet<_>>();
            if relative.is_empty() {
                continue;
            }
            for retry in 0..5 {
                match workspace.synchronize_markdown_paths(&relative) {
                    Ok(ids) => {
                        if !ids.is_empty() {
                            let _ = app.emit(
                                "researchatlas-markdown",
                                serde_json::json!({"token":token,"ids":ids}),
                            );
                        }
                        break;
                    }
                    Err(error) if error.code == "WORKSPACE_LOCKED" && retry < 4 => {
                        std::thread::sleep(Duration::from_millis(120));
                    }
                    Err(_) => break,
                }
            }
        }
    });
    Ok(watcher)
}

fn validate_name(name: &str) -> Result<&str> {
    let name = name.trim();
    let mut parts = Path::new(name).components();
    let valid = matches!(parts.next(), Some(Component::Normal(_)))
        && parts.next().is_none()
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '\\' | '/' | ':' | '?' | '*' | '"' | '<' | '>' | '|'
                )
        });
    if valid {
        Ok(name)
    } else {
        Err(Error::new(
            "INVALID_INPUT",
            "请输入可用作文件夹名称的工作区名",
        ))
    }
}

#[tauri::command]
async fn recent_workspaces(app: AppHandle) -> Result<Vec<RecentWorkspace>> {
    worker(move || read_recents(&recent_file(&app)?)).await
}

#[tauri::command]
async fn forget_recent_workspace(app: AppHandle, path: PathBuf) -> Result<()> {
    worker(move || {
        let session = app.state::<Session>();
        let _lock = session.recent_updates.lock().map_err(|_| session_error())?;
        forget_recent(&recent_file(&app)?, &path)
    })
    .await
}

#[tauri::command]
async fn open_recent(app: AppHandle, path: PathBuf) -> Result<ActiveWorkspace> {
    worker(move || {
        let entry = read_recents(&recent_file(&app)?)?
            .into_iter()
            .find(|entry| dunce::simplified(&entry.path) == dunce::simplified(&path))
            .ok_or_else(|| Error::new("INVALID_INPUT", "该目录不在最近工作区列表中"))?;
        activate(
            &app,
            inspect_saved_workspace(&entry)?,
            WorkspaceOpen::Explicit,
        )
    })
    .await
}

#[tauri::command]
async fn open_last_workspace(app: AppHandle) -> Result<Option<ActiveWorkspace>> {
    worker(move || {
        let file = last_workspace_file(&app)?;
        let last = match fs::read(&file) {
            Ok(bytes) => Some(serde_json::from_slice::<RecentWorkspace>(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                read_recents(&recent_file(&app)?)?.into_iter().next()
            }
            Err(error) => return Err(error.into()),
        };
        last.map(|entry| {
            activate(
                &app,
                inspect_saved_workspace(&entry)?,
                WorkspaceOpen::Startup,
            )
        })
        .transpose()
    })
    .await
}

#[tauri::command]
async fn select_workspace(
    app: AppHandle,
    create_name: Option<String>,
    sample: Option<bool>,
) -> Result<Option<ActiveWorkspace>> {
    worker(move || {
        let name = create_name.as_deref().map(validate_name).transpose()?;
        let sample = sample.unwrap_or(false);
        if sample && name.is_none() {
            return Err(Error::new("INVALID_INPUT", "请填写示例工作区名称"));
        }
        let title = if sample {
            "选择示例工作区的上级文件夹"
        } else if name.is_some() {
            "选择新建工作区的上级文件夹"
        } else {
            "打开 ResearchAtlas 工作区"
        };
        let Some(selection) = app.dialog().file().set_title(title).blocking_pick_folder() else {
            return Ok(None);
        };
        let path = selection
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地文件夹"))?;
        let workspace = match name {
            Some(name) if sample => Workspace::create_sample(&path.join(name), name)?,
            Some(name) => Workspace::create(path.join(name), name)?,
            None => Workspace::inspect(path)?,
        };
        activate(&app, workspace, WorkspaceOpen::Explicit).map(Some)
    })
    .await
}

#[tauri::command]
fn begin_exchange_job(
    state: State<'_, Session>,
    token: Option<Uuid>,
    job: Uuid,
    kind: ExchangeKind,
) -> Result<()> {
    if token.is_none() && kind != ExchangeKind::Restore {
        return Err(Error::new("SESSION_CHANGED", "请先打开工作区"));
    }
    state.with_current(token, || {
        let mut jobs = state.exchange_jobs.lock().map_err(|_| session_error())?;
        if jobs.contains_key(&job) {
            return Err(Error::new("EXCHANGE_JOB_EXISTS", "操作标识已使用"));
        }
        jobs.insert(job, (token, Arc::new(ExchangeJob::new(kind))));
        Ok(())
    })
}

#[tauri::command]
fn cancel_exchange_job(state: State<'_, Session>, token: Option<Uuid>, job: Uuid) -> Result<bool> {
    state.with_exchange_job(token, job, |operation| operation.request_cancel())
}

#[tauri::command]
fn end_exchange_job(state: State<'_, Session>, token: Option<Uuid>, job: Uuid) -> Result<()> {
    state.with_current(token, || {
        let mut jobs = state.exchange_jobs.lock().map_err(|_| session_error())?;
        if let Some((session, operation)) = jobs.get(&job) {
            if *session != token || operation.in_use.load(Ordering::SeqCst) {
                return Err(operation.busy_error());
            }
            jobs.remove(&job);
        }
        Ok(())
    })
}

fn export_observer<'a>(
    app: &'a AppHandle,
    token: Uuid,
    job: Uuid,
    active: &'a ActiveExchangeCall,
) -> impl Fn(ExportProgress) -> Result<()> + 'a {
    let publish = exchange_observer(
        app,
        Some(token),
        job,
        active,
        "researchatlas-export-progress",
    );
    move |event| {
        let (stage, processed, total) = match event {
            ExportProgress::Reading { records } => ("reading", records as u64, 0),
            ExportProgress::Selecting => ("selecting", 0, 0),
            ExportProgress::Gathering { records, total } => {
                ("gathering", records as u64, total as u64)
            }
            ExportProgress::History { records } => ("history", records as u64, 0),
            ExportProgress::Rendering => ("rendering", 0, 0),
            ExportProgress::Writing { bytes, total } => ("writing", bytes, total),
            ExportProgress::Finalizing => ("finalizing", 0, 0),
            ExportProgress::Publishing => ("publishing", 0, 0),
        };
        publish(stage, processed, total)
    }
}

fn exchange_observer<'a>(
    app: &'a AppHandle,
    token: Option<Uuid>,
    job: Uuid,
    active: &'a ActiveExchangeCall,
    channel: &'static str,
) -> impl Fn(&'static str, u64, u64) -> Result<()> + 'a {
    let last = Mutex::new((None, Instant::now() - Duration::from_secs(1)));
    move |stage, processed, total| {
        let publishing = stage == "publishing";
        let mut previous = last.lock().map_err(|_| session_error())?;
        let now = Instant::now();
        let changed = previous.0 != Some(stage)
            || now.duration_since(previous.1) >= Duration::from_millis(150);
        if changed || publishing {
            app.state::<Session>()
                .with_current(token, || active.0.checkpoint(publishing))?;
            *previous = (Some(stage), now);
            let _ = app.emit(channel, serde_json::json!({
                "token": token, "job": job, "stage": stage, "processed": processed, "total": total,
                "cancellable": !publishing,
            }));
        } else {
            active.0.checkpoint(false)?;
        }
        Ok(())
    }
}

fn backup_observer<'a>(
    app: &'a AppHandle,
    token: Option<Uuid>,
    job: Uuid,
    active: &'a ActiveExchangeCall,
) -> impl Fn(BackupProgress) -> Result<()> + 'a {
    let publish = exchange_observer(app, token, job, active, "researchatlas-backup-progress");
    move |event| publish(event.stage, event.processed, event.total)
}

#[tauri::command]
async fn research_request(
    app: AppHandle,
    state: State<'_, Session>,
    token: Uuid,
    command: String,
    mut payload: Value,
    progress_id: Option<Uuid>,
) -> Result<Value> {
    let workspace = state.selected(token)?;
    if matches!(
        command.as_str(),
        "import inspect"
            | "import validate"
            | "import preview"
            | "import apply"
            | "reference bibliography-preview"
            | "reference bibliography-import"
            | "attachment version-preview"
            | "attachment version-apply"
    ) {
        let ticket = payload
            .get("ticket")
            .and_then(Value::as_str)
            .and_then(|id| Uuid::parse_str(id).ok())
            .ok_or_else(|| Error::new("INPUT_SELECTION_REQUIRED", "请先选择导入来源"))?;
        let grants = state.imports.lock().map_err(|_| session_error())?;
        let path = grants
            .get(&ticket)
            .filter(|(session, _)| *session == token)
            .map(|(_, path)| path)
            .ok_or_else(|| Error::new("INPUT_SELECTION_REQUIRED", "导入来源选择已失效"))?;
        payload
            .as_object_mut()
            .expect("identified payload")
            .remove("ticket");
        payload["path"] = serde_json::json!(path);
    }
    if matches!(
        command.as_str(),
        "attachment add"
            | "attachment export"
            | "attachment export-many"
            | "task export"
            | "workspace backup"
            | "workspace repair-preview"
            | "workspace repair-apply"
            | "section export"
            | "export package"
            | "export markdown"
            | "export markdown-objects"
            | "export markdown-sections"
            | "export html"
            | "export json"
            | "export csv"
            | "reference bibliography-export"
    ) {
        return Err(Error::new(
            "INPUT_SELECTION_REQUIRED",
            "请通过系统文件对话框选择附件位置",
        ));
    }
    let running = if let Some(id) = progress_id {
        let kind = match command.as_str() {
            "import inspect" | "import preview" | "import apply" => ExchangeKind::Import,
            "export preview" => ExchangeKind::Export,
            _ => return Err(Error::new("INVALID_INPUT", "此命令不支持进度跟踪")),
        };
        Some((id, state.start_exchange(Some(token), id, kind)?))
    } else {
        None
    };
    worker(move || {
        if let Some((job, active)) = &running && active.0.kind == ExchangeKind::Export {
            return preview_export_from_payload(&workspace, payload, Some(&export_observer(&app, token, *job, active)));
        }
        let result = if let Some((job_id, active)) = &running {
            let last = Mutex::new((None, Instant::now() - Duration::from_secs(1)));
            let observer = |progress: research_core::ImportProgress| {
                active.0.checkpoint(progress.stage == "committing")?;
                let mut previous = last.lock().map_err(|_| session_error())?;
                let now = Instant::now();
                if previous.0 != Some(progress.stage) || now.duration_since(previous.1) >= Duration::from_millis(150)
                    || (progress.total > 0 && progress.processed == progress.total)
                {
                    *previous = (Some(progress.stage), now);
                    let _ = app.emit("researchatlas-import-progress", serde_json::json!({
                        "token":token,"job":job_id,"mode":match command.as_str() {
                            "import inspect" => "inspect", "import preview" => "preview", _ => "apply"
                        },
                        "stage":progress.stage,"processed":progress.processed,"total":progress.total,
                        "cancellable":progress.stage != "committing",
                    }));
                }
                Ok(())
            };
            dispatch_with_import_observer(&workspace, &command, payload, &observer)?
        } else {
            dispatch(&workspace, &command, payload)?
        };
        let may_resume_watcher = match command.as_str() {
            "workspace info" => result["recovery_check_pending"] == false,
            "workspace verify-recovery" => result["healthy"] == true,
            "workspace repair-schema" if result["repaired"] == true => {
                !workspace.info()?.recovery_check_pending
            }
            _ => false,
        };
        if may_resume_watcher {
            resume_workspace_watcher(&app, token)?;
        }
        Ok(result)
    })
    .await
}

#[tauri::command]
async fn preview_trash_purge(
    state: State<'_, Session>,
    token: Uuid,
    batch: Uuid,
) -> Result<TrashPurgePreview> {
    let workspace = state.selected(token)?;
    worker(move || workspace.preview_trash_purge(batch)).await
}

#[tauri::command]
async fn apply_trash_purge(
    state: State<'_, Session>,
    token: Uuid,
    operation: Uuid,
    batch: Uuid,
    expected_revision: i64,
    confirmation: String,
) -> Result<Value> {
    let workspace = state.selected(token)?;
    worker(move || workspace.apply_trash_purge(operation, batch, expected_revision, &confirmation))
        .await
}

fn choose_output(
    app: &AppHandle,
    title: &str,
    filename: &str,
    extensions: &[&str],
) -> Result<Option<PathBuf>> {
    app.dialog()
        .file()
        .set_title(title)
        .set_file_name(filename)
        .add_filter(title, extensions)
        .blocking_save_file()
        .map(|file| {
            file.into_path()
                .map_err(|_| Error::new("INVALID_OUTPUT_PATH", "请使用本地输出位置"))
        })
        .transpose()
}

fn export_history(app: &AppHandle) -> Result<ExportHistory> {
    let path = app_config_directory(app)?;
    Ok(ExportHistory::new(path.join("export-history.sqlite")))
}

fn remember_export(app: &AppHandle, workspace: &Workspace, token: Uuid, result: &Value) {
    let saved = (|| export_history(app)?.record(workspace.inspect_info()?.workspace_id, result))();
    if let Err(error) = saved {
        let _ = app.emit(
            "researchatlas-export-history-warning",
            serde_json::json!({
                "token": token,
                "message": format!("文件已导出，导出历史登记失败：{}", error.message),
            }),
        );
    }
}

#[tauri::command]
async fn list_export_history(app: AppHandle, token: Uuid, before: Option<Uuid>) -> Result<Value> {
    let workspace = app.state::<Session>().selected(token)?;
    worker(move || export_history(&app)?.list(workspace.inspect_info()?.workspace_id, before, None))
        .await
}

#[tauri::command]
async fn export_bibliography(
    app: AppHandle,
    token: Uuid,
    format: BibliographyFormat,
    ids: Option<Vec<Uuid>>,
    include_archived: bool,
) -> Result<Option<Value>> {
    worker(move || {
        let state = app.state::<Session>();
        let workspace = state.selected(token)?;
        let (name, extension) = match format {
            BibliographyFormat::Bibtex => ("科研文献.bib", "bib"),
            BibliographyFormat::Ris => ("科研文献.ris", "ris"),
            BibliographyFormat::Csv => ("科研文献.csv", "csv"),
        };
        let Some(path) = choose_output(&app, "导出文献清单", name, &[extension])? else {
            return Ok(None);
        };
        state.selected(token)?;
        if BibliographyFormat::for_path(&path)? != format {
            return Err(Error::new(
                "INVALID_OUTPUT_PATH",
                format!("请使用 .{extension} 扩展名"),
            ));
        }
        let result = workspace.bibliography_export(&path, format, ids, include_archived)?;
        remember_export(&app, &workspace, token, &result);
        Ok(Some(result))
    })
    .await
}

#[tauri::command]
async fn export_research(
    app: AppHandle,
    token: Uuid,
    format: ExportFormat,
    scope: ExportScope,
    limits: PackageLimits,
    directory_name: Option<String>,
    plan: Option<String>,
    progress_id: Option<Uuid>,
) -> Result<Option<Value>> {
    worker(move || {
        let session = app.state::<Session>();
        let ws = session.selected(token)?;
        let running = progress_id
            .map(|job| session.start_exchange(Some(token), job, ExchangeKind::Export))
            .transpose()?;
        let output = match format {
            ExportFormat::Directory
            | ExportFormat::MarkdownObjects
            | ExportFormat::MarkdownSections => {
                let (default_name, title) = if format == ExportFormat::Directory {
                    ("科研数据包", "选择数据包目录的上级位置")
                } else {
                    ("科研 Markdown 报告", "选择 Markdown 报告目录的上级位置")
                };
                let name = validate_name(directory_name.as_deref().unwrap_or(default_name))?;
                let Some(parent) = app.dialog().file().set_title(title).blocking_pick_folder()
                else {
                    return Ok(None);
                };
                Some(
                    parent
                        .into_path()
                        .map_err(|_| Error::new("INVALID_OUTPUT_PATH", "请选择本地文件夹"))?
                        .join(name),
                )
            }
            ExportFormat::Zip => choose_output(&app, "导出科研数据包", "科研数据包.zip", &["zip"])?,
            ExportFormat::Markdown => choose_output(&app, "导出科研报告", "科研报告.md", &["md"])?,
            ExportFormat::Html => {
                choose_output(&app, "导出 HTML 报告", "科研报告.html", &["html"])?
            }
            ExportFormat::Csv => choose_output(&app, "导出 CSV 清单", "科研清单.csv", &["csv"])?,
            ExportFormat::Json => {
                choose_output(&app, "导出 JSON 记录", "科研记录.json", &["json"])?
            }
        };
        let Some(path) = output else {
            return Ok(None);
        };
        session.selected(token)?;
        let request = ExportRequest {
            path,
            format,
            scope,
            limits,
        };
        let result = if let Some((job, active)) = progress_id.zip(running.as_ref()) {
            ws.export_observed(
                request,
                plan.as_deref(),
                Some(&export_observer(&app, token, job, active)),
            )?
        } else {
            ws.export_reviewed(request, plan.as_deref())?
        };
        remember_export(&app, &ws, token, &result);
        Ok(Some(result))
    })
    .await
}

#[tauri::command]
async fn export_task_archive(
    app: AppHandle,
    token: Uuid,
    id: Uuid,
) -> Result<Option<research_core::ResearchTask>> {
    worker(move || {
        let session = app.state::<Session>();
        let ws = session.selected(token)?;
        let Some(path) = choose_output(&app, "导出外部调研任务", "科研调研任务.zip", &["zip"])?
        else {
            return Ok(None);
        };
        session.selected(token)?;
        ws.export_task(id, &path).map(Some)
    })
    .await
}

#[tauri::command]
async fn back_up_workspace(
    app: AppHandle,
    token: Uuid,
    progress_id: Option<Uuid>,
) -> Result<Option<Value>> {
    worker(move || {
        let session = app.state::<Session>();
        let ws = session.selected(token)?;
        let running = progress_id
            .map(|job| {
                session
                    .start_exchange(Some(token), job, ExchangeKind::Backup)
                    .map(|active| (job, active))
            })
            .transpose()?;
        let Some(path) = choose_output(
            &app,
            "保存完整工作区备份",
            "ResearchAtlas-完整备份.zip",
            &["zip"],
        )?
        else {
            return Ok(None);
        };
        session.selected(token)?;
        let observe = running
            .as_ref()
            .map(|(job, active)| backup_observer(&app, Some(token), *job, active));
        ws.backup_observed(
            &path,
            observe
                .as_ref()
                .map(|observe| observe as &research_core::BackupObserver<'_>),
        )
        .map(Some)
    })
    .await
}

#[tauri::command]
async fn inspect_restore_backup(
    app: AppHandle,
    progress_id: Option<Uuid>,
) -> Result<Option<RestoreSource>> {
    worker(move || {
        let session = app.state::<Session>();
        let current = session.current_token()?;
        let running = progress_id
            .map(|job| {
                session
                    .start_exchange(current, job, ExchangeKind::Restore)
                    .map(|active| (job, active))
            })
            .transpose()?;
        let Some(backup) = app
            .dialog()
            .file()
            .set_title("选择完整工作区备份")
            .add_filter("ZIP 备份", &["zip"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let source = backup
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地备份文件"))?;
        let observe = running
            .as_ref()
            .map(|(job, active)| backup_observer(&app, current, *job, active));
        let preview = Workspace::inspect_backup_observed(
            &source,
            observe
                .as_ref()
                .map(|observe| observe as &research_core::BackupObserver<'_>),
        )?;
        let ticket = Uuid::new_v4();
        session.save_restore(
            RestoreGrant {
                ticket,
                session: current,
                source: source.clone(),
                preview: preview.clone(),
                destination: None,
                published_workspace_id: None,
            },
            false,
        )?;
        Ok(Some(RestoreSource {
            ticket,
            path: source,
            preview,
        }))
    })
    .await
}

#[tauri::command]
async fn choose_restore_destination(
    app: AppHandle,
    ticket: Uuid,
    name: String,
) -> Result<Option<RestoreDestination>> {
    worker(move || {
        let name = validate_name(&name)?;
        let session = app.state::<Session>();
        let mut grant = session.selected_restore(ticket)?;
        let Some(parent) = app
            .dialog()
            .file()
            .set_title("选择恢复目录的上级位置")
            .blocking_pick_folder()
        else {
            return Ok(None);
        };
        let target = parent
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地文件夹"))?
            .join(name);
        let destination =
            Workspace::preview_restore_destination(&grant.source, &target, grant.preview.bytes)?;
        grant.destination = Some(destination.clone());
        grant.published_workspace_id = None;
        session.save_restore(grant, true)?;
        Ok(Some(destination))
    })
    .await
}

#[tauri::command]
async fn restore_workspace(
    app: AppHandle,
    ticket: Uuid,
    progress_id: Option<Uuid>,
    independent: Option<bool>,
) -> Result<ActiveWorkspace> {
    worker(move || {
        let session = app.state::<Session>();
        let mut grant = session.selected_restore(ticket)?;
        let running = progress_id
            .map(|job| {
                session
                    .start_exchange(grant.session, job, ExchangeKind::Restore)
                    .map(|active| (job, active))
            })
            .transpose()?;
        let destination = grant
            .destination
            .clone()
            .ok_or_else(|| Error::new("INPUT_SELECTION_REQUIRED", "请先选择并预览恢复位置"))?;
        let observe = running
            .as_ref()
            .map(|(job, active)| backup_observer(&app, grant.session, *job, active));
        let restored = Workspace::restore_selected_backup_observed(
            &grant.source,
            &destination.path,
            independent.unwrap_or_default(),
            Some(&grant.preview.plan),
            observe
                .as_ref()
                .map(|observe| observe as &research_core::BackupObserver<'_>),
        );
        let (workspace, workspace_id) = match restored {
            Ok(restored) => restored,
            Err(error) => {
                if error.code == "RESTORE_OPEN_FAILED"
                    && let Some(id) = error.details["workspace_id"].as_str()
                        .and_then(|id| Uuid::parse_str(id).ok())
                {
                    grant.published_workspace_id = Some(id);
                    let _ = session.save_restore(grant, true);
                }
                return Err(error);
            }
        };
        grant.published_workspace_id = Some(workspace_id);
        session
            .save_restore(grant, true)
            .and_then(|_| activate(&app, workspace, WorkspaceOpen::Explicit))
            .map_err(|error| {
                Error::new("RESTORE_OPEN_FAILED", "工作区目录已写入，暂时无法打开")
                    .with_details(serde_json::json!({"path":destination.path,"workspace_id":workspace_id,"open_error":error}))
            })
    })
    .await
}

#[tauri::command]
async fn open_restored_workspace(app: AppHandle, ticket: Uuid) -> Result<ActiveWorkspace> {
    worker(move || {
        let session = app.state::<Session>();
        let grant = session.selected_restore(ticket)?;
        let destination = grant.destination.ok_or_else(|| {
            Error::new(
                "INPUT_SELECTION_REQUIRED",
                "恢复目录记录已失效，请手动打开恢复目录",
            )
        })?;
        let workspace_id = grant.published_workspace_id.ok_or_else(|| {
            Error::new(
                "INPUT_SELECTION_REQUIRED",
                "没有已恢复工作区的记录，请手动打开恢复目录",
            )
        })?;
        let workspace = inspect_saved_workspace(&RecentWorkspace {
            path: destination.path,
            name: grant.preview.name,
            workspace_id: Some(workspace_id),
        })?;
        session.selected_restore(ticket)?;
        activate(&app, workspace, WorkspaceOpen::Explicit)
    })
    .await
}

#[tauri::command]
async fn clone_workspace(
    app: AppHandle,
    token: Uuid,
    name: String,
) -> Result<Option<ActiveWorkspace>> {
    worker(move || {
        let name = validate_name(&name)?;
        let session = app.state::<Session>();
        let workspace = session.selected(token)?;
        let Some(parent) = app
            .dialog()
            .file()
            .set_title("选择独立工作区的上级目录")
            .blocking_pick_folder()
        else {
            return Ok(None);
        };
        let target = parent
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地文件夹"))?
            .join(name);
        session.selected(token)?;
        let cloned = workspace.clone_to(&target)?;
        session.selected(token)?;
        activate(&app, cloned, WorkspaceOpen::Explicit).map(Some)
    })
    .await
}

#[tauri::command]
async fn choose_repair_plan(
    app: AppHandle,
    token: Uuid,
    record_id: Option<Uuid>,
    asset_sha256: Option<String>,
) -> Result<Option<RepairPlan>> {
    worker(move || {
        let session = app.state::<Session>();
        let ws = session.selected(token)?;
        let source_file = if asset_sha256.is_some() {
            let Some(source) = app
                .dialog()
                .file()
                .set_title("选择同散列的附件文件")
                .blocking_pick_file()
            else {
                return Ok(None);
            };
            Some(
                source
                    .into_path()
                    .map_err(|_| Error::new("INVALID_INPUT", "请选择本地附件文件"))?,
            )
        } else {
            None
        };
        let Some(capture) = choose_output(
            &app,
            "保存故障现场副本",
            "ResearchAtlas-现场副本.zip",
            &["zip"],
        )?
        else {
            return Ok(None);
        };
        session.selected(token)?;
        let plan = ws.preview_repair(RepairOptions {
            capture,
            backup: None,
            record_id,
            asset_sha256,
            source_file,
        })?;
        session.with_selected(token, |_| {
            session
                .repairs
                .lock()
                .map_err(|_| session_error())?
                .insert(plan.recovery_id, plan.clone());
            Ok(())
        })?;
        Ok(Some(plan))
    })
    .await
}

#[tauri::command]
async fn apply_repair_plan(
    app: AppHandle,
    state: State<'_, Session>,
    token: Uuid,
    id: Uuid,
) -> Result<Value> {
    let workspace = state.selected(token)?;
    let plan = state
        .repairs
        .lock()
        .map_err(|_| session_error())?
        .get(&id)
        .cloned()
        .ok_or_else(|| Error::new("PLAN_STALE", "从诊断页面重新选择修复目标"))?;
    worker(move || {
        let result = workspace.apply_repair(plan, true)?;
        if result["doctor"]["healthy"] == true {
            resume_workspace_watcher(&app, token)?;
        }
        Ok(result)
    })
    .await
}

fn resume_workspace_watcher(app: &AppHandle, token: Uuid) -> Result<()> {
    let session = app.state::<Session>();
    match session.with_selected(token, |active| {
        let mut watcher = session.watcher.lock().map_err(|_| session_error())?;
        if watcher.is_none() {
            *watcher = record_watcher(app, token, active.clone()).ok();
        }
        Ok(())
    }) {
        Err(error) if error.code == "SESSION_CHANGED" => Ok(()),
        outcome => outcome,
    }
}

#[tauri::command]
async fn choose_import(
    app: AppHandle,
    token: Uuid,
    directory: bool,
) -> Result<Option<ImportSource>> {
    worker(move || {
        app.state::<Session>().selected(token)?;
        let dialog = app.dialog().file().set_title("选择科研数据包");
        let selection = if directory {
            dialog.blocking_pick_folder()
        } else {
            dialog
                .add_filter("科研数据包（JSON / ZIP）", &["json", "zip"])
                .blocking_pick_file()
        };
        let Some(selection) = selection else {
            return Ok(None);
        };
        let path = selection
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地文件或文件夹"))?;
        grant_import_source(&app.state::<Session>(), token, path).map(Some)
    })
    .await
}

#[tauri::command]
async fn choose_bibliography(app: AppHandle, token: Uuid) -> Result<Option<ImportSource>> {
    worker(move || {
        let state = app.state::<Session>();
        state.selected(token)?;
        let Some(selection) = app
            .dialog()
            .file()
            .set_title("选择文献文件")
            .add_filter("BibTeX 或 RIS", &["bib", "ris"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = selection
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地文献文件"))?;
        BibliographyFormat::for_path(&path)?;
        grant_import_source(&state, token, path).map(Some)
    })
    .await
}

#[tauri::command]
async fn choose_attachment_version(app: AppHandle, token: Uuid) -> Result<Option<ImportSource>> {
    worker(move || {
        let state = app.state::<Session>();
        state.selected(token)?;
        let Some(selection) = app
            .dialog()
            .file()
            .set_title("选择附件的新版本文件")
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = selection
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地附件文件"))?;
        grant_import_source(&state, token, path).map(Some)
    })
    .await
}

fn grant_import_source(state: &Session, token: Uuid, path: PathBuf) -> Result<ImportSource> {
    let ticket = Uuid::new_v4();
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    state.with_selected(token, |_| {
        state
            .imports
            .lock()
            .map_err(|_| session_error())?
            .insert(ticket, (token, path));
        Ok(ImportSource { ticket, name })
    })
}

#[tauri::command]
async fn choose_attachments(
    app: AppHandle,
    token: Uuid,
    owner: Uuid,
    directory: bool,
    folder_id: Option<Uuid>,
) -> Result<Option<Value>> {
    worker(move || {
        let session = app.state::<Session>();
        let workspace = session.selected(token)?;
        let dialog = app.dialog().file().set_title("选择要添加的附件");
        let selection = if directory {
            dialog.blocking_pick_folder().map(|path| vec![path])
        } else {
            dialog.blocking_pick_files()
        };
        let Some(selection) = selection else {
            return Ok(None);
        };
        let paths = selection
            .into_iter()
            .map(|path| {
                path.into_path()
                    .map_err(|_| Error::new("INVALID_INPUT", "请选择本地附件"))
            })
            .collect::<Result<Vec<_>>>()?;
        session.selected(token)?;
        workspace
            .add_attachments(
                Uuid::new_v4(),
                research_core::AttachmentAdd {
                    paths,
                    owner_id: Some(owner),
                    expect_revision: None,
                    folder_id,
                },
            )
            .map(Some)
    })
    .await
}

#[tauri::command]
async fn save_attachment(app: AppHandle, token: Uuid, attachment: Uuid) -> Result<bool> {
    worker(move || {
        let session = app.state::<Session>();
        let workspace = session.selected(token)?;
        let name = workspace.attachment_export_filename(attachment)?;
        let Some(selection) = app
            .dialog()
            .file()
            .set_title("另存附件")
            .set_file_name(name)
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = selection
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地输出位置"))?;
        session.selected(token)?;
        workspace.export_attachment(attachment, &path)?;
        Ok(true)
    })
    .await
}

#[tauri::command]
async fn save_attachment_links(
    app: AppHandle,
    token: Uuid,
    owner: Uuid,
    link_ids: Vec<Uuid>,
    directory_name: String,
) -> Result<Option<Value>> {
    worker(move || {
        let session = app.state::<Session>();
        let workspace = session.selected(token)?;
        let name = validate_name(&directory_name)?;
        let Some(selection) = app
            .dialog()
            .file()
            .set_title("选择附件输出目录的上级位置")
            .blocking_pick_folder()
        else {
            return Ok(None);
        };
        let path = selection
            .into_path()
            .map_err(|_| Error::new("INVALID_OUTPUT_PATH", "请选择本地文件夹"))?
            .join(name);
        session.selected(token)?;
        let result = workspace.export_attachment_links(owner, link_ids, &path)?;
        remember_export(&app, &workspace, token, &result);
        Ok(Some(result))
    })
    .await
}

#[tauri::command]
fn set_attachment_drop_target(
    state: State<'_, Session>,
    token: Uuid,
    registration: Uuid,
    owner: Option<Uuid>,
    folder_id: Option<Uuid>,
    release: bool,
) -> Result<()> {
    state.set_drop_target(token, registration, owner, folder_id, release)
}

#[tauri::command]
fn accept_attachment_drop(
    app: AppHandle,
    state: State<'_, Session>,
    token: Uuid,
    registration: Uuid,
    ticket: Uuid,
) -> Result<()> {
    let Some((workspace, pending)) = state.accept_attachment_drop(token, registration, ticket)?
    else {
        return Ok(());
    };
    let AttachmentDropTarget {
        owner, folder_id, ..
    } = pending.target;
    tauri::async_runtime::spawn_blocking(move || {
        let result = workspace.add_attachments(
            Uuid::new_v4(),
            research_core::AttachmentAdd {
                paths: pending.paths,
                owner_id: Some(owner),
                expect_revision: None,
                folder_id,
            },
        );
        let payload = match result {
            Ok(data) => {
                serde_json::json!({"token":token,"owner":owner,"count":data["data"]["results"].as_array().map(Vec::len)})
            }
            Err(error) => serde_json::json!({"token":token,"owner":owner,"error":error}),
        };
        let _ = app.emit("researchatlas-attachments", payload);
    });
    Ok(())
}

#[cfg(windows)]
fn open_in_associated_app(path: &std::ffi::OsStr) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.encode_wide().chain([0]).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    // Both buffers remain valid for the synchronous system call.
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if result as isize <= 32 {
        return Err(Error::new("SYSTEM_OPEN_FAILED", "系统未能打开该文件或网页"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn open_in_associated_app(_: &std::ffi::OsStr) -> Result<()> {
    Err(Error::new(
        "UNSUPPORTED_PLATFORM",
        "系统文件关联入口仅在 Windows 上开放",
    ))
}

#[tauri::command]
fn open_research_link(url: String) -> Result<()> {
    let url = tauri::Url::parse(&url).map_err(|_| Error::new("INVALID_INPUT", "网页地址无效"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Error::new(
            "INVALID_INPUT",
            "请选择公开的 HTTP 或 HTTPS 链接",
        ));
    }
    open_in_associated_app(std::ffi::OsStr::new(url.as_str()))
}

#[tauri::command]
async fn open_associated_attachment(
    state: State<'_, Session>,
    token: Uuid,
    id: Uuid,
) -> Result<()> {
    let workspace = state.selected(token)?;
    worker(move || open_in_associated_app(workspace.associated_attachment_copy(id)?.as_os_str()))
        .await
}

#[cfg(windows)]
fn reveal_in_explorer(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName};

    let path: Vec<u16> = dunce::simplified(path)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    // The shell item and its COM apartment are confined to this worker call.
    let opened = unsafe {
        if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err(Error::new("SYSTEM_OPEN_FAILED", "无法初始化资源管理器接口"));
        }
        let mut item = null_mut();
        let parsed = SHParseDisplayName(path.as_ptr(), null_mut(), &mut item, 0, null_mut());
        // A single absolute item with zero children selects that item in its parent folder.
        let selected =
            parsed >= 0 && !item.is_null() && SHOpenFolderAndSelectItems(item, 0, null(), 0) >= 0;
        CoTaskMemFree(item.cast());
        CoUninitialize();
        selected
    };
    if !opened {
        return Err(Error::new("SYSTEM_OPEN_FAILED", "资源管理器未能定位此附件"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn reveal_in_explorer(_: &Path) -> Result<()> {
    Err(Error::new(
        "UNSUPPORTED_PLATFORM",
        "存储位置入口仅在 Windows 上开放",
    ))
}

#[tauri::command]
async fn reveal_attachment(state: State<'_, Session>, token: Uuid, id: Uuid) -> Result<()> {
    let workspace = state.selected(token)?;
    let path = worker(move || workspace.verified_attachment_location(id)).await?;
    state.selected(token)?;
    worker(move || reveal_in_explorer(&path)).await
}

#[tauri::command]
async fn preview_pdf_page(
    state: State<'_, Session>,
    token: Uuid,
    id: Uuid,
    page: u32,
) -> Result<pdf_preview::PdfPreview> {
    let workspace = state.selected(token)?;
    let result = worker(move || pdf_preview::render(&workspace, id, page)).await;
    state.selected(token)?;
    result
}

#[tauri::command]
async fn save_map_image(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<bool> {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    let token = header("x-researchatlas-token")
        .and_then(|token| Uuid::parse_str(token).ok())
        .ok_or_else(|| Error::new("INVALID_INPUT", "缺少科研地图工作区标识"))?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(Error::new("INVALID_INPUT", "请选择科研地图图片"));
    };
    let extension = match header("x-researchatlas-format") {
        Some("svg") if bytes.starts_with(b"<svg xmlns=\"http://www.w3.org/2000/svg\"") => "svg",
        Some("png") if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "png",
        _ => return Err(Error::new("INVALID_INPUT", "科研地图图片格式无效")),
    };
    if bytes.len() > 64 << 20 {
        return Err(Error::new("FILE_TOO_LARGE", "图片过大，请缩小科研地图范围"));
    }
    let bytes = bytes.clone();
    worker(move || {
        let session = app.state::<Session>();
        session.selected(token)?;
        let default = format!("科研地图.{extension}");
        let Some(path) = choose_output(&app, "导出科研地图图片", &default, &[extension])?
        else {
            return Ok(false);
        };
        session.selected(token)?;
        if !path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case(extension))
        {
            return Err(Error::new(
                "INVALID_OUTPUT_PATH",
                format!("请选择 .{extension} 文件名"),
            ));
        }
        write_new_export_file(&path, |file| file.write_all(&bytes))?;
        Ok(true)
    })
    .await
}

fn write_new_export_file(
    path: &Path,
    write: impl FnOnce(&mut File) -> std::io::Result<()>,
) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "请选择导出目录"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    write(temporary.as_file_mut())?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(path).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            Error::new("OUTPUT_EXISTS", "请选择尚未使用的文件名")
        } else {
            error.error.into()
        }
    })?;
    Ok(())
}

#[tauri::command]
async fn save_template_json(app: AppHandle, token: Uuid, id: Uuid, version: u32) -> Result<bool> {
    worker(move || {
        let session = app.state::<Session>();
        let workspace = session.selected(token)?;
        let template = dispatch(
            &workspace,
            "template export",
            serde_json::json!({"id": id, "version": version}),
        )?;
        let kind = if template["kind"] == "score" {
            "评分模板"
        } else {
            "内容模板"
        };
        let filename = format!("{kind}-{id}-v{version}.json");
        let Some(path) = choose_output(&app, "导出模板 JSON", &filename, &["json"])? else {
            return Ok(false);
        };
        session.selected(token)?;
        if !path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("json"))
        {
            return Err(Error::new("INVALID_OUTPUT_PATH", "请选择 .json 文件名"));
        }
        let mut bytes = serde_json::to_vec_pretty(&template)?;
        bytes.push(b'\n');
        write_new_export_file(&path, |file| file.write_all(&bytes))?;
        Ok(true)
    })
    .await
}

#[tauri::command]
async fn save_rescue_markdown(app: AppHandle, body: String) -> Result<bool> {
    worker(move || {
        let Some(path) = choose_output(&app, "另存草稿全文", "科研草稿.md", &["md"])?
        else {
            return Ok(false);
        };
        write_new_export_file(&path, |file| file.write_all(body.as_bytes()))?;
        Ok(true)
    })
    .await
}

#[tauri::command]
async fn choose_markdown(app: AppHandle, token: Uuid) -> Result<Option<String>> {
    worker(move || {
        const MAX_BYTES: u64 = 64 << 20;
        let session = app.state::<Session>();
        session.selected(token)?;
        let Some(file) = app
            .dialog()
            .file()
            .set_title("选择要导入的 Markdown")
            .add_filter("Markdown", &["md", "markdown"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = file
            .into_path()
            .map_err(|_| Error::new("INVALID_INPUT", "请选择本地 Markdown 文件"))?;
        session.selected(token)?;
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.is_file() || metadata.len() > MAX_BYTES {
            return Err(Error::new(
                "INVALID_INPUT",
                "请选择不超过 64 MiB 的普通 Markdown 文件",
            ));
        }
        let mut body = String::new();
        fs::File::open(&path)?
            .take(MAX_BYTES + 1)
            .read_to_string(&mut body)
            .map_err(|error| Error::new("INVALID_MARKDOWN", error.to_string()))?;
        if body.len() as u64 > MAX_BYTES {
            return Err(Error::new("INVALID_INPUT", "Markdown 正文超出 64 MiB"));
        }
        Ok(Some(body))
    })
    .await
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Session::default())
        .manage(window_state::WindowState::default())
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                window_state::restore(&window.as_ref().window());
            }
            Ok(())
        })
        .on_window_event(window_state::handle_event)
        .on_webview_event(|webview, event| {
            if let tauri::WebviewEvent::DragDrop(tauri::DragDropEvent::Drop { paths, position }) =
                event
                && let Some((target, registration, ticket)) = webview
                    .state::<Session>()
                    .offer_attachment_drop(paths.clone())
            {
                let _ = webview.emit("researchatlas-attachment-drop", serde_json::json!({
                    "token":target.token, "owner":target.owner, "folder":target.folder_id,
                    "registration":registration, "ticket":ticket, "x":position.x, "y":position.y,
                }));
            }
        })
        .invoke_handler(tauri::generate_handler![
            select_workspace,
            recent_workspaces,
            forget_recent_workspace,
            open_recent,
            open_last_workspace,
            begin_exchange_job,
            cancel_exchange_job,
            end_exchange_job,
            research_request,
            preview_trash_purge,
            apply_trash_purge,
            save_rescue_markdown,
            save_map_image,
            save_template_json,
            choose_markdown,
            choose_import,
            choose_bibliography,
            export_bibliography,
            list_export_history,
            choose_attachments,
            choose_attachment_version,
            save_attachment,
            save_attachment_links,
            export_research,
            export_task_archive,
            back_up_workspace,
            inspect_restore_backup,
            choose_restore_destination,
            restore_workspace,
            open_restored_workspace,
            clone_workspace,
            synchronize_workspace,
            choose_repair_plan,
            apply_repair_plan,
            set_attachment_drop_target,
            accept_attachment_drop,
            open_research_link,
            open_associated_attachment,
            reveal_attachment,
            preview_pdf_page,
        ])
        .run(tauri::generate_context!())
        .expect("failed to run ResearchAtlas");
}
