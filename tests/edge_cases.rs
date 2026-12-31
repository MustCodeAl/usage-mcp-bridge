//! Edge-case integration tests for schema defaults, negate prefixes, count/variadic/equals
//! flags, keyword codegen escaping, parent command policies, and CLI error handling.

use std::ffi::OsStr;

use serde_json::{Map, Value, json};
use usage_mcp_bridge::{
    BridgeError, CodegenOptions, CommandOutput, McpOptions, ParentCommandPolicy, ServerCatalog,
    TargetSdk, ToolNaming, arguments_to_argv, generate_mcp_module,
};
use usage_rs::{Args, Cli, Subcommands};

#[derive(Debug, PartialEq, Eq, Cli)]
#[usage(bin = "edge", version = "1.2.3", unknown_flags = "error")]
struct EdgeCli {
    #[usage(subcommand)]
    cmd: EdgeCmd,
}

#[derive(Debug, PartialEq, Eq, Subcommands)]
enum EdgeCmd {
    /// Exercises negate, `bool_value`, count, `require_equals`, and typed array defaults.
    Run(RunArgs),
    /// Parent command that is also directly callable when `ParentCommandPolicy::IncludeWhenCallable`.
    Manage(ManageArgs),
}

#[derive(Debug, PartialEq, Eq, Args)]
struct RunArgs {
    /// Color switch with explicit `--no-color` negation.
    #[usage(long, negate = "--no-color")]
    color: bool,

    /// Explicit `=false` capable boolean flag.
    #[usage(long, bool_value)]
    cache: bool,

    /// Counted verbosity flag (`-v`, `-vv`).
    #[usage(short = 'v', count)]
    verbose: u8,

    /// Port requiring `=` attachment.
    #[usage(long, require_equals)]
    port: Option<u16>,

    /// Leading-dash capable pattern flag.
    #[usage(long)]
    pattern: Option<String>,

    /// Rust keyword field name (`type`).
    #[usage(long = "type")]
    kind: Option<String>,

    /// Integer array with defaults to verify typed JSON Schema defaults.
    #[usage(long, default = "1", default = "2")]
    shards: Vec<u32>,
}

#[derive(Debug, PartialEq, Eq, Args)]
struct ManageArgs {
    /// List all entries when no subcommand is given.
    #[usage(long)]
    all: bool,

    #[usage(subcommand)]
    sub: Option<ManageSub>,
}

#[derive(Debug, PartialEq, Eq, Subcommands)]
enum ManageSub {
    /// Show manager status.
    Status,
}

