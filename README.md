# usage-mcp-bridge

Auto-generate Model Context Protocol (MCP) tool schemas, runtime CLI `argv` dispatchers, live MCP servers, and Rust source modules from any [`usage-rs`](https://docs.rs/usage-rs) (`#[derive(Cli)]`) or `.usage.kdl` CLI specification, with first-class support for **both** Rust MCP SDKs:

- **`rmcp`** (`3.14+`, official Rust MCP SDK: `#[tool_router]`, `#[tool]`, `rmcp::model::Tool`, `rmcp::ServerHandler`)
- **`rust-mcp-sdk`** (`2.3+` / `rust-mcp-schema` `2.1+`: `#[mcp_tool]`, `tool_box!`, `rust_mcp_sdk::schema::Tool`, `rust_mcp_sdk::mcp_server::ServerHandler`)

Targets `usage-rs` `8.0+` and `usage-lib` `8.0+` (`default-features = false`; `usage-lib` `8.0` replaced `miette` with `jdx-err`). Because `usage-rs` `8.0` removed `Flag::binding_type`, value flags extracted from compiled `Spec` tables emit `string` or `string[]` schemas (matching `.usage.kdl` extraction), while count flags emit `integer` and switch flags emit `boolean`.

## Features

| Feature | Default | What it enables |
| --- | --- | --- |
| *(none)* | Yes | Zero-async core IR (`ServerCatalog`, `ToolDescriptor`, `ToolAnnotationsSpec`), JSON Schema builder, `arguments_to_argv`, and Rust source codegen for **both** `rmcp` and `rust-mcp-sdk` |
| `kdl` | No | Load `.usage.kdl` specs from strings or files via `usage-lib` |
| `rmcp` | No | Direct conversion to `rmcp::model::Tool` + live `RmcpUsageServer` (`rmcp::ServerHandler`) |
| `rust-mcp-sdk` | No | Direct conversion to `rust_mcp_sdk::schema::Tool` + live `RustMcpUsageServer` (`rust_mcp_sdk::mcp_server::ServerHandler`) |
| `cli` | No | Installs the `usage-mcp-bridge` CLI binary (`schema` and `codegen` subcommands over `.usage.kdl`) |
| `all` | No | Enables `kdl`, `rmcp`, `rust-mcp-sdk`, and `cli` |

## Quick Start

### 1. Inspect tool schemas and translate MCP calls back to CLI `argv`

```rust
use std::ffi::OsStr;
use serde_json::json;
use usage_mcp_bridge::{
    McpOptions, ToolNaming, arguments_to_argv, tool_descriptors_from_spec,
};
use usage_rs::{Args, Cli, Subcommands, ValueEnum};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Debug, Cli)]
#[usage(bin = "acme", version = "1.0.0", about = "Project checker")]
struct AcmeCli {
    #[usage(long, global, value_enum)]
    format: Option<Format>,
    #[usage(subcommand)]
    command: AcmeCommand,
}

#[derive(Debug, Subcommands)]
enum AcmeCommand {
    /// Run read-only checks.
    Check(CheckArgs),
}

#[derive(Debug, Args)]
#[usage(effect = "read")]
struct CheckArgs {
    /// Scan only modified files.
    #[usage(long)]
    changed: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = McpOptions::new().with_naming(ToolNaming::BinPrefixed);
    let tools = tool_descriptors_from_spec(AcmeCli::spec(), &options)?;
    assert_eq!(tools[0].name, "acme_check");

    let args = json!({ "changed": true, "format": "json" })
        .as_object()
        .cloned()
        .unwrap_or_default();
    let argv = arguments_to_argv(AcmeCli::spec(), "acme_check", &args, &options)?;
    let refs: Vec<&OsStr> = argv.iter().map(|s| OsStr::new(s.as_str())).collect();
    let _parsed = AcmeCli::parse_from(&refs)?;
    Ok(())
}
```

### 2. Generate Rust server code for either `rmcp` or `rust-mcp-sdk`

```rust
use usage_mcp_bridge::{CodegenOptions, TargetSdk, generate_mcp_module};

# use usage_rs::{Args, Cli, Subcommands};
# #[derive(Debug, Cli)]
# #[usage(bin = "acme")]
# struct AcmeCli { #[usage(subcommand)] command: AcmeCommand }
# #[derive(Debug, Subcommands)]
# enum AcmeCommand { Ping(PingArgs) }
# #[derive(Debug, Args)]
# #[usage(effect = "read")]
# struct PingArgs {}
# fn main() -> Result<(), Box<dyn std::error::Error>> {
let options = CodegenOptions::new();

// Official Rust MCP SDK (`rmcp` 3.14+): #[tool_router] + #[tool] + ServerHandler
let rmcp_rs = generate_mcp_module(AcmeCli::spec(), TargetSdk::Rmcp, &options)?;

// `rust-mcp-sdk` 2.3+: #[mcp_tool] + tool_box! + ServerHandler
let rust_mcp_sdk_rs = generate_mcp_module(AcmeCli::spec(), TargetSdk::RustMcpSdk, &options)?;
# assert!(rmcp_rs.contains("#[tool_router]"));
# assert!(rust_mcp_sdk_rs.contains("tool_box!"));
# Ok(())
# }
```

### 3. Run a live MCP server with an injectable `CommandRunner`

Enable `features = ["rmcp"]` or `features = ["rust-mcp-sdk"]` to wrap any `usage-rs` or `.usage.kdl` spec directly as a live `ServerHandler`:

- `RmcpUsageServer::from_usage_spec(spec, &options, runner)` / `RmcpUsageServer::for_binary(spec, "/path/to/cli", &options)`
- `RustMcpUsageServer::from_usage_spec(spec, &options, runner)` / `RustMcpUsageServer::for_binary(spec, "/path/to/cli", &options)`

Both live servers share the same `CommandRunner` trait so you can dispatch either in-process (`MyCli::parse_from`) or out-of-process (`ProcessRunner`, invoking the binary directly without a shell).

### 4. CLI tool (`.usage.kdl` -> JSON Schema or Rust module)

```bash
# Inspect JSON Schema catalog from a .usage.kdl file
usage-mcp-bridge schema mycli.usage.kdl --naming bin-prefixed

# Generate an rmcp 3.14+ server module
usage-mcp-bridge codegen mycli.usage.kdl --sdk rmcp --output src/generated_mcp.rs

# Generate a rust-mcp-sdk 2.3+ server module
usage-mcp-bridge codegen mycli.usage.kdl --sdk rust-mcp-sdk --output src/generated_mcp.rs
```

## Effect-to-Annotation Mapping

`usage-rs` / `.usage.kdl` `effect` metadata is computed as the worst-case effect across a command and all of its flags/arguments (so a `--clear` flag with `effect = "destructive"` raises a `read` command to `destructive`):

| `usage` `effect` | `readOnlyHint` | `destructiveHint` | `idempotentHint` |
| --- | --- | --- | --- |
| `read` | `true` | `false` | `true` |
| `write` | `false` | `false` | *(unset)* |
| `destructive` | `false` | `true` | `false` |
| *(unset)* | *(unset)* | *(unset)* | *(unset)* |

## Safety & Requirements

- `#![forbid(unsafe_code)]`
- Edition `2024` (stable Rust)
- Dual-licensed under `MIT OR Apache-2.0`
