//! Live `rust-mcp-sdk` (`2.3+` / `rust-mcp-schema` `2.1+`) adapter converting a `usage-rs` or
//! `.usage.kdl` CLI into `rust_mcp_sdk::schema::Tool` definitions and an executable
//! `rust_mcp_sdk::mcp_server::ServerHandler`.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use rust_mcp_sdk::mcp_server::ServerHandler;
use rust_mcp_sdk::schema::schema_utils::CallToolError;
use rust_mcp_sdk::schema::{
    CallToolRequestParams, CallToolResult, ListToolsResult, ListToolsResultCacheScope,
    PaginatedRequestParams, RpcError, ServerResult, TextContent, Tool, ToolAnnotations,
    ToolInputSchema,
};
use rust_mcp_sdk::{McpServer, RequestContext};
use serde_json::{Map, Value};
use usage_rs::spec::Spec;

use crate::adapters::AdapterState;
use crate::error::BridgeError;
use crate::model::{McpOptions, ServerCatalog, ToolAnnotationsSpec, ToolDescriptor};
use crate::runner::{CommandOutput, CommandRunner, ProcessRunner};

/// Converts a [`ToolAnnotationsSpec`] into a `rust-mcp-sdk` [`ToolAnnotations`].
#[must_use]
pub fn to_rust_mcp_annotations(spec: &ToolAnnotationsSpec) -> ToolAnnotations {
    ToolAnnotations {
        title: spec.title.clone(),
        read_only_hint: spec.read_only_hint,
        destructive_hint: spec.destructive_hint,
        idempotent_hint: spec.idempotent_hint,
        open_world_hint: spec.open_world_hint,
    }
}

/// Converts a [`ToolDescriptor`] into a `rust-mcp-sdk` [`Tool`].
#[must_use]
pub fn to_rust_mcp_tool(descriptor: &ToolDescriptor) -> Tool {
    let mut extra = descriptor.input_schema.clone();
    extra.remove("type");
    let schema = extra
        .remove("$schema")
        .and_then(|val| val.as_str().map(str::to_owned));

    Tool {
        name: descriptor.name.clone(),
        description: Some(descriptor.description.clone()),
        input_schema: ToolInputSchema::new(
            schema,
            if extra.is_empty() { None } else { Some(extra) },
        ),
        annotations: descriptor.annotations.as_ref().map(to_rust_mcp_annotations),
        title: descriptor
            .annotations
            .as_ref()
            .and_then(|ann| ann.title.clone()),
        icons: Vec::new(),
        meta: None,
        output_schema: None,
    }
}

/// Converts all visible commands of a `usage-rs` [`Spec`] into `rust-mcp-sdk` [`Tool`] values.
///
/// # Errors
/// Returns [`BridgeError::DuplicateToolName`] if two visible commands resolve to the same MCP
/// tool name.
pub fn rust_mcp_tools_from_spec(
    spec: &Spec<'_>,
    options: &McpOptions,
) -> Result<Vec<Tool>, BridgeError> {
    let catalog = ServerCatalog::from_usage_spec(spec, options)?;
    Ok(rust_mcp_tools_from_catalog(&catalog))
}

/// Converts every [`ToolDescriptor`] in a [`ServerCatalog`] into `rust-mcp-sdk` [`Tool`] values.
#[must_use]
pub fn rust_mcp_tools_from_catalog(catalog: &ServerCatalog) -> Vec<Tool> {
    catalog.tools.iter().map(to_rust_mcp_tool).collect()
}

/// Live `rust-mcp-sdk` [`ServerHandler`] backed by a [`ServerCatalog`] and an injectable
/// [`CommandRunner`].
///
/// Implements [`ServerHandler::handle_list_tools_request`] and
/// [`ServerHandler::handle_call_tool_request`], translating MCP JSON arguments into validated CLI
/// `argv` tokens and delegating execution to `R`.
#[derive(Clone)]
pub struct RustMcpUsageServer<R = ProcessRunner> {
    state: AdapterState<Tool, R>,
}

impl<R> fmt::Debug for RustMcpUsageServer<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RustMcpUsageServer")
            .field("name", &self.state.catalog.name)
            .field("version", &self.state.catalog.version)
            .field("tool_count", &self.state.tools.len())
            .finish()
    }
}

