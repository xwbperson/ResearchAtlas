use crate::domain::valid_hash;
use crate::paths::durable_rename;
use crate::records::require_record;
use crate::workspace::{now, write_new};
use crate::{Error, Kind, Result, Workspace};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Draft {
    pub id: Uuid,
    pub body: String,
    pub base_revision: i64,
    pub base_hash: Option<String>,
    #[serde(default)]
    pub saved_at: String,
}

impl Draft {
    pub(crate) fn decode(bytes: &[u8], id: Uuid) -> Result<Self> {
        let draft: Self = serde_json::from_slice(bytes)?;
        if draft.id != id {
            return Err(Error::new("WORKSPACE_CORRUPT", "草稿文件与对象身份不符"));
        }
        Ok(draft)
    }

    pub(crate) fn has_valid_baseline(&self) -> bool {
        self.base_revision >= 1 && self.base_hash.as_deref().is_none_or(valid_hash)
    }
}

impl Workspace {
    pub fn draft(&self, id: Uuid) -> Result<Option<Draft>> {
        let _lock = self.lock(false)?;
        self.draft_unlocked(id)
    }

    pub fn save_draft(&self, draft: Draft) -> Result<Draft> {
        let _lock = self.lock(true)?;
        self.write_draft_locked(draft, None)
    }

    pub fn save_draft_if_matches(&self, draft: Draft, expected: Option<&Draft>) -> Result<Draft> {
        if expected.is_some_and(|expected| expected.id != draft.id) {
            return Err(Error::new("INVALID_INPUT", "草稿身份与对象不符"));
        }
        let _lock = self.lock(true)?;
        self.write_draft_locked(draft, Some(expected))
    }

    fn write_draft_locked(
        &self,
        mut draft: Draft,
        expected: Option<Option<&Draft>>,
    ) -> Result<Draft> {
        let connection = self.connect(false)?;
        self.verify(&connection)?;
        let record = require_record(&connection, draft.id)?;
        if !matches!(record.kind, Kind::Section | Kind::Resource | Kind::Prompt)
            || record.deleted_at.is_some()
        {
            return Err(Error::new("INVALID_INPUT", "该对象无法接收工作区草稿"));
        }
        if !draft.has_valid_baseline() {
            return Err(Error::new("INVALID_INPUT", "草稿缺少有效的正文基线"));
        }
        if let Some(expected) = expected {
            let current = self.draft_unlocked(draft.id)?;
            if current.as_ref() != expected {
                return current
                    .filter(|current| {
                        current.body == draft.body
                            && current.base_revision == draft.base_revision
                            && current.base_hash == draft.base_hash
                    })
                    .ok_or_else(|| {
                        Error::new("DRAFT_CONFLICT", "工作区中的草稿已被另一处操作更改")
                    });
            }
        }
        let target = self.draft_path(draft.id)?;
        let temporary = self.resolve(&format!(".workspace/drafts/{}.writing", Uuid::new_v4()))?;
        draft.saved_at = now();
        let bytes = serde_json::to_vec(&draft)?;
        crate::journal::failure_point("draft_storage_full")?;
        write_new(&temporary, &bytes)?;
        if let Err(error) = durable_rename(&temporary, &target, true) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        if self.draft_unlocked(draft.id)?.as_ref() != Some(&draft) {
            return Err(Error::new(
                "DRAFT_VALIDATION_FAILED",
                "草稿文件写入后未通过复核",
            ));
        }
        Ok(draft)
    }

    pub fn clear_draft(&self, id: Uuid, body: &str) -> Result<bool> {
        let _lock = self.lock(true)?;
        let matches = self
            .draft_unlocked(id)?
            .is_some_and(|draft| draft.body == body);
        if matches {
            fs::remove_file(self.draft_path(id)?)?;
        }
        Ok(matches)
    }

    pub fn clear_draft_if_matches(&self, expected: &Draft) -> Result<bool> {
        let _lock = self.lock(true)?;
        let matches = self.draft_unlocked(expected.id)?.as_ref() == Some(expected);
        if matches {
            fs::remove_file(self.draft_path(expected.id)?)?;
        }
        Ok(matches)
    }

    fn draft_path(&self, id: Uuid) -> Result<PathBuf> {
        self.resolve(&format!(".workspace/drafts/{id}.json"))
    }

    pub(crate) fn draft_files(&self) -> Result<Vec<(Uuid, String)>> {
        let mut files = Vec::new();
        for entry in fs::read_dir(self.resolve(".workspace/drafts")?)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if let Some(id) = name
                .strip_suffix(".json")
                .and_then(|name| Uuid::parse_str(name).ok())
            {
                files.push((id, format!(".workspace/drafts/{name}")));
            }
        }
        files.sort_unstable();
        Ok(files)
    }

    fn draft_unlocked(&self, id: Uuid) -> Result<Option<Draft>> {
        match fs::read(self.draft_path(id)?) {
            Ok(bytes) => Ok(Some(Draft::decode(&bytes, id)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}
