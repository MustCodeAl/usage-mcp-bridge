//! SDK-agnostic MCP tool intermediate representation (IR) types and options.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use usage_rs::spec::Effect;

/// Maximum repetitions accepted for a count flag (`-vvv`) to prevent denial-of-service expansion.
pub(crate) const MAX_COUNT_FLAG_REPEAT: u64 = 32;

/// Strategy for naming generated MCP tools from a CLI's command path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ToolNaming {
    /// Join command segments with `_` without a program prefix (e.g. `ai sync` -> `ai_sync`).
    #[default]
    Bare,
    /// Prepend the CLI's binary/program name (e.g. `mycli_ai_sync`).
    BinPrefixed,
    /// Prepend a custom snake-case prefix (e.g. `Prefixed("tool")` -> `tool_ai_sync`).
    Prefixed(String),
}

/// Controls whether global flags declared on ancestor commands appear on every generated tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum GlobalFlagPolicy {
    /// Include visible global flags from the root and ancestor commands on each leaf tool.
    #[default]
    Include,
    /// Omit inherited global flags; expose only flags declared on the leaf command itself.
    Omit,
}

/// Controls whether a command that declares both subcommands and its own flags/arguments is also
/// emitted as a directly invokable tool when `subcommand_required` is false.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ParentCommandPolicy {
    /// Emit a parent command as a tool when `subcommand_required` is false and it declares flags or arguments.
    #[default]
    IncludeWhenCallable,
    /// Emit only leaf commands with no visible subcommands.
    LeavesOnly,
}

/// Controls how `usage-rs` `Effect` metadata maps to MCP `openWorldHint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum OpenWorldHintPolicy {
    /// Leave `openWorldHint` unset (`None`) unless overridden by the caller.
    #[default]
    Unspecified,
    /// Explicitly emit `openWorldHint = false` (closed local domain).
    Closed,
    /// Explicitly emit `openWorldHint = true` (interacts with external entities).
    Open,
}

/// Configuration controlling tool discovery, naming, filtering, and schema hints.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct McpOptions {
    /// How command paths map to MCP tool names.
    pub naming: ToolNaming,
    /// Command paths (space-separated, e.g. `"mcp"` or `"completions generate"`) or single top-level
    /// command names to exclude from tool generation.
    pub skip_commands: Vec<String>,
    /// Whether inherited global flags from ancestor commands are exposed on generated tools.
    pub global_flags: GlobalFlagPolicy,
    /// Whether non-leaf commands with optional subcommands are also exposed as tools.
    pub parent_commands: ParentCommandPolicy,
    /// Default value for MCP `openWorldHint` on generated tool annotations.
    pub open_world_hint: OpenWorldHintPolicy,
}

impl Default for McpOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl McpOptions {
    /// Creates default options (`ToolNaming::Bare`, global flags included, no skipped commands).
    #[must_use]
    pub fn new() -> Self {
        Self {
            naming: ToolNaming::Bare,
            skip_commands: Vec::new(),
            global_flags: GlobalFlagPolicy::Include,
            parent_commands: ParentCommandPolicy::IncludeWhenCallable,
            open_world_hint: OpenWorldHintPolicy::Unspecified,
        }
    }

    /// Sets the tool naming policy.
    #[must_use]
    pub fn with_naming(mut self, naming: ToolNaming) -> Self {
        self.naming = naming;
        self
    }

    /// Adds command paths or top-level command names to omit from MCP export.
    #[must_use]
    pub fn with_skip_commands<I, S>(mut self, commands: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.skip_commands
            .extend(commands.into_iter().map(Into::into));
        self
    }

    /// Sets whether ancestor global flags are included on each tool.
    #[must_use]
    pub fn with_global_flags(mut self, policy: GlobalFlagPolicy) -> Self {
        self.global_flags = policy;
        self
    }

    /// Sets whether non-leaf commands with optional subcommands are exposed as tools.
    #[must_use]
    pub fn with_parent_commands(mut self, policy: ParentCommandPolicy) -> Self {
        self.parent_commands = policy;
        self
    }

