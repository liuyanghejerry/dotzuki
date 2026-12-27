use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use serde_json;

use crate::ast;
use crate::codegen::js_storyline;
use crate::codegen::js_variables;
use crate::codegen::json_atlas;
use crate::codegen::json_theme;
use crate::codegen::json_ui;
use crate::lexer;
use crate::parser;
use crate::sourcemap;

// ── Routing table entry ────────────────────────────────────────────────────

/// A single routing entry mapping (map, npc/onEnter) → storyline function.
/// This is the dispatch table the engine uses to decide which storyline
/// to activate when a player interacts with an NPC or enters a map.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RouteEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    pub map: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npc: Option<String>,
    #[serde(rename = "onEnter", skip_serializing_if = "is_false", default)]
    pub on_enter: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coords: Vec<(u16, u16)>,
    pub storyline: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

// ── Compile output variants ────────────────────────────────────────────────

#[derive(Debug)]
pub enum CompileOutput {
    Scene {
        name: String,
        js: String,
        /// Routing entries extracted from storylines with @trigger declarations
        routes: Vec<RouteEntry>,
        /// `(importing_scene, storyline, declaring_scene)` provenance triples for
        /// `@import`-inherited storylines whose triggers were stripped on copy.
        imported_storylines: Vec<(String, String, String)>,
        source_path: String,
    },
    UILayout {
        name: String,
        json: String,
        source_path: String,
    },
    Theme {
        name: String,
        json: String,
        source_path: String,
    },
    Style {
        name: String,
        json: String,
        source_path: String,
    },
    /// A declarations-only `.gui` prelude (e.g. `components.gui`): no
    /// artifact is emitted — the declarations are collected by
    /// [`compile_dirs`] and pre-registered when compiling screen files.
    ComponentDecls,
}

// Fragments included flat into the `compiler` module scope (also mirrored in `build.rs`).
include!("discover.rs");
include!("pipeline_compile.rs");
include!("pipeline_resolve.rs");
include!("codegen_emit.rs");
include!("disk.rs");
include!("tests.rs");
