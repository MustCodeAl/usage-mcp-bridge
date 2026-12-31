//! Integration tests covering schema generation, `argv` round-tripping through `usage-rs`
//! `parse_from`, dual-SDK codegen (`rmcp` + `rust-mcp-sdk`), KDL loading, live adapters, and CLI.

use std::ffi::OsStr;

use serde_json::{Map, Value, json};
use usage_mcp_bridge::{
    BridgeError, CodegenOptions, CommandEffect, GlobalFlagPolicy, McpOptions, OpenWorldHintPolicy,
    ParameterType, ServerCatalog, TargetSdk, ToolNaming, arguments_to_argv, generate_mcp_module,
    generate_rmcp_module, generate_rust_mcp_sdk_module, tool_descriptors_from_spec,
};
use usage_rs::{Args, Cli, Subcommands, ValueEnum};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum OutputFormat {
    /// Human-readable text.
    Text,
    /// Machine-readable JSON.
    Json,
    /// SARIF report.
    Sarif,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum TargetClient {
    Claude,
    Codex,
    Cursor,
}

#[derive(Debug, PartialEq, Eq, Cli)]
#[usage(
    bin = "acme",
    version = "2.4.0",
    about = "ACME project verifier and deployment helper",
    unknown_flags = "error"
)]
struct AcmeCli {
    /// Output format across all subcommands.
    #[usage(long, global, value_enum)]
    format: Option<OutputFormat>,

    /// Enable verbose diagnostic logging globally.
    #[usage(short, long, global)]
    verbose: bool,

    #[usage(subcommand)]
    command: AcmeCommand,
}

#[derive(Debug, PartialEq, Eq, Subcommands)]
enum AcmeCommand {
    /// Inspect project health without changing files.
    Check(CheckArgs),

    /// Manage AI integrations.
    Ai(AiArgs),

    /// Delete cached artifacts permanently.
    Purge(PurgeArgs),

    /// Internal hidden diagnostic command that must not be exported.
    #[usage(hide)]
    InternalDebug(EmptyArgs),
}

#[derive(Debug, PartialEq, Eq, Args)]
struct EmptyArgs {}

#[derive(Debug, PartialEq, Eq, Args)]
#[usage(effect = "read")]
struct CheckArgs {
    /// Only scan files changed in git.
    #[usage(long)]
    changed: bool,

    /// Fail on warnings as well as errors.
    #[usage(long)]
    strict: bool,

    /// Maximum number of findings to report.
    #[usage(long)]
    max_findings: Option<u32>,

    /// Filter by language (repeatable).
    #[usage(long)]
    lang: Vec<String>,

    /// Root directory to inspect.
    root: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Args)]
struct AiArgs {
    #[usage(subcommand)]
    action: AiAction,
}

#[derive(Debug, PartialEq, Eq, Subcommands)]
enum AiAction {
    /// Synchronize client configuration files.
    Sync(AiSyncArgs),
}

#[derive(Debug, PartialEq, Eq, Args)]
#[usage(effect = "write")]
struct AiSyncArgs {
    /// Target client to synchronize.
    #[usage(long, value_enum)]
    client: TargetClient,

    /// Preview changes without writing files.
    #[usage(long)]
    dry_run: bool,

    /// Explicit config files to include.
    files: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Args)]
#[usage(effect = "destructive")]
struct PurgeArgs {
    /// Confirm irreversible deletion.
    #[usage(long)]
    yes: bool,

    /// Target cache bucket.
    bucket: String,
}

