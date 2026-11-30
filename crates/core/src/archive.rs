use crate::domain::valid_hash;
use crate::journal::digest;
use crate::package::{FileDeclaration, PackageLimits, available_space, count_limit};
use crate::paths::{durable_rename, path_below};
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

pub(crate) enum ArchiveProgress {
    Writing { bytes: u64, total: u64 },
    Finalizing,
    Publishing,
}

struct ArchiveWriter<'a> {
    written: u64,
    total: u64,
    observe: &'a mut dyn FnMut(ArchiveProgress) -> Result<()>,
}

impl ArchiveWriter<'_> {
    fn advance(&mut self, bytes: usize) -> Result<()> {
        self.written += bytes as u64;
        (self.observe)(ArchiveProgress::Writing {
            bytes: self.written,
            total: self.total,
        })
    }
}

pub(crate) struct BundleEntry {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
    source: Source,
}

enum Source {
    Bytes(Vec<u8>),
    File(PathBuf),
}

impl BundleEntry {
    pub(crate) fn bytes(path: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            path: path.into(),
            sha256: digest(&bytes),
            size: bytes.len() as u64,
            source: Source::Bytes(bytes),
        }
    }

    pub(crate) fn file(
        path: impl Into<String>,
        source: PathBuf,
        expected: String,
        size: u64,
    ) -> Result<Self> {
        if !valid_hash(&expected) {
            return Err(Error::new("WORKSPACE_CORRUPT", "文件没有合法的已登记散列"));
        }
        let metadata = fs::symlink_metadata(&source)?;
        if !metadata.is_file()
            || crate::paths::is_reparse_point(&metadata)
            || metadata.len() != size
        {
            return Err(Error::new("FILE_CHANGED", "待导出文件类型或大小发生变化"));
        }
        Ok(Self {
            path: path.into(),
            sha256: expected,
            size,
            source: Source::File(source),
        })
    }

    pub(crate) fn declaration(&self) -> FileDeclaration {
        FileDeclaration {
            path: self.path.clone(),
            sha256: Some(self.sha256.clone()),
            size_bytes: Some(self.size),
        }
    }

    fn write_to(&self, target: &mut impl Write, progress: &mut ArchiveWriter<'_>) -> Result<()> {
        match &self.source {
            Source::Bytes(bytes) => {
                for chunk in bytes.chunks(64 * 1024) {
                    target.write_all(chunk)?;
                    progress.advance(chunk.len())?;
                }
            }
            Source::File(path) => {
                let mut input = BufReader::new(File::open(path)?);
                let mut remaining = self.size;
                let mut found = Sha256::new();
                let mut buffer = [0; 64 * 1024];
                loop {
                    let count = input.read(&mut buffer)?;
                    if count == 0 {
                        break;
                    }
                    remaining = remaining
                        .checked_sub(count as u64)
                        .ok_or_else(|| self.changed())?;
                    found.update(&buffer[..count]);
                    target.write_all(&buffer[..count])?;
                    progress.advance(count)?;
                }
                if remaining != 0 || format!("{:x}", found.finalize()) != self.sha256 {
                    return Err(self.changed());
                }
            }
        }
        Ok(())
    }

    fn changed(&self) -> Error {
        Error::new(
            "FILE_CHANGED",
            format!("{} 的实际字节与导出快照不一致", self.path),
        )
    }
}

pub(crate) fn preflight(entries: &[BundleEntry], limits: &PackageLimits) -> Result<(u64, u64)> {
    limits.verify()?;
    let mut paths = HashSet::new();
    let mut files = HashSet::new();
    let mut total = 0;
    for entry in entries {
        if !files.insert(entry.path.as_str()) {
            return Err(Error::new("INVALID_EXPORT", "导出路径重复"));
        }
        let mut end = 0;
        for component in entry.path.split('/') {
            if !crate::paths::valid_component(component) {
                return Err(Error::new("UNSAFE_PATH", "导出路径包含无效文件名"));
            }
            end += component.len();
            paths.insert(&entry.path[..end]);
            end += 1;
        }
        count_limit(entry.size, paths.len() as u64, &mut total, limits)?;
    }
    for entry in entries {
        if entry
            .path
            .match_indices('/')
            .any(|(index, _)| files.contains(&entry.path[..index]))
        {
            return Err(Error::new("INVALID_EXPORT", "同一路径不能同时为文件与目录"));
        }
    }
    Ok((paths.len() as u64, total))
}

pub(crate) fn write_bundle(
    entries: &[BundleEntry],
    output: &Path,
    directory: bool,
    bytes: u64,
) -> Result<()> {
    write_bundle_observed(entries, output, directory, bytes, &mut |_| Ok(()))
}

