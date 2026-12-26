# Changelog

All notable changes to `usage-mcp-bridge` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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
