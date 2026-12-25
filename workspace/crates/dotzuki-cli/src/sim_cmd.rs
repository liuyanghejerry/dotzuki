//! `dotzuki simulate` — CLI entry points for the Monte Carlo battle balance
//! simulator (`dotzuki simulate battle`) and scripted headless playtest harness
//! (`dotzuki simulate playtest`).

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::Subcommand;
use dotzuki_runner::save::SaveVar;
use dotzuki_runner::sim::{
    parse_playtest_steps, run_playtest, simulate_battle, BattleSimOptions, PlaytestOptions,
    PlaytestStep, DEFAULT_SIM_SEED,
};
use dotzuki_runner::LoadedProject;

#[derive(Subcommand)]
pub enum SimulateCommand {
    /// Run automated Monte Carlo battles to measure win rate, TTK, and balance warnings
    Battle {
        /// Project root containing .dotzuki-editor.json
        dir: PathBuf,
        /// Encounter record id (from battle.encounters) or enemy record id (from battle.enemies)
        #[arg(long)]
        encounter: String,
        /// Number of simulated runs
        #[arg(long, default_value_t = 200)]
        runs: u32,
        /// Maximum player turns before declaring a timeout/stall
        #[arg(long, default_value_t = 100)]
        max_turns: u32,
        /// Deterministic base PRNG seed
        #[arg(long, default_value_t = DEFAULT_SIM_SEED)]
        seed: u64,
        /// Optional uniform level override for all party members
        #[arg(long)]
        level: Option<u8>,
        /// Optional comma-separated active party member ids
        #[arg(long)]
        party: Option<String>,
        /// Optional comma-separated skill rotation (empty = smart heuristic AI)
        #[arg(long)]
        skills: Option<String>,
        /// Emit machine-readable BattleSimReport JSON on stdout
        #[arg(long)]
        json: bool,
    },
    /// Drive RunnerGame headlessly through scripted input steps and inspect save/screen state
    Playtest {
        /// Project root containing .dotzuki-editor.json
        dir: PathBuf,
        /// Step DSL (e.g. "auto_advance:120, hold:Right:32, press:A")
        #[arg(long)]
        steps: Option<String>,
        /// Frames for default auto-advance when --steps is omitted
        #[arg(long, default_value_t = 180)]
        frames: u32,
        /// Starting map override (defaults to game.entryMap)
        #[arg(long)]
        map: Option<String>,
        /// Optional starting player tile `X,Y`
        #[arg(long)]
        pos: Option<String>,
        /// UI/script language
        #[arg(long, default_value = "en", value_parser = ["en", "zh"])]
        lang: String,
        /// Seed initial story flags (`KEY=true` or `KEY=false`, repeatable)
        #[arg(long = "flag")]
        flags: Vec<String>,
        /// Seed initial variables (`KEY=VALUE`, repeatable; numeric values parse as numbers)
        #[arg(long = "var")]
        vars: Vec<String>,
        /// Seed typed initial variables as a JSON object (`{"code":"0012","gold":50}`)
        #[arg(long = "vars-json")]
        vars_json: Option<String>,
        /// Optional deterministic battle/encounter RNG seed
        #[arg(long)]
        seed: Option<u64>,
        /// Write final 320×240 PNG screenshot to this path
        #[arg(long)]
        screenshot: Option<PathBuf>,
        /// Optional directory for intermediate per-step screenshots
        #[arg(long)]
        step_screenshots: Option<PathBuf>,
        /// Optional hard cap on cumulative executed frames across all steps
        #[arg(long)]
        max_frames: Option<u32>,
        /// Emit machine-readable PlaytestReport JSON on stdout
        #[arg(long)]
        json: bool,
    },
}

