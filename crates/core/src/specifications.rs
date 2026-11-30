use crate::journal::{Bytes, FileChanges, current_hash, digest};
use crate::workspace::write_new;
use crate::{Error, Kind, Result, Workspace};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use uuid::Uuid;

const STATE_PATH: &str = "specifications/managed-files.json";
const MAX_STATE_BYTES: u64 = 1024 * 1024;
pub(crate) const TOPIC_RESEARCH_GUIDE: &str = "AI具体选题调研导入模板.md";
const TOPIC_RESEARCH_GUIDE_BYTES: &[u8] = include_bytes!("../../../docs/AI具体选题调研导入模板.md");

const SCHEMAS: &[(&str, &[u8])] = &[
    (
        "package.schema.json",
        include_bytes!("../../../specifications/package.schema.json"),
    ),
    (
        "manifest.schema.json",
        include_bytes!("../../../specifications/manifest.schema.json"),
    ),
    (
        "records.schema.json",
        include_bytes!("../../../specifications/records.schema.json"),
    ),
    (
        "task.schema.json",
        include_bytes!("../../../specifications/task.schema.json"),
    ),
];
const EXAMPLES: &[(&str, &[u8])] = &[
    (
        "最小选题导入.json",
        include_bytes!("../../../docs/v0.1.4/examples/最小选题导入.json"),
    ),
    (
        "最小方向包示例/manifest.json",
        include_bytes!("../../../docs/v0.1.4/examples/最小方向包示例/manifest.json"),
    ),
    (
        "最小方向包示例/records.json",
        include_bytes!("../../../docs/v0.1.4/examples/最小方向包示例/records.json"),
    ),
    (
        "最小方向包示例/content/direction_overview.md",
        include_bytes!(
            "../../../docs/v0.1.4/examples/最小方向包示例/content/direction_overview.md"
        ),
    ),
    (
        "方向快照往返示例/manifest.json",
        include_bytes!("../../../docs/v0.1.4/examples/方向快照往返示例/manifest.json"),
    ),
    (
        "方向快照往返示例/records.json",
        include_bytes!("../../../docs/v0.1.4/examples/方向快照往返示例/records.json"),
    ),
    (
        "方向快照往返示例/content/overview.md",
        include_bytes!("../../../docs/v0.1.4/examples/方向快照往返示例/content/overview.md"),
    ),
    (
        "方向快照往返示例/content/frontier.md",
        include_bytes!("../../../docs/v0.1.4/examples/方向快照往返示例/content/frontier.md"),
    ),
    (
        "方向快照往返示例/content/contribution.md",
        include_bytes!("../../../docs/v0.1.4/examples/方向快照往返示例/content/contribution.md"),
    ),
    (
        "方向快照往返示例/assets/example.txt",
        include_bytes!("../../../docs/v0.1.4/examples/方向快照往返示例/assets/example.txt"),
    ),
];

pub fn public_schema(name: Option<&str>) -> Result<Value> {
    if let Some(name) = name {
        let expected = name.trim_end_matches(".schema.json");
        let bytes = SCHEMAS
            .iter()
            .find_map(|(file, bytes)| file.starts_with(&format!("{expected}.")).then_some(*bytes))
            .ok_or_else(|| {
                Error::new(
                    "SCHEMA_NOT_FOUND",
                    "可用 Schema 为 package、manifest、records 和 task",
                )
            })?;
        return Ok(serde_json::from_slice(bytes)?);
    }
    let names: Vec<_> = SCHEMAS.iter().map(|(name, _)| *name).collect();
    Ok(
        json!({"design_version":"0.1.4","workspace_schema":1,"package_schema":"1.0","task_schema":1,"files":names}),
    )
}

