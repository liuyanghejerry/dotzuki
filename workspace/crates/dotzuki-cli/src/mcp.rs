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

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use dotzuki_engine_dsl::compiler::{compile_files_with_scene_asts, discover_dsl_files};
use dotzuki_runner::manifest::{Manifest, DEFAULT_RULES_FILE};
use dotzuki_runner::map::{LEGACY_SIDECAR, OBJECTS_SIDECAR};
use dotzuki_runner::save::SaveVar;
use dotzuki_runner::sim::{
    min_playtest_step_frames, parse_playtest_steps, run_playtest_with_frame, simulate_battle,
    BattleSimOptions, PlaytestOptions, PlaytestStep, DEFAULT_SIM_SEED,
};
use dotzuki_runner::LoadedProject;
use serde_json::{json, Value};

use crate::check;

const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

/// Framing style detected from the incoming stdio message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    Newline,
    ContentLength,
}

/// Run the stdio MCP server loop until EOF.
pub fn run(default_project: Option<PathBuf>) -> Result<()> {
    let base_dir = match default_project {
        Some(p) => p,
        None => std::env::current_dir().context("failed to read current directory")?,
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    serve_stream(&mut reader, &mut writer, &base_dir)
}

/// Testable stream loop driving JSON-RPC over any `BufRead` + `Write`.
pub fn serve_stream<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    default_project: &Path,
) -> Result<()> {
    while let Some((framing, payload)) = read_framed_message(reader)? {
        let parsed: Value = match serde_json::from_str(&payload) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32700,
                        "message": format!("Parse error: {e}")
                    }
                });
                write_framed_message(writer, framing, &err_resp)?;
                continue;
            }
        };

        if let Some(batch) = parsed.as_array() {
            let mut responses = Vec::new();
            for item in batch {
                if let Some(resp) = handle_rpc_request(item, default_project) {
                    responses.push(resp);
                }
            }
            if !responses.is_empty() {
                write_framed_message(writer, framing, &Value::Array(responses))?;
            }
        } else if let Some(resp) = handle_rpc_request(&parsed, default_project) {
            write_framed_message(writer, framing, &resp)?;
        }
    }
    Ok(())
}

fn read_framed_message<R: BufRead>(reader: &mut R) -> Result<Option<(Framing, String)>> {
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Auto-detect LSP-style Content-Length framing vs newline-delimited JSON.
        if let Some(rest) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            let len: usize = rest
                .trim()
                .parse()
                .context("invalid Content-Length header")?;
            // Consume remaining headers up to the blank line.
            loop {
                let mut hdr = String::new();
                let hn = reader.read_line(&mut hdr)?;
                if hn == 0 || hdr.trim().is_empty() {
                    break;
                }
            }
            let mut buf = vec![0u8; len];
            reader.read_exact(&mut buf)?;
            let body = String::from_utf8(buf).context("MCP message is not valid UTF-8")?;
            return Ok(Some((Framing::ContentLength, body)));
        }
        return Ok(Some((Framing::Newline, trimmed.to_string())));
    }
}

fn write_framed_message<W: Write>(writer: &mut W, framing: Framing, msg: &Value) -> Result<()> {
    let serialized = serde_json::to_string(msg)?;
    match framing {
        Framing::Newline => {
            writeln!(writer, "{serialized}")?;
        }
        Framing::ContentLength => {
            write!(
                writer,
                "Content-Length: {}\r\n\r\n{}",
                serialized.len(),
                serialized
            )?;
        }
    }
    writer.flush()?;
    Ok(())
}

/// Handle one JSON-RPC 2.0 request/notification. Notifications (no `id`) return `None`.
pub fn handle_rpc_request(req: &Value, default_project: &Path) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications produce no response.
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap_or(Value::Null);

    let result = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            let version = match requested {
                "2025-06-18" | "2025-03-26" | "2024-11-05" => requested,
                _ => DEFAULT_PROTOCOL_VERSION,
            };
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": "dotzuki-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }))
        }
        "ping" => Ok(json!({})),
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if name.is_empty() {
                Err((-32602, "tools/call requires a tool 'name'".to_string()))
            } else {
                Ok(dispatch_tool(name, &args, default_project))
            }
        }
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": res
        }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": code,
                "message": message
            }
        }),
    })
}

fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "project_overview",
            "description": "Inspect a Dotzuki zero-Rust JRPG project: manifest config, declared data tables and record counts, maps, scenes/storylines, and battle rules summary.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string", "description": "Optional path to project root (defaults to the server's --project dir)." }
                }
            }
        }),
        json!({
            "name": "check_project",
            "description": "Run `dotzuki check` deep validation: DSL compilation, rules.ron validation, JSON record schemas, foreign keys, map warps/collision/sprites/encounter zones, and .scene call cross-references.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "strict": { "type": "boolean", "description": "Promote advisory warnings (such as missing optional audio tracks) to blocking errors." }
                }
            }
        }),
        json!({
            "name": "list_records",
            "description": "List all JSON records in a declared data table.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "table": { "type": "string", "description": "Data table id from .dotzuki-editor.json (e.g. 'heroes', 'monsters', 'spells', 'items', 'encounters')." }
                },
                "required": ["table"]
            }
        }),
        json!({
            "name": "read_record",
            "description": "Read a single JSON record from a declared data table by record id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "table": { "type": "string" },
                    "id": { "type": "string" }
                },
                "required": ["table", "id"]
            }
        }),
        json!({
            "name": "write_record",
            "description": "Create or update a JSON record in a declared data table, validating required fields and primitive field types against the manifest schema.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "table": { "type": "string" },
                    "id": { "type": "string", "description": "Record id (written to <dataRoot>/<table.dir>/<id>.json)." },
                    "record": { "type": "object", "description": "Complete record JSON object." }
                },
                "required": ["table", "id", "record"]
            }
        }),
        json!({
            "name": "list_scenes",
            "description": "List all `.scene` DSL files across the project's DSL directories, including scene names and `@storyline` / `@trigger` routes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "read_scene",
            "description": "Read a `.scene` file by project-relative path (e.g. 'data/maps/StartTown/script.scene' or 'assets/scenes/main.scene') or map/scene stem.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "write_scene",
            "description": "Compile-check a `.scene` DSL buffer with `dotzuki-engine-dsl` and write it to disk when valid (refuses invalid DSL syntax with exact line/column diagnostics).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "path": { "type": "string", "description": "Project-relative `.scene` path (must reside under one of the manifest's DSL directories)." },
                    "content": { "type": "string", "description": "Complete `.scene` source code." }
                },
                "required": ["path", "content"]
            }
        }),
        json!({
            "name": "read_rules",
            "description": "Read the project's declarative battle rules (`rules.ron`), including parsed types, stats, resources, type_chart, and effect summaries.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "write_rules",
            "description": "Validate a `rules.ron` battle ruleset against `dotzuki-rules` closed vocabulary and write it to disk when valid.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "content": { "type": "string", "description": "Complete `Ruleset(...)` RON text." }
                },
                "required": ["content"]
            }
        }),
        json!({
            "name": "inspect_map",
            "description": "Inspect a map's dimensions, layers, ASCII collision & entity grid visualization ('#'=solid, '.'=walkable, 'N'=NPC, 'W'=warp, 'S'=sign, 'E'=encounter zone), warps, NPCs, signs, and encounter zones.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "map": { "type": "string", "description": "Map directory name under mapsDir." }
                },
                "required": ["map"]
            }
        }),
        json!({
            "name": "write_map_objects",
            "description": "Validate and safely write a map's `objects.json` sidecar (npcs, warps, signs, encounters).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "map": { "type": "string" },
                    "objects": { "type": "object", "description": "Complete objects.json object ({ npcs, warps, signs, encounters })." }
                },
                "required": ["map", "objects"]
            }
        }),
        json!({
            "name": "simulate_battle",
            "description": "Run the deterministic Monte Carlo battle balance simulator (`dotzuki_runner::sim::simulate_battle`) and return win/wipe/timeout rates, TTK percentiles, skill usage, balance warnings, and RON hook trace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "encounter": { "type": "string", "description": "Encounter id or enemy id." },
                    "runs": { "type": "integer", "default": 200, "minimum": 1, "maximum": MAX_MCP_SIM_RUNS },
                    "max_turns": { "type": "integer", "default": 100, "minimum": 1, "maximum": MAX_MCP_SIM_TURNS },
                    "seed": { "type": ["string", "integer"], "description": "Optional 64-bit PRNG seed (decimal string or integer)." },
                    "party_level": { "type": "integer", "minimum": 1, "maximum": 255, "description": "Optional uniform level override (1-255)." },
                    "party_override": { "type": "array", "items": { "type": "string" } },
                    "skill_rotation": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["encounter"]
            }
        }),
        json!({
            "name": "headless_playtest",
            "description": "Boot `RunnerGame` headlessly, drive scripted input steps (e.g. 'auto_advance:120, move:Right:3, press:A'), and return both the structured PlaytestReport JSON (map, player x/y, flags, vars, party, bag, pixel stats) AND a base64 PNG image of the rendered game screen.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_dir": { "type": "string" },
                    "steps": { "type": "string", "description": "Comma-separated step DSL: frames:N, press:BTN, hold:BTN:N, move:DIR:TILES, auto_advance:N." },
                    "frames": { "type": "integer", "default": 180, "minimum": 1, "maximum": MAX_MCP_PLAYTEST_FRAMES, "description": "Fallback auto-advance frame count when `steps` is omitted (1..=36000)." },
                    "map": { "type": "string", "description": "Optional starting map override." },
                    "player_x": { "type": "integer", "minimum": -4096, "maximum": 4096 },
                    "player_y": { "type": "integer", "minimum": -4096, "maximum": 4096 },
                    "flags": { "type": "object", "description": "Optional initial boolean flags ({ \"FLAG\": true })." },
                    "vars": { "type": "object", "description": "Optional initial variables ({ \"score\": 10 })." },
                    "seed": { "type": ["string", "integer"], "description": "Optional 64-bit PRNG seed (decimal string or integer)." },
                    "screenshot": { "type": "string", "description": "Optional project-relative or absolute path to also save the final PNG on disk." }
                }
            }
        }),
    ]
}