    /// Sets the default `openWorldHint` policy for generated tool annotations.
    #[must_use]
    pub fn with_open_world_hint(mut self, policy: OpenWorldHintPolicy) -> Self {
        self.open_world_hint = policy;
        self
    }
}

/// Coarse side-effect classification extracted from `usage-rs` / `.usage.kdl` `effect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CommandEffect {
    /// Inspects state without modifying the environment.
    Read,
    /// Modifies state without destructive deletion.
    Write,
    /// May delete or irreversibly overwrite state.
    Destructive,
}

impl From<Effect> for CommandEffect {
    fn from(value: Effect) -> Self {
        match value {
            Effect::Read => Self::Read,
            Effect::Write => Self::Write,
            Effect::Destructive => Self::Destructive,
        }
    }
}

/// SDK-agnostic representation of MCP tool annotation hints.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ToolAnnotationsSpec {
    /// Human-readable display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// True when the tool does not modify its environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_hint: Option<bool>,
    /// True when the tool may perform destructive updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive_hint: Option<bool>,
    /// True when repeated calls with identical arguments have no additional effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotent_hint: Option<bool>,
    /// True when the tool may interact with an open world of external entities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_world_hint: Option<bool>,
}

impl ToolAnnotationsSpec {
    /// Returns `true` when every hint field is `None`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.read_only_hint.is_none()
            && self.destructive_hint.is_none()
            && self.idempotent_hint.is_none()
            && self.open_world_hint.is_none()
    }

    /// Maps an optional [`CommandEffect`] and [`OpenWorldHintPolicy`] into MCP tool annotations.
    #[must_use]
    pub fn from_effect(
        effect: Option<CommandEffect>,
        open_world: OpenWorldHintPolicy,
    ) -> Option<Self> {
        let open_world_hint = match open_world {
            OpenWorldHintPolicy::Unspecified => None,
            OpenWorldHintPolicy::Closed => Some(false),
            OpenWorldHintPolicy::Open => Some(true),
        };
        let (read_only_hint, destructive_hint, idempotent_hint) = match effect {
            Some(CommandEffect::Read) => (Some(true), Some(false), Some(true)),
            Some(CommandEffect::Write) => (Some(false), Some(false), None),
            Some(CommandEffect::Destructive) => (Some(false), Some(true), Some(false)),
            None => (None, None, None),
        };
        let spec = Self {
            title: None,
            read_only_hint,
            destructive_hint,
            idempotent_hint,
            open_world_hint,
        };
        if spec.is_empty() { None } else { Some(spec) }
    }
}

/// Scalar or collection JSON Schema type inferred for a CLI flag or positional argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ParameterType {
    /// JSON string (`"type": "string"`).
    String,
    /// JSON boolean (`"type": "boolean"`).
    Boolean,
    /// JSON integer (`"type": "integer"`).
    Integer,
    /// JSON number (`"type": "number"`).
    Number,
    /// JSON array of strings (`"type": "array", "items": {"type": "string"}`).
    StringArray,
    /// JSON array of integers (`"type": "array", "items": {"type": "integer"}`).
    IntegerArray,
    /// JSON array of numbers (`"type": "array", "items": {"type": "number"}`).
    NumberArray,
}

/// How an MCP parameter maps back into CLI `argv` tokens.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ParameterBinding {
    /// A boolean switch flag (e.g. `--verbose`, optional `--no-verbose` negation).
    BoolFlag {
        /// Canonical flag token including leading dashes (e.g. `"--verbose"` or `"-v"`).
        flag: String,
        /// Optional negation token including leading `--` (e.g. `"--no-verbose"`).
        negate: Option<String>,
        /// Whether `--flag=true` / `--flag=false` syntax is accepted.
        bool_value: bool,
    },
    /// A counted switch flag (e.g. `-v` repeated `N` times for `-v -v -v`).
    CountFlag {
        /// Canonical flag token including leading dashes.
        flag: String,
    },
    /// A flag that consumes one value per occurrence (or multiple values when repeatable/variadic).
    ValueFlag {
        /// Canonical flag token including leading dashes.
        flag: String,
        /// Whether the flag may appear multiple times (`repeatable`) or consume multiple tokens (`variadic`).
        multiple: bool,
        /// Whether one occurrence consumes multiple trailing words rather than repeating the flag token.
        variadic: bool,
        /// Whether `--flag=value` syntax is required instead of `--flag value`.
        require_equals: bool,
        /// Optional value delimiter for splitting one word into multiple values.
        delimiter: Option<char>,
    },
    /// A positional argument in declaration order.
    Positional {
        /// Zero-based positional index on the command.
        index: usize,
        /// Whether this positional accepts multiple values.
        variadic: bool,
        /// Whether `--` is required before passing values for this positional.
        requires_double_dash: bool,
    },
}