pub(crate) fn initialize(workspace: &Workspace) -> Result<()> {
    let documents = managed_documents();
    for (relative, bytes) in &documents {
        if relative == "AGENTS.md" {
            continue;
        }
        let file = workspace.resolve(relative)?;
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        write_new(&file, bytes)?;
    }
    let state = ManagedState::new(&documents, Vec::new());
    write_new(
        &workspace.resolve(STATE_PATH)?,
        &serde_json::to_vec_pretty(&state)?,
    )?;
    Ok(())
}

pub(crate) fn exchange_specifications() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    SCHEMAS.iter().copied().chain(std::iter::once((
        "CLI.md",
        include_bytes!("../../../specifications/CLI.md").as_slice(),
    )))
}

pub(crate) fn task_specifications(
    target_kind: Kind,
) -> impl Iterator<Item = (String, &'static str)> {
    SCHEMAS
        .iter()
        .map(|(name, bytes)| (name.to_string(), *bytes))
        .chain(std::iter::once((
            "CLI.md".to_owned(),
            include_bytes!("../../../specifications/CLI.md").as_slice(),
        )))
        .chain(
            (target_kind == Kind::Topic)
                .then(|| (TOPIC_RESEARCH_GUIDE.to_owned(), TOPIC_RESEARCH_GUIDE_BYTES)),
        )
        .chain(
            EXAMPLES
                .iter()
                .filter(|(name, _)| name.starts_with("最小方向包示例/"))
                .map(|(name, bytes)| (format!("examples/{name}"), *bytes)),
        )
        .map(|(name, bytes)| {
            (
                name,
                std::str::from_utf8(bytes).expect("bundled specification UTF-8"),
            )
        })
}

pub(crate) fn task_interface_specification() -> String {
    include_str!("../../../docs/v0.1.4/07_提示词与外部操作接口.md")
        .replace("../../specifications/CLI.md", "CLI.md")
}

fn managed_documents() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::from([(
        "AGENTS.md".to_owned(),
        include_bytes!("workspace-guide.md").to_vec(),
    )]);
    for (name, bytes) in exchange_specifications() {
        files.insert(format!("specifications/{name}"), bytes.to_vec());
    }
    for (name, bytes) in EXAMPLES {
        files.insert(format!("specifications/examples/{name}"), bytes.to_vec());
    }
    files.insert(
        "specifications/交换包规范.md".into(),
        include_bytes!("../../../docs/v0.1.4/08_导入导出与数据包规范.md").to_vec(),
    );
    files.insert(
        "specifications/调研任务与外部接口.md".into(),
        task_interface_specification().into_bytes(),
    );
    files.insert(
        format!("specifications/{TOPIC_RESEARCH_GUIDE}"),
        TOPIC_RESEARCH_GUIDE_BYTES.to_vec(),
    );
    files
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManagedState {
    version: u32,
    hashes: BTreeMap<String, String>,
    preserved_agents: Vec<String>,
}

impl ManagedState {
    fn new(files: &BTreeMap<String, Vec<u8>>, preserved_agents: Vec<String>) -> Self {
        Self {
            version: 1,
            hashes: files
                .iter()
                .map(|(path, bytes)| (path.clone(), digest(bytes)))
                .collect(),
            preserved_agents,
        }
    }
}

fn saved_agent_path(path: &str) -> bool {
    path.strip_prefix("specifications/user-preserved/")
        .and_then(|remaining| remaining.split_once('/'))
        .is_some_and(|(operation, name)| Uuid::parse_str(operation).is_ok() && name == "AGENTS.md")
}

fn read_state(workspace: &Workspace) -> Result<(Option<ManagedState>, Option<String>, bool)> {
    let path = workspace.resolve(STATE_PATH)?;
    let Some(hash) = current_hash(&path)? else {
        return Ok((None, None, false));
    };
    if fs::metadata(&path)?.len() > MAX_STATE_BYTES {
        return Ok((None, Some(hash), true));
    }
    let bytes = fs::read(&path)?;
    if digest(&bytes) != hash {
        return Err(Error::new(
            "FILE_CHANGED",
            "读取接口规范状态时文件发生变化，请重试",
        ));
    }
    let state = serde_json::from_slice::<ManagedState>(&bytes)
        .ok()
        .filter(|state| {
            state.version == 1
                && state
                    .preserved_agents
                    .iter()
                    .all(|path| saved_agent_path(path))
                && state.hashes.values().all(|hash| {
                    hash.len() == 64
                        && hash
                            .bytes()
                            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
                })
        });
    let invalid = state.is_none();
    Ok((state, Some(hash), invalid))
}