pub(crate) fn write_bundle_observed(
    entries: &[BundleEntry],
    output: &Path,
    directory: bool,
    bytes: u64,
    observe: &mut dyn FnMut(ArchiveProgress) -> Result<()>,
) -> Result<()> {
    let parent = output
        .parent()
        .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "找不到可用的输出目录"))?;
    if output.exists() {
        return Err(Error::new(
            "OUTPUT_EXISTS",
            "输出位置已存在，请选择新文件或目录",
        ));
    }
    available_space(parent, bytes)?;
    let mut progress = ArchiveWriter {
        written: 0,
        total: bytes,
        observe,
    };
    progress.advance(0)?;
    let stage = tempfile::Builder::new()
        .prefix(".researchatlas-export-")
        .tempdir_in(parent)?;
    if directory {
        let root = stage.path().join("directory");
        write_directory(entries, &root, &mut progress)?;
        (progress.observe)(ArchiveProgress::Publishing)?;
        durable_rename(&root, output, false)
    } else {
        let temporary = stage.path().join("output.zip");
        let mut writer = ZipWriter::new(File::create(&temporary)?);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for entry in entries {
            progress.advance(0)?;
            writer
                .start_file(
                    &entry.path,
                    options.large_file(entry.size >= u64::from(u32::MAX)),
                )
                .map_err(|error| Error::new("ZIP_WRITE_FAILED", error.to_string()))?;
            entry.write_to(&mut writer, &mut progress)?;
        }
        (progress.observe)(ArchiveProgress::Finalizing)?;
        let output_file = writer
            .finish()
            .map_err(|error| Error::new("ZIP_WRITE_FAILED", error.to_string()))?;
        output_file.sync_all()?;
        drop(output_file);
        (progress.observe)(ArchiveProgress::Publishing)?;
        durable_rename(&temporary, output, false)
    }
}

pub(crate) fn write_single(entry: &BundleEntry, output: &Path) -> Result<()> {
    write_report_observed(entry, output, None, &mut |_| Ok(()))
}

pub(crate) fn write_report_observed(
    entry: &BundleEntry,
    output: &Path,
    assets: Option<(&Path, &[BundleEntry])>,
    observe: &mut dyn FnMut(ArchiveProgress) -> Result<()>,
) -> Result<()> {
    let parent = output
        .parent()
        .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "找不到可用的输出目录"))?;
    let mut bytes = entry.size;
    for path in std::iter::once(output).chain(assets.iter().map(|(path, _)| *path)) {
        match fs::symlink_metadata(path) {
            Ok(_) => {
                return Err(Error::new("OUTPUT_EXISTS", "输出文件或随行附件目录已存在")
                    .with_details(serde_json::json!({ "path": path })));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    if let Some((_, assets)) = assets {
        bytes = assets.iter().try_fold(bytes, |total, entry| {
            total
                .checked_add(entry.size)
                .ok_or_else(|| Error::new("INVALID_EXPORT", "报告总字节数超出支持范围"))
        })?;
    }
    available_space(parent, bytes)?;
    let mut progress = ArchiveWriter {
        written: 0,
        total: bytes,
        observe,
    };
    progress.advance(0)?;
    let stage = tempfile::Builder::new()
        .prefix(".researchatlas-export-")
        .tempdir_in(parent)?;
    let temporary = stage.path().join("output");
    let mut file = File::create(&temporary)?;
    entry.write_to(&mut file, &mut progress)?;
    file.sync_all()?;
    drop(file);
    if let Some((companion, attachments)) = assets {
        let staged_assets = stage.path().join("assets");
        write_directory(attachments, &staged_assets, &mut progress)?;
        (progress.observe)(ArchiveProgress::Publishing)?;
        durable_rename(&staged_assets, companion, false)?;
        if let Err(error) = durable_rename(&temporary, output, false) {
            return match durable_rename(companion, &staged_assets, false) {
                Ok(()) => Err(error),
                Err(rollback) => Err(Error::new("PARTIAL_EXPORT", "报告未发布，附件目录仍可取回")
                    .with_details(serde_json::json!({"attachment_directory": companion, "write_error": error, "rollback_error": rollback}))),
            };
        }
        return Ok(());
    }
    (progress.observe)(ArchiveProgress::Publishing)?;
    durable_rename(&temporary, output, false)
}

fn write_directory(
    entries: &[BundleEntry],
    root: &Path,
    progress: &mut ArchiveWriter<'_>,
) -> Result<()> {
    fs::create_dir(root)?;
    for entry in entries {
        progress.advance(0)?;
        let path = path_below(root, &entry.path)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut target = OpenOptions::new().write(true).create_new(true).open(path)?;
        entry.write_to(&mut target, progress)?;
        target.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_external_save_after_snapshot_preflight_cannot_publish_an_inconsistent_archive() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("managed.md");
        let output = root.path().join("backup.zip");
        fs::write(&source, "旧正文").unwrap();
        let entry = BundleEntry::file(
            "content/body.md",
            source.clone(),
            digest("旧正文".as_bytes()),
            "旧正文".len() as u64,
        )
        .unwrap();
        let entries = [entry];
        let (_, bytes) = preflight(&entries, &PackageLimits::default()).unwrap();
        fs::write(source, "新正文").unwrap();
        assert_eq!(
            write_bundle(&entries, &output, false, bytes)
                .unwrap_err()
                .code,
            "FILE_CHANGED"
        );
        assert!(!output.exists());
    }
}