fn json_obj(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn parse_acme(argv: &[String]) -> AcmeCli {
    let refs: Vec<&OsStr> = argv.iter().map(|tok| OsStr::new(tok.as_str())).collect();
    AcmeCli::parse_from(&refs).expect("generated argv should parse with AcmeCli")
}

fn acme_catalog() -> ServerCatalog {
    let options = McpOptions::new()
        .with_naming(ToolNaming::BinPrefixed)
        .with_open_world_hint(OpenWorldHintPolicy::Closed);
    ServerCatalog::from_usage_spec(AcmeCli::spec(), &options)
        .expect("extracting AcmeCli catalog should succeed")
}

#[test]
fn extracts_nested_commands_global_flags_and_choices() {
    let catalog = acme_catalog();

    assert_eq!(catalog.name, "acme", "catalog name");
    assert_eq!(catalog.version, "2.4.0", "catalog version");
    let names: Vec<&str> = catalog.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["acme_check", "acme_ai_sync", "acme_purge"],
        "visible tool names"
    );

    let check = catalog.tool("acme_check").expect("missing acme_check");
    let props = check
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
        .expect("missing properties");
    assert_eq!(props["changed"]["type"], "boolean", "changed type");
    // `usage-rs` 8.0 removed `Flag::binding_type`, so value flags expose `string`.
    assert_eq!(props["max_findings"]["type"], "string", "max_findings type");
    assert_eq!(props["lang"]["type"], "array", "lang type");
    assert_eq!(props["lang"]["items"]["type"], "string", "lang item type");
    assert_eq!(props["format"]["type"], "string", "inherited format type");
    assert_eq!(
        props["format"]["enum"],
        json!(["text", "json", "sarif"]),
        "inherited format choices"
    );
    assert_eq!(
        props["verbose"]["type"], "boolean",
        "inherited verbose type"
    );

    let ai_sync = catalog.tool("acme_ai_sync").expect("missing acme_ai_sync");
    assert_eq!(
        ai_sync.command_path,
        vec!["ai", "sync"],
        "ai_sync command path"
    );
    assert_eq!(
        ai_sync.input_schema["required"],
        json!(["client"]),
        "ai_sync required params"
    );

    let purge = catalog.tool("acme_purge").expect("missing acme_purge");
    assert_eq!(
        purge.input_schema["required"],
        json!(["bucket"]),
        "purge required params"
    );
}

#[test]
fn maps_command_effects_to_mcp_annotations() {
    let catalog = acme_catalog();

    let check = catalog.tool("acme_check").expect("missing acme_check");
    assert_eq!(check.effect, Some(CommandEffect::Read), "check effect");
    let check_ann = check.annotations.as_ref().expect("missing annotations");
    assert_eq!(check_ann.read_only_hint, Some(true), "check readOnlyHint");
    assert_eq!(
        check_ann.destructive_hint,
        Some(false),
        "check destructiveHint"
    );
    assert_eq!(
        check_ann.idempotent_hint,
        Some(true),
        "check idempotentHint"
    );
    assert_eq!(
        check_ann.open_world_hint,
        Some(false),
        "check openWorldHint"
    );

    let ai_sync = catalog.tool("acme_ai_sync").expect("missing acme_ai_sync");
    assert_eq!(ai_sync.effect, Some(CommandEffect::Write), "ai_sync effect");
    let sync_ann = ai_sync
        .annotations
        .as_ref()
        .expect("missing ai_sync annotations");
    assert_eq!(sync_ann.read_only_hint, Some(false), "write readOnlyHint");
    assert_eq!(
        sync_ann.destructive_hint,
        Some(false),
        "write destructiveHint"
    );
    assert_eq!(sync_ann.idempotent_hint, None, "write idempotentHint");

    let purge = catalog.tool("acme_purge").expect("missing acme_purge");
    assert_eq!(
        purge.effect,
        Some(CommandEffect::Destructive),
        "purge effect"
    );
    let purge_ann = purge
        .annotations
        .as_ref()
        .expect("missing purge annotations");
    assert_eq!(
        purge_ann.read_only_hint,
        Some(false),
        "destructive readOnlyHint"
    );
    assert_eq!(
        purge_ann.destructive_hint,
        Some(true),
        "destructive destructiveHint"
    );
    assert_eq!(
        purge_ann.idempotent_hint,
        Some(false),
        "destructive idempotentHint"
    );
}