pub fn run(cmd: SimulateCommand) -> Result<()> {
    match cmd {
        SimulateCommand::Battle {
            dir,
            encounter,
            runs,
            max_turns,
            seed,
            level,
            party,
            skills,
            json,
        } => {
            let project = LoadedProject::load(&dir)?;
            let party_override = party.map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            });
            let skill_rotation = skills
                .map(|s| {
                    s.split(',')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();

            let report = simulate_battle(
                &project,
                &BattleSimOptions {
                    encounter_id: encounter,
                    runs,
                    max_turns,
                    seed,
                    party_override,
                    party_level: level,
                    member_levels: HashMap::new(),
                    skill_rotation,
                },
            )?;

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }

            println!(
                "Battle Simulation: '{}' ({} runs, max {} turns, seed {:#x})",
                report.encounter_id, report.runs, report.max_turns, report.seed
            );
            println!("──────────────────────────────────────────────────────────");
            println!(
                "  Win rate     : {:6.1}%  ({} / {})",
                report.win_rate * 100.0,
                report.wins,
                report.runs
            );
            println!(
                "  Wipe rate    : {:6.1}%  ({} / {})",
                report.wipe_rate * 100.0,
                report.wipes,
                report.runs
            );
            println!(
                "  Timeout rate : {:6.1}%  ({} / {})",
                report.timeout_rate * 100.0,
                report.timeouts,
                report.runs
            );
            println!(
                "  Turns (TTK)  : min {} | avg {:.2} | p50 {} | p95 {} | max {}",
                report.turns_min,
                report.turns_avg,
                report.turns_p50,
                report.turns_p95,
                report.turns_max
            );
            println!(
                "  Avg party HP : {:6.1}% remaining",
                report.avg_remaining_hp_pct
            );
            if !report.skill_usage_counts.is_empty() {
                println!("  Action usage :");
                for (skill, count) in &report.skill_usage_counts {
                    println!("    - {:<20} {}", skill, count);
                }
            }
            if report.balance_warnings.is_empty() {
                println!("  Balance      : OK (no heuristic warnings)");
            } else {
                println!("  Warnings     :");
                for w in &report.balance_warnings {
                    println!("    ! {w}");
                }
            }
            if !report.sample_trace.is_empty() {
                println!(
                    "  Sample trace : {} RON hook event(s) captured on run #0",
                    report.sample_trace.len()
                );
            }
            Ok(())
        }
        SimulateCommand::Playtest {
            dir,
            steps,
            frames,
            map,
            pos,
            lang,
            flags,
            vars,
            vars_json,
            seed,
            screenshot,
            step_screenshots,
            max_frames,
            json,
        } => {
            let project = LoadedProject::load(&dir)?;
            let parsed_steps = match steps {
                Some(ref spec) => parse_playtest_steps(spec)?,
                None => vec![PlaytestStep::AutoAdvance {
                    frames,
                    cadence: 15,
                }],
            };
            let player_pos = match pos {
                Some(ref s) => {
                    let (xs, ys) = s
                        .split_once(',')
                        .ok_or_else(|| anyhow::anyhow!("expected --pos X,Y, got '{s}'"))?;
                    Some((xs.trim().parse::<i32>()?, ys.trim().parse::<i32>()?))
                }
                None => None,
            };
            let mut initial_flags = HashMap::new();
            for item in flags {
                let (k, v) = match item.split_once('=') {
                    Some((k, v)) => (k.trim(), !matches!(v.trim(), "false" | "0")),
                    None => (item.trim(), true),
                };
                if k.is_empty() {
                    bail!("empty flag key in --flag");
                }
                initial_flags.insert(k.to_string(), v);
            }
            let mut initial_vars = HashMap::new();
            for item in vars {
                let Some((k, v)) = item.split_once('=') else {
                    bail!("expected --var KEY=VALUE, got '{item}'");
                };
                let key = k.trim();
                let raw = v.trim();
                let sv = match raw.parse::<f64>() {
                    Ok(n) => SaveVar::Number(n),
                    Err(_) => SaveVar::Text(raw.to_string()),
                };
                initial_vars.insert(key.to_string(), sv);
            }
            if let Some(raw_json) = vars_json {
                let obj: serde_json::Map<String, serde_json::Value> =
                    serde_json::from_str(&raw_json)
                        .map_err(|e| anyhow::anyhow!("invalid --vars-json object: {e}"))?;
                for (key, val) in obj {
                    let sv = match val {
                        serde_json::Value::Number(n) => {
                            let Some(f) = n.as_f64().filter(|f| f.is_finite()) else {
                                bail!("non-finite numeric variable '{key}' in --vars-json");
                            };
                            SaveVar::Number(f)
                        }
                        serde_json::Value::String(s) => SaveVar::Text(s),
                        serde_json::Value::Bool(b) => SaveVar::Number(if b { 1.0 } else { 0.0 }),
                        _ => bail!(
                            "unsupported value for variable '{key}' in --vars-json (expected string or number)"
                        ),
                    };
                    initial_vars.insert(key, sv);
                }
            }

            let report = run_playtest(
                project,
                &PlaytestOptions {
                    steps: parsed_steps,
                    map,
                    player_pos,
                    lang,
                    initial_flags,
                    initial_vars,
                    seed,
                    screenshot,
                    step_screenshots_dir: step_screenshots,
                    max_frames,
                },
            )?;

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }

            println!(
                "Playtest Report ({} frames executed)",
                report.frames_executed
            );
            println!("──────────────────────────────────────────────────────────");
            println!(
                "  Map / Pos    : {} @ ({}, {}) facing {} (level {})",
                report.save_snapshot.map.as_deref().unwrap_or("<none>"),
                report.save_snapshot.player.x,
                report.save_snapshot.player.y,
                report.save_snapshot.player.facing,
                report.save_snapshot.player.level
            );
            println!("  Money        : {}", report.save_snapshot.money);
            println!(
                "  Screen stats : {}x{}, {:.1}% non-black ({} sampled colors)",
                report.pixel_stats.width,
                report.pixel_stats.height,
                report.pixel_stats.non_black_pixel_ratio * 100.0,
                report.pixel_stats.distinct_colors_sampled
            );
            if let Some(w) = &report.pixel_stats.blank_screen_warning {
                println!("  Screen warn  : ! {w}");
            }
            if let Some(text) = &report.save_snapshot.active_dialogue {
                println!("  Active text  : {:?}", text);
            }
            if !report.save_snapshot.flags.is_empty() {
                println!("  Flags        : {:?}", report.save_snapshot.flags);
            }
            if !report.save_snapshot.vars.is_empty() {
                println!("  Vars         : {:?}", report.save_snapshot.vars);
            }
            if let Some(path) = &report.screenshot_path {
                println!("  Screenshot   : {path}");
            }
            Ok(())
        }
    }
}
