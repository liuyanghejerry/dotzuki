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

