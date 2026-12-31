# Changelog

All notable changes to `usage-mcp-bridge` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.1] - 2026-12-31

### Changed

- Bumped optional `rust-mcp-sdk` dependency floor to `2.4` and `rmcp` dependency floor to `3.17`, and refreshed lockfile dependencies (`serde_json 1.0.158`, `thiserror 2.0.28`, `tokio 1.55.1`).

## [0.2.0] - 2026-12-31

### Changed

- **Breaking:** Upgraded `usage-rs` and `usage-lib` from `7.7` to `8.0`.
  - Migrated `src/usage_spec.rs` to the `FlagMetaRef` / `ArgMetaRef` / `FlagRef` / `ArgRef` accessor APIs and `CommandMeta::arg_count()`.
  - Because `usage-rs` `8.0` removed `Flag::binding_type` and `BindingType`, value flags extracted from compiled `Spec` tables now map to `ParameterType::String` or `ParameterType::StringArray` (matching `.usage.kdl` extraction). Count flags still map to `ParameterType::Integer`, boolean switches still map to `ParameterType::Boolean`, and `ParameterType::{Integer, Number, IntegerArray, NumberArray}` remain supported for programmatic `ParameterDescriptor` construction.
  - `usage-lib` `8.0` replaced its `miette` feature with `jdx-err`; this crate continues to depend on `usage-lib` with `default-features = false`.
- Extracted `codegen::common` leaf module (`TargetSdk`, `CodegenOptions`, and Rust identifier/formatting helpers) to eliminate the circular dependency inside `src/codegen/`.
- Renamed internal `AdapterState::new` to `AdapterState::from_parts` to resolve ambiguous call-graph resolution across adapters.
- Decoupled `src/argv.rs` helper functions (`validate_known_parameters`, `append_flag_arguments`, `append_positional_arguments`) from `ToolDescriptor` to remove the `argv`/`model` dependency tangle.
- Decomposed `render_rmcp_module`, `render_rust_mcp_sdk_module`, `usage_flag_to_parameter`, `kdl_flag_to_parameter`, `arguments_to_argv`, `emit_flag_tokens`, `build_json_schema`, and oversized integration tests into focused helpers (`<= 100` lines each), and replaced the 9-parameter recursive KDL walk with a stateful `KdlWalk` helper.
- Added `Display` and `FromStr` for `TargetSdk`, `Hash` derives on `McpOptions`, `ToolNaming`, `GlobalFlagPolicy`, `ParentCommandPolicy`, `OpenWorldHintPolicy`, `ToolAnnotationsSpec`, `ParameterBinding`, `ParameterDescriptor`, `CodegenOptions`, and `CommandOutput`, plus compile-time `Send + Sync` assertions.
- Switched `RmcpUsageServer`'s `ServerHandler::list_tools` implementation to `std::future::ready` so it avoids an unnecessary `async` state machine.
- Enabled full BeautifulRust pedantic Clippy lints and strict test-unwrap enforcement in `Cargo.toml` and `clippy.toml`.

### Fixed

- Preserved leading dashes when formatting `flag.negate` in compiled `usage-rs` specs so flags declaring `negate = "--no-color"` no longer emit `"----no-color"`.
- Emitted typed JSON numbers/integers for `IntegerArray` and `NumberArray` default values in generated JSON Schemas, while preserving symbolic defaults as raw strings.
- Matched generated `to_argv()` output with runtime `arguments_to_argv` for leading-dash long flag values (`--flag=-value`), variadic flags, and delimited value flags, and avoided emitting bare flags for empty variadic arrays.
- Handled oversized `u64` count flag values cleanly as `BridgeError::InvalidValue` and created missing parent directories for `usage-mcp-bridge codegen --output`.

## [0.1.0] - 2026-12-26

### Added

- SDK-agnostic IR (`ServerCatalog`, `ToolDescriptor`, `ParameterDescriptor`, `ToolAnnotationsSpec`) built from compiled `usage-rs` `Spec` tables with inherited global flags, nested subcommands, `ValueEnum` choices, repeatable/variadic flags, count flags, and positional arguments.
- Effect-to-annotation mapping translating `usage-rs` / `.usage.kdl` `effect` (`read` / `write` / `destructive`) to MCP `readOnlyHint`, `destructiveHint`, `idempotentHint`, and configurable `openWorldHint`.
- Deterministic `arguments_to_argv` translator validating unknown parameters, required fields, JSON types, count limits, strict choices, and `--` separators for round-tripping straight into `MyCli::parse_from`.
- Dual-SDK Rust source code generators (`TargetSdk::Rmcp` for `rmcp` `3.14+` `#[tool_router]` / `#[tool]` and `TargetSdk::RustMcpSdk` for `rust-mcp-sdk` `2.3+` `#[mcp_tool]` / `tool_box!`).
- Optional `kdl` feature (`usage-lib` `7.7`) to load `.usage.kdl` specs from strings or files.
- Optional `rmcp` feature with `rmcp_tools_from_spec` and live `RmcpUsageServer` (`rmcp::handler::server::ServerHandler`) backed by injectable `CommandRunner` / `ProcessRunner`.
- Optional `rust-mcp-sdk` feature with `rust_mcp_tools_from_spec` and live `RustMcpUsageServer` (`rust_mcp_sdk::mcp_server::ServerHandler`) backed by the same `CommandRunner` / `ProcessRunner`.
- Optional `cli` feature providing the `usage-mcp-bridge` binary (`schema` and `codegen` subcommands).