const MAX_MCP_SIM_RUNS: u32 = 10_000;
const MAX_MCP_SIM_TURNS: u32 = 2_000;
const MAX_MCP_SIM_TURN_BUDGET: u64 = 2_000_000;
const MAX_MCP_PLAYTEST_FRAMES: u32 = 36_000;

fn parse_bounded_u32_arg(
    args: &Value,
    key: &str,
    min: u32,
    max: u32,
    default: u32,
) -> anyhow::Result<u32> {
    let Some(v) = args.get(key).filter(|v| !v.is_null()) else {
        return Ok(default);
    };
    let Some(n) = v.as_u64() else {
        anyhow::bail!("'{key}' must be an integer in {min}..={max}");
    };
    let val = u32::try_from(n)
        .ok()
        .filter(|&x| (min..=max).contains(&x))
        .ok_or_else(|| anyhow::anyhow!("'{key}' ({n}) is out of range ({min}..={max})"))?;
    Ok(val)
}

fn parse_optional_u8_range(
    args: &Value,
    key: &str,
    min: u8,
    max: u8,
) -> anyhow::Result<Option<u8>> {
    let Some(v) = args.get(key).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let Some(n) = v.as_u64() else {
        anyhow::bail!("'{key}' must be an integer in {min}..={max}");
    };
    let val = u8::try_from(n)
        .ok()
        .filter(|&x| (min..=max).contains(&x))
        .ok_or_else(|| anyhow::anyhow!("'{key}' ({n}) is out of range ({min}..={max})"))?;
    Ok(Some(val))
}

fn parse_optional_i32_range(
    args: &Value,
    key: &str,
    min: i32,
    max: i32,
) -> anyhow::Result<Option<i32>> {
    let Some(v) = args.get(key).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let Some(n) = v.as_i64() else {
        anyhow::bail!("'{key}' must be an integer in {min}..={max}");
    };
    let val = i32::try_from(n)
        .ok()
        .filter(|&x| (min..=max).contains(&x))
        .ok_or_else(|| anyhow::anyhow!("'{key}' ({n}) is out of range ({min}..={max})"))?;
    Ok(Some(val))
}

fn validate_playtest_step_budget(steps: &[PlaytestStep]) -> anyhow::Result<()> {
    let min_frames = min_playtest_step_frames(steps);
    if min_frames > u64::from(MAX_MCP_PLAYTEST_FRAMES) {
        anyhow::bail!(
            "playtest step workload (at least {min_frames} frames) exceeds MCP limit ({MAX_MCP_PLAYTEST_FRAMES} frames)"
        );
    }
    Ok(())
}

fn parse_u64_seed_json(val: &Value) -> anyhow::Result<u64> {
    if let Some(n) = val.as_u64() {
        return Ok(n);
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        let parsed = if let Some(hex) = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
        {
            u64::from_str_radix(hex, 16)
        } else {
            trimmed.parse::<u64>()
        };
        return parsed.map_err(|e| anyhow::anyhow!("invalid 64-bit seed '{s}': {e}"));
    }
    anyhow::bail!("seed must be a non-negative 64-bit integer or decimal string")
}

fn text_ok(val: Value) -> Value {
    let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
    json!({
        "content": [
            { "type": "text", "text": pretty }
        ],
        "isError": false
    })
}

fn tool_err(msg: impl Into<String>) -> Value {
    json!({
        "content": [
            { "type": "text", "text": format!("Error: {}", msg.into()) }
        ],
        "isError": true
    })
}

fn resolve_project_root(args: &Value, default_project: &Path) -> Result<(PathBuf, Manifest)> {
    let root = match args.get("project_dir").and_then(Value::as_str) {
        Some(s) if !s.trim().is_empty() => {
            let p = PathBuf::from(s.trim());
            if p.is_absolute() {
                p
            } else {
                default_project.join(p)
            }
        }
        _ => default_project.to_path_buf(),
    };
    let manifest_path = root.join(".dotzuki-editor.json");
    if !manifest_path.is_file() {
        bail!(
            "No .dotzuki-editor.json found in {} — pass a valid `project_dir` or start `dotzuki mcp --project <dir>`",
            root.display()
        );
    }
    let text = fs::read_to_string(&manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let manifest: Manifest = serde_json::from_str(&text)
        .with_context(|| format!("failed to parse {}", manifest_path.display()))?;
    let canon_root = fs::canonicalize(&root)
        .with_context(|| format!("failed to canonicalize project root {}", root.display()))?;
    Ok((canon_root, manifest))
}

fn safe_id(id: &str, label: &str) -> Result<String> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed == "."
        || trimmed == ".."
    {
        bail!("invalid {label} '{id}'");
    }
    Ok(trimmed.to_string())
}

fn resolve_data_dir(root: &Path, manifest: &Manifest, sub: &str) -> Result<PathBuf> {
    let dr = manifest
        .data_root
        .strip_prefix("./")
        .unwrap_or(&manifest.data_root);
    let sc = sub.strip_prefix("./").unwrap_or(sub);
    let raw = if dr.is_empty() || dr == "." {
        root.join(sc)
    } else {
        root.join(dr).join(sc)
    };
    ensure_within_base(root, &raw, "data directory")
}

fn maps_dir_for(root: &Path, manifest: &Manifest) -> Result<PathBuf> {
    let rel = manifest
        .activities
        .iter()
        .find(|a| a.kind == "map")
        .and_then(|a| a.config.get("mapsDir"))
        .and_then(Value::as_str)
        .unwrap_or(dotzuki_runner::project::DEFAULT_MAPS_DIR);
    resolve_data_dir(root, manifest, rel)
}

fn rules_path_for(root: &Path, manifest: &Manifest) -> Result<PathBuf> {
    let rel = manifest
        .battle
        .as_ref()
        .and_then(|b| b.rules.as_deref())
        .unwrap_or(DEFAULT_RULES_FILE);
    let raw = root.join(rel.strip_prefix("./").unwrap_or(rel));
    ensure_within_base(root, &raw, "battle.rules path")
}

fn dispatch_tool(name: &str, args: &Value, default_project: &Path) -> Value {
    match dispatch_tool_inner(name, args, default_project) {
        Ok(res) => res,
        Err(e) => tool_err(format!("{e:#}")),
    }
}

