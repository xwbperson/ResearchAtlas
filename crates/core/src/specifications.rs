use crate::workspace::write_new;
use crate::{Error, Result, Workspace};
use serde_json::{Value, json};
use std::fs;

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
    for (name, bytes) in exchange_specifications() {
        write_new(
            &workspace.resolve(&format!("specifications/{name}"))?,
            bytes,
        )?;
    }
    for &(path, bytes) in EXAMPLES {
        let relative = format!("specifications/examples/{path}");
        let file = workspace.resolve(&relative)?;
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        write_new(&file, bytes)?;
    }
    Ok(())
}

pub(crate) fn exchange_specifications() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    SCHEMAS.iter().copied().chain(std::iter::once((
        "CLI.md",
        include_bytes!("../../../specifications/CLI.md").as_slice(),
    )))
}

pub(crate) fn task_specifications() -> impl Iterator<Item = (String, &'static str)> {
    SCHEMAS
        .iter()
        .map(|(name, bytes)| (name.to_string(), *bytes))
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
