//! Live runtime MCP server adapters for `rmcp` and `rust-mcp-sdk`.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::error::BridgeError;
use crate::model::{ServerCatalog, ToolDescriptor};
use crate::runner::{CommandOutput, CommandRunner};

#[cfg(feature = "rmcp")]
pub mod rmcp;

#[cfg(feature = "rust-mcp-sdk")]
pub mod rust_mcp_sdk;

/// Shared immutable server state reused across SDK adapters so `Clone`, lookup, and dispatch
/// stay identical between `rmcp` and `rust-mcp-sdk`.
pub(crate) struct AdapterState<T, R> {
    pub(crate) catalog: Arc<ServerCatalog>,
    pub(crate) descriptors: Arc<BTreeMap<String, ToolDescriptor>>,
    pub(crate) tools: Arc<[T]>,
    pub(crate) runner: Arc<R>,
}

impl<T, R> Clone for AdapterState<T, R> {
    fn clone(&self) -> Self {
        Self {
            catalog: Arc::clone(&self.catalog),
            descriptors: Arc::clone(&self.descriptors),
            tools: Arc::clone(&self.tools),
            runner: Arc::clone(&self.runner),
        }
    }
}

impl<T, R: CommandRunner + 'static> AdapterState<T, R> {
    pub(crate) fn from_parts(catalog: ServerCatalog, tools: Vec<T>, runner: R) -> Self {
        let descriptors = catalog.tool_map();
        Self {
            catalog: Arc::new(catalog),
            descriptors: Arc::new(descriptors),
            tools: Arc::from(tools),
            runner: Arc::new(runner),
        }
    }

    pub(crate) async fn execute_tool(
        &self,
        tool_name: &str,
        arguments: Option<&Map<String, Value>>,
    ) -> Result<CommandOutput, BridgeError> {
        let descriptor =
            self.descriptors
                .get(tool_name)
                .ok_or_else(|| BridgeError::UnknownTool {
                    tool: tool_name.to_owned(),
                })?;
        let empty = Map::new();
        let args = arguments.unwrap_or(&empty);
        let tokens = descriptor.arguments_to_argv(args)?;
        self.runner.execute(descriptor, &tokens).await
    }
}
