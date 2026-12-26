//! Rust source code generators targeting both `rmcp` and `rust-mcp-sdk`.

mod argv_emit;
mod rmcp;
mod rust_mcp_sdk;

use usage_rs::spec::Spec;

use crate::error::BridgeError;
use crate::model::{McpOptions, ParameterDescriptor, ParameterType, ServerCatalog};

/// Target Rust MCP SDK for generated source modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum TargetSdk {
    /// Official Rust MCP SDK (`rmcp` `3.14+`, `#[tool_router]` + `#[tool]` + `ServerHandler`).
    #[default]
    Rmcp,
    /// `rust-mcp-stack/rust-mcp-sdk` (`2.3+`, `#[mcp_tool]` + `tool_box!` + `ServerHandler`).
    RustMcpSdk,
}

/// Configuration for generating a Rust MCP server module from a CLI specification.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CodegenOptions {
    /// Tool discovery, naming, and annotation options.
    pub mcp: McpOptions,
    /// Name of the generated server handler struct (defaults to `<BinPascal>McpServer`).
    pub server_struct: Option<String>,
    /// Name of the generated `tool_box!` enum for `rust-mcp-sdk` (defaults to `<BinPascal>Tools`).
    pub toolbox_enum: Option<String>,
    /// Name of the generated dispatch trait invoked by every tool handler.
    pub executor_trait: String,
}

impl Default for CodegenOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl CodegenOptions {
    /// Creates default codegen options.
    #[must_use]
    pub fn new() -> Self {
        Self {
            mcp: McpOptions::new(),
            server_struct: None,
            toolbox_enum: None,
            executor_trait: "ToolExecutor".to_owned(),
        }
    }

    /// Overrides the MCP extraction options.
    #[must_use]
    pub fn with_mcp_options(mut self, mcp: McpOptions) -> Self {
        self.mcp = mcp;
        self
    }

    /// Sets the generated server struct identifier.
    #[must_use]
    pub fn with_server_struct(mut self, name: impl Into<String>) -> Self {
        self.server_struct = Some(name.into());
        self
    }

    /// Sets the generated `tool_box!` enum identifier for `rust-mcp-sdk`.
    #[must_use]
    pub fn with_toolbox_enum(mut self, name: impl Into<String>) -> Self {
        self.toolbox_enum = Some(name.into());
        self
    }

    /// Sets the generated command execution trait name.
    #[must_use]
    pub fn with_executor_trait(mut self, name: impl Into<String>) -> Self {
        self.executor_trait = name.into();
        self
    }
}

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

pub(crate) fn resolved_server_struct(catalog: &ServerCatalog, options: &CodegenOptions) -> String {
    options
        .server_struct
        .as_deref()
        .filter(|name| !name.is_empty())
        .map_or_else(
            || format!("{}McpServer", to_pascal_case(&catalog.name, "UsageCli")),
            |name| to_pascal_case(name, "UsageMcpServer"),
        )
}

pub(crate) fn resolved_toolbox_enum(catalog: &ServerCatalog, options: &CodegenOptions) -> String {
    options
        .toolbox_enum
        .as_deref()
        .filter(|name| !name.is_empty())
        .map_or_else(
            || format!("{}Tools", to_pascal_case(&catalog.name, "UsageCli")),
            |name| to_pascal_case(name, "UsageTools"),
        )
}

pub(crate) fn resolved_executor_trait(options: &CodegenOptions) -> String {
    if options.executor_trait.is_empty() {
        "ToolExecutor".to_owned()
    } else {
        to_pascal_case(&options.executor_trait, "ToolExecutor")
    }
}

pub(crate) fn to_pascal_case(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for part in raw.split(|ch: char| !ch.is_ascii_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            for ch in chars {
                out.push(ch);
            }
        }
    }
    if out.is_empty() {
        fallback.to_owned()
    } else if out.as_bytes()[0].is_ascii_digit() {
        format!("Cmd{out}")
    } else {
        out
    }
}

pub(crate) fn escape_rust_ident(raw: &str) -> String {
    if is_rust_keyword(raw) {
        format!("r#{raw}")
    } else {
        raw.to_owned()
    }
}

pub(crate) fn rust_field_type(param: &ParameterDescriptor) -> &'static str {
    let base = match param.param_type {
        ParameterType::String => "String",
        ParameterType::Boolean => "bool",
        ParameterType::Integer => "i64",
        ParameterType::Number => "f64",
        ParameterType::StringArray => "Vec<String>",
        ParameterType::IntegerArray => "Vec<i64>",
        ParameterType::NumberArray => "Vec<f64>",
    };
    if param.required {
        base
    } else {
        match param.param_type {
            ParameterType::String => "Option<String>",
            ParameterType::Boolean => "Option<bool>",
            ParameterType::Integer => "Option<i64>",
            ParameterType::Number => "Option<f64>",
            ParameterType::StringArray => "Option<Vec<String>>",
            ParameterType::IntegerArray => "Option<Vec<i64>>",
            ParameterType::NumberArray => "Option<Vec<f64>>",
        }
    }
}

pub(crate) fn write_doc_comment(out: &mut String, indent: &str, text: &str) {
    use std::fmt::Write as _;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            let _ = writeln!(out, "{indent}///");
        } else {
            let _ = writeln!(out, "{indent}/// {trimmed}");
        }
    }
}

pub(crate) fn quote_rust_str(raw: &str) -> String {
    serde_json::to_string(raw).unwrap_or_else(|_| "\"\"".to_owned())
}

fn is_rust_keyword(word: &str) -> bool {
    matches!(
        word,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "gen"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "macro"
            | "override"
            | "priv"
            | "try"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
    )
}
