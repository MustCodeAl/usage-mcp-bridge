//! CLI binary (`usage-mcp-bridge`) for inspecting MCP tool schemas and generating Rust MCP
//! server modules (`rmcp` or `rust-mcp-sdk`) directly from `.usage.kdl` specifications.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

use usage_mcp_bridge::{
    BridgeError, CodegenOptions, GlobalFlagPolicy, McpOptions, OpenWorldHintPolicy,
    ParentCommandPolicy, ServerCatalog, TargetSdk, ToolNaming, generate_mcp_module_from_catalog,
};
use usage_rs::{Args, Cli, Subcommands, ValueEnum};

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error("spec processing failed: {0}")]
    Bridge(#[from] BridgeError),
    #[error("JSON serialization failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O failed: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Cli)]
#[usage(
    bin = "usage-mcp-bridge",
    version = env!("CARGO_PKG_VERSION"),
    about = "Generate MCP tool schemas and Rust server modules (rmcp / rust-mcp-sdk) from .usage.kdl specs",
    unknown_flags = "error"
)]
struct BridgeCli {
    #[usage(subcommand)]
    command: BridgeCommand,
}

#[derive(Debug, Subcommands)]
enum BridgeCommand {
    /// Emit generated MCP tool descriptors and JSON Schemas as pretty-printed JSON.
    Schema(SchemaArgs),
    /// Generate a Rust MCP server module for `rmcp` or `rust-mcp-sdk`.
    Codegen(CodegenArgs),
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SdkArg {
    /// Official Rust MCP SDK (`rmcp` 3.14+).
    Rmcp,
    /// `rust-mcp-stack/rust-mcp-sdk` (2.3+).
    #[usage(name = "rust-mcp-sdk")]
    RustMcpSdk,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum NamingArg {
    /// Bare command path joined by `_` (e.g. `ai_sync`).
    Bare,
    /// Prefix every tool with the CLI binary name (e.g. `mycli_ai_sync`).
    #[usage(name = "bin-prefixed")]
    BinPrefixed,
}

#[derive(Debug, Args)]
struct CommonSpecArgs {
    /// Path to a `.usage.kdl` specification file (use `-` to read from stdin).
    spec: String,
    /// How command paths map to MCP tool names.
    #[usage(long, value_enum)]
    naming: Option<NamingArg>,
    /// Custom `snake_case` prefix for tool names (overrides `--naming`).
    #[usage(long)]
    prefix: Option<String>,
    /// Subcommand names or space-separated paths to skip (repeatable).
    #[usage(long)]
    skip: Vec<String>,
    /// Exclude inherited global flags from leaf tools.
    #[usage(long)]
    omit_globals: bool,
    /// Emit only leaf commands without visible subcommands.
    #[usage(long)]
    leaves_only: bool,
}

#[derive(Debug, Args)]
#[usage(effect = "read")]
struct SchemaArgs {
    #[usage(flatten)]
    common: CommonSpecArgs,
}

#[derive(Debug, Args)]
#[usage(effect = "write")]
struct CodegenArgs {
    #[usage(flatten)]
    common: CommonSpecArgs,
    /// Target Rust MCP SDK (`rmcp` or `rust-mcp-sdk`).
    #[usage(long, value_enum)]
    sdk: SdkArg,
    /// Optional output file path (writes to stdout when omitted).
    #[usage(short, long)]
    output: Option<PathBuf>,
    /// Custom server handler struct name.
    #[usage(long)]
    server_struct: Option<String>,
    /// Custom `tool_box!` enum name (only used for `rust-mcp-sdk`).
    #[usage(long)]
    toolbox_enum: Option<String>,
    /// Custom executor trait name.
    #[usage(long)]
    executor_trait: Option<String>,
}

fn main() -> ExitCode {
    let cli = BridgeCli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(io::stderr(), "error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: BridgeCli) -> Result<(), CliError> {
    match cli.command {
        BridgeCommand::Schema(args) => {
            let options = build_options(&args.common);
            let catalog = load_catalog(&args.common.spec, &options)?;
            let rendered = serde_json::to_string_pretty(&catalog)?;
            writeln!(io::stdout(), "{rendered}")?;
            Ok(())
        }
        BridgeCommand::Codegen(args) => {
            let options = build_options(&args.common);
            let catalog = load_catalog(&args.common.spec, &options)?;
            let mut codegen_options = CodegenOptions::new().with_mcp_options(options);
            if let Some(name) = args.server_struct {
                codegen_options = codegen_options.with_server_struct(name);
            }
            if let Some(name) = args.toolbox_enum {
                codegen_options = codegen_options.with_toolbox_enum(name);
            }
            if let Some(name) = args.executor_trait {
                codegen_options = codegen_options.with_executor_trait(name);
            }
            let target = match args.sdk {
                SdkArg::Rmcp => TargetSdk::Rmcp,
                SdkArg::RustMcpSdk => TargetSdk::RustMcpSdk,
            };
            let source = generate_mcp_module_from_catalog(&catalog, target, &codegen_options);
            if let Some(path) = args.output {
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    fs::create_dir_all(parent)?;
                }
                fs::write(path, source)?;
            } else {
                io::stdout().write_all(source.as_bytes())?;
            }
            Ok(())
        }
    }
}

fn build_options(common: &CommonSpecArgs) -> McpOptions {
    let naming = if let Some(prefix) = &common.prefix {
        ToolNaming::Prefixed(prefix.clone())
    } else {
        match common.naming.unwrap_or(NamingArg::Bare) {
            NamingArg::Bare => ToolNaming::Bare,
            NamingArg::BinPrefixed => ToolNaming::BinPrefixed,
        }
    };
    let mut options = McpOptions::new()
        .with_naming(naming)
        .with_skip_commands(common.skip.iter().cloned())
        .with_open_world_hint(OpenWorldHintPolicy::Unspecified);
    if common.omit_globals {
        options = options.with_global_flags(GlobalFlagPolicy::Omit);
    }
    if common.leaves_only {
        options = options.with_parent_commands(ParentCommandPolicy::LeavesOnly);
    }
    options
}

fn load_catalog(spec_arg: &str, options: &McpOptions) -> Result<ServerCatalog, CliError> {
    if spec_arg == "-" {
        let mut buf = String::new();
        io::stdin().read_to_string(&mut buf)?;
        Ok(ServerCatalog::from_kdl_str(&buf, options)?)
    } else {
        Ok(ServerCatalog::from_kdl_file(spec_arg, options)?)
    }
}