fn dispatch_tool_inner(name: &str, args: &Value, default_project: &Path) -> Result<Value> {
    let (root, manifest) = resolve_project_root(args, default_project)?;

    match name {
        "project_overview" => {
            let schemas = check::extract_rich_tables(&manifest);
            let tables: Vec<Value> = schemas
                .iter()
                .map(|t| {
                    let count = resolve_data_dir(&root, &manifest, &t.dir)
                        .ok()
                        .and_then(|dir| fs::read_dir(dir).ok())
                        .map(|it| {
                            it.flatten()
                                .filter(|e| {
                                    e.path().extension().and_then(|x| x.to_str()) == Some("json")
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    let fields: Vec<Value> = t
                        .fields
                        .iter()
                        .map(|f| {
                            json!({
                                "key": f.key,
                                "type": f.field_type,
                                "required": f.required
                            })
                        })
                        .collect();
                    json!({
                        "id": t.id,
                        "dir": t.dir,
                        "record_count": count,
                        "fields": fields
                    })
                })
                .collect();

            let mut maps = Vec::new();
            if let Ok(maps_dir) = maps_dir_for(&root, &manifest) {
                if let Ok(entries) = fs::read_dir(&maps_dir) {
                    let mut dirs: Vec<PathBuf> = entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_dir() && ensure_within_base(&root, p, "map").is_ok())
                        .collect();
                    dirs.sort();
                    for d in dirs {
                        let id = d
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let tmx_path = d.join("map.tmx.json");
                        let (w, h) = fs::read_to_string(&tmx_path)
                            .ok()
                            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                            .map(|v| {
                                (
                                    v.get("width").and_then(Value::as_i64).unwrap_or(0),
                                    v.get("height").and_then(Value::as_i64).unwrap_or(0),
                                )
                            })
                            .unwrap_or((0, 0));
                        maps.push(json!({
                            "id": id,
                            "has_tmx": tmx_path.is_file(),
                            "width": w,
                            "height": h,
                            "has_objects": d.join(OBJECTS_SIDECAR).is_file() || d.join(LEGACY_SIDECAR).is_file(),
                            "has_script": d.join("script.scene").is_file(),
                        }));
                    }
                }
            }

            let scenes = collect_project_scenes(&root, &manifest);
            let rules_summary = match rules_path_for(&root, &manifest) {
                Ok(rules_path) if rules_path.is_file() => {
                    match fs::read_to_string(&rules_path)
                        .ok()
                        .and_then(|t| dotzuki_rules::Ruleset::from_ron(&t).ok())
                    {
                        Some(rs) => json!({
                            "exists": true,
                            "path": rules_path.strip_prefix(&root).unwrap_or(&rules_path).display().to_string(),
                            "types": rs.types,
                            "stats": rs.stats,
                            "resources": rs.resources,
                            "type_chart_edges": rs.type_chart.len(),
                            "effect_ids": rs.effects.iter().map(|e| &e.id).collect::<Vec<_>>(),
                        }),
                        None => json!({
                            "exists": true,
                            "path": rules_path.strip_prefix(&root).unwrap_or(&rules_path).display().to_string(),
                            "parse_error": true
                        }),
                    }
                }
                _ => json!({ "exists": false }),
            };

            Ok(text_ok(json!({
                "name": manifest.name,
                "project_root": root.display().to_string(),
                "data_root": manifest.data_root,
                "gfx_root": manifest.gfx_root,
                "activities": manifest.activities.iter().map(|a| json!({ "id": a.id, "type": a.kind, "enabled": a.enabled })).collect::<Vec<_>>(),
                "game": manifest.game,
                "battle": manifest.battle,
                "shop": manifest.shop,
                "tables": tables,
                "maps": maps,
                "scenes": scenes,
                "rules": rules_summary,
            })))
        }

        "check_project" => {
            let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
            let diags = check::diagnose_with_options(&root, strict)?;
            Ok(text_ok(serde_json::to_value(diags.to_json_summary())?))
        }

        "list_records" => {
            let table_id = args
                .get("table")
                .and_then(Value::as_str)
                .context("'table' is required")?;
            let schemas = check::extract_rich_tables(&manifest);
            let schema = schemas
                .iter()
                .find(|t| t.id == table_id)
                .with_context(|| format!("unknown data table '{table_id}'"))?;
            let dir = resolve_data_dir(&root, &manifest, &schema.dir)?;
            let mut records = Vec::new();
            if dir.is_dir() {
                let mut files: Vec<PathBuf> = fs::read_dir(&dir)?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.extension().and_then(|x| x.to_str()) == Some("json")
                            && ensure_within_base(&dir, p, "record file").is_ok()
                    })
                    .collect();
                files.sort();
                for f in files {
                    let id = f
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let val: Value = serde_json::from_str(&fs::read_to_string(&f)?)
                        .unwrap_or_else(|e| json!({ "_parse_error": e.to_string() }));
                    records.push(json!({ "id": id, "record": val }));
                }
            }
            Ok(text_ok(json!({
                "table": table_id,
                "count": records.len(),
                "records": records
            })))
        }

        "read_record" => {
            let table_id = args
                .get("table")
                .and_then(Value::as_str)
                .context("'table' is required")?;
            let id = safe_id(
                args.get("id")
                    .and_then(Value::as_str)
                    .context("'id' is required")?,
                "record id",
            )?;
            let schemas = check::extract_rich_tables(&manifest);
            let schema = schemas
                .iter()
                .find(|t| t.id == table_id)
                .with_context(|| format!("unknown data table '{table_id}'"))?;
            let dir = resolve_data_dir(&root, &manifest, &schema.dir)?;
            let file = ensure_within_base(&dir, &dir.join(format!("{id}.json")), "record file")?;
            if !file.is_file() {
                bail!(
                    "record '{id}' not found in table '{table_id}' ({})",
                    file.display()
                );
            }
            let val: Value = serde_json::from_str(&fs::read_to_string(&file)?)?;
            Ok(text_ok(val))
        }

        "write_record" => {
            let table_id = args
                .get("table")
                .and_then(Value::as_str)
                .context("'table' is required")?;
            let id = safe_id(
                args.get("id")
                    .and_then(Value::as_str)
                    .context("'id' is required")?,
                "record id",
            )?;
            let mut record = args
                .get("record")
                .cloned()
                .context("'record' object is required")?;
            let Some(obj) = record.as_object_mut() else {
                bail!("'record' must be a JSON object");
            };
            let schemas = check::extract_rich_tables(&manifest);
            let schema = schemas
                .iter()
                .find(|t| t.id == table_id)
                .with_context(|| format!("unknown data table '{table_id}'"))?;

            let value_id_str = |v: &Value| -> Option<String> {
                match v {
                    Value::String(s) => {
                        let trimmed = s.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    }
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                }
            };
            let id_field_type = schema
                .fields
                .iter()
                .find(|f| f.key == schema.id_field)
                .and_then(|f| f.field_type.as_deref());
            let id_field_is_integer =
                id_field_type.is_some_and(|ft| matches!(ft, "int" | "integer"));
            let id_field_is_numeric = id_field_is_integer
                || id_field_type.is_some_and(|ft| matches!(ft, "number" | "float"));

            match obj.get(&schema.id_field) {
                None => {
                    let inserted = if id_field_is_integer {
                        let parsed = id.parse::<i64>().with_context(|| {
                            format!(
                                "record id '{}' must be a valid integer for id field '{}'",
                                id, schema.id_field
                            )
                        })?;
                        Value::Number(parsed.into())
                    } else if id_field_is_numeric {
                        if let Ok(parsed_i) = id.parse::<i64>() {
                            Value::Number(parsed_i.into())
                        } else {
                            let parsed_f = id
                                .parse::<f64>()
                                .ok()
                                .filter(|f| f.is_finite())
                                .and_then(serde_json::Number::from_f64)
                                .with_context(|| {
                                    format!(
                                        "record id '{}' must be a valid finite number for id field '{}'",
                                        id, schema.id_field
                                    )
                                })?;
                            Value::Number(parsed_f)
                        }
                    } else {
                        Value::String(id.clone())
                    };
                    let Some(inserted_str) = value_id_str(&inserted) else {
                        bail!("record '{}' field could not be serialized", schema.id_field);
                    };
                    if inserted_str != id {
                        bail!(
                            "numeric record id '{}' must use canonical form '{}' (matching '{inserted_str}.json')",
                            id,
                            inserted_str
                        );
                    }
                    obj.insert(schema.id_field.clone(), inserted);
                }
                Some(Value::Null) => {
                    bail!("record is missing required id field '{}'", schema.id_field);
                }
                Some(existing_val) => {
                    let Some(rec_id_str) = value_id_str(existing_val) else {
                        bail!(
                            "record '{}' field must be a non-empty string or number",
                            schema.id_field
                        );
                    };
                    if rec_id_str != id {
                        bail!(
                            "record '{}' field ('{}') does not match target record id '{}' (written to '{id}.json')",
                            schema.id_field,
                            rec_id_str,
                            id
                        );
                    }
                }
            }
            let canonical_id_val = obj.get(&schema.id_field).cloned().unwrap_or(Value::Null);
            let canonical_id = value_id_str(&canonical_id_val).unwrap_or_else(|| id.clone());
            let canonical_num = id_field_is_numeric
                .then(|| canonical_id_val.as_f64())
                .flatten();

            let mut errs = Vec::new();
            let mut warns = Vec::new();
            check::validate_record_value(schema, &id, &record, &mut errs, &mut warns);
            if !errs.is_empty() {
                bail!("record validation failed:\n  {}", errs.join("\n  "));
            }

            let dir = resolve_data_dir(&root, &manifest, &schema.dir)?;
            let target_file_name = format!("{id}.json");
            let file = ensure_within_base(&dir, &dir.join(&target_file_name), "record file")?;
            if dir.is_dir() {
                for entry in fs::read_dir(&dir)?.flatten() {
                    let sib_path = entry.path();
                    if sib_path.extension().and_then(|e| e.to_str()) != Some("json") {
                        continue;
                    }
                    let Some(sib_name) = sib_path.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if sib_name.starts_with('.') || sib_name == target_file_name {
                        continue;
                    }
                    if ensure_within_base(&dir, &sib_path, "record file").is_err() {
                        continue;
                    }
                    if let Ok(sib_text) = fs::read_to_string(&sib_path) {
                        if let Ok(sib_json) = serde_json::from_str::<Value>(&sib_text) {
                            if let Some(sib_val) = sib_json.get(&schema.id_field) {
                                let same_str = value_id_str(sib_val)
                                    .is_some_and(|sib_id| sib_id == canonical_id);
                                let same_num = canonical_num
                                    .zip(sib_val.as_f64())
                                    .is_some_and(|(a, b)| a == b);
                                if same_str || same_num {
                                    bail!(
                                        "id '{}' is already used by '{}' in table '{}' — record ids must be unique within the table",
                                        canonical_id,
                                        sib_name,
                                        table_id
                                    );
                                }
                            }
                        }
                    }
                }
            }
            fs::create_dir_all(&dir)?;
            fs::write(&file, serde_json::to_string_pretty(&record)? + "\n")?;
            Ok(text_ok(json!({
                "ok": true,
                "table": table_id,
                "id": id,
                "path": file.strip_prefix(&root).unwrap_or(&file).display().to_string(),
                "warnings": warns
            })))
        }

        "list_scenes" => {
            let scenes = collect_project_scenes(&root, &manifest);
            Ok(text_ok(json!({
                "count": scenes.len(),
                "scenes": scenes
            })))
        }

        "read_scene" => {
            let wanted = args
                .get("path")
                .and_then(Value::as_str)
                .context("'path' is required")?;
            let file = resolve_existing_scene_path(&root, &manifest, wanted)?;
            let content = fs::read_to_string(&file)?;
            Ok(text_ok(json!({
                "path": file.strip_prefix(&root).unwrap_or(&file).display().to_string(),
                "content": content
            })))
        }

        "write_scene" => {
            let rel = args
                .get("path")
                .and_then(Value::as_str)
                .context("'path' is required")?;
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .context("'content' is required")?;
            let target = resolve_writable_scene_path(&root, &manifest, rel)?;
            let rel_label = target
                .strip_prefix(&root)
                .unwrap_or(&target)
                .display()
                .to_string();

            let diags = check::check_scene_in_project(&root, &manifest, &target, content);
            if !diags.is_empty() {
                bail!(
                    ".scene compile check failed ({} error(s)):\n  {}",
                    diags.len(),
                    diags.join("\n  ")
                );
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&target, content)?;
            Ok(text_ok(json!({
                "ok": true,
                "path": rel_label,
                "compiled": true
            })))
        }

        "read_rules" => {
            let path = rules_path_for(&root, &manifest)?;
            let rel = path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .display()
                .to_string();
            if !path.is_file() {
                return Ok(text_ok(json!({
                    "exists": false,
                    "path": rel,
                    "content": null
                })));
            }
            let content = fs::read_to_string(&path)?;
            let validation_errors = dotzuki_runner::validate_ruleset(&content);
            let parsed_summary = dotzuki_rules::Ruleset::from_ron(&content).ok().map(|rs| {
                json!({
                    "stats": rs.stats,
                    "types": rs.types,
                    "resources": rs.resources,
                    "type_chart": rs.type_chart.iter().map(|e| json!({
                        "atk": e.atk,
                        "def": e.def,
                        "mult": [e.mult.num, e.mult.den]
                    })).collect::<Vec<_>>(),
                    "effects": rs.effects.iter().map(|e| json!({
                        "id": e.id,
                        "kind": format!("{:?}", e.kind),
                        "power": e.power,
                        "type": e.mtype,
                        "accuracy": e.accuracy,
                        "hooks": e.hooks.len()
                    })).collect::<Vec<_>>()
                })
            });
            Ok(text_ok(json!({
                "exists": true,
                "path": rel,
                "valid": validation_errors.is_empty(),
                "diagnostics": validation_errors,
                "summary": parsed_summary,
                "content": content
            })))
        }

        "write_rules" => {
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .context("'content' is required")?;
            let diags = dotzuki_runner::validate_ruleset(content);
            if !diags.is_empty() {
                bail!(
                    "rules.ron validation failed ({} error(s)):\n  {}",
                    diags.len(),
                    diags.join("\n  ")
                );
            }
            let path = rules_path_for(&root, &manifest)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, content)?;
            Ok(text_ok(json!({
                "ok": true,
                "path": path.strip_prefix(&root).unwrap_or(&path).display().to_string(),
                "valid": true
            })))
        }

        "inspect_map" => {
            let map_id = safe_id(
                args.get("map")
                    .and_then(Value::as_str)
                    .context("'map' is required")?,
                "map name",
            )?;
            let maps_dir = maps_dir_for(&root, &manifest)?;
            let map_dir = ensure_within_base(&maps_dir, &maps_dir.join(&map_id), "map directory")?;
            if !map_dir.is_dir() {
                bail!("map '{}' does not exist at {}", map_id, map_dir.display());
            }
            let report = build_map_inspection(&map_id, &map_dir)?;
            Ok(text_ok(report))
        }

        "write_map_objects" => {
            let map_id = safe_id(
                args.get("map")
                    .and_then(Value::as_str)
                    .context("'map' is required")?,
                "map name",
            )?;
            let objects_val = args
                .get("objects")
                .cloned()
                .context("'objects' JSON object is required")?;
            if !objects_val.is_object() {
                bail!("'objects' must be a JSON object");
            }
            // Validate deserialization against the runner's `MapObjects` schema.
            let parsed: dotzuki_runner::MapObjects = serde_json::from_value(objects_val.clone())
                .context("invalid objects.json structure")?;

            let maps_dir = maps_dir_for(&root, &manifest)?;
            let map_dir = ensure_within_base(&maps_dir, &maps_dir.join(&map_id), "map directory")?;
            if !map_dir.is_dir() {
                bail!("map '{}' does not exist at {}", map_id, map_dir.display());
            }

            // Bounds-check against `map.tmx.json` if present (enforcing physical
            // containment within `map_dir` so symlinked TMX files cannot escape).
            let mut warnings = Vec::new();
            let raw_tmx_path = map_dir.join("map.tmx.json");
            if fs::symlink_metadata(&raw_tmx_path).is_ok() {
                let tmx_path = ensure_within_base(&map_dir, &raw_tmx_path, "map.tmx.json")?;
                if tmx_path.is_file() {
                    if let Ok(tmx) = serde_json::from_str::<Value>(&fs::read_to_string(&tmx_path)?)
                    {
                        let w = tmx.get("width").and_then(Value::as_i64).unwrap_or(0) as i32;
                        let h = tmx.get("height").and_then(Value::as_i64).unwrap_or(0) as i32;
                        if w > 0 && h > 0 {
                            for npc in &parsed.npcs {
                                if npc.x < 0 || npc.y < 0 || npc.x >= w || npc.y >= h {
                                    warnings.push(format!(
                                        "NPC #{} at ({}, {}) is outside map bounds {}x{}",
                                        npc.id, npc.x, npc.y, w, h
                                    ));
                                }
                            }
                            for warp in &parsed.warps {
                                if warp.x < 0 || warp.y < 0 || warp.x >= w || warp.y >= h {
                                    warnings.push(format!(
                                        "warp at ({}, {}) is outside map bounds {}x{}",
                                        warp.x, warp.y, w, h
                                    ));
                                }
                            }
                        }
                    }
                }
            }

            let out_path =
                ensure_within_base(&map_dir, &map_dir.join(OBJECTS_SIDECAR), "objects.json")?;
            fs::write(
                &out_path,
                serde_json::to_string_pretty(&objects_val)? + "\n",
            )?;
            Ok(text_ok(json!({
                "ok": true,
                "map": map_id,
                "path": out_path.strip_prefix(&root).unwrap_or(&out_path).display().to_string(),
                "npcs": parsed.npcs.len(),
                "warps": parsed.warps.len(),
                "signs": parsed.signs.len(),
                "warnings": warnings
            })))
        }

        "simulate_battle" => {
            let encounter = args
                .get("encounter")
                .and_then(Value::as_str)
                .context("'encounter' is required")?
                .to_string();
            let runs = parse_bounded_u32_arg(args, "runs", 1, MAX_MCP_SIM_RUNS, 200)?;
            let max_turns = parse_bounded_u32_arg(args, "max_turns", 1, MAX_MCP_SIM_TURNS, 100)?;
            let total_turn_budget = u64::from(runs) * u64::from(max_turns);
            if total_turn_budget > MAX_MCP_SIM_TURN_BUDGET {
                bail!(
                    "requested simulation workload ({runs} runs * {max_turns} max_turns = {total_turn_budget}) exceeds MCP limit ({MAX_MCP_SIM_TURN_BUDGET})"
                );
            }
            let seed = match args.get("seed").filter(|v| !v.is_null()) {
                Some(v) => parse_u64_seed_json(v)?,
                None => DEFAULT_SIM_SEED,
            };
            let party_level = parse_optional_u8_range(args, "party_level", 1, 255)?;
            let party_override = args
                .get("party_override")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                });
            let skill_rotation = args
                .get("skill_rotation")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();

            let project = LoadedProject::load(&root)?;
            let report = simulate_battle(
                &project,
                &BattleSimOptions {
                    encounter_id: encounter,
                    runs,
                    max_turns,
                    seed,
                    party_override,
                    party_level,
                    member_levels: HashMap::new(),
                    skill_rotation,
                },
            )?;
            Ok(text_ok(serde_json::to_value(report)?))
        }

        "headless_playtest" => {
            let frames = parse_bounded_u32_arg(args, "frames", 1, MAX_MCP_PLAYTEST_FRAMES, 180)?;
            let steps = match args.get("steps").and_then(Value::as_str) {
                Some(s) if !s.trim().is_empty() => {
                    let parsed = parse_playtest_steps(s)?;
                    validate_playtest_step_budget(&parsed)?;
                    parsed
                }
                _ => vec![PlaytestStep::AutoAdvance {
                    frames,
                    cadence: 15,
                }],
            };
            let map = args
                .get("map")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let px = parse_optional_i32_range(args, "player_x", -4096, 4096)?;
            let py = parse_optional_i32_range(args, "player_y", -4096, 4096)?;
            let player_pos = match (px, py) {
                (Some(x), Some(y)) => Some((x, y)),
                (None, None) => None,
                _ => bail!("'player_x' and 'player_y' must be provided together"),
            };
            let mut initial_flags = HashMap::new();
            if let Some(obj) = args.get("flags").and_then(Value::as_object) {
                for (k, v) in obj {
                    if let Some(b) = v.as_bool() {
                        initial_flags.insert(k.clone(), b);
                    }
                }
            }
            let mut initial_vars = HashMap::new();
            if let Some(obj) = args.get("vars").and_then(Value::as_object) {
                for (k, v) in obj {
                    if let Some(n) = v.as_f64() {
                        initial_vars.insert(k.clone(), SaveVar::Number(n));
                    } else if let Some(s) = v.as_str() {
                        initial_vars.insert(k.clone(), SaveVar::Text(s.to_string()));
                    }
                }
            }
            let seed = match args.get("seed").filter(|v| !v.is_null()) {
                Some(v) => Some(parse_u64_seed_json(v)?),
                None => None,
            };
            let screenshot = match args
                .get("screenshot")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                Some(s) => {
                    let p = PathBuf::from(s);
                    let candidate = if p.is_absolute() { p } else { root.join(p) };
                    Some(ensure_within_base(&root, &candidate, "screenshot path")?)
                }
                None => None,
            };

            let project = LoadedProject::load(&root)?;
            let (report, png_bytes) = run_playtest_with_frame(
                project,
                &PlaytestOptions {
                    steps,
                    map,
                    player_pos,
                    lang: "en".to_string(),
                    initial_flags,
                    initial_vars,
                    seed,
                    screenshot,
                    step_screenshots_dir: None,
                    max_frames: Some(MAX_MCP_PLAYTEST_FRAMES),
                },
            )?;
            let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
            let pretty = serde_json::to_string_pretty(&report)?;
            Ok(json!({
                "content": [
                    {
                        "type": "text",
                        "text": pretty
                    },
                    {
                        "type": "image",
                        "data": png_b64,
                        "mimeType": "image/png"
                    }
                ],
                "isError": false
            }))
        }

        other => bail!("unknown MCP tool '{other}'"),
    }
}