#[test]
fn arguments_to_argv_round_trips_through_usage_rs_parse_from() {
    let options = McpOptions::new().with_naming(ToolNaming::Bare);

    let check_args = json_obj(json!({
        "changed": true,
        "strict": true,
        "max_findings": "25",
        "lang": ["rust", "go"],
        "format": "json",
        "verbose": true,
        "root": "crates/core"
    }));
    let argv = arguments_to_argv(AcmeCli::spec(), "check", &check_args, &options)
        .expect("arguments_to_argv should succeed for check");
    let parsed = parse_acme(&argv);
    assert_eq!(
        parsed,
        AcmeCli {
            format: Some(OutputFormat::Json),
            verbose: true,
            command: AcmeCommand::Check(CheckArgs {
                changed: true,
                strict: true,
                max_findings: Some(25),
                lang: vec!["rust".to_owned(), "go".to_owned()],
                root: Some("crates/core".to_owned()),
            }),
        },
        "check argv round-trip mismatch"
    );

    let sync_args = json_obj(json!({
        "client": "claude",
        "dry_run": true,
        "files": ["a.toml", "-dash-file.toml"]
    }));
    let sync_tokens = arguments_to_argv(AcmeCli::spec(), "ai_sync", &sync_args, &options)
        .expect("arguments_to_argv should succeed for ai_sync");
    assert!(
        sync_tokens.contains(&"--".to_owned()),
        "leading dash positional must emit `--` separator: {sync_tokens:?}"
    );
    let parsed_sync = parse_acme(&sync_tokens);
    assert_eq!(
        parsed_sync,
        AcmeCli {
            format: None,
            verbose: false,
            command: AcmeCommand::Ai(AiArgs {
                action: AiAction::Sync(AiSyncArgs {
                    client: TargetClient::Claude,
                    dry_run: true,
                    files: vec!["a.toml".to_owned(), "-dash-file.toml".to_owned()],
                }),
            }),
        },
        "ai_sync argv round-trip mismatch"
    );
}

#[test]
fn arguments_to_argv_validates_unknown_missing_type_and_choices() {
    let options = McpOptions::new();

    let unknown_tool = arguments_to_argv(AcmeCli::spec(), "nope", &Map::new(), &options);
    assert!(
        matches!(unknown_tool, Err(BridgeError::UnknownTool { .. })),
        "unknown tool error expected"
    );

    let unknown_param = arguments_to_argv(
        AcmeCli::spec(),
        "check",
        &json_obj(json!({ "bogus": true })),
        &options,
    );
    assert!(
        matches!(unknown_param, Err(BridgeError::UnknownParameter { .. })),
        "unknown parameter error expected"
    );

    let missing_required = arguments_to_argv(AcmeCli::spec(), "purge", &Map::new(), &options);
    assert!(
        matches!(
            missing_required,
            Err(BridgeError::MissingRequired { ref parameter, .. }) if parameter == "bucket"
        ),
        "missing required bucket error expected"
    );

    let wrong_type = arguments_to_argv(
        AcmeCli::spec(),
        "check",
        &json_obj(json!({ "max_findings": 123 })),
        &options,
    );
    assert!(
        matches!(
            wrong_type,
            Err(BridgeError::InvalidParameterType { ref parameter, .. }) if parameter == "max_findings"
        ),
        "wrong string type error expected"
    );

    let invalid_choice = arguments_to_argv(
        AcmeCli::spec(),
        "ai_sync",
        &json_obj(json!({ "client": "emacs" })),
        &options,
    );
    assert!(
        matches!(
            invalid_choice,
            Err(BridgeError::InvalidChoice { ref parameter, .. }) if parameter == "client"
        ),
        "invalid choice error expected"
    );
}

