//! Live `rmcp` (`3.14+`) adapter converting a `usage-rs` or `.usage.kdl` CLI into `rmcp::model::Tool`
//! definitions and an executable `rmcp::handler::server::ServerHandler`.

use std::borrow::Cow;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use serde_json::{Map, Value};
use usage_rs::spec::Spec;

use crate::adapters::AdapterState;
use crate::error::BridgeError;
use crate::model::{McpOptions, ServerCatalog, ToolAnnotationsSpec, ToolDescriptor};
use crate::runner::{CommandOutput, CommandRunner, ProcessRunner};

/// Converts a [`ToolAnnotationsSpec`] into an `rmcp` [`ToolAnnotations`].
#[must_use]
pub fn to_rmcp_annotations(spec: &ToolAnnotationsSpec) -> ToolAnnotations {
    ToolAnnotations::from_raw(
        spec.title.clone(),
        spec.read_only_hint,
        spec.destructive_hint,
        spec.idempotent_hint,
        spec.open_world_hint,
    )
}

/// Converts a [`ToolDescriptor`] into an `rmcp` [`Tool`].
#[must_use]
pub fn to_rmcp_tool(descriptor: &ToolDescriptor) -> Tool {
    let mut tool = Tool::new(
        Cow::Owned(descriptor.name.clone()),
        Cow::Owned(descriptor.description.clone()),
        Arc::new(descriptor.input_schema.clone()),
    );
    if let Some(annotations) = &descriptor.annotations {
        tool = tool.with_annotations(to_rmcp_annotations(annotations));
    }
    tool
}

/// Converts all visible commands of a `usage-rs` [`Spec`] into `rmcp` [`Tool`] values.
///
/// # Errors
/// Returns [`BridgeError::DuplicateToolName`] if two visible commands resolve to the same MCP
/// tool name.
pub fn rmcp_tools_from_spec(
    spec: &Spec<'_>,
    options: &McpOptions,
) -> Result<Vec<Tool>, BridgeError> {
    let catalog = ServerCatalog::from_usage_spec(spec, options)?;
    Ok(rmcp_tools_from_catalog(&catalog))
}

/// Converts every [`ToolDescriptor`] in a [`ServerCatalog`] into `rmcp` [`Tool`] values.
#[must_use]
pub fn rmcp_tools_from_catalog(catalog: &ServerCatalog) -> Vec<Tool> {
    catalog.tools.iter().map(to_rmcp_tool).collect()
}

/// Live `rmcp` [`ServerHandler`] backed by a [`ServerCatalog`] and an injectable [`CommandRunner`].
///
/// Every visible command in the catalog is advertised through `tools/list` with its generated JSON
/// Schema and [`ToolAnnotations`]. Incoming `tools/call` requests validate their arguments, build
/// exact CLI `argv` tokens, and delegate execution to `R`.
#[derive(Clone)]
pub struct RmcpUsageServer<R = ProcessRunner> {
    state: AdapterState<Tool, R>,
}

impl<R> fmt::Debug for RmcpUsageServer<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RmcpUsageServer")
            .field("name", &self.state.catalog.name)
            .field("version", &self.state.catalog.version)
            .field("tool_count", &self.state.tools.len())
            .finish()
    }
}

impl<R: CommandRunner + 'static> RmcpUsageServer<R> {
    /// Builds a live `rmcp` server from a precomputed [`ServerCatalog`] and custom [`CommandRunner`].
    #[must_use]
    pub fn from_catalog(catalog: ServerCatalog, runner: R) -> Self {
        let tools = rmcp_tools_from_catalog(&catalog);
        Self {
            state: AdapterState::new(catalog, tools, runner),
        }
    }

    /// Builds a live `rmcp` server directly from a compiled `usage-rs` [`Spec`] and custom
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

    /// Builds a live `rmcp` server from a `.usage.kdl` specification string and custom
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

    /// Returns the `rmcp` [`Tool`] catalog advertised by this server.
    #[must_use]
    pub fn tools(&self) -> &[Tool] {
        &self.state.tools
    }

    /// Validates arguments, builds CLI `argv`, and invokes the configured [`CommandRunner`].
    ///
    /// # Errors
    /// Returns `rmcp::model::ErrorData` when the tool is unknown, parameters fail validation
    /// (`invalid_params`), or the runner fails to spawn/complete (`internal_error`).
    pub async fn dispatch_call(
        &self,
        tool_name: &str,
        arguments: Option<&Map<String, Value>>,
    ) -> Result<CallToolResult, ErrorData> {
        match self.state.execute_tool(tool_name, arguments).await {
            Ok(output) => Ok(output_to_rmcp_result(&output)),
            Err(err) => Err(bridge_error_to_rmcp(&err)),
        }
    }
}

impl RmcpUsageServer<ProcessRunner> {
    /// Builds a live `rmcp` server executing `binary` directly for each command in `spec`.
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

    /// Builds a live `rmcp` server executing `binary` directly for each command in a `.usage.kdl`
    /// spec string.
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

fn bridge_error_to_rmcp(err: &BridgeError) -> ErrorData {
    match err {
        BridgeError::Runner(_) => ErrorData::internal_error(err.to_string(), None),
        _ => ErrorData::invalid_params(err.to_string(), None),
    }
}

fn output_to_rmcp_result(output: &CommandOutput) -> CallToolResult {
    let body = output.display_body();
    if output.is_success() {
        CallToolResult::success(vec![ContentBlock::text(body)])
    } else {
        CallToolResult::error(vec![ContentBlock::text(body)])
    }
}

#[expect(
    clippy::manual_async_fn,
    reason = "rmcp::ServerHandler declares these methods returning `impl Future`"
)]
impl<R: CommandRunner + 'static> ServerHandler for RmcpUsageServer<R> {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().build();
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new(
                self.state.catalog.name.clone(),
                self.state.catalog.version.clone(),
            ))
            .with_instructions(self.state.catalog.instructions.clone())
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> + '_ {
        async move {
            Ok(ListToolsResult {
                tools: self.state.tools.to_vec(),
                ..Default::default()
            })
        }
    }

    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, ErrorData>> + '_ {
        async move {
            let result = self
                .dispatch_call(request.name.as_ref(), request.arguments.as_ref())
                .await?;
            Ok(CallToolResponse::Complete(result))
        }
    }
}