fn json_obj(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn parse_edge(argv: &[String]) -> EdgeCli {
    let refs: Vec<&OsStr> = argv.iter().map(|tok| OsStr::new(tok.as_str())).collect();
    EdgeCli::parse_from(&refs).expect("generated argv should parse with EdgeCli")
}

#[test]
fn target_sdk_display_and_from_str_round_trip() {
    assert_eq!(TargetSdk::default(), TargetSdk::Rmcp, "default SDK is Rmcp");
    assert_eq!(TargetSdk::Rmcp.to_string(), "rmcp", "Rmcp Display");
    assert_eq!(
        TargetSdk::RustMcpSdk.to_string(),
        "rust-mcp-sdk",
        "RustMcpSdk Display"
    );
    assert_eq!(
        "RMCP".parse::<TargetSdk>().ok(),
        Some(TargetSdk::Rmcp),
        "case-insensitive rmcp parse"
    );
    assert_eq!(
        "rust_mcp_sdk".parse::<TargetSdk>().ok(),
        Some(TargetSdk::RustMcpSdk),
        "underscore alias parse"
    );
    assert!(
        matches!(
            "unknown".parse::<TargetSdk>(),
            Err(BridgeError::InvalidValue { .. })
        ),
        "unknown SDK must return InvalidValue"
    );
}

#[test]
fn negate_prefix_bool_value_count_equals_and_leading_dash_round_trip() {
    let options = McpOptions::new().with_naming(ToolNaming::Bare);
    let catalog = ServerCatalog::from_usage_spec(EdgeCli::spec(), &options)
        .expect("EdgeCli catalog extraction");
    let run = catalog.tool("run").expect("run tool exists");

    // `usage-rs` 8.0 removed `Flag::binding_type`, so spec-derived value arrays use strings.
    let shards_schema = &run.input_schema["properties"]["shards"];
    assert_eq!(
        shards_schema["default"],
        json!(["1", "2"]),
        "spec-derived array defaults preserve string elements without binding_type"
    );

    let argv = catalog
        .arguments_to_argv(
            "run",
            &json_obj(json!({
                "color": false,
                "cache": false,
                "v": 3,
                "port": "9000",
                "pattern": "-leading-dash",
                "type": "fast"
            })),
        )
        .expect("arguments_to_argv should succeed");

    assert!(
        argv.contains(&"--no-color".to_owned()),
        "negate with `--` prefix must not double-prefix to `----no-color`: {argv:?}"
    );
    assert!(
        !argv.iter().any(|tok| tok.starts_with("----")),
        "argv must never contain quadruple dashes: {argv:?}"
    );
    assert!(
        argv.contains(&"--cache=false".to_owned()),
        "bool_value=false must emit --cache=false: {argv:?}"
    );
    assert_eq!(
        argv.iter().filter(|tok| tok.as_str() == "-v").count(),
        3,
        "count=3 must emit three -v tokens"
    );
    assert!(
        argv.contains(&"--port=9000".to_owned()),
        "require_equals must emit --port=9000: {argv:?}"
    );
    assert!(
        argv.contains(&"--pattern=-leading-dash".to_owned()),
        "leading-dash long flag value must attach with `=`: {argv:?}"
    );

    let parsed = parse_edge(&argv);
    assert_eq!(
        parsed,
        EdgeCli {
            cmd: EdgeCmd::Run(RunArgs {
                color: false,
                cache: false,
                verbose: 3,
                port: Some(9000),
                pattern: Some("-leading-dash".to_owned()),
                kind: Some("fast".to_owned()),
                shards: vec![1, 2],
            }),
        },
        "synthesized argv must round-trip cleanly into EdgeCli::parse_from"
    );
}

#[test]
fn count_flag_enforces_negative_max_and_u64_overflow_bounds() {
    let options = McpOptions::new();

    let neg = arguments_to_argv(
        EdgeCli::spec(),
        "run",
        &json_obj(json!({ "v": -1 })),
        &options,
    );
    assert!(
        matches!(neg, Err(BridgeError::InvalidCount { count: -1, .. })),
        "negative count must return InvalidCount"
    );

    let too_high = arguments_to_argv(
        EdgeCli::spec(),
        "run",
        &json_obj(json!({ "v": 99 })),
        &options,
    );
    assert!(
        matches!(too_high, Err(BridgeError::InvalidCount { count: 99, .. })),
        "count above 32 must return InvalidCount"
    );

    let huge = arguments_to_argv(
        EdgeCli::spec(),
        "run",
        &json_obj(json!({ "v": u64::MAX })),
        &options,
    );
    assert!(
        matches!(huge, Err(BridgeError::InvalidValue { ref parameter, .. }) if parameter == "v"),
        "u64::MAX count must return InvalidValue rather than generic type error"
    );
}

#[test]
fn parent_command_policy_and_codegen_keyword_escaping() {
    let with_parent = ServerCatalog::from_usage_spec(
        EdgeCli::spec(),
        &McpOptions::new().with_parent_commands(ParentCommandPolicy::IncludeWhenCallable),
    )
    .expect("catalog with callable parent");
    assert!(
        with_parent.tool("manage").is_some(),
        "callable parent `manage` included under IncludeWhenCallable"
    );
    assert!(
        with_parent.tool("manage_status").is_some(),
        "leaf `manage_status` included"
    );

    let leaves_only = ServerCatalog::from_usage_spec(
        EdgeCli::spec(),
        &McpOptions::new().with_parent_commands(ParentCommandPolicy::LeavesOnly),
    )
    .expect("catalog with leaves only");
    assert!(
        leaves_only.tool("manage").is_none(),
        "parent `manage` omitted under LeavesOnly"
    );
    assert!(
        leaves_only.tool("manage_status").is_some(),
        "leaf `manage_status` retained under LeavesOnly"
    );

    let generated = generate_mcp_module(EdgeCli::spec(), TargetSdk::Rmcp, &CodegenOptions::new())
        .expect("codegen should succeed");
    assert!(
        generated.contains("pub r#type: Option<String>,"),
        "Rust keyword parameter `type` must be escaped as `r#type`"
    );
    assert!(
        generated.contains("if rendered.starts_with('-')"),
        "generated to_argv() must guard leading-dash long flag values"
    );
    assert!(
        generated.contains("argv.push(\"--no-color\".to_owned());"),
        "generated to_argv() must emit single `--no-color` negation"
    );
}

#[test]
fn command_output_display_body_covers_all_stdout_stderr_combinations() {
    assert_eq!(
        CommandOutput::success("ok").display_body(),
        "ok",
        "success prefers stdout"
    );
    assert_eq!(
        CommandOutput::success("").display_body(),
        "",
        "empty success yields empty string"
    );
    assert_eq!(
        CommandOutput::failure(1, "boom").display_body(),
        "boom",
        "failure with stderr returns stderr"
    );
    let both = {
        let mut out = CommandOutput::failure(2, "err");
        out.stdout = "partial".to_owned();
        out
    };
    assert_eq!(
        both.display_body(),
        "partial\nerr",
        "failure with both stdout and stderr joins them with newline"
    );
}

#[cfg(feature = "kdl")]
#[test]
fn kdl_supports_variadic_delimited_flags_duplicate_tool_detection_and_ignore_case() {
    let kdl = r#"
name "demo"
bin "demo"
cmd "tag" {
    flag "--labels <label>..." var=#true delimiter=","
    flag "--mode <mode>" {
        arg "<mode>" {
            choices "Alpha" "Beta" ignore_case=#true
        }
    }
    flag "--color" negate="--no-color"
}
"#;
    let catalog = ServerCatalog::from_kdl_str(kdl, &McpOptions::new()).expect("KDL parses");
    let argv = catalog
        .arguments_to_argv(
            "tag",
            &json_obj(json!({
                "labels": ["a", "b", "c"],
                "mode": "alpha",
                "color": false
            })),
        )
        .expect("KDL variadic delimiter + ignore_case + negate should succeed");
    assert_eq!(
        argv,
        vec!["tag", "--labels", "a,b,c", "--mode", "alpha", "--no-color"],
        "delimited variadic flag and ignore_case choice should emit expected argv"
    );

    let generated = usage_mcp_bridge::generate_mcp_module_from_catalog(
        &catalog,
        TargetSdk::RustMcpSdk,
        &CodegenOptions::new(),
    );
    assert!(
        generated.contains(".join(\",\")"),
        "generated to_argv() must honor delimiter on variadic flags"
    );

    let dup_kdl = r#"
name "dup"
bin "dup"
cmd "foo-bar"
cmd "foo_bar"
"#;
    let err = ServerCatalog::from_kdl_str(dup_kdl, &McpOptions::new())
        .expect_err("colliding sanitized tool names must fail");
    assert!(
        matches!(err, BridgeError::DuplicateToolName { ref tool } if tool == "foo_bar"),
        "duplicate sanitized command names must return DuplicateToolName"
    );
}