#[test]
fn skip_commands_and_global_flag_policy_work() {
    let options = McpOptions::new()
        .with_naming(ToolNaming::Prefixed("custom".to_owned()))
        .with_skip_commands(["purge", "ai sync"])
        .with_global_flags(GlobalFlagPolicy::Omit);
    let tools = tool_descriptors_from_spec(AcmeCli::spec(), &options)
        .expect("extracting filtered tools should succeed");

    assert_eq!(tools.len(), 1, "only check tool should remain");
    assert_eq!(tools[0].name, "custom_check", "prefixed tool name");
    assert!(
        tools[0]
            .parameters
            .iter()
            .all(|p| p.name != "format" && p.name != "verbose"),
        "global flags should be omitted"
    );
    let max_findings = tools[0]
        .parameters
        .iter()
        .find(|p| p.name == "max_findings")
        .expect("missing max_findings");
    assert_eq!(
        max_findings.param_type,
        ParameterType::String,
        "max_findings type"
    );
}

#[test]
fn codegen_produces_deterministic_rmcp_and_rust_mcp_sdk_modules() {
    let options = CodegenOptions::new()
        .with_mcp_options(McpOptions::new().with_naming(ToolNaming::BinPrefixed))
        .with_server_struct("AcmeBridgeServer")
        .with_toolbox_enum("AcmeToolBox")
        .with_executor_trait("AcmeExecutor");

    let rmcp_a = generate_rmcp_module(AcmeCli::spec(), &options).expect("rmcp codegen");
    let rmcp_b =
        generate_mcp_module(AcmeCli::spec(), TargetSdk::Rmcp, &options).expect("rmcp codegen");
    assert_eq!(rmcp_a, rmcp_b, "codegen output must be deterministic");
    for marker in [
        "#[tool_router]",
        "pub struct AcmeBridgeServer<E>",
        "pub trait AcmeExecutor",
        "pub struct AcmeCheckParams",
        "pub struct AcmeAiSyncParams",
        "pub struct AcmePurgeParams",
        "name = \"acme_check\"",
        "read_only_hint = true",
        "destructive_hint = true",
        "impl<E: AcmeExecutor> ServerHandler for AcmeBridgeServer<E>",
    ] {
        assert!(rmcp_a.contains(marker), "rmcp codegen missing `{marker}`");
    }

    let sdk_a =
        generate_rust_mcp_sdk_module(AcmeCli::spec(), &options).expect("rust-mcp-sdk codegen");
    let sdk_b = generate_mcp_module(AcmeCli::spec(), TargetSdk::RustMcpSdk, &options)
        .expect("rust-mcp-sdk codegen");
    assert_eq!(sdk_a, sdk_b, "codegen output must be deterministic");
    for marker in [
        "#[mcp_tool(",
        "pub struct AcmeCheckTool",
        "pub struct AcmeAiSyncTool",
        "pub struct AcmePurgeTool",
        "tool_box!(AcmeToolBox, [AcmeCheckTool, AcmeAiSyncTool, AcmePurgeTool]);",
        "async fn handle_list_tools_request",
        "async fn handle_call_tool_request",
        "read_only_hint = true,",
        "destructive_hint = true,",
    ] {
        assert!(
            sdk_a.contains(marker),
            "rust-mcp-sdk codegen missing `{marker}`"
        );
    }
}

#[cfg(feature = "kdl")]
#[test]
fn kdl_spec_loader_builds_equivalent_catalog_and_argv() {
    let kdl = AcmeCli::to_kdl();
    let options = McpOptions::new().with_naming(ToolNaming::BinPrefixed);
    let catalog = ServerCatalog::from_kdl_str(&kdl, &options).expect("KDL spec should parse");

    let names: Vec<&str> = catalog.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["acme_check", "acme_ai_sync", "acme_purge"],
        "KDL tool names match compiled spec"
    );

    let argv = catalog
        .arguments_to_argv(
            "acme_purge",
            &json_obj(json!({ "yes": true, "bucket": "build-cache" })),
        )
        .expect("KDL argv translation should succeed");
    assert_eq!(
        argv,
        vec!["purge", "--yes", "build-cache"],
        "KDL synthesized purge argv"
    );
}

