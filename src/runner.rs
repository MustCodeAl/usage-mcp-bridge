//! Injectable command execution contract shared by live MCP adapters (`rmcp` and `rust-mcp-sdk`).

use std::future::Future;
use std::pin::Pin;

use crate::error::BridgeError;
use crate::model::ToolDescriptor;

/// Outcome of executing a CLI invocation for an MCP tool call.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct CommandOutput {
    /// Captured standard output text.
    pub stdout: String,
    /// Captured standard error text.
    pub stderr: String,
    /// Process exit code (`0` indicates success).
    pub exit_code: i32,
}

impl CommandOutput {
    /// Creates a successful [`CommandOutput`] (`exit_code == 0`) with the given `stdout`.
    #[must_use]
    pub fn success(stdout: impl Into<String>) -> Self {
        Self {
            stdout: stdout.into(),
            stderr: String::new(),
            exit_code: 0,
        }
    }

    /// Creates a failed [`CommandOutput`] with the given `exit_code` and `stderr`.
    #[must_use]
    pub fn failure(exit_code: i32, stderr: impl Into<String>) -> Self {
        Self {
            stdout: String::new(),
            stderr: stderr.into(),
            exit_code,
        }
    }

    /// Returns `true` when `exit_code == 0`.
    #[must_use]
    pub const fn is_success(&self) -> bool {
        self.exit_code == 0
    }

    /// Combines `stdout` and `stderr` into a single human-readable text body for MCP responses.
    #[must_use]
    pub fn display_body(&self) -> String {
        if self.is_success() {
            if self.stdout.is_empty() {
                self.stderr.clone()
            } else {
                self.stdout.clone()
            }
        } else if self.stderr.is_empty() {
            self.stdout.clone()
        } else if self.stdout.is_empty() {
            self.stderr.clone()
        } else {
            format!("{}\n{}", self.stdout, self.stderr)
        }
    }
}

/// Boxed future returned by [`CommandRunner::execute`].
pub type RunnerFuture<'a> =
    Pin<Box<dyn Future<Output = Result<CommandOutput, BridgeError>> + Send + 'a>>;

/// Executes a resolved CLI invocation (tool metadata + argument vector excluding `argv[0]`).
///
/// Implement this trait to execute commands in-process (for example by parsing `argv` directly
/// with `MyCli::parse_from`) or out-of-process (via [`ProcessRunner`]).
pub trait CommandRunner: Send + Sync {
    /// Runs the command corresponding to `tool` with the validated `argv` tokens (excluding `argv[0]`).
    fn execute<'a>(&'a self, tool: &'a ToolDescriptor, argv: &'a [String]) -> RunnerFuture<'a>;
}

/// Subprocess [`CommandRunner`] that executes a CLI binary directly without a shell.
#[cfg(any(feature = "rmcp", feature = "rust-mcp-sdk"))]
#[derive(Debug, Clone)]
pub struct ProcessRunner {
    binary: std::path::PathBuf,
    working_dir: Option<std::path::PathBuf>,
}

#[cfg(any(feature = "rmcp", feature = "rust-mcp-sdk"))]
impl ProcessRunner {
    /// Creates a [`ProcessRunner`] invoking `binary` directly via `tokio::process::Command`.
    #[must_use]
    pub fn new(binary: impl Into<std::path::PathBuf>) -> Self {
        Self {
            binary: binary.into(),
            working_dir: None,
        }
    }

    /// Sets an explicit working directory for spawned child processes.
    #[must_use]
    pub fn with_working_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.working_dir = Some(dir.into());
        self
    }

    /// Returns the configured binary path.
    #[must_use]
    pub fn binary(&self) -> &std::path::Path {
        &self.binary
    }
}

#[cfg(any(feature = "rmcp", feature = "rust-mcp-sdk"))]
impl CommandRunner for ProcessRunner {
    fn execute<'a>(&'a self, _tool: &'a ToolDescriptor, argv: &'a [String]) -> RunnerFuture<'a> {
        let binary = self.binary.clone();
        let working_dir = self.working_dir.clone();
        let tokens = argv.to_vec();

        Box::pin(async move {
            let mut cmd = tokio::process::Command::new(&binary);
            cmd.args(&tokens)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            if let Some(dir) = working_dir {
                cmd.current_dir(dir);
            }
            let output = cmd.output().await.map_err(BridgeError::runner)?;
            let exit_code = output.status.code().unwrap_or(1);
            Ok(CommandOutput {
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
                exit_code,
            })
        })
    }
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<CommandOutput>();
    #[cfg(any(feature = "rmcp", feature = "rust-mcp-sdk"))]
    assert_send_sync::<ProcessRunner>();
};
