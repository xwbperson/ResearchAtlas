use clap::{Arg, ArgAction, ArgMatches, Command, value_parser};
use research_core::{Error, Result, Workspace, dispatch, public_schema};
use serde_json::{Value, json};
use std::{fs, io, path::PathBuf, process::ExitCode};
use uuid::Uuid;

const GROUPS: &[(&str, &str, &[&str])] = &[
    (
        "workspace",
        "本地工作区",
        &[
            "create",
            "info",
            "home-activity",
            "research-overview",
            "doctor",
            "verify-recovery",
            "specifications-status",
            "refresh-specifications",
            "repair-schema",
            "repair-preview",
            "repair-apply",
            "rebuild-index",
            "sync-markdown",
            "constraints",
            "save-constraints",
            "backup",
            "backup-inspect",
            "restore",
            "clone",
        ],
    ),
    (
        "category",
        "普通分类与选题方向",
        &[
            "tree",
            "tree-snapshot",
            "list",
            "get",
            "create",
            "update",
            "move",
            "convert",
            "archive",
            "delete",
            "restore",
            "tree-move-preview",
            "tree-move-apply",
        ],
    ),
    (
        "topic",
        "具体选题",
        &[
            "list", "get", "create", "update", "move", "archive", "delete", "restore", "search",
            "similar",
        ],
    ),
    (
        "section",
        "Markdown 调研板块",
        &[
            "list",
            "get",
            "create",
            "update",
            "set-content",
            "review-disk-body",
            "adopt-disk-body",
            "export",
            "progress",
            "delete",
            "restore",
        ],
    ),
    (
        "reference",
        "参考文献",
        &[
            "list",
            "catalogue",
            "candidates",
            "connections",
            "get",
            "add",
            "update",
            "search",
            "link",
            "link-many",
            "unlink",
            "archive",
            "delete",
            "restore",
            "bibliography-preview",
            "bibliography-import",
            "bibliography-export",
        ],
    ),
    (
        "resource",
        "科研资源",
        &[
            "list",
            "get",
            "add",
            "update",
            "set-content",
            "review-disk-body",
            "adopt-disk-body",
            "link",
            "unlink",
            "archive",
            "delete",
            "restore",
        ],
    ),
    (
        "attachment",
        "工作区附件",
        &[
            "list",
            "get",
            "add",
            "link",
            "unlink",
            "export",
            "export-many",
            "folders",
            "location",
            "references",
            "version-preview",
            "version-apply",
            "delete",
            "restore",
            "reclaim-preview",
            "reclaim-apply",
        ],
    ),
    (
        "relation",
        "对象关联",
        &[
            "list",
            "get",
            "add",
            "update",
            "delete",
            "remove",
            "graph",
            "materials",
        ],
    ),
    (
        "reference_evidence",
        "文献证据",
        &["list", "get", "add", "update", "delete", "restore"],
    ),
    (
        "evaluation",
        "评估记录",
        &[
            "list",
            "history",
            "detail",
            "get",
            "add",
            "score",
            "overview",
            "compare",
            "rank-changes",
            "template-default",
            "set-current",
        ],
    ),
    (
        "template",
        "模板版本",
        &[
            "list",
            "get",
            "export",
            "create-version",
            "application-preview",
            "apply-version",
        ],
    ),
    (
        "prompt",
        "提示词模板",
        &["list", "get", "create", "update", "set-content", "render"],
    ),
    (
        "task",
        "持久调研任务",
        &[
            "preview", "create", "list", "history", "get", "close", "cancel", "export",
        ],
    ),
    (
        "export",
        "范围预检与资料导出",
        &[
            "preview",
            "package",
            "markdown",
            "markdown-objects",
            "markdown-sections",
            "html",
            "json",
            "csv",
        ],
    ),
    ("search", "检索工作区", &["query"]),
    (
        "history",
        "操作历史及撤销",
        &[
            "list",
            "get",
            "body",
            "body-by-hash",
            "restore-body",
            "preview-undo",
            "undo",
            "trash-purge-preview",
            "trash-purge-apply",
            "import-list",
            "import-detail",
        ],
    ),
    ("schema", "接口版本及 JSON Schema", &["version", "export"]),
    (
        "batch",
        "校验、提交及查询批次",
        &["preview", "apply", "status"],
    ),
    (
        "import",
        "数据包校验与导入",
        &["inspect", "validate", "preview", "apply", "status"],
    ),
];