#[cfg(feature = "rmcp")]
#[tokio::test]
async fn rmcp_adapter_lists_tools_and_dispatches_via_injectable_runner() {
    use std::sync::Mutex;
    use usage_mcp_bridge::{
        CommandOutput, CommandRunner, RmcpUsageServer, RunnerFuture, ToolDescriptor,
        rmcp_tools_from_spec,
    };

    struct RecordingRunner {
        seen: Mutex<Vec<(String, Vec<String>)>>,
    }

    impl CommandRunner for RecordingRunner {
        fn execute<'a>(&'a self, tool: &'a ToolDescriptor, argv: &'a [String]) -> RunnerFuture<'a> {
            let tool_name = tool.name.clone();
            let tokens = argv.to_vec();
            Box::pin(async move {
                if let Ok(mut guard) = self.seen.lock() {
                    guard.push((tool_name.clone(), tokens.clone()));
                }
                Ok(CommandOutput::success(format!(
                    "executed {tool_name}: {}",
                    tokens.join(" ")
                )))
            })
        }
    }

    let options = McpOptions::new().with_naming(ToolNaming::BinPrefixed);
    let tools = rmcp_tools_from_spec(AcmeCli::spec(), &options).expect("rmcp tools");
    assert_eq!(tools.len(), 3, "rmcp tool count");
    assert_eq!(tools[0].name.as_ref(), "acme_check", "first rmcp tool name");
    assert_eq!(
        tools[0].annotations.as_ref().and_then(|a| a.read_only_hint),
        Some(true),
        "first rmcp tool read_only_hint"
    );

    let server = RmcpUsageServer::from_usage_spec(
        AcmeCli::spec(),
        &options,
        RecordingRunner {
            seen: Mutex::new(Vec::new()),
        },
    )
    .expect("RmcpUsageServer init");
    assert_eq!(server.tools().len(), 3, "server tool count");

    let args = json_obj(json!({ "changed": true, "lang": ["rust"] }));
    let res = server
        .dispatch_call("acme_check", Some(&args))
        .await
        .expect("dispatch_call should succeed");
    assert_eq!(
        res.is_error,
        Some(false),
        "successful call has is_error=false"
    );
    let serialized = serde_json::to_string(&res).expect("result serializes to JSON");
    assert!(
        serialized.contains("executed acme_check: check --changed --lang rust"),
        "response contains runner stdout"
    );

    let bad = server.dispatch_call("acme_missing", None).await;
    assert!(bad.is_err(), "unknown tool call must fail");
}