fn desired_documents(preserved_agents: &[String]) -> BTreeMap<String, Vec<u8>> {
    let mut documents = managed_documents();
    if !preserved_agents.is_empty() {
        let mut agents = String::from_utf8(documents.remove("AGENTS.md").expect("bundled guide"))
            .expect("UTF-8 guide");
        agents.push_str("\n## 已保留的工作区原有说明\n\n以下文件保留更新前的原始说明；其中用户自定义要求仍应遵守。旧接口描述如与当前规范不一致，以当前接口为准。\n\n");
        for path in preserved_agents {
            agents.push_str(&format!("- `{path}`\n"));
        }
        documents.insert("AGENTS.md".into(), agents.into_bytes());
    }
    documents
}

fn preserve_path(operation: Uuid, source: &str) -> String {
    format!("specifications/user-preserved/{operation}/{source}")
}

fn preserve_file(
    workspace: &Workspace,
    files: &mut FileChanges,
    operation: Uuid,
    source: &str,
    hash: &str,
) -> Result<String> {
    let destination = preserve_path(operation, source);
    if current_hash(&workspace.resolve(&destination)?)?.is_some() {
        return Err(Error::new(
            "OUTPUT_EXISTS",
            "保留原说明的位置已存在，请重新操作",
        ));
    }
    files.replace(
        destination.clone(),
        None,
        hash.to_owned(),
        Bytes::File(workspace.resolve(source)?),
    )?;
    Ok(destination)
}

impl Workspace {
    pub fn specifications_status(&self) -> Result<Value> {
        self.read(|_, _| {
            let (state, marker_hash, invalid) = read_state(self)?;
            let documents = desired_documents(state.as_ref().map_or(&[], |state| &state.preserved_agents));
            let mut rows = Vec::new();
            for (path, bytes) in documents {
                let actual = current_hash(&self.resolve(&path)?)?;
                let expected = digest(&bytes);
                let status = if actual.as_ref() == Some(&expected) { "current" }
                    else if actual.is_none() { "missing" }
                    else if state.as_ref().and_then(|state| state.hashes.get(&path)) == actual.as_ref() { "outdated" }
                    else { "modified" };
                rows.push(json!({"path":path,"status":status}));
            }
            let missing_preserved = state.as_ref().map_or(Ok(Vec::new()), |state| {
                state.preserved_agents.iter().filter_map(|path| match self.resolve(path).and_then(|file| current_hash(&file)) {
                    Ok(Some(_)) => None,
                    Ok(None) => Some(Ok(path.clone())),
                    Err(error) => Some(Err(error)),
                }).collect::<Result<Vec<_>>>()
            })?;
            Ok(json!({"files":rows,"managed_state":if invalid {"invalid"} else if marker_hash.is_none() {"missing"} else {"present"},
                "missing_preserved":missing_preserved}))
        })
    }