fn cli() -> Command {
    let mut cli = Command::new("research-cli")
        .about("ResearchAtlas 本地科研选题库命令行")
        .version(env!("CARGO_PKG_VERSION"))
        .subcommand_required(true)
        .arg_required_else_help(true)
        .arg(
            Arg::new("workspace")
                .long("workspace")
                .global(true)
                .value_parser(value_parser!(PathBuf))
                .help("工作区目录"),
        )
        .arg(
            Arg::new("json")
                .long("json")
                .global(true)
                .action(ArgAction::SetTrue)
                .help("输出单个机器可读 JSON 对象"),
        );
    for &(group, description, actions) in GROUPS {
        let mut command = Command::new(group)
            .about(description)
            .subcommand_required(true);
        for &action in actions {
            command = command.subcommand(action_command(group, action));
        }
        cli = cli.subcommand(command);
    }
    cli
}

fn action_command(group: &'static str, action: &'static str) -> Command {
    let mut command = Command::new(action).arg(
        Arg::new("input")
            .long("input")
            .value_name("JSON 或 -")
            .value_parser(value_parser!(PathBuf))
            .help("读取 JSON 请求，使用 - 从标准输入读取"),
    );
    let ids = [
        ("id", "对象 ID"),
        ("operation-id", "幂等操作 ID"),
        ("scope-id", "列表或检索的范围 ID"),
        ("parent-id", "父分类或目标方向 ID"),
        ("owner-id", "调研板块所有者 ID"),
        ("template-id", "模板标识"),
        ("evaluation-id", "评分记录标识"),
        ("batch-id", "历史批次标识"),
        ("record-id", "历史对象标识"),
        ("target-id", "调研任务目标"),
        ("root", "分类树根 ID"),
        ("cursor", "上一页返回的游标"),
    ];
    for (option, help) in ids {
        command = command.arg(
            Arg::new(option)
                .long(option)
                .value_parser(value_parser!(Uuid))
                .help(help),
        );
    }
    for (option, help) in [
        ("expect-revision", "对象基线修订号"),
        ("expect-workspace-revision", "工作区基线修订号"),
        ("sort-order", "排序位置"),
    ] {
        command = command.arg(
            Arg::new(option)
                .long(option)
                .value_parser(value_parser!(i64))
                .help(help),
        );
    }
    for (option, help) in [
        ("limit", "每页条目数量"),
        ("depth", "分类树展开深度"),
        ("version", "模板版本"),
        ("template-version", "应用或引用的模板版本"),
    ] {
        command = command.arg(
            Arg::new(option)
                .long(option)
                .value_parser(value_parser!(u32))
                .help(help),
        );
    }
    for (option, help) in [
        ("name", "工作区名称"),
        ("title", "对象标题"),
        ("role", "分类角色 branch 或 direction"),
        ("type", "文献或资源类型"),
        ("key", "内容板块语义键"),
        ("owner-type", "所有者类型"),
        ("query", "检索文本"),
        ("expect-body-hash", "正文散列，首次登记使用 null"),
    ] {
        command = command.arg(Arg::new(option).long(option).help(help));
    }
    command = command.arg(
        Arg::new("body-file")
            .long("body-file")
            .value_parser(value_parser!(PathBuf))
            .help("读取本地 UTF-8 Markdown 正文"),
    );
    for flag in [
        "preview",
        "confirmed",
        "include-archived",
        "include-deleted",
        "deleted-only",
        "root-only",
        "descendants",
    ] {
        command = command.arg(Arg::new(flag).long(flag).action(ArgAction::SetTrue));
    }
    command = command.arg(
        Arg::new("path")
            .long("path")
            .value_parser(value_parser!(PathBuf))
            .help("命令所需的本地输入或输出路径"),
    );
    if group == "workspace" && action == "restore" {
        command = command.arg(
            Arg::new("backup-file")
                .long("backup-file")
                .value_parser(value_parser!(PathBuf))
                .help("完整备份 ZIP 文件"),
        );
        command = command.arg(
            Arg::new("independent")
                .long("independent")
                .action(ArgAction::SetTrue)
                .help("恢复为具有新工作区 ID 的独立副本"),
        );
    }
    if matches!(group, "category" | "topic") && action == "restore" {
        command = command.arg(
            Arg::new("unclassified")
                .long("unclassified")
                .action(ArgAction::SetTrue)
                .help("恢复到未分类"),
        );
    }
    if group == "reference" && action == "catalogue" {
        command = command.arg(
            Arg::new("source")
                .long("source")
                .help("按录入来源筛选，例如 manual、import 或 ai"),
        );
    }
    command
}