#[cfg(feature = "rust-mcp-sdk")]
#[tokio::test]
async fn rust_mcp_sdk_adapter_lists_tools_and_dispatches_via_injectable_runner() {
    use usage_mcp_bridge::{
        CommandOutput, CommandRunner, RunnerFuture, RustMcpUsageServer, ToolDescriptor,
        rust_mcp_tools_from_spec,
    };

    struct EchoRunner;

    impl CommandRunner for EchoRunner {
        fn execute<'a>(&'a self, tool: &'a ToolDescriptor, argv: &'a [String]) -> RunnerFuture<'a> {
            let name = tool.name.clone();
            let tokens = argv.to_vec();
            Box::pin(async move {
                if tokens.iter().any(|tok| tok == "fail-bucket") {
                    Ok(CommandOutput::failure(2, "bucket locked"))
                } else {
                    Ok(CommandOutput::success(format!(
                        "ran {name}: {}",
                        tokens.join(" ")
                    )))
                }
            })
        }
    }

    let options = McpOptions::new().with_naming(ToolNaming::BinPrefixed);
    let tools = rust_mcp_tools_from_spec(AcmeCli::spec(), &options).expect("rust-mcp-sdk tools");
    assert_eq!(tools.len(), 3, "rust-mcp-sdk tool count");
    assert_eq!(tools[2].name, "acme_purge", "purge tool name");
    assert_eq!(
        tools[2]
            .annotations
            .as_ref()
            .and_then(|a| a.destructive_hint),
        Some(true),
        "purge destructive_hint"
    );
    assert_eq!(tools[2].input_schema.type_(), "object", "input schema type");

    let server = RustMcpUsageServer::from_usage_spec(AcmeCli::spec(), &options, EchoRunner)
        .expect("RustMcpUsageServer init");
    assert_eq!(server.tools().len(), 3, "server tool count");

    let ok_args = json_obj(json!({ "yes": true, "bucket": "tmp-cache" }));
    let ok_res = server
        .dispatch_call("acme_purge", Some(&ok_args))
        .await
        .expect("ok dispatch_call should succeed");
    assert_eq!(ok_res.is_error, Some(false), "ok call is_error=false");
    let ok_json = serde_json::to_string(&ok_res).expect("ok_res serializes to JSON");
    assert!(
        ok_json.contains("ran acme_purge: purge --yes tmp-cache"),
        "ok_json contains stdout"
    );

    let fail_args = json_obj(json!({ "bucket": "fail-bucket" }));
    let fail_res = server
        .dispatch_call("acme_purge", Some(&fail_args))
        .await
        .expect("fail dispatch_call should return is_error=true");
    assert_eq!(
        fail_res.is_error,
        Some(true),
        "failed command has is_error=true"
    );
    let fail_json = serde_json::to_string(&fail_res).expect("fail_res serializes to JSON");
    assert!(
        fail_json.contains("bucket locked"),
        "fail_json contains stderr"
    );

    let unknown = server.dispatch_call("acme_unknown", None).await;
    assert!(unknown.is_err(), "unknown tool call must fail");
}

#[cfg(feature = "cli")]
#[test]
fn cli_binary_emits_schema_and_both_sdk_codegen_targets() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let bin = env!("CARGO_BIN_EXE_usage-mcp-bridge");
    let kdl = AcmeCli::to_kdl();

    let mut schema_child = Command::new(bin)
        .args(["schema", "-", "--naming", "bin-prefixed"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn schema command");
    if let Some(mut stdin) = schema_child.stdin.take() {
        stdin
            .write_all(kdl.as_bytes())
            .expect("write KDL to schema stdin");
    }
    let schema_out = schema_child
        .wait_with_output()
        .expect("wait on schema command");
    assert!(
        schema_out.status.success(),
        "schema command failed: {}",
        String::from_utf8_lossy(&schema_out.stderr)
    );
    let schema_json: Value =
        serde_json::from_slice(&schema_out.stdout).expect("schema output should be valid JSON");
    assert_eq!(schema_json["name"], "acme", "CLI schema name");
    assert_eq!(
        schema_json["tools"].as_array().map(Vec::len),
        Some(3),
        "CLI schema tool count"
    );

    for (sdk_arg, expected_marker) in [("rmcp", "#[tool_router]"), ("rust-mcp-sdk", "tool_box!(")] {
        let mut child = Command::new(bin)
            .args(["codegen", "-", "--sdk", sdk_arg, "--naming", "bin-prefixed"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn codegen command");
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(kdl.as_bytes())
                .expect("write KDL to codegen stdin");
        }
        let out = child.wait_with_output().expect("wait on codegen command");
        assert!(
            out.status.success(),
            "codegen {sdk_arg} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let generated = String::from_utf8(out.stdout).expect("codegen output should be UTF-8");
        assert!(
            generated.contains(expected_marker),
            "codegen {sdk_arg} missing marker `{expected_marker}`"
        );
    }
}
