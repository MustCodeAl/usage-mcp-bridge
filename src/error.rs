//! Typed error definitions for `usage-mcp-bridge`.

use std::fmt;

/// Errors produced when extracting MCP metadata, mapping arguments to CLI `argv`,
/// parsing `.usage.kdl` specifications, or invoking a command runner.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BridgeError {
    /// No visible command in the specification matched the requested MCP tool name.
    #[error("unknown MCP tool `{tool}`")]
    UnknownTool {
        /// The requested MCP tool name.
        tool: String,
    },

    /// The MCP call included an argument key that is not declared by the target tool.
    #[error("unknown parameter `{parameter}` for tool `{tool}`")]
    UnknownParameter {
        /// The target MCP tool name.
        tool: String,
        /// The unrecognized JSON property name.
        parameter: String,
    },

    /// A required flag or positional parameter was omitted (or passed as `null`).
    #[error("missing required parameter `{parameter}` for tool `{tool}`")]
    MissingRequired {
        /// The target MCP tool name.
        tool: String,
        /// The missing JSON property name.
        parameter: String,
    },

    /// A parameter value had an incompatible JSON type for the declared CLI flag or argument.
    #[error("invalid type for parameter `{parameter}` on tool `{tool}`: expected {expected}")]
    InvalidParameterType {
        /// The target MCP tool name.
        tool: String,
        /// The offending JSON property name.
        parameter: String,
        /// Human-readable description of the expected JSON type.
        expected: &'static str,
    },

    /// A string value violated a strict choice / `ValueEnum` constraint declared on the CLI.
    #[error(
        "invalid value `{value}` for parameter `{parameter}` on tool `{tool}`; expected one of: {}",
        allowed.join(", ")
    )]
    InvalidChoice {
        /// The target MCP tool name.
        tool: String,
        /// The offending JSON property name.
        parameter: String,
        /// The rejected value.
        value: String,
        /// Canonical choices declared by the CLI.
        allowed: Vec<String>,
    },

    /// A count flag received an integer outside the safe non-negative repeat limit.
    #[error(
        "invalid count `{count}` for parameter `{parameter}` on tool `{tool}` (expected 0..={max})"
    )]
    InvalidCount {
        /// The target MCP tool name.
        tool: String,
        /// The offending JSON property name.
        parameter: String,
        /// The requested repetition count.
        count: i64,
        /// Maximum supported repetition count.
        max: u64,
    },

    /// A parameter received a negative value or otherwise rejected token.
    #[error("invalid value for parameter `{parameter}` on tool `{tool}`: {reason}")]
    InvalidValue {
        /// The target MCP tool name.
        tool: String,
        /// The offending JSON property name.
        parameter: String,
        /// Explanation of why the value was rejected.
        reason: String,
    },

    /// Two distinct visible commands produced the same MCP tool name.
    #[error("duplicate MCP tool name `{tool}`")]
    DuplicateToolName {
        /// The colliding MCP tool name.
        tool: String,
    },

    /// Parsing a `.usage.kdl` specification failed.
    #[cfg(feature = "kdl")]
    #[error("failed to parse usage KDL specification: {0}")]
    KdlParse(#[source] Box<dyn std::error::Error + Send + Sync>),

    /// A command runner failed to start or finish executing a command.
    #[error("command execution failed: {0}")]
    Runner(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl BridgeError {
    /// Wraps any external runner error inside [`BridgeError::Runner`].
    #[must_use]
    pub fn runner<E>(source: E) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Self::Runner(Box::new(source))
    }

    /// Creates a [`BridgeError::Runner`] from a plain message when no typed source exists.
    #[must_use]
    pub fn runner_message(message: impl Into<String>) -> Self {
        Self::Runner(Box::new(RunnerMessageError(message.into())))
    }
}

#[derive(Debug)]
struct RunnerMessageError(String);

impl fmt::Display for RunnerMessageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RunnerMessageError {}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<BridgeError>();
};