fn payload(arguments: &ArgMatches, group: &str, action: &str) -> Result<Value> {
    let mut payload = if let Some(input) = arguments.get_one::<PathBuf>("input") {
        if input.as_os_str() == "-" {
            serde_json::from_reader(io::stdin().lock())?
        } else {
            serde_json::from_slice(strip_bom(&fs::read(input)?))?
        }
    } else {
        json!({})
    };
    let map = payload
        .as_object_mut()
        .ok_or_else(|| Error::new("INVALID_INPUT", "JSON 请求必须为对象"))?;
    if let Some(path) = arguments.get_one::<PathBuf>("path") {
        map.insert("path".into(), json!(path));
    }
    for option in [
        "id",
        "operation-id",
        "scope-id",
        "root",
        "cursor",
        "template-id",
        "evaluation-id",
        "batch-id",
        "record-id",
        "target-id",
    ] {
        if let Some(value) = arguments.get_one::<Uuid>(option) {
            map.insert(option.replace('-', "_"), json!(value));
        }
    }
    for option in ["expect-revision", "expect-workspace-revision", "sort-order"] {
        if let Some(value) = arguments.get_one::<i64>(option) {
            map.insert(option.replace('-', "_"), json!(value));
        }
    }
    for option in ["limit", "depth", "version", "template-version"] {
        if let Some(value) = arguments.get_one::<u32>(option) {
            map.insert(option.replace('-', "_"), json!(value));
        }
    }
    for flag in [
        "preview",
        "confirmed",
        "include-archived",
        "include-deleted",
        "deleted-only",
        "root-only",
        "descendants",
    ] {
        if arguments.get_flag(flag) {
            map.insert(flag.replace('-', "_"), Value::Bool(true));
        }
    }
    for option in ["name", "query", "expect-body-hash"] {
        if let Some(value) = arguments.get_one::<String>(option) {
            let value = if option == "expect-body-hash" && value == "null" {
                Value::Null
            } else {
                json!(value)
            };
            map.insert(option.replace('-', "_"), value);
        }
    }
    if group == "topic"
        && action == "similar"
        && let Some(title) = arguments.get_one::<String>("title")
    {
        map.insert("title".into(), json!(title));
    }
    if group == "reference"
        && action == "catalogue"
        && let Some(source) = arguments.get_one::<String>("source")
    {
        map.insert("source".into(), json!(source));
    }
    if let Some(file) = arguments.get_one::<PathBuf>("body-file") {
        let bytes = fs::read(file)?;
        let text = std::str::from_utf8(strip_bom(&bytes))
            .map_err(|_| Error::new("INVALID_UTF8", "Markdown 正文需要使用 UTF-8"))?;
        map.insert("body".into(), json!(text));
    }
    let parent = arguments.get_one::<Uuid>("parent-id").copied();
    if !matches!(action, "create" | "add" | "update") {
        if let Some(owner) = arguments.get_one::<Uuid>("owner-id") {
            map.insert("owner_id".into(), json!(owner));
        }
        if let Some(role) = arguments.get_one::<String>("role") {
            map.insert("role".into(), json!(role));
        }
    }
    if matches!(action, "move" | "restore") {
        if let Some(parent) = parent {
            map.insert("parent_id".into(), json!(parent));
        }
        if matches!(group, "category" | "topic")
            && action == "restore"
            && arguments.get_flag("unclassified")
        {
            map.insert("unclassified".into(), Value::Bool(true));
        }
    } else if matches!(action, "create" | "add" | "update")
        && !matches!(group, "workspace" | "task" | "attachment")
    {
        let fields = map
            .entry("fields")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| Error::new("INVALID_INPUT", "fields 必须为 JSON 对象"))?;
        for option in ["title", "role", "type", "key", "owner-type"] {
            if let Some(value) = arguments.get_one::<String>(option) {
                fields.insert(option.replace('-', "_"), json!(value));
            }
        }
        if let Some(owner) = arguments.get_one::<Uuid>("owner-id") {
            fields.insert("owner_id".into(), json!(owner));
        }
        if let Some(parent) = parent {
            let field = if group == "topic" {
                "direction_id"
            } else {
                "parent_id"
            };
            fields.insert(field.into(), json!(parent));
        }
    }
    Ok(payload)
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)
}

