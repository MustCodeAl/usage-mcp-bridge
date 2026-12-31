//! Rust source code generators targeting both `rmcp` and `rust-mcp-sdk`.

mod argv_emit;
mod common;
mod rmcp;
mod rust_mcp_sdk;

use usage_rs::spec::Spec;

use crate::error::BridgeError;
use crate::model::ServerCatalog;

pub use crate::codegen::common::{CodegenOptions, TargetSdk};

/// Generates a complete Rust MCP server module for the chosen [`TargetSdk`] from a `usage-rs`
/// [`Spec`].
///
/// # Errors
/// Returns [`BridgeError::DuplicateToolName`] if two visible commands resolve to the same MCP
/// tool name.
pub fn generate_mcp_module(
    spec: &Spec<'_>,
    target: TargetSdk,
    options: &CodegenOptions,
) -> Result<String, BridgeError> {
    let catalog = ServerCatalog::from_usage_spec(spec, &options.mcp)?;
    Ok(generate_mcp_module_from_catalog(&catalog, target, options))
}

/// Convenience wrapper generating an `rmcp` (`3.14+`) server module from a `usage-rs` [`Spec`].
///
/// # Errors
/// Returns [`BridgeError::DuplicateToolName`] if two visible commands resolve to the same MCP
/// tool name.
pub fn generate_rmcp_module(
    spec: &Spec<'_>,
    options: &CodegenOptions,
) -> Result<String, BridgeError> {
    generate_mcp_module(spec, TargetSdk::Rmcp, options)
}

/// Convenience wrapper generating a `rust-mcp-sdk` (`2.3+`) server module from a `usage-rs`
/// [`Spec`].
///
/// # Errors
/// Returns [`BridgeError::DuplicateToolName`] if two visible commands resolve to the same MCP
/// tool name.
pub fn generate_rust_mcp_sdk_module(
    spec: &Spec<'_>,
    options: &CodegenOptions,
) -> Result<String, BridgeError> {
    generate_mcp_module(spec, TargetSdk::RustMcpSdk, options)
}

/// Generates a complete Rust MCP server module for the chosen [`TargetSdk`] directly from a
/// [`ServerCatalog`] (built either from `usage-rs` or `.usage.kdl`).
#[must_use]
pub fn generate_mcp_module_from_catalog(
    catalog: &ServerCatalog,
    target: TargetSdk,
    options: &CodegenOptions,
) -> String {
    match target {
        TargetSdk::Rmcp => rmcp::render_rmcp_module(catalog, options),
        TargetSdk::RustMcpSdk => rust_mcp_sdk::render_rust_mcp_sdk_module(catalog, options),
    }
}