impl<R: CommandRunner + 'static> RustMcpUsageServer<R> {
    /// Builds a live `rust-mcp-sdk` server from a precomputed [`ServerCatalog`] and custom
    /// [`CommandRunner`].
    #[must_use]
    pub fn from_catalog(catalog: ServerCatalog, runner: R) -> Self {
        let tools = rust_mcp_tools_from_catalog(&catalog);
        Self {
            state: AdapterState::from_parts(catalog, tools, runner),
        }
    }

    /// Builds a live `rust-mcp-sdk` server directly from a compiled `usage-rs` [`Spec`] and custom
    /// [`CommandRunner`].
    ///
    /// # Errors
    /// Returns [`BridgeError::DuplicateToolName`] if two visible commands collide.
    pub fn from_usage_spec(
        spec: &Spec<'_>,
        options: &McpOptions,
        runner: R,
    ) -> Result<Self, BridgeError> {
        let catalog = ServerCatalog::from_usage_spec(spec, options)?;
        Ok(Self::from_catalog(catalog, runner))
    }

    /// Builds a live `rust-mcp-sdk` server from a `.usage.kdl` specification string and custom
    /// [`CommandRunner`].
    ///
    /// # Errors
    /// Returns [`BridgeError::KdlParse`] if `kdl` is invalid, or [`BridgeError::DuplicateToolName`]
    /// if two visible commands collide.
    #[cfg(feature = "kdl")]
    pub fn from_kdl_str(kdl: &str, options: &McpOptions, runner: R) -> Result<Self, BridgeError> {
        let catalog = ServerCatalog::from_kdl_str(kdl, options)?;
        Ok(Self::from_catalog(catalog, runner))
    }

    /// Returns the underlying SDK-agnostic [`ServerCatalog`].
    #[must_use]
    pub fn catalog(&self) -> &ServerCatalog {
        &self.state.catalog
    }

    /// Returns the `rust-mcp-sdk` [`Tool`] catalog advertised by this server.
    #[must_use]
    pub fn tools(&self) -> &[Tool] {
        &self.state.tools
    }

    /// Validates arguments, builds CLI `argv`, and invokes the configured [`CommandRunner`].
    ///
    /// # Errors
    /// Returns [`CallToolError`] when the tool is unknown, parameters fail validation, or the
    /// runner fails to execute the command.
    pub async fn dispatch_call(
        &self,
        tool_name: &str,
        arguments: Option<&Map<String, Value>>,
    ) -> Result<CallToolResult, CallToolError> {
        match self.state.execute_tool(tool_name, arguments).await {
            Ok(output) => Ok(output_to_rust_mcp_result(&output)),
            Err(BridgeError::UnknownTool { tool }) => Err(CallToolError::unknown_tool(tool)),
            Err(err) => Err(CallToolError::new(err)),
        }
    }
}

impl RustMcpUsageServer<ProcessRunner> {
    /// Builds a live `rust-mcp-sdk` server executing `binary` directly for each command in `spec`.
    ///
    /// # Errors
    /// Returns [`BridgeError::DuplicateToolName`] if two visible commands collide.
    pub fn for_binary(
        spec: &Spec<'_>,
        binary: impl Into<PathBuf>,
        options: &McpOptions,
    ) -> Result<Self, BridgeError> {
        Self::from_usage_spec(spec, options, ProcessRunner::new(binary))
    }

    /// Builds a live `rust-mcp-sdk` server executing `binary` directly for each command in a
    /// `.usage.kdl` spec string.
    ///
    /// # Errors
    /// Returns [`BridgeError::KdlParse`] or [`BridgeError::DuplicateToolName`] on spec errors.
    #[cfg(feature = "kdl")]
    pub fn for_kdl_binary(
        kdl: &str,
        binary: impl Into<PathBuf>,
        options: &McpOptions,
    ) -> Result<Self, BridgeError> {
        Self::from_kdl_str(kdl, options, ProcessRunner::new(binary))
    }
}

fn output_to_rust_mcp_result(output: &CommandOutput) -> CallToolResult {
    let mut result = CallToolResult::text_content(vec![TextContent::from(output.display_body())]);
    result.is_error = Some(!output.is_success());
    result
}

#[async_trait]
impl<R: CommandRunner + 'static> ServerHandler for RustMcpUsageServer<R> {
    async fn handle_list_tools_request(
        &self,
        _params: Option<PaginatedRequestParams>,
        _context: &RequestContext,
        _runtime: Arc<dyn McpServer>,
    ) -> Result<ListToolsResult, RpcError> {
        Ok(ListToolsResult {
            tools: self.state.tools.to_vec(),
            cache_scope: ListToolsResultCacheScope::Private,
            result_type: "complete".to_owned(),
            ttl_ms: 0,
            meta: None,
            next_cursor: None,
        })
    }

    async fn handle_call_tool_request(
        &self,
        params: CallToolRequestParams,
        _context: &RequestContext,
        _runtime: Arc<dyn McpServer>,
    ) -> Result<ServerResult, CallToolError> {
        let result = self
            .dispatch_call(&params.name, params.arguments.as_ref())
            .await?;
        Ok(result.into())
    }
}