fn run(arguments: &ArgMatches) -> Result<Value> {
    let (group, arguments) = arguments.subcommand().expect("group required");
    let (action, arguments) = arguments.subcommand().expect("action required");
    let mut request = payload(arguments, group, action)?;
    if group == "schema" {
        let value = if action == "export" {
            public_schema(request.get("name").and_then(Value::as_str))?
        } else {
            public_schema(None)?
        };
        return Ok(
            json!({"ok":true,"data":value,"warnings":[],"workspace_id":null,"workspace_revision":null,"next_cursor":null}),
        );
    }
    if group == "workspace" && action == "backup-inspect" {
        let input = request
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new("INVALID_INPUT", "请使用 --path 指定完整备份"))?;
        let data = Workspace::inspect_backup(std::path::Path::new(input))?;
        return Ok(
            json!({"ok":true,"data":data,"warnings":[],"workspace_id":data.workspace_id,
            "workspace_revision":data.workspace_revision,"next_cursor":null}),
        );
    }
    let workspace_path = arguments.get_one::<PathBuf>("workspace");
    if group == "workspace" && action == "restore" {
        let input = arguments
            .get_one::<PathBuf>("backup-file")
            .cloned()
            .or_else(|| {
                request
                    .get("backup_file")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
            })
            .ok_or_else(|| Error::new("INVALID_INPUT", "请指定 --backup-file"))?;
        let target = workspace_path
            .cloned()
            .or_else(|| {
                request
                    .get("path")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
            })
            .ok_or_else(|| Error::new("INVALID_INPUT", "请指定恢复目标 --workspace"))?;
        let plan = request
            .get("plan")
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| Error::new("INVALID_INPUT", "备份预览指纹应为字符串"))
            })
            .transpose()?;
        let workspace = if arguments.get_flag("independent") {
            Workspace::restore_independent_backup_observed(&input, &target, plan, None)?
        } else {
            Workspace::restore_reviewed_backup(&input, &target, plan)?
        };
        return response(&workspace, "workspace info", json!({})).map_err(|error| {
            Error::new("RESTORE_OPEN_FAILED", "工作区目录已写入，暂时无法打开")
                .with_details(json!({"path":workspace.root(),"open_error":error}))
        });
    }
    let workspace = if group == "workspace" && action == "create" {
        let path = arguments
            .get_one::<PathBuf>("path")
            .or(workspace_path)
            .ok_or_else(|| {
                Error::new("INVALID_INPUT", "请使用 --workspace 或 --path 指定新工作区")
            })?;
        let name = request
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new("INVALID_INPUT", "请指定 --name"))?;
        let workspace = Workspace::create(path, name)?;
        request = json!({});
        return response(&workspace, "workspace info", request);
    } else {
        let path = workspace_path
            .ok_or_else(|| Error::new("INVALID_INPUT", "请使用 --workspace 指定工作区"))?;
        if diagnostic_command(group, action) {
            Workspace::inspect(path)?
        } else {
            Workspace::open(path)?
        }
    };
    if group == "workspace" && action == "clone" {
        let path = request
            .get("path")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .ok_or_else(|| Error::new("INVALID_INPUT", "请指定克隆目标 --path"))?;
        let cloned = workspace.clone_to(&path)?;
        return response(&cloned, "workspace info", json!({}));
    }
    response(&workspace, &format!("{group} {action}"), request)
}

