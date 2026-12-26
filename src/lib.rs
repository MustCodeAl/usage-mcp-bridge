//! Bridge any [`usage-rs`](https://docs.rs/usage-rs) or `.usage.kdl` CLI specification into
//! Model Context Protocol (MCP) tool schemas, runtime CLI `argv` dispatchers, live MCP servers,
//! and generated Rust source code for **both** major Rust MCP SDKs:
//!
//! - [`rmcp`](https://docs.rs/rmcp) (`3.14+`, official Rust MCP SDK)
//! - [`rust-mcp-sdk`](https://docs.rs/rust-mcp-sdk) (`2.3+` / `rust-mcp-schema` `2.1+`)
//!
//! # Architecture
//!
//! - **SDK-agnostic core (default, zero async dependencies)**:
//!   - [`ServerCatalog`] and [`ToolDescriptor`] extract every visible leaf command (including
//!     nested subcommands, inherited global flags, `ValueEnum` choices, repeatable flags, and
//!     positional arguments) from `usage_rs::spec::Spec`.
//!   - [`ToolAnnotationsSpec`] maps `usage-rs` `Effect` metadata (`read` / `write` / `destructive`)
//!     into MCP `readOnlyHint`, `destructiveHint`, `idempotentHint`, and `openWorldHint`.
//!   - [`arguments_to_argv`] deterministically validates an MCP `CallToolRequest` JSON object and
//!     synthesizes exact CLI `argv` tokens that round-trip straight back into `MyCli::parse_from`.
//!   - [`generate_mcp_module`] (and conveniences [`generate_rmcp_module`],
//!     [`generate_rust_mcp_sdk_module`]) emit idiomatic Rust server modules targeting either SDK.
//! - **Optional Cargo features**:
//!   - `kdl`: load `.usage.kdl` specs from strings or files via `usage-lib`.
//!   - `rmcp`: convert specs directly to `rmcp::model::Tool` and run a live
//!     `adapters::rmcp::RmcpUsageServer` (`rmcp::handler::server::ServerHandler`).
//!   - `rust-mcp-sdk`: convert specs directly to `rust_mcp_sdk::schema::Tool` and run a live
//!     `adapters::rust_mcp_sdk::RustMcpUsageServer` (`rust_mcp_sdk::mcp_server::ServerHandler`).
//!   - `cli`: enables the `usage-mcp-bridge` CLI binary for generating server code or inspecting
//!     JSON tool schemas from `.usage.kdl` files.
//!
//! # Examples
//!
//! ```rust
//! use serde_json::json;
//! use usage_mcp_bridge::{
//!     CodegenOptions, McpOptions, TargetSdk, ToolNaming, arguments_to_argv,
//!     generate_mcp_module, tool_descriptors_from_spec,
//! };
//! use usage_rs::{Args, Cli, Subcommands};
//!
//! #[derive(Debug, Cli)]
//! #[usage(bin = "demo", version = "1.0.0", about = "Demo CLI")]
//! struct DemoCli {
//!     #[usage(subcommand)]
//!     command: DemoCommand,
//! }
//!
//! #[derive(Debug, Subcommands)]
//! enum DemoCommand {
//!     /// Inspect project status.
//!     Status(StatusArgs),
//! }
//!
//! #[derive(Debug, Args)]
//! #[usage(effect = "read")]
//! struct StatusArgs {
//!     /// Emit JSON output.
//!     #[usage(long)]
//!     json: bool,
//! }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let options = McpOptions::new().with_naming(ToolNaming::BinPrefixed);
//! let tools = tool_descriptors_from_spec(DemoCli::spec(), &options)?;
//! assert_eq!(tools.len(), 1);
//! assert_eq!(tools[0].name, "demo_status");
//!
//! let args = json!({ "json": true }).as_object().cloned().unwrap_or_default();
//! let argv = arguments_to_argv(DemoCli::spec(), "demo_status", &args, &options)?;
//! assert_eq!(argv, vec!["status", "--json"]);
//!
//! let codegen = CodegenOptions::new().with_mcp_options(options);
//! let rmcp_src = generate_mcp_module(DemoCli::spec(), TargetSdk::Rmcp, &codegen)?;
//! assert!(rmcp_src.contains("#[tool_router]"));
//!
//! let rust_mcp_src = generate_mcp_module(DemoCli::spec(), TargetSdk::RustMcpSdk, &codegen)?;
//! assert!(rust_mcp_src.contains("#[mcp_tool("));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

#[cfg(any(feature = "rmcp", feature = "rust-mcp-sdk"))]
pub mod adapters;
pub mod argv;
pub mod codegen;
pub mod error;
#[cfg(feature = "kdl")]
pub mod kdl;
pub mod model;
pub mod runner;
mod schema;
mod usage_spec;

pub use crate::argv::arguments_to_argv;
pub use crate::codegen::{
    CodegenOptions, TargetSdk, generate_mcp_module, generate_mcp_module_from_catalog,
    generate_rmcp_module, generate_rust_mcp_sdk_module,
};
pub use crate::error::BridgeError;
#[cfg(feature = "kdl")]
pub use crate::kdl::tool_descriptors_from_kdl;
pub use crate::model::{
    CommandEffect, GlobalFlagPolicy, McpOptions, OpenWorldHintPolicy, ParameterBinding,
    ParameterDescriptor, ParameterType, ParentCommandPolicy, ServerCatalog, ToolAnnotationsSpec,
    ToolDescriptor, ToolNaming,
};
#[cfg(any(feature = "rmcp", feature = "rust-mcp-sdk"))]
pub use crate::runner::ProcessRunner;
pub use crate::runner::{CommandOutput, CommandRunner, RunnerFuture};
pub use crate::usage_spec::tool_descriptors_from_spec;

#[cfg(feature = "rmcp")]
pub use crate::adapters::rmcp::{
    RmcpUsageServer, rmcp_tools_from_catalog, rmcp_tools_from_spec, to_rmcp_annotations,
    to_rmcp_tool,
};

#[cfg(feature = "rust-mcp-sdk")]
pub use crate::adapters::rust_mcp_sdk::{
    RustMcpUsageServer, rust_mcp_tools_from_catalog, rust_mcp_tools_from_spec,
    to_rust_mcp_annotations, to_rust_mcp_tool,
};