// ── Scene & Map inspection helpers ──────────────────────────────────────────

fn collect_project_scenes(root: &Path, manifest: &Manifest) -> Vec<Value> {
    let mut raw_files: Vec<(String, String, String)> = Vec::new();
    let canon_root = fs::canonicalize(root).ok();
    let mut scene_entries: Vec<String> = Vec::new();
    let mut seen_rel = std::collections::HashSet::new();
    for dir in manifest.dsl_dirs(root) {
        if !dir.is_dir() || ensure_within_base(root, &dir, "DSL dir").is_err() {
            continue;
        }
        for (ext, full_str) in discover_dsl_files(&dir) {
            if ensure_within_base(root, Path::new(&full_str), "DSL file").is_err() {
                continue;
            }
            let rel =
                check::to_project_rel_posix(root, canon_root.as_deref(), Path::new(&full_str));
            if !seen_rel.insert(rel.clone()) {
                continue;
            }
            let text = fs::read_to_string(&full_str).unwrap_or_default();
            if ext == "scene" {
                scene_entries.push(rel.clone());
            }
            raw_files.push((ext, rel, text));
        }
    }

    // Compile all project DSL files together using project-relative POSIX paths so
    // cross-file `@import "..."` scenes resolve with the exact same root boundary as
    // `LoadedProject` and `dotzuki check`.
    let mut ast_queue = Vec::new();
    let rep = compile_files_with_scene_asts(&raw_files, None, |scene| {
        ast_queue.push(scene);
    });
    let mut scenes_by_source: std::collections::HashMap<
        String,
        dotzuki_engine_dsl::ast::GameScene,
    > = std::collections::HashMap::new();
    let mut sorted_scene_files: Vec<&String> = raw_files
        .iter()
        .filter(|(ext, _, _)| ext == "scene")
        .map(|(_, path, _)| path)
        .collect();
    sorted_scene_files.sort();
    // `compile_files_with_scene_asts` sorts `files` by path and invokes
    // `on_scene` once per succeeded `.scene` file (those present in `rep.scenes`).
    let succeeded_sources: std::collections::HashSet<&str> =
        rep.scenes.iter().map(|(_, _, src)| src.as_str()).collect();
    let mut ast_iter = ast_queue.into_iter();
    for path in sorted_scene_files {
        if succeeded_sources.contains(path.as_str()) {
            if let Some(scene) = ast_iter.next() {
                scenes_by_source.insert(path.clone(), scene);
            }
        }
    }

    let mut seen = BTreeMap::new();
    for rel in scene_entries {
        if seen.contains_key(&rel) {
            continue;
        }
        let info = if let Some(scene) = scenes_by_source.get(&rel) {
            let storylines: Vec<Value> = scene
                .storylines
                .iter()
                .map(|sl| {
                    let triggers: Vec<Value> = sl
                        .triggers
                        .iter()
                        .map(|t| {
                            json!({
                                "map": t.map,
                                "npc": t.npc,
                                "on_enter": t.on_enter
                            })
                        })
                        .collect();
                    json!({
                        "name": sl.name,
                        "triggers": triggers
                    })
                })
                .collect();
            json!({
                "path": rel,
                "scene_name": scene.name,
                "storylines": storylines
            })
        } else {
            let file_diags: Vec<String> = rep
                .diagnostics
                .iter()
                .filter(|d| d.contains(&rel))
                .cloned()
                .collect();
            json!({
                "path": rel,
                "parse_error": true,
                "diagnostics": if file_diags.is_empty() { rep.diagnostics.clone() } else { file_diags }
            })
        };
        seen.insert(rel, info);
    }
    seen.into_values().collect()
}

