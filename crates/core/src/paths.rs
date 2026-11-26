use crate::{Error, Result};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};

pub(crate) fn path_below(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut path = root.to_path_buf();
    for component in relative.split('/') {
        if !valid_component(component) {
            return Err(Error::new("UNSAFE_PATH", "路径包含非法文件名或目录片段"));
        }
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if is_reparse_point(&metadata) => {
                return Err(Error::new(
                    "UNSAFE_PATH",
                    "受管理路径包含符号链接或重解析点",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(path)
}

pub(crate) fn is_reparse_point(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(crate) fn durable_rename(from: &Path, to: &Path, replace: bool) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        let old: Vec<u16> = from.as_os_str().encode_wide().chain([0]).collect();
        let new: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
        let flags = MOVEFILE_WRITE_THROUGH
            | if replace {
                MOVEFILE_REPLACE_EXISTING
            } else {
                0
            };
        // Both strings are owned and NUL-terminated for this synchronous call.
        if unsafe { MoveFileExW(old.as_ptr(), new.as_ptr(), flags) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        if !replace {
            fs::hard_link(from, to)?;
            fs::remove_file(from)?;
        } else {
            fs::rename(from, to)?;
        }
        if let Some(parent) = to.parent() {
            fs::File::open(parent)?.sync_all()?;
        }
        if let Some(parent) = from.parent().filter(|parent| Some(*parent) != to.parent()) {
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    }
}

pub(crate) fn valid_component(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with(['.', ' '])
        || part.chars().any(|character| {
            character.is_control()
                || matches!(character, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        })
    {
        return false;
    }
    let name = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        name.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    if let Some(suffix) = name
        .strip_prefix("COM")
        .or_else(|| name.strip_prefix("LPT"))
    {
        return !matches!(
            suffix,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        );
    }
    true
}