/// Normalized description of a single MCP tool parameter derived from a CLI flag or positional arg.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ParameterDescriptor {
    /// JSON Schema property name (`snake_case` identifier).
    pub name: String,
    /// Human-readable description from CLI help text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Inferred JSON Schema parameter type.
    pub param_type: ParameterType,
    /// Whether the parameter must be supplied on every tool invocation.
    pub required: bool,
    /// Allowed canonical string choices (`ValueEnum` or `choices`), if any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// Additional case/alias values accepted at runtime by the CLI.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_choices: Vec<String>,
    /// True when values outside `choices` are rejected.
    pub strict_choices: bool,
    /// True when choice comparison ignores ASCII case.
    pub ignore_case: bool,
    /// Default value(s) declared on the CLI, when not hidden.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defaults: Vec<String>,
    /// How this parameter translates back to CLI `argv` tokens.
    pub binding: ParameterBinding,
}

/// Complete, SDK-agnostic MCP tool definition derived from a CLI command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ToolDescriptor {
    /// Unique MCP tool name (e.g. `ai_sync` or `mycli_ai_sync`).
    pub name: String,
    /// Human-readable description shown to models and MCP clients.
    pub description: String,
    /// Exact subcommand path tokens passed after the binary name (empty for a root-only CLI).
    pub command_path: Vec<String>,
    /// Worst-case `Effect` computed across the command and its flags/arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<CommandEffect>,
    /// Optional MCP tool annotations mapped from [`Self::effect`] and [`McpOptions`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<ToolAnnotationsSpec>,
    /// Ordered list of parameters (flags followed by positionals).
    pub parameters: Vec<ParameterDescriptor>,
    /// Draft-2020-12 compatible JSON Schema object (`"type": "object"`).
    pub input_schema: Map<String, Value>,
}

/// Complete, SDK-agnostic MCP catalog extracted from a `usage-rs` [`usage_rs::spec::Spec`] or
/// `.usage.kdl` spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ServerCatalog {
    /// CLI program / server name.
    pub name: String,
    /// CLI binary name used for invocation.
    pub bin: String,
    /// CLI version string, defaulting to `"0.1.0"` when unspecified in the spec.
    pub version: String,
    /// Server-level instructions derived from the CLI's `about` / `long_about`.
    pub instructions: String,
    /// Ordered list of generated MCP tools.
    pub tools: Vec<ToolDescriptor>,
}

impl ServerCatalog {
    /// Looks up a generated [`ToolDescriptor`] by its MCP tool name.
    #[must_use]
    pub fn tool(&self, name: &str) -> Option<&ToolDescriptor> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    /// Returns an indexed map from MCP tool name to [`ToolDescriptor`] for fast lookup.
    #[must_use]
    pub fn tool_map(&self) -> BTreeMap<String, ToolDescriptor> {
        self.tools
            .iter()
            .cloned()
            .map(|tool| (tool.name.clone(), tool))
            .collect()
    }
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<McpOptions>();
    assert_send_sync::<ToolAnnotationsSpec>();
    assert_send_sync::<ParameterBinding>();
    assert_send_sync::<ParameterDescriptor>();
    assert_send_sync::<ToolDescriptor>();
    assert_send_sync::<ServerCatalog>();
};