/// Resolve `path` component-by-component, following both live and dangling
/// filesystem symlinks so containment checks reflect actual OS kernel path
/// resolution even before non-existent leaf directories/files are created.
fn resolve_real_path(path: &Path) -> Result<PathBuf> {
    resolve_real_path_bounded(path, 16)
}

fn resolve_real_path_bounded(path: &Path, hops_left: usize) -> Result<PathBuf> {
    use std::path::Component;
    if hops_left == 0 {
        bail!("too many symlink hops while resolving '{}'", path.display());
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let comps: Vec<Component<'_>> = abs.components().collect();
    let mut acc = PathBuf::new();
    for (idx, comp) in comps.iter().enumerate() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                acc.pop();
            }
            Component::Prefix(_) | Component::RootDir => {
                acc.push(comp.as_os_str());
            }
            Component::Normal(seg) => {
                acc.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&acc) {
                    if meta.file_type().is_symlink() {
                        if acc.exists() {
                            acc = fs::canonicalize(&acc)?;
                        } else {
                            let link_target = fs::read_link(&acc)?;
                            let parent = acc.parent().unwrap_or_else(|| Path::new("/"));
                            let mut redirected = if link_target.is_absolute() {
                                link_target
                            } else {
                                parent.join(link_target)
                            };
                            for rest in &comps[idx + 1..] {
                                redirected.push(rest.as_os_str());
                            }
                            return resolve_real_path_bounded(&redirected, hops_left - 1);
                        }
                    } else {
                        acc = fs::canonicalize(&acc)?;
                    }
                }
            }
        }
    }
    Ok(acc)
}

fn ensure_within_base(base: &Path, candidate: &Path, label: &str) -> Result<PathBuf> {
    let real_base = resolve_real_path(base)?;
    let real_cand = resolve_real_path(candidate)?;
    if real_cand == real_base || real_cand.starts_with(&real_base) {
        Ok(real_cand)
    } else {
        bail!(
            "access denied: {label} '{}' escapes project boundary '{}'",
            candidate.display(),
            real_base.display()
        )
    }
}

fn allowed_canonical_dsl_dirs(root: &Path, manifest: &Manifest) -> Result<Vec<PathBuf>> {
    let real_root = resolve_real_path(root)?;
    let mut dirs = Vec::new();
    for dir in manifest.dsl_dirs(root) {
        if let Ok(real_dir) = resolve_real_path(&dir) {
            if real_dir == real_root || real_dir.starts_with(&real_root) {
                dirs.push(real_dir);
            }
        }
    }
    Ok(dirs)
}

fn resolve_existing_scene_path(root: &Path, manifest: &Manifest, query: &str) -> Result<PathBuf> {
    let q = query.trim().trim_start_matches("./");
    let allowed_dirs = allowed_canonical_dsl_dirs(root, manifest)?;
    if let Ok(direct) = ensure_within_base(root, &root.join(q), "scene path") {
        if direct.is_file()
            && allowed_dirs
                .iter()
                .any(|d| direct == *d || direct.starts_with(d))
        {
            return Ok(direct);
        }
    }
    for dir in &allowed_dirs {
        for (ext, full_str) in discover_dsl_files(dir) {
            if ext != "scene" {
                continue;
            }
            let Ok(full) = ensure_within_base(dir, Path::new(&full_str), "scene path") else {
                continue;
            };
            let stem = full
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let parent_name = full
                .parent()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let full_norm = full.to_string_lossy();
            if stem == q
                || (stem == "script" && parent_name == q)
                || full_norm.ends_with(&format!("/{q}"))
                || full_norm.ends_with(&format!("/{q}.scene"))
            {
                return Ok(full);
            }
        }
    }
    bail!("scene '{}' not found", query)
}

fn resolve_writable_scene_path(root: &Path, manifest: &Manifest, rel: &str) -> Result<PathBuf> {
    let clean = rel.trim().trim_start_matches("./");
    if !clean.ends_with(".scene") || Path::new(clean).is_absolute() {
        bail!(
            "scene path '{}' must be a project-relative '.scene' file",
            rel
        );
    }
    let real_target = ensure_within_base(root, &root.join(clean), "scene path")?;
    let allowed_dirs = allowed_canonical_dsl_dirs(root, manifest)?;
    if !allowed_dirs
        .iter()
        .any(|d| real_target == *d || real_target.starts_with(d))
    {
        let real_root = resolve_real_path(root)?;
        let allowed_labels: Vec<String> = allowed_dirs
            .iter()
            .map(|d| {
                d.strip_prefix(&real_root)
                    .unwrap_or(d)
                    .display()
                    .to_string()
            })
            .collect();
        bail!(
            "scene path '{}' must reside inside one of the project's DSL directories: {:?}",
            rel,
            allowed_labels
        );
    }
    Ok(real_target)
}

/// Maximum tile cells permitted when inspecting a TMX map (`1024 × 1024`).
const MAX_INSPECT_MAP_CELLS: usize = 1_048_576;