    pub fn refresh_specifications(&self, operation: Uuid) -> Result<Value> {
        self.write_transaction(
            operation,
            &json!({"refresh_specifications":true}),
            |_, files| {
                let (state, marker_hash, invalid) = read_state(self)?;
                let mut preserved_agents = state
                    .as_ref()
                    .map(|state| state.preserved_agents.clone())
                    .unwrap_or_default();
                let mut documents = desired_documents(&preserved_agents);
                let mut preserved = Vec::new();
                let current_agents = current_hash(&self.resolve("AGENTS.md")?)?;
                let expected_agents = digest(&documents["AGENTS.md"]);
                if let Some(hash) = current_agents
                    .as_ref()
                    .filter(|hash| **hash != expected_agents)
                    && state
                        .as_ref()
                        .and_then(|state| state.hashes.get("AGENTS.md"))
                        != Some(hash)
                {
                    let saved = preserve_file(self, files, operation, "AGENTS.md", hash)?;
                    preserved_agents.push(saved.clone());
                    preserved.push(saved);
                    documents = desired_documents(&preserved_agents);
                }
                let mut updated = Vec::new();
                for (path, bytes) in &documents {
                    let actual = current_hash(&self.resolve(path)?)?;
                    if path == "AGENTS.md" && actual != current_agents {
                        return Err(Error::new(
                            "FILE_CHANGED",
                            "读取工作区说明时文件发生变化，请重试",
                        ));
                    }
                    let expected = digest(bytes);
                    if actual.as_ref() == Some(&expected) {
                        files.observe(path.clone(), actual);
                        continue;
                    }
                    if path != "AGENTS.md"
                        && let Some(hash) = &actual
                        && state.as_ref().and_then(|state| state.hashes.get(path)) != Some(hash)
                    {
                        preserved.push(preserve_file(self, files, operation, path, hash)?);
                    }
                    let text = String::from_utf8(bytes.clone())
                        .map_err(|_| Error::new("INVALID_INPUT", "内置规范不是 UTF-8"))?;
                    files.replace(path.clone(), actual, expected, Bytes::Utf8(text))?;
                    updated.push(path.clone());
                }
                if invalid && let Some(hash) = &marker_hash {
                    preserved.push(preserve_file(self, files, operation, STATE_PATH, hash)?);
                }
                let next_state = ManagedState::new(&documents, preserved_agents);
                let marker = serde_json::to_string_pretty(&next_state)?;
                let marker_digest = digest(marker.as_bytes());
                let marker_changed = marker_hash.as_ref() != Some(&marker_digest);
                if marker_changed {
                    files.replace(
                        STATE_PATH.into(),
                        marker_hash,
                        marker_digest,
                        Bytes::Utf8(marker),
                    )?;
                } else {
                    files.observe(STATE_PATH.into(), marker_hash);
                }
                let changed = marker_changed || !updated.is_empty();
                Ok((
                    changed,
                    json!({"updated_files":updated,"preserved_files":preserved}),
                ))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_updates_recover_guides_and_their_preserved_originals() {
        for (phase, committed) in [
            ("journal_prepared", false),
            ("journal_first_file", false),
            ("before_database_commit", false),
            ("after_database_commit", true),
        ] {
            let temporary = tempfile::tempdir().unwrap();
            let root = temporary.path().join("工作区");
            let workspace = Workspace::create(&root, "规范恢复").unwrap();
            let custom = b"my custom workspace instructions";
            fs::write(root.join("AGENTS.md"), custom).unwrap();
            let operation = Uuid::new_v4();
            crate::journal::inject_failure(phase);
            assert_eq!(
                workspace
                    .refresh_specifications(operation)
                    .unwrap_err()
                    .code,
                "INJECTED_FAILURE"
            );
            drop(workspace);

            let reopened = Workspace::open(&root).unwrap();
            assert_eq!(
                reopened.operation_status(operation).unwrap().is_some(),
                committed
            );
            let preserved = root.join(preserve_path(operation, "AGENTS.md"));
            if committed {
                assert_eq!(fs::read(&preserved).unwrap(), custom);
                assert!(
                    fs::read_to_string(root.join("AGENTS.md"))
                        .unwrap()
                        .contains(&preserve_path(operation, "AGENTS.md"))
                );
            } else {
                assert_eq!(fs::read(root.join("AGENTS.md")).unwrap(), custom);
                assert!(!preserved.exists());
            }
            assert!(reopened.doctor().unwrap().healthy);
        }
    }
}
