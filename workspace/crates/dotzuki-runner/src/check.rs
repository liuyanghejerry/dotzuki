//! VFS-backed project integrity checker (`dotzuki check` / `dotzuki mcp` / WASM).
//!
//! Compiles every DSL file in a zero-Rust game project in memory, validates
//! battle rules, data-table records & schemas, foreign keys, map warps /
//! collision / encounters / sprites, audio tracks, and `.scene` AST
//! cross-references against any [`ProjectFiles`] backend (`DiskFiles` on
//! native CLI/MCP, `MemoryFiles` in WASM/editor memory).

// Fragment manifest included into the `check` module scope.
include!("check/core.rs");
include!("check/tables.rs");
include!("check/maps.rs");
include!("check/scenes.rs");
include!("check/tests.rs");