/// Build an LLM-friendly map inspection payload including an ASCII collision
/// and entity overlay grid.
pub fn build_map_inspection(map_id: &str, map_dir: &Path) -> Result<Value> {
    let canon_map_dir = ensure_within_base(map_dir, map_dir, "map directory")?;
    let mut sidecar_path: Option<PathBuf> = None;
    for name in [OBJECTS_SIDECAR, LEGACY_SIDECAR] {
        let candidate = canon_map_dir.join(name);
        if fs::symlink_metadata(&candidate).is_ok() {
            let safe = ensure_within_base(&canon_map_dir, &candidate, "map objects sidecar")?;
            if safe.is_file() {
                sidecar_path = Some(safe);
                break;
            }
        }
    }
    let (objects_raw, objects): (Value, dotzuki_runner::MapObjects) = match &sidecar_path {
        Some(p) => {
            let raw: Value = serde_json::from_str(&fs::read_to_string(p)?)
                .with_context(|| format!("failed to parse {}", p.display()))?;
            let typed: dotzuki_runner::MapObjects = serde_json::from_value(raw.clone())
                .with_context(|| format!("invalid map objects schema in {}", p.display()))?;
            (raw, typed)
        }
        None => (
            json!({ "npcs": [], "warps": [], "signs": [] }),
            dotzuki_runner::MapObjects::default(),
        ),
    };

    let raw_tmx_path = canon_map_dir.join("map.tmx.json");
    let tmx_path = if fs::symlink_metadata(&raw_tmx_path).is_ok() {
        let safe = ensure_within_base(&canon_map_dir, &raw_tmx_path, "map.tmx.json")?;
        safe.is_file().then_some(safe)
    } else {
        None
    };
    let Some(tmx_path) = tmx_path else {
        let raw_backdrop = canon_map_dir.join("source.png");
        let has_backdrop = if fs::symlink_metadata(&raw_backdrop).is_ok() {
            ensure_within_base(&canon_map_dir, &raw_backdrop, "map backdrop")?.is_file()
        } else {
            false
        };
        return Ok(json!({
            "map": map_id,
            "has_tmx": false,
            "has_backdrop": has_backdrop,
            "objects": objects_raw,
        }));
    };

    let tmx: Value = serde_json::from_str(&fs::read_to_string(&tmx_path)?)
        .with_context(|| format!("failed to parse {}", tmx_path.display()))?;
    let raw_w = tmx.get("width").and_then(Value::as_u64).unwrap_or(0);
    let raw_h = tmx.get("height").and_then(Value::as_u64).unwrap_or(0);
    let width = usize::try_from(raw_w).unwrap_or(usize::MAX);
    let height = usize::try_from(raw_h).unwrap_or(usize::MAX);
    let Some(cells) = (width > 0 && height > 0)
        .then(|| width.checked_mul(height))
        .flatten()
        .filter(|&c| c <= MAX_INSPECT_MAP_CELLS)
    else {
        bail!(
            "invalid or oversized map dimensions {}x{} in {} (max {} cells)",
            raw_w,
            raw_h,
            tmx_path.display(),
            MAX_INSPECT_MAP_CELLS
        );
    };
    let tile_w = tmx.get("tilewidth").and_then(Value::as_u64).unwrap_or(16);
    let tile_h = tmx.get("tileheight").and_then(Value::as_u64).unwrap_or(16);

    // Allocate ONLY the bounded 96×96 preview window while streaming layer counts
    // so large maps never allocate full-map grid vectors.
    let max_vis_w = width.min(96);
    let max_vis_h = height.min(96);
    let vis_cells = max_vis_w * max_vis_h;
    let mut vis_collision = vec![false; vis_cells];
    let mut vis_stairs = vec![0u64; vis_cells];
    let mut vis_ground = vec![0u64; vis_cells];
    let mut ground_assigned = false;
    let mut blocked_cells = 0usize;
    let mut layer_summaries = Vec::new();

    if let Some(layers) = tmx.get("layers").and_then(Value::as_array) {
        for layer in layers {
            let lname = layer.get("name").and_then(Value::as_str).unwrap_or("");
            let empty = Vec::new();
            let data = layer
                .get("data")
                .and_then(Value::as_array)
                .unwrap_or(&empty);
            let non_zero = data.iter().filter(|v| v.as_u64().unwrap_or(0) != 0).count();
            layer_summaries.push(json!({
                "name": lname,
                "non_empty_cells": non_zero,
                "total_cells": data.len()
            }));
            if lname == "collision" {
                blocked_cells = data
                    .iter()
                    .take(cells)
                    .filter(|v| v.as_u64().unwrap_or(0) != 0)
                    .count();
                for y in 0..max_vis_h {
                    let row_base = y * width;
                    for x in 0..max_vis_w {
                        if let Some(v) = data.get(row_base + x) {
                            vis_collision[y * max_vis_w + x] = v.as_u64().unwrap_or(0) != 0;
                        }
                    }
                }
            } else if lname == "stairs" {
                for y in 0..max_vis_h {
                    let row_base = y * width;
                    for x in 0..max_vis_w {
                        if let Some(v) = data.get(row_base + x) {
                            vis_stairs[y * max_vis_w + x] = v.as_u64().unwrap_or(0) & 0x1FFF_FFFF;
                        }
                    }
                }
            } else if lname == "ground" || !ground_assigned {
                if lname == "ground" || non_zero > 0 {
                    ground_assigned = true;
                }
                for y in 0..max_vis_h {
                    let row_base = y * width;
                    for x in 0..max_vis_w {
                        if let Some(v) = data.get(row_base + x) {
                            vis_ground[y * max_vis_w + x] = v.as_u64().unwrap_or(0) & 0x1FFF_FFFF;
                        }
                    }
                }
            }
        }
    }

    let mut ascii_rows = Vec::with_capacity(max_vis_h);
    for y in 0..max_vis_h {
        let mut row = String::with_capacity(max_vis_w);
        for x in 0..max_vis_w {
            let (ix, iy) = (x as i32, y as i32);
            let idx = y * max_vis_w + x;
            let ch = if objects.npcs.iter().any(|n| n.x == ix && n.y == iy) {
                'N'
            } else if objects.warps.iter().any(|w| w.x == ix && w.y == iy) {
                'W'
            } else if objects.signs.iter().any(|s| s.x == ix && s.y == iy) {
                'S'
            } else if vis_stairs[idx] == 1 {
                '^'
            } else if vis_stairs[idx] == 2 {
                'v'
            } else if vis_collision[idx] {
                '#'
            } else if objects
                .encounters
                .as_ref()
                .is_some_and(|e| e.zones.iter().any(|z| z.contains(ix, iy)))
            {
                'E'
            } else if vis_ground[idx] == 0 {
                ' '
            } else {
                '.'
            };
            row.push(ch);
        }
        ascii_rows.push(format!("{y:02} | {row}"));
    }

    let walkable_count = cells.saturating_sub(blocked_cells);

    Ok(json!({
        "map": map_id,
        "has_tmx": true,
        "width": width,
        "height": height,
        "tile_width": tile_w,
        "tile_height": tile_h,
        "walkable_cells": walkable_count,
        "blocked_cells": blocked_cells,
        "layers": layer_summaries,
        "legend": "'.'=walkable, '#'=blocked(collision), ' '=empty(gid 0), 'N'=NPC, 'W'=Warp, 'S'=Sign, 'E'=EncounterZone, '^'=StairUp, 'v'=StairDown",
        "ascii_grid": ascii_rows.join("\n"),
        "truncated": width > max_vis_w || height > max_vis_h,
        "objects": objects_raw,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_ID: AtomicU32 = AtomicU32::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!(
                "dotzuki-cli-mcp-{name}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn seed_tutorial_project(name: &str) -> (TestDir, PathBuf) {
        let tmp = TestDir::new(name);
        let proj = crate::scaffold::run(
            "mcp-game",
            Some(&tmp.0),
            Some("MCP Game"),
            Some("your-first-game"),
        )
        .expect("scaffold tutorial project");
        (tmp, proj)
    }

    #[test]
    fn mcp_stdio_supports_newline_and_content_length_framing() {
        let (_tmp, proj) = seed_tutorial_project("framing");

        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        })
        .to_string();
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        })
        .to_string();
        let list_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        })
        .to_string();

        let input = format!(
            "{init_req}\n{notif}\nContent-Length: {}\r\n\r\n{list_req}",
            list_req.len()
        );
        let mut reader = Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        serve_stream(&mut reader, &mut output, &proj).unwrap();

        let out_str = String::from_utf8(output).unwrap();
        // First response is newline-framed; notification produced no response;
        // second response is Content-Length framed!
        assert!(out_str.contains("\"serverInfo\""), "{out_str}");
        assert!(out_str.contains("Content-Length: "), "{out_str}");
        assert!(out_str.contains("\"simulate_battle\""), "{out_str}");
        assert!(out_str.contains("\"headless_playtest\""), "{out_str}");
    }

    #[test]
    fn mcp_full_closed_loop_tool_roundtrips() {
        let (_tmp, proj) = seed_tutorial_project("roundtrip");

        let call = |id: u32, tool: &str, args: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        // 1. project_overview
        let ov = call(1, "project_overview", json!({}));
        assert_eq!(ov["result"]["isError"], false, "{ov}");
        let ov_json: Value =
            serde_json::from_str(ov["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ov_json["name"], "MCP Game");
        assert!(!ov_json["maps"].as_array().unwrap().is_empty());

        // 2. check_project passes cleanly on fresh tutorial scaffold
        let chk = call(2, "check_project", json!({}));
        let chk_json: Value =
            serde_json::from_str(chk["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(chk_json["ok"], true, "{chk_json}");

        // 3. write_record rejects bad schema types, accepts valid record, and read_record reads it back
        let bad_rec = call(
            3,
            "write_record",
            json!({
                "table": "monsters",
                "id": "wolf",
                "record": { "name": "Wolf", "hp": "wrong-type" }
            }),
        );
        assert_eq!(bad_rec["result"]["isError"], true, "{bad_rec}");

        let ok_rec = call(
            4,
            "write_record",
            json!({
                "table": "monsters",
                "id": "wolf",
                "record": {
                    "id": "wolf", "name": "Dire Wolf",
                    "hp": 42, "mp": 0, "atk": 11, "def": 6, "spd": 9,
                    "element": "None", "skills": ["slash"]
                }
            }),
        );
        assert_eq!(ok_rec["result"]["isError"], false, "{ok_rec}");

        // 3b. write_record rejects conflicting inner `id` (`"goblin"` written to `"slime"`)
        //     and rejects sibling duplicate `id` collisions across files!
        let mismatch_id = call(
            40,
            "write_record",
            json!({
                "table": "monsters",
                "id": "slime",
                "record": {
                    "id": "goblin", "name": "Impostor",
                    "hp": 20, "mp": 0, "atk": 5, "def": 3, "spd": 4,
                    "element": "None", "skills": ["slash"]
                }
            }),
        );
        assert_eq!(mismatch_id["result"]["isError"], true, "{mismatch_id}");

        fs::write(
            proj.join("data/monsters/legacy_file.json"),
            r#"{"id":"dup_monster","name":"Legacy","hp":10,"mp":0,"atk":3,"def":2,"spd":2}"#,
        )
        .unwrap();
        let dup_sib = call(
            41,
            "write_record",
            json!({
                "table": "monsters",
                "id": "dup_monster",
                "record": {
                    "id": "dup_monster", "name": "Clashing",
                    "hp": 15, "mp": 0, "atk": 4, "def": 2, "spd": 3,
                    "element": "None", "skills": ["slash"]
                }
            }),
        );
        assert_eq!(dup_sib["result"]["isError"], true, "{dup_sib}");
        assert!(!proj.join("data/monsters/dup_monster.json").exists());
        let _ = fs::remove_file(proj.join("data/monsters/legacy_file.json"));

        let rd_rec = call(
            5,
            "read_record",
            json!({ "table": "monsters", "id": "wolf" }),
        );
        assert!(rd_rec["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Dire Wolf"));

        // 4. write_scene rejects broken DSL syntax and accepts valid DSL
        let bad_scene = call(
            6,
            "write_scene",
            json!({
                "path": "assets/scenes/broken.scene",
                "content": "game_scene Broken { @storylines { {{{ }"
            }),
        );
        assert_eq!(bad_scene["result"]["isError"], true, "{bad_scene}");
        assert!(!proj.join("assets/scenes/broken.scene").exists());

        let ok_scene = call(
            7,
            "write_scene",
            json!({
                "path": "assets/scenes/bonus.scene",
                "content": "game_scene Bonus {\n  @storyline(\"greet\") {\n    @speaker(\"Wolf\") { \"Awooo!\" }\n  }\n}\n"
            }),
        );
        assert_eq!(ok_scene["result"]["isError"], false, "{ok_scene}");

        // 4b. write_scene resolves cross-file `@import` against the full project DSL
        let common_lib = call(
            70,
            "write_scene",
            json!({
                "path": "assets/scenes/common.scene",
                "content": "game_scene Common {\n  @storyline(\"shared_greeting\") {\n    @speaker(\"Guide\") { \"Hello from common!\" }\n  }\n}\n"
            }),
        );
        assert_eq!(common_lib["result"]["isError"], false, "{common_lib}");
        let importing_scene = call(
            71,
            "write_scene",
            json!({
                "path": "assets/scenes/bonus.scene",
                "content": "@import \"common.scene\"\n\ngame_scene Bonus {\n  @storyline(\"greet\") {\n    shared_greeting()\n    @speaker(\"Wolf\") { \"Awooo!\" }\n  }\n}\n"
            }),
        );
        assert_eq!(
            importing_scene["result"]["isError"], false,
            "write_scene must resolve @import against project scenes: {importing_scene}"
        );
        let ov_after = call(72, "project_overview", json!({}));
        let ov_after_json: Value =
            serde_json::from_str(ov_after["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        let bonus_entry = ov_after_json["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["path"] == "assets/scenes/bonus.scene")
            .expect("bonus.scene listed in project_overview");
        assert_eq!(bonus_entry["scene_name"], "Bonus", "{bonus_entry}");
        assert!(bonus_entry.get("parse_error").is_none(), "{bonus_entry}");

        // 5. read_rules & write_rules validation
        let rules_rd = call(8, "read_rules", json!({}));
        assert_eq!(rules_rd["result"]["isError"], false);
        let bad_rules = call(9, "write_rules", json!({ "content": "Ruleset(types: [" }));
        assert_eq!(bad_rules["result"]["isError"], true);

        // 6. inspect_map & write_map_objects
        let map_res = call(10, "inspect_map", json!({ "map": "Hometown" }));
        assert_eq!(map_res["result"]["isError"], false, "{map_res}");
        let map_json: Value =
            serde_json::from_str(map_res["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(map_json["ascii_grid"].as_str().unwrap().contains('W'));
        assert!(map_json["ascii_grid"].as_str().unwrap().contains('N'));

        // 7. simulate_battle against our newly written 'wolf' enemy
        let sim_res = call(
            11,
            "simulate_battle",
            json!({ "encounter": "wolf", "runs": 25, "seed": 7 }),
        );
        assert_eq!(sim_res["result"]["isError"], false, "{sim_res}");
        let sim_json: Value =
            serde_json::from_str(sim_res["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(sim_json["runs"], 25);
        assert!(sim_json["win_rate"].as_f64().unwrap() > 0.5);

        // 8. headless_playtest returns PlaytestReport JSON + base64 PNG image block
        let play_res = call(
            12,
            "headless_playtest",
            json!({ "steps": "auto_advance:45, hold:Down:16" }),
        );
        assert_eq!(play_res["result"]["isError"], false, "{play_res}");
        let blocks = play_res["result"]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[1]["type"], "image");
        assert_eq!(blocks[1]["mimeType"], "image/png");
        let decoded_png = base64::engine::general_purpose::STANDARD
            .decode(blocks[1]["data"].as_str().unwrap())
            .unwrap();
        assert_eq!(&decoded_png[0..4], b"\x89PNG");
    }

    #[cfg(unix)]
    #[test]
    fn mcp_enforces_canonical_project_boundaries_against_symlinks_and_manifest_escapes() {
        use std::os::unix::fs::symlink;

        let (_tmp, proj) = seed_tutorial_project("boundary");
        let outside = TestDir::new("outside-secret");
        let outside_scene = outside.0.join("escaped.scene");
        let outside_rules = outside.0.join("escaped.ron");
        let outside_dir = outside.0.join("sub");
        fs::create_dir_all(&outside_dir).unwrap();

        let call = |id: u32, tool: &str, args: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        // 1. Dangling symlink inside `assets/scenes/` pointing outside project root
        fs::create_dir_all(proj.join("assets/scenes")).unwrap();
        symlink(&outside_scene, proj.join("assets/scenes/dangling.scene")).unwrap();
        let sym_file_res = call(
            1,
            "write_scene",
            json!({
                "path": "assets/scenes/dangling.scene",
                "content": "game_scene Evil {\n  @storyline(\"main\") { @speaker(\"X\") { \"Hi\" } }\n}\n"
            }),
        );
        assert_eq!(sym_file_res["result"]["isError"], true, "{sym_file_res}");
        assert!(
            !outside_scene.exists(),
            "must never follow symlink outside project"
        );

        // 2. Directory symlink inside `assets/scenes/linked_dir` pointing outside project root
        symlink(&outside_dir, proj.join("assets/scenes/linked_dir")).unwrap();
        let sym_dir_res = call(
            2,
            "write_scene",
            json!({
                "path": "assets/scenes/linked_dir/evil.scene",
                "content": "game_scene Evil {\n  @storyline(\"main\") { @speaker(\"X\") { \"Hi\" } }\n}\n"
            }),
        );
        assert_eq!(sym_dir_res["result"]["isError"], true, "{sym_dir_res}");
        assert!(!outside_dir.join("evil.scene").exists());

        // 3. Manifest-derived paths (`battle.rules` absolute path & table `dir` with `..`)
        let manifest_path = proj.join(".dotzuki-editor.json");
        let mut manifest_json: Value =
            serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        manifest_json["battle"]["rules"] = Value::String(outside_rules.display().to_string());
        if let Some(tables) = manifest_json["activities"]
            .as_array_mut()
            .and_then(|acts| acts.iter_mut().find(|a| a["type"] == "data"))
            .and_then(|a| a["config"]["tables"].as_array_mut())
        {
            tables[0]["dir"] = Value::String("../../../escaped_table".into());
        }
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&manifest_json).unwrap(),
        )
        .unwrap();

        let esc_rules = call(
            3,
            "write_rules",
            json!({ "content": "Ruleset(types: [\"Fire\"], effects: [])" }),
        );
        assert_eq!(esc_rules["result"]["isError"], true, "{esc_rules}");
        assert!(!outside_rules.exists());

        let esc_rec = call(
            4,
            "write_record",
            json!({
                "table": "heroes",
                "id": "pwn",
                "record": { "name": "Pwn", "hp": 10, "mp": 5, "atk": 5, "def": 5, "spd": 5, "element": "None", "skills": [] }
            }),
        );
        assert_eq!(esc_rec["result"]["isError"], true, "{esc_rec}");
    }

    #[test]
    fn mcp_write_record_rejects_noncanonical_and_duplicate_numeric_ids() {
        let (_tmp, proj) = seed_tutorial_project("numeric-record-id-uniqueness");
        let manifest_path = proj.join(".dotzuki-editor.json");
        let mut manifest_json: Value =
            serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        manifest_json["activities"]
            .as_array_mut()
            .and_then(|acts| acts.iter_mut().find(|a| a["type"] == "data"))
            .and_then(|a| a["config"]["tables"].as_array_mut())
            .unwrap()
            .push(json!({
                "id": "Dex",
                "dir": "dex",
                "idField": "id",
                "fields": [
                    { "key": "id", "type": "integer", "required": true },
                    { "key": "name", "type": "string", "required": true }
                ]
            }));
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&manifest_json).unwrap(),
        )
        .unwrap();

        let call = |id: u64, tool: &str, arguments: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": arguments }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        // 1. Canonical `"1"` with omitted `record.id` succeeds and writes `data/dex/1.json` with `"id": 1`.
        let ok_one = call(
            1,
            "write_record",
            json!({ "table": "Dex", "id": "1", "record": { "name": "Sprout" } }),
        );
        assert_ne!(ok_one["result"]["isError"], Value::Bool(true), "{ok_one}");
        assert!(proj.join("data/dex/1.json").is_file());

        // 2. Noncanonical `"01"` or `"+1"` with omitted `record.id` MUST be rejected before writing!
        for bad_id in ["01", "+1", "001"] {
            let bad_res = call(
                2,
                "write_record",
                json!({ "table": "Dex", "id": bad_id, "record": { "name": "Clone" } }),
            );
            assert_eq!(
                bad_res["result"]["isError"], true,
                "expected noncanonical numeric id '{bad_id}' to fail, got {bad_res}"
            );
            assert!(!proj.join(format!("data/dex/{bad_id}.json")).exists());
        }

        // 3. Even if a legacy file `legacy_two.json` on disk already owns `"id": 2`,
        //    writing `"2"` MUST reject the duplicate numeric ID!
        fs::write(
            proj.join("data/dex/legacy_two.json"),
            r#"{"id": 2, "name": "ExistingTwo"}"#,
        )
        .unwrap();
        let dup_two = call(
            3,
            "write_record",
            json!({ "table": "Dex", "id": "2", "record": { "name": "DuplicateTwo" } }),
        );
        assert_eq!(dup_two["result"]["isError"], true, "{dup_two}");
        assert!(!proj.join("data/dex/2.json").exists());
    }

    #[test]
    fn mcp_inspect_map_and_write_map_objects_reject_symlinked_sidecars_and_oversized_tmx() {
        let (tmp, proj) = seed_tutorial_project("map-security-and-bounds");
        let call = |id: u64, tool: &str, arguments: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": arguments }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        let map_dir = proj.join("data/maps/Hometown");

        // 1. Malformed oversized TMX dimensions (`1_000_000_000 x 1_000_000_000` with empty data)
        //    must return a clean tool error without overflowing `width * height` or exhausting memory!
        let orig_tmx = fs::read_to_string(map_dir.join("map.tmx.json")).unwrap();
        fs::write(
            map_dir.join("map.tmx.json"),
            r#"{"width":1000000000,"height":1000000000,"tilewidth":16,"tileheight":16,"layers":[]}"#,
        )
        .unwrap();
        let huge_res = call(1, "inspect_map", json!({ "map": "Hometown" }));
        assert_eq!(huge_res["result"]["isError"], true, "{huge_res}");
        assert!(
            huge_res["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or("")
                .contains("invalid or oversized map dimensions"),
            "{huge_res}"
        );
        fs::write(map_dir.join("map.tmx.json"), &orig_tmx).unwrap();

        // 2. Malformed `objects.json` schema (valid JSON, invalid `MapObjects` such as a string NPC
        //    coordinate) must return an explicit schema error naming the sidecar path instead of
        //    silently rendering an empty entity overlay!
        let obj_path = map_dir.join("objects.json");
        let saved_valid_obj = fs::read_to_string(&obj_path).unwrap();
        fs::write(
            &obj_path,
            r#"{"npcs":[{"id":1,"name":"Good","x":1,"y":1},{"id":2,"name":"BadCoord","x":"oops","y":2}]}"#,
        )
        .unwrap();
        let bad_schema_res = call(99, "inspect_map", json!({ "map": "Hometown" }));
        assert_eq!(
            bad_schema_res["result"]["isError"], true,
            "invalid MapObjects sidecar must fail inspect_map, got {bad_schema_res}"
        );
        let bad_schema_msg = bad_schema_res["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("");
        assert!(
            bad_schema_msg.contains("invalid map objects schema")
                && bad_schema_msg.contains("objects.json"),
            "expected sidecar schema error naming objects.json, got: {bad_schema_msg}"
        );
        fs::write(&obj_path, saved_valid_obj).unwrap();

        // 3. Symlinked `objects.json` or `map.tmx.json` pointing outside the project must be rejected!
        #[cfg(unix)]
        {
            let outside = tmp.0.join("outside-secret.json");
            fs::write(
                &outside,
                r#"{"npcs":[{"id":99,"name":"Leaked","x":0,"y":0}]}"#,
            )
            .unwrap();

            let obj_path = map_dir.join("objects.json");
            let orig_obj = fs::read_to_string(&obj_path).unwrap();
            fs::remove_file(&obj_path).unwrap();
            std::os::unix::fs::symlink(&outside, &obj_path).unwrap();

            let sym_obj_res = call(2, "inspect_map", json!({ "map": "Hometown" }));
            assert_eq!(sym_obj_res["result"]["isError"], true, "{sym_obj_res}");
            fs::remove_file(&obj_path).unwrap();
            fs::write(&obj_path, orig_obj).unwrap();

            let tmx_path = map_dir.join("map.tmx.json");
            fs::remove_file(&tmx_path).unwrap();
            std::os::unix::fs::symlink(&outside, &tmx_path).unwrap();

            let sym_tmx_inspect = call(3, "inspect_map", json!({ "map": "Hometown" }));
            assert_eq!(
                sym_tmx_inspect["result"]["isError"], true,
                "{sym_tmx_inspect}"
            );
            let sym_tmx_write = call(
                4,
                "write_map_objects",
                json!({ "map": "Hometown", "objects": { "npcs": [], "warps": [], "signs": [] } }),
            );
            assert_eq!(sym_tmx_write["result"]["isError"], true, "{sym_tmx_write}");
        }
    }

    #[test]
    fn mcp_simulate_battle_and_headless_playtest_reject_out_of_range_counts_without_truncating() {
        let (_tmp, proj) = seed_tutorial_project("mcp-sim-bounds");
        let call = |id: u64, tool: &str, arguments: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": arguments }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        // 1. 2^32 (`4_294_967_296`) MUST NOT wrap `as u32` to 0 -> 1 run!
        for bad_args in [
            json!({ "encounter": "slime", "runs": 4_294_967_296u64 }),
            json!({ "encounter": "slime", "runs": 0 }),
            json!({ "encounter": "slime", "runs": -5 }),
            json!({ "encounter": "slime", "max_turns": 4_294_967_296u64 }),
            json!({ "encounter": "slime", "runs": 10_000, "max_turns": 2_000 }),
            json!({ "encounter": "slime", "party_level": 999 }),
        ] {
            let res = call(10, "simulate_battle", bad_args.clone());
            assert_eq!(
                res["result"]["isError"], true,
                "expected out-of-range simulate_battle error for {bad_args}, got {res}"
            );
        }

        // 2. `headless_playtest` rejects 2^32 `frames`, oversized `steps` budgets, and partial coords!
        for bad_playtest in [
            json!({ "frames": 4_294_967_296u64 }),
            json!({ "frames": 0 }),
            json!({ "steps": "frames:30000,frames:20000" }),
            json!({ "steps": "move:Right:10000" }),
            json!({ "frames": 10, "player_x": 2 }),
        ] {
            let res = call(11, "headless_playtest", bad_playtest.clone());
            assert_eq!(
                res["result"]["isError"], true,
                "expected out-of-range headless_playtest error for {bad_playtest}, got {res}"
            );
        }

        // 3. Even when `Move` tile count is only 600, on a 128px-tile map (`600 * 64 = 38,400`
        //    actual frames > `36,000`), live `max_frames` enforcement stops the playtest!
        let big_map_dir = proj.join("data/maps/Big128");
        fs::create_dir_all(&big_map_dir).unwrap();
        fs::write(
            big_map_dir.join("map.tmx.json"),
            r#"{"width":2,"height":2,"tilewidth":128,"tileheight":128,"layers":[{"name":"ground","type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]},{"name":"collision","type":"tilelayer","width":2,"height":2,"data":[0,1,0,1]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":128,"tileheight":128,"tilecount":1}]}"#,
        )
        .unwrap();
        let mut tile128 = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut tile128, 128, 128);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&vec![90u8; 128 * 128 * 4])
                .unwrap();
        }
        fs::write(big_map_dir.join("tileset.png"), tile128).unwrap();
        let big_res = call(
            12,
            "headless_playtest",
            json!({ "map": "Big128", "player_x": 0, "player_y": 0, "steps": "move:Right:600" }),
        );
        assert_eq!(big_res["result"]["isError"], true, "{big_res}");
        assert!(
            big_res["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or("")
                .contains("exceeded maximum frame budget"),
            "expected actual movement frame budget rejection on 128px map, got {big_res}"
        );
    }
}