fn response(workspace: &Workspace, command: &str, request: Value) -> Result<Value> {
    let data = dispatch(workspace, command, request)?;
    let (workspace_id, workspace_revision) = if command
        .split_once(' ')
        .is_some_and(|(group, action)| diagnostic_command(group, action))
    {
        let info = workspace.inspect_recovery_info()?;
        (info.workspace_id, info.workspace_revision)
    } else {
        let info = workspace.info()?;
        (info.workspace_id, Some(info.workspace_revision))
    };
    let cursor = data.get("next_cursor").cloned().unwrap_or(Value::Null);
    Ok(json!({
        "ok": true, "workspace_id": workspace_id, "workspace_revision": workspace_revision,
        "data": data, "warnings": [], "next_cursor": cursor,
    }))
}

fn diagnostic_command(group: &str, action: &str) -> bool {
    group == "workspace"
        && matches!(
            action,
            "doctor" | "verify-recovery" | "repair-schema" | "repair-preview" | "repair-apply"
        )
}

fn exit_status(code: &str) -> u8 {
    match code {
        "INVALID_INPUT" | "INVALID_JSON" | "INVALID_FIELD" | "INVALID_UTF8" | "UNSAFE_PATH"
        | "UNKNOWN_COMMAND" => 2,
        "RECORD_NOT_FOUND" | "NOT_A_WORKSPACE" | "TEMPLATE_NOT_FOUND" => 3,
        "PLAN_STALE"
        | "REVISION_CONFLICT"
        | "BODY_CONFLICT"
        | "DUPLICATE_ID"
        | "DUPLICATE_RECORD"
        | "OPERATION_ID_REUSED"
        | "WORKSPACE_MISMATCH"
        | "TARGET_MAPPING_REQUIRED"
        | "TASK_NOT_FOUND"
        | "TASK_CLOSED"
        | "TASK_MISMATCH"
        | "TASK_SCOPE_VIOLATION" => 4,
        "PERMISSION_DENIED" | "STORAGE_FULL" | "WORKSPACE_LOCKED" | "IO_ERROR" => 5,
        "WORKSPACE_CORRUPT"
        | "WORKSPACE_VERSION_UNSUPPORTED"
        | "RECOVERY_REQUIRED"
        | "WORKSPACE_SCHEMA_INCOMPLETE"
        | "WORKSPACE_SETTINGS_RECOVERY_REQUIRED" => 6,
        _ => 1,
    }
}

fn main() -> ExitCode {
    let raw = std::env::args_os().collect::<Vec<_>>();
    let json_mode = raw.iter().any(|argument| argument == "--json");
    let arguments = match cli().try_get_matches_from(raw) {
        Ok(arguments) => arguments,
        Err(parser_error) if json_mode && parser_error.use_stderr() => {
            println!(
                "{}",
                json!({"ok": false, "error": {"code": "INVALID_INPUT", "message": parser_error.to_string()}, "warnings": []})
            );
            return ExitCode::from(2);
        }
        Err(parser_error) => parser_error.exit(),
    };
    match run(&arguments) {
        Ok(output) => {
            if json_mode {
                println!("{output}");
            } else {
                println!("{output:#}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_mode {
                println!("{}", json!({"ok": false, "error": error, "warnings": []}));
            } else {
                eprintln!("{} · {}", error.code, error.message);
            }
            ExitCode::from(exit_status(error.code))
        }
    }
}
