//! `dotzuki mcp` — Model Context Protocol (MCP) JSON-RPC 2.0 server over stdio.
//!
//! Gives external AI coding agents (Claude Code, Cursor, Antigravity) full
//! closed-loop authoring & verification access to any zero-Rust Dotzuki game
//! project:
//! - `project_overview` / `check_project`
//! - `list_records` / `read_record` / `write_record` (with schema validation)
//! - `list_scenes` / `read_scene` / `write_scene` (with instant DSL compile check)
//! - `read_rules` / `write_rules` (with instant `dotzuki-rules` RON validation)
//! - `inspect_map` / `write_map_objects` (ASCII collision+entity visualization + safe sidecar write)
//! - `simulate_battle` (Monte Carlo battle balance oracle)
//! - `headless_playtest` (scripted headless playtest + base64 PNG screen visual!)
//!
//! Supports both standard newline-delimited JSON-RPC 2.0 (MCP stdio 2024-11-05 /
//! 2025-03-26) and `Content-Length` framed JSON-RPC 2.0 automatically.

// Fragment manifest included into the `mcp` module scope.
include!("mcp/protocol.rs");
include!("mcp/dispatch.rs");
include!("mcp/inspect.rs");
include!("mcp/tests.rs");
