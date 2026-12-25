//! Headless Monte Carlo battle simulator and scripted playtest state oracle.
//!
//! Powers `dotzuki simulate battle`, `dotzuki simulate playtest`, `dotzuki mcp`,
//! and the in-editor AI Co-Pilot verification loop without modifying the live
//! game/battle state machines.

use std::collections::{BTreeMap, HashMap};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use dotzuki_engine::render::FrameBuffer;
#[cfg(not(target_arch = "wasm32"))]
use dotzuki_engine::render::Rgba;
#[cfg(not(target_arch = "wasm32"))]
use dotzuki_engine::render_config::RenderConfig;
use dotzuki_renderer::input::{GbButton, InputState};
use serde::{Deserialize, Serialize};

use crate::battle::{
    Battle, BattleOutcome, BattleSetup, PartyMemberState, SkillCategory, TypeChart, XorshiftRng,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::game::{RunnerGame, RunnerOptions, RunnerSeed};
use crate::manifest::DEFAULT_RULES_FILE;
use crate::project::LoadedProject;
#[cfg(not(target_arch = "wasm32"))]
use crate::save::{PlayerSave, SaveVar};
use crate::vfs::join_path;

/// Default seed for reproducible Monte Carlo battle simulations.
pub const DEFAULT_SIM_SEED: u64 = 0xD072_5140_0000_0001;

/// Serialize `u64` PRNG seeds as decimal strings so 64-bit seeds past
/// `Number.MAX_SAFE_INTEGER` (such as [`DEFAULT_SIM_SEED`]) round-trip
/// losslessly through JavaScript `JSON.parse` bridges, while accepting either
/// decimal strings or JSON integers when deserializing.
mod u64_decimal_str {
    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(val: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&val.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        struct SeedVisitor;

        impl Visitor<'_> for SeedVisitor {
            type Value = u64;

            fn expecting(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
                f.write_str("a 64-bit unsigned integer or decimal string")
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<u64, E> {
                Ok(v)
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<u64, E> {
                u64::try_from(v).map_err(|_| E::custom("negative seed"))
            }

            fn visit_str<E: de::Error>(self, s: &str) -> Result<u64, E> {
                let trimmed = s.trim();
                if let Some(hex) = trimmed
                    .strip_prefix("0x")
                    .or_else(|| trimmed.strip_prefix("0X"))
                {
                    u64::from_str_radix(hex, 16).map_err(E::custom)
                } else {
                    trimmed.parse::<u64>().map_err(E::custom)
                }
            }
        }

        deserializer.deserialize_any(SeedVisitor)
    }
}

/// Configuration for [`simulate_battle`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BattleSimOptions {
    /// Encounter record id (from `battle.encounters`) or enemy record id
    /// (from `battle.enemies`).
    pub encounter_id: String,
    /// Number of Monte Carlo battles to run (default 200).
    #[serde(default = "default_runs")]
    pub runs: u32,
    /// Maximum player turns per battle before declaring a timeout/stall (default 100).
    #[serde(default = "default_max_turns")]
    pub max_turns: u32,
    /// Base deterministic PRNG seed (run `i` mixes `seed` with `i`).
    #[serde(default = "default_seed", with = "u64_decimal_str")]
    pub seed: u64,
    /// Optional explicit active party roster ids (overrides `battle.party`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party_override: Option<Vec<String>>,
    /// Optional uniform level override applied to all participating party members.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party_level: Option<u8>,
    /// Optional per-member level overrides (`member_id` → `level`).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub member_levels: HashMap<String, u8>,
    /// Optional deterministic skill id rotation; empty uses the smart heuristic AI.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_rotation: Vec<String>,
}

fn default_runs() -> u32 {
    200
}
fn default_max_turns() -> u32 {
    100
}
fn default_seed() -> u64 {
    DEFAULT_SIM_SEED
}

impl Default for BattleSimOptions {
    fn default() -> Self {
        Self {
            encounter_id: String::new(),
            runs: default_runs(),
            max_turns: default_max_turns(),
            seed: default_seed(),
            party_override: None,
            party_level: None,
            member_levels: HashMap::new(),
            skill_rotation: Vec::new(),
        }
    }
}

/// One serialized step from [`dotzuki_rules::TraceSink`] captured on the sample run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceStepReport {
    /// Synthesized runtime `EffectId`.
    pub effect_id: u32,
    /// Engine battle stack event (`DamagingHit`, `Residual`, `SwitchIn`, …).
    pub event: String,
    /// Primitive RON op executed.
    pub op: String,
    /// Relay value before the op ran.
    pub before: String,
    /// Relay value after the op ran.
    pub after: String,
}

/// Aggregated Monte Carlo battle balance report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BattleSimReport {
    /// Target encounter or enemy id simulated.
    pub encounter_id: String,
    /// Total battles simulated.
    pub runs: u32,
    /// Max turns cap per battle.
    pub max_turns: u32,
    /// Deterministic base seed used (serialized as a decimal string so 64-bit
    /// values survive JavaScript `JSON.parse` without rounding).
    #[serde(with = "u64_decimal_str")]
    pub seed: u64,
    /// Raw win count.
    pub wins: u32,
    /// Raw party-wipe loss count.
    pub wipes: u32,
    /// Raw timeout / stall count.
    pub timeouts: u32,
    /// Fraction of runs won (`0.0..=1.0`).
    pub win_rate: f64,
    /// Fraction of runs lost by party wipe (`0.0..=1.0`).
    pub wipe_rate: f64,
    /// Fraction of runs exceeding `max_turns` or stalling (`0.0..=1.0`).
    pub timeout_rate: f64,
    /// Minimum turns taken across all runs.
    pub turns_min: u32,
    /// Mean turns taken across all runs.
    pub turns_avg: f64,
    /// Median (P50) turns taken.
    pub turns_p50: u32,
    /// 95th-percentile turns taken.
    pub turns_p95: u32,
    /// Maximum turns taken across all runs.
    pub turns_max: u32,
    /// Mean remaining total party HP percentage (`0.0..=100.0`) across runs.
    pub avg_remaining_hp_pct: f64,
    /// Total times each skill id (or `"item:<label>"` / `"switch:<name>"`) was used.
    pub skill_usage_counts: BTreeMap<String, u32>,
    /// Automated balance heuristic warnings.
    pub balance_warnings: Vec<String>,
    /// Narration lines from the sample run (run 0).
    pub sample_log: Vec<String>,
    /// `dotzuki_rules` effect-stack interpreter trace from the sample run (run 0).
    pub sample_trace: Vec<TraceStepReport>,
}

/// Mix a base seed and run index via SplitMix64 so adjacent runs get
/// uncorrelated `XorshiftRng` streams.
fn run_seed(base: u64, run_idx: u32) -> u64 {
    let mut z = base.wrapping_add((run_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let out = z ^ (z >> 31);
    if out == 0 {
        0x9E37_79B9_7F4A_7C15
    } else {
        out
    }
}

/// Load the project's type chart for player-side heuristic skill scoring.
fn load_project_chart(project: &LoadedProject) -> TypeChart {
    let Some(section) = &project.manifest().battle else {
        return TypeChart::default();
    };
    let rules_rel = section.rules.as_deref().unwrap_or(DEFAULT_RULES_FILE);
    let rules_rel = join_path("", rules_rel);
    let Ok(bytes) = project.files().read_bytes(&rules_rel) else {
        return TypeChart::default();
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return TypeChart::default();
    };
    dotzuki_rules::Ruleset::from_ron(text)
        .map(|r| TypeChart::from_ruleset(&r))
        .unwrap_or_default()
}

/// Verify `target_id` actually names an encounter or enemy record (preventing
/// silent fallback to the first enemy record when an agent typos an ID).
fn verify_battle_target_exists(project: &LoadedProject, target_id: &str) -> Result<()> {
    if target_id.trim().is_empty() {
        bail!("encounter_id must not be empty");
    }
    let section = project
        .manifest()
        .battle
        .as_ref()
        .context("manifest has no battle section")?;
    if let Some(enc) = &section.encounters {
        if let Some(dir) = project.table_dir_rel(&enc.table) {
            if project.records.contains(&dir, target_id) {
                return Ok(());
            }
        }
    }
    if let Some(enemies) = &section.enemies {
        if let Some(dir) = project.table_dir_rel(&enemies.table) {
            if project.records.contains(&dir, target_id) {
                return Ok(());
            }
        }
    }
    bail!(
        "unknown encounter or enemy id '{}' — not found in battle.encounters or battle.enemies",
        target_id
    )
}

fn send_button(battle: &mut Battle, btn: GbButton) {
    let mut input = InputState::new();
    input.set_from_bitmask(btn.bit_mask());
    battle.update(&input);
}

fn drain_narration(battle: &mut Battle) {
    let mut safety = 0u32;
    while !battle.in_menu() && battle.outcome().is_none() && safety < 512 {
        send_button(battle, GbButton::A);
        safety += 1;
    }
}

fn effective_sim_roster<'a>(
    project: &'a LoadedProject,
    opts: &'a BattleSimOptions,
) -> Option<&'a [String]> {
    opts.party_override.as_deref().or_else(|| {
        project
            .manifest()
            .battle
            .as_ref()
            .and_then(|b| b.party.as_ref())
            .and_then(|p| p.starting.as_deref())
    })
}

/// Build optional initial `PartyMemberState`s and an explicit per-member level
/// override map when level overrides are supplied. Passing `hp: u32::MAX, mp: u32::MAX`
/// lets `start_with_roster_and_levels` compute grown stats and unlock `learnset`
/// skills at the requested level before clamping HP/MP to full max pools.
fn build_level_overrides(
    setup: &BattleSetup,
    opts: &BattleSimOptions,
    roster: Option<&[String]>,
) -> Result<(Option<Vec<PartyMemberState>>, Option<HashMap<String, u8>>)> {
    if opts.party_level.is_none() && opts.member_levels.is_empty() {
        return Ok((None, None));
    }
    let probe = setup.start_with_roster(
        &opts.encounter_id,
        Box::new(XorshiftRng::seed(1)),
        None,
        None,
        roster,
    )?;
    let mut level_map = HashMap::new();
    let states = probe
        .party()
        .iter()
        .map(|c| {
            let level = opts
                .member_levels
                .get(&c.id)
                .copied()
                .or(opts.party_level)
                .unwrap_or(c.level)
                .max(1);
            level_map.insert(c.id.clone(), level);
            PartyMemberState {
                id: c.id.clone(),
                hp: u32::MAX,
                mp: u32::MAX,
                status: None,
                level,
                level_explicit: true,
                exp: 0,
                equipment: c.equipment.clone(),
            }
        })
        .collect();
    Ok((Some(states), Some(level_map)))
}

fn find_affordable_rotation_skill(
    player: &crate::battle::Combatant,
    rotation: &[String],
    turn: u32,
) -> Option<usize> {
    if rotation.is_empty() {
        return None;
    }
    let wanted = &rotation[(turn as usize) % rotation.len()];
    player.skills.iter().position(|s| {
        (s.id == *wanted || s.name.eq_ignore_ascii_case(wanted)) && s.cost <= player.mp
    })
}

/// Choose the best skill index (`0..player.skills.len()`) for the active
/// combatant, returning `None` if no skill is currently affordable.
fn choose_skill_index(
    battle: &Battle,
    chart: &TypeChart,
    rotation: &[String],
    turn: u32,
) -> Option<usize> {
    let player = battle.player();
    let enemy = battle.enemy();

    // Explicit skill rotation override takes precedence over heuristic AI
    // (including defensive < 35% HP healing) whenever the requested skill is affordable.
    if let Some(idx) = find_affordable_rotation_skill(player, rotation, turn) {
        return Some(idx);
    }

    // Low HP (< 35%): prioritize an affordable healing skill (widen to u64 so
    // large u32 HP pools > 42,949,672 never overflow).
    let low_hp = player.max_hp > 0 && u64::from(player.hp) * 100 < u64::from(player.max_hp) * 35;
    if low_hp {
        if let Some((idx, _)) = player
            .skills
            .iter()
            .enumerate()
            .filter(|(_, s)| s.cost <= player.mp && s.category == SkillCategory::Heal)
            .max_by_key(|(_, s)| s.power)
        {
            return Some(idx);
        }
    }

    // Smart tactical scoring across all affordable skills.
    player
        .skills
        .iter()
        .enumerate()
        .filter(|(_, s)| s.cost <= player.mp)
        .max_by(|(ia, a), (ib, b)| {
            let score = |s: &crate::battle::Skill| -> f64 {
                let acc = (s.accuracy.min(100) as f64) / 100.0;
                match s.category {
                    SkillCategory::Heal => {
                        if u64::from(player.hp) * 100 < u64::from(player.max_hp) * 50 {
                            (s.power.max(1) as f64) * 1.1
                        } else {
                            0.1
                        }
                    }
                    SkillCategory::Buff | SkillCategory::Debuff => {
                        if turn == 0 && u64::from(player.hp) * 100 >= u64::from(player.max_hp) * 70
                        {
                            22.0 * acc
                        } else {
                            2.0 * acc
                        }
                    }
                    SkillCategory::Damage => {
                        if s.power == 0 && s.ron {
                            if enemy.status.is_none() && turn == 0 {
                                28.0 * acc
                            } else {
                                1.5 * acc
                            }
                        } else {
                            let (num, den) =
                                chart.mult(s.element.as_deref(), enemy.element.as_deref());
                            let mult = (num as f64) / (den.max(1) as f64);
                            (s.power.max(1) as f64) * mult * acc
                        }
                    }
                }
            };
            score(a)
                .partial_cmp(&score(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| ib.cmp(ia)) // ties prefer earlier skill
        })
        .map(|(idx, _)| idx)
}

fn move_cursor_to(battle: &mut Battle, target_idx: usize, len: usize) {
    if len == 0 {
        return;
    }
    let cur = battle.cursor() % len;
    let steps = (target_idx + len - cur) % len;
    for _ in 0..steps {
        send_button(battle, GbButton::Down);
    }
}

/// Run `opts.runs` automated Monte Carlo battles against `opts.encounter_id`
/// and return structured balance metrics, warnings, and a sample trace.
pub fn simulate_battle(
    project: &LoadedProject,
    opts: &BattleSimOptions,
) -> Result<BattleSimReport> {
    verify_battle_target_exists(project, &opts.encounter_id)?;
    let setup = BattleSetup::from_project_headless(project)?;
    let chart = load_project_chart(project);
    let runs = opts.runs.max(1);
    let max_turns = opts.max_turns.max(1);
    let roster = effective_sim_roster(project, opts);
    let (party_template, level_overrides) = build_level_overrides(&setup, opts, roster)?;

    let mut wins = 0u32;
    let mut wipes = 0u32;
    let mut timeouts = 0u32;
    let mut turn_counts = Vec::with_capacity(runs as usize);
    let mut total_hp_pct_sum = 0.0f64;
    let mut skill_usage_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut mp_exhaustion_combatant: Option<String> = None;
    let mut sample_log = Vec::new();
    let mut sample_trace = Vec::new();

    struct TraceCleanupGuard;
    impl Drop for TraceCleanupGuard {
        fn drop(&mut self) {
            let _ = dotzuki_rules::take_trace();
        }
    }
    let _trace_guard = TraceCleanupGuard;

    for run_idx in 0..runs {
        let rng = Box::new(XorshiftRng::seed(run_seed(opts.seed, run_idx)));
        let mut battle = setup.start_with_roster_and_levels(
            &opts.encounter_id,
            rng,
            party_template.as_deref(),
            None,
            roster,
            level_overrides.as_ref(),
            None,
        )?;
        if run_idx == 0 {
            let _ = dotzuki_rules::take_trace();
            dotzuki_rules::enable_trace();
        }
        battle.begin();
        drain_narration(&mut battle);

        let mut turns = 0u32;
        let mut stalled = false;

        while battle.outcome().is_none() && turns < max_turns {
            drain_narration(&mut battle);
            if battle.outcome().is_some() {
                break;
            }

            let root_items = battle.menu_items();
            if root_items.is_empty() {
                break;
            }

            // ForcedSwitch menu: first item is not "Fight" (party labels instead).
            if root_items[0] != "Fight" {
                let selectable = root_items.iter().position(|s| !s.starts_with("× "));
                if let Some(idx) = selectable {
                    move_cursor_to(&mut battle, idx, root_items.len());
                    send_button(&mut battle, GbButton::A);
                    drain_narration(&mut battle);
                    continue;
                } else {
                    stalled = true;
                    break;
                }
            }

            let player = battle.player();
            let has_explicit_rotation_move =
                find_affordable_rotation_skill(player, &opts.skill_rotation, turns).is_some();
            let low_hp =
                player.max_hp > 0 && u64::from(player.hp) * 100 < u64::from(player.max_hp) * 35;
            let has_heal_skill = player
                .skills
                .iter()
                .any(|s| s.cost <= player.mp && s.category == SkillCategory::Heal);
            let item_menu_pos = root_items.iter().position(|s| s == "Item");

            // Try using a battle HP-healing item when HP < 35%, no heal skill is available,
            // and no explicit affordable rotation move overrides the turn's action.
            let mut acted = false;
            if !has_explicit_rotation_move && low_hp && !has_heal_skill {
                if let Some(item_pos) = item_menu_pos {
                    // Pick the highest-HP-restoring non-revive item in the stocked item list.
                    let best_heal_item = battle
                        .usable_battle_items()
                        .into_iter()
                        .enumerate()
                        .filter(|(_, item)| item.heal > 0 && !item.revive)
                        .max_by_key(|(_, item)| item.heal)
                        .map(|(idx, item)| (idx, item.name.clone()));

                    if let Some((heal_idx, item_name)) = best_heal_item {
                        move_cursor_to(&mut battle, item_pos, root_items.len());
                        send_button(&mut battle, GbButton::A);
                        let item_entries = battle.menu_items();
                        if heal_idx < item_entries.len() {
                            move_cursor_to(&mut battle, heal_idx, item_entries.len());
                            let log_len_before = battle.log().len();
                            send_button(&mut battle, GbButton::A);
                            // In multi-member parties, `Phase::ItemTarget` opens: target the
                            // injured active fighter (`battle.active_index()`) directly.
                            if battle.in_menu() {
                                let targets = battle.menu_items();
                                let active_idx = battle.active_index();
                                let target_idx = if active_idx < targets.len()
                                    && !targets[active_idx].starts_with("× ")
                                {
                                    Some(active_idx)
                                } else {
                                    battle
                                        .party()
                                        .iter()
                                        .enumerate()
                                        .find(|(i, c)| {
                                            c.hp > 0
                                                && c.hp < c.max_hp
                                                && *i < targets.len()
                                                && !targets[*i].starts_with("× ")
                                        })
                                        .map(|(i, _)| i)
                                };
                                if let Some(t_idx) = target_idx {
                                    move_cursor_to(&mut battle, t_idx, targets.len());
                                    send_button(&mut battle, GbButton::A);
                                    *skill_usage_counts
                                        .entry(format!("item:{item_name}"))
                                        .or_insert(0) += 1;
                                    turns += 1;
                                    acted = true;
                                } else {
                                    send_button(&mut battle, GbButton::B); // back to Items
                                    send_button(&mut battle, GbButton::B); // back to Root
                                }
                            } else {
                                let ineffective = battle.log()[log_len_before..]
                                    .iter()
                                    .any(|l| l.contains("won't have any effect"));
                                drain_narration(&mut battle);
                                if !ineffective {
                                    *skill_usage_counts
                                        .entry(format!("item:{item_name}"))
                                        .or_insert(0) += 1;
                                    turns += 1;
                                    acted = true;
                                }
                            }
                        } else {
                            send_button(&mut battle, GbButton::B);
                        }
                    }
                }
            }

            if acted {
                drain_narration(&mut battle);
                continue;
            }

            // Pick a skill via heuristic / rotation.
            if let Some(skill_idx) =
                choose_skill_index(&battle, &chart, &opts.skill_rotation, turns)
            {
                let skill_id = battle.player().skills[skill_idx].id.clone();
                let skill_count = battle.player().skills.len();
                // Root -> Fight (index 0)
                move_cursor_to(&mut battle, 0, root_items.len());
                send_button(&mut battle, GbButton::A);
                move_cursor_to(&mut battle, skill_idx, skill_count);
                send_button(&mut battle, GbButton::A);
                *skill_usage_counts.entry(skill_id).or_insert(0) += 1;
                turns += 1;
                drain_narration(&mut battle);
            } else {
                // Active combatant has no affordable skill! Check if we can switch to a
                // living teammate who still has affordable skills.
                let active = battle.active_index();
                let switch_target = battle.party().iter().enumerate().position(|(i, c)| {
                    i != active && c.hp > 0 && c.skills.iter().any(|s| s.cost <= c.mp)
                });
                if let Some(target_idx) = switch_target {
                    move_cursor_to(&mut battle, 1, root_items.len()); // Party
                    send_button(&mut battle, GbButton::A);
                    let party_len = battle.party().len();
                    move_cursor_to(&mut battle, target_idx, party_len);
                    let ally_id = battle.party()[target_idx].id.clone();
                    send_button(&mut battle, GbButton::A);
                    *skill_usage_counts
                        .entry(format!("switch:{ally_id}"))
                        .or_insert(0) += 1;
                    turns += 1;
                    drain_narration(&mut battle);
                } else {
                    if mp_exhaustion_combatant.is_none() {
                        mp_exhaustion_combatant = Some(battle.player().id.clone());
                    }
                    stalled = true;
                    break;
                }
            }
        }

        if run_idx == 0 {
            sample_log = battle.log().iter().take(80).cloned().collect();
            if let Some(sink) = dotzuki_rules::take_trace() {
                sample_trace = sink
                    .events
                    .into_iter()
                    .map(|ev| TraceStepReport {
                        effect_id: ev.effect.0,
                        event: format!("{:?}", ev.event),
                        op: format!("{:?}", ev.op),
                        before: format!("{:?}", ev.before),
                        after: format!("{:?}", ev.after),
                    })
                    .collect();
            }
        }

        match battle.outcome() {
            Some(BattleOutcome::Win) => wins += 1,
            Some(BattleOutcome::Lose) => wipes += 1,
            Some(BattleOutcome::Run) | None => {
                let _ = stalled;
                timeouts += 1;
            }
        }

        let (rem_hp, max_hp) = battle.party().iter().fold((0u64, 0u64), |(h, m), c| {
            (h + c.hp as u64, m + c.max_hp as u64)
        });
        if max_hp > 0 {
            total_hp_pct_sum += (rem_hp as f64 / max_hp as f64) * 100.0;
        }
        turn_counts.push(turns);
    }

    turn_counts.sort_unstable();
    let turns_min = turn_counts.first().copied().unwrap_or(0);
    let turns_max = turn_counts.last().copied().unwrap_or(0);
    let turns_sum: u64 = turn_counts.iter().map(|&t| t as u64).sum();
    let turns_avg = turns_sum as f64 / runs as f64;
    let p_idx = |pct: f64| -> usize {
        let idx = ((turn_counts.len() as f64 - 1.0) * pct).round() as usize;
        idx.min(turn_counts.len().saturating_sub(1))
    };
    let turns_p50 = turn_counts.get(p_idx(0.50)).copied().unwrap_or(0);
    let turns_p95 = turn_counts.get(p_idx(0.95)).copied().unwrap_or(0);

    let win_rate = wins as f64 / runs as f64;
    let wipe_rate = wipes as f64 / runs as f64;
    let timeout_rate = timeouts as f64 / runs as f64;
    let avg_remaining_hp_pct = total_hp_pct_sum / runs as f64;

    let mut balance_warnings = Vec::new();
    if wins == 0 {
        balance_warnings.push("Win rate 0% — encounter likely overtuned".to_string());
    } else if win_rate < 0.30 {
        balance_warnings.push(format!(
            "Low win rate ({:.1}%) — encounter may be overly punishing",
            win_rate * 100.0
        ));
    }
    if win_rate >= 0.98 && turns_avg <= 1.2 {
        balance_warnings.push(format!(
            "Avg TTK {:.1} turns — trivial encounter",
            turns_avg
        ));
    }
    if win_rate >= 0.95 && avg_remaining_hp_pct >= 92.0 && turns_avg <= 2.0 {
        balance_warnings.push(format!(
            "Party finishes at {:.1}% HP on average — negligible resource pressure",
            avg_remaining_hp_pct
        ));
    }
    if turns_avg > 25.0 {
        balance_warnings.push(format!(
            "High average duration ({:.1} turns) — encounter may feel spongey",
            turns_avg
        ));
    }
    if timeout_rate > 0.05 {
        balance_warnings.push(format!(
            "Timeout > 5% ({:.1}%) — possible stall loop",
            timeout_rate * 100.0
        ));
    }
    if let Some(combatant_id) = mp_exhaustion_combatant {
        balance_warnings.push(format!(
            "Combatant '{combatant_id}' ran out of MP with no 0-cost fallback skill — add a 0-cost basic attack skill"
        ));
    }

    Ok(BattleSimReport {
        encounter_id: opts.encounter_id.clone(),
        runs,
        max_turns,
        seed: opts.seed,
        wins,
        wipes,
        timeouts,
        win_rate,
        wipe_rate,
        timeout_rate,
        turns_min,
        turns_avg,
        turns_p50,
        turns_p95,
        turns_max,
        avg_remaining_hp_pct,
        skill_usage_counts,
        balance_warnings,
        sample_log,
        sample_trace,
    })
}

// ── Scripted Headless Playtest & State Oracle ───────────────────────────────

/// A single high-level input step for [`run_playtest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlaytestStep {
    /// Advance `frames` idle frames with no buttons held.
    Frames { frames: u32 },
    /// Tap `mask` for 1 frame followed by `settle_frames` idle frames (default 1)
    /// so consecutive `press:A` steps register distinct `just_pressed` edges.
    Press { mask: u16, settle_frames: u32 },
    /// Hold `mask` continuously for `frames` frames.
    Hold { mask: u16, frames: u32 },
    /// Step `tiles` tiles in `mask` direction, counting actual actor tile steps
    /// (adapting automatically to 16px, 24px, or 32px map tile sizes and walk/run speed).
    Move { mask: u16, tiles: u32 },
    /// Advance `frames` frames, tapping `A` every `cadence` frames (default 15)
    /// to page through dialogue/choices automatically.
    AutoAdvance { frames: u32, cadence: u32 },
}

/// Parse a `+`-joined button chord (`"A"`, `"Right"`, `"Down+B"`, `"Start"`).
pub fn parse_button_chord(spec: &str) -> Result<u16> {
    let mut mask = 0u16;
    for part in spec.split('+') {
        let btn = match part.trim().to_ascii_lowercase().as_str() {
            "a" => GbButton::A,
            "b" => GbButton::B,
            "start" => GbButton::Start,
            "select" => GbButton::Select,
            "up" | "u" => GbButton::Up,
            "down" | "d" => GbButton::Down,
            "left" | "l" => GbButton::Left,
            "right" | "r" => GbButton::Right,
            other => bail!(
                "unknown button '{other}' (expected A, B, Start, Select, Up, Down, Left, Right)"
            ),
        };
        mask |= btn.bit_mask();
    }
    if mask == 0 {
        bail!("empty button specification");
    }
    Ok(mask)
}

/// Parse a concise step DSL string into [`PlaytestStep`]s.
///
/// Supported step tokens (separated by `,`, `;`, or newlines):
/// - `frames:60` / `wait:60`
/// - `press:A` / `tap:A` / `press:A:4`
/// - `hold:Right:16` / `hold:Down+B:32`
/// - `move:Right:3` (holds direction for `3 * 16` frames)
/// - `auto_advance:120` / `auto:120` / `auto_advance:120:20`
pub fn parse_playtest_steps(spec: &str) -> Result<Vec<PlaytestStep>> {
    let mut out = Vec::new();
    for raw in spec.split([',', ';', '\n']) {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let parts: Vec<&str> = token.split(':').map(str::trim).collect();
        match parts[0].to_ascii_lowercase().as_str() {
            "frames" | "wait" => {
                if parts.len() != 2 {
                    bail!("expected 'frames:<N>', got '{token}'");
                }
                let frames: u32 = parts[1]
                    .parse()
                    .with_context(|| format!("invalid frame count in '{token}'"))?;
                out.push(PlaytestStep::Frames { frames });
            }
            "press" | "tap" => {
                if parts.len() < 2 || parts.len() > 3 {
                    bail!("expected 'press:<Button>[:<settle_frames>]', got '{token}'");
                }
                let mask = parse_button_chord(parts[1])?;
                let settle_frames = if parts.len() == 3 {
                    parts[2]
                        .parse()
                        .with_context(|| format!("invalid settle frames in '{token}'"))?
                } else {
                    1
                };
                out.push(PlaytestStep::Press {
                    mask,
                    settle_frames,
                });
            }
            "hold" => {
                if parts.len() != 3 {
                    bail!("expected 'hold:<Button>:<frames>', got '{token}'");
                }
                let mask = parse_button_chord(parts[1])?;
                let frames: u32 = parts[2]
                    .parse()
                    .with_context(|| format!("invalid frame count in '{token}'"))?;
                out.push(PlaytestStep::Hold { mask, frames });
            }
            "move" | "walk" => {
                if parts.len() != 3 {
                    bail!("expected 'move:<Direction>:<tiles>', got '{token}'");
                }
                let mask = parse_button_chord(parts[1])?;
                let tiles: u32 = parts[2]
                    .parse()
                    .with_context(|| format!("invalid tile count in '{token}'"))?;
                out.push(PlaytestStep::Move { mask, tiles });
            }
            "auto_advance" | "auto" => {
                if parts.len() < 2 || parts.len() > 3 {
                    bail!("expected 'auto_advance:<frames>[:<cadence>]', got '{token}'");
                }
                let frames: u32 = parts[1]
                    .parse()
                    .with_context(|| format!("invalid frame count in '{token}'"))?;
                let cadence = if parts.len() == 3 {
                    parts[2]
                        .parse()
                        .with_context(|| format!("invalid cadence in '{token}'"))?
                } else {
                    15
                };
                out.push(PlaytestStep::AutoAdvance { frames, cadence });
            }
            _ => bail!(
                "unknown playtest step '{token}' (expected frames:N, press:BTN, hold:BTN:N, move:DIR:TILES, or auto_advance:N)"
            ),
        }
    }
    Ok(out)
}

/// Framebuffer pixel statistics used to detect blank-screen or stuck-fade bugs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PixelStats {
    pub width: u32,
    pub height: u32,
    pub non_black_pixels: u32,
    pub total_pixels: u32,
    pub non_black_pixel_ratio: f64,
    pub distinct_colors_sampled: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blank_screen_warning: Option<String>,
}

/// Compute [`PixelStats`] over a rendered [`FrameBuffer`].
pub fn analyze_framebuffer(fb: &FrameBuffer) -> PixelStats {
    let total_pixels = fb.width() * fb.height();
    let mut non_black_pixels = 0u32;
    let mut sampled_colors = std::collections::HashSet::new();
    for (idx, px) in fb.data.chunks_exact(4).enumerate() {
        if px[0] > 4 || px[1] > 4 || px[2] > 4 {
            non_black_pixels += 1;
        }
        if idx % 13 == 0 {
            sampled_colors.insert([px[0] >> 2, px[1] >> 2, px[2] >> 2]);
        }
    }
    let non_black_pixel_ratio = if total_pixels == 0 {
        0.0
    } else {
        non_black_pixels as f64 / total_pixels as f64
    };
    let blank_screen_warning = if non_black_pixel_ratio < 0.01 {
        Some(
            "Rendered frame is >99% black — possible blank-screen bug, missing tileset, or mid-fade blackout"
                .to_string(),
        )
    } else {
        None
    };
    PixelStats {
        width: fb.width(),
        height: fb.height(),
        non_black_pixels,
        total_pixels,
        non_black_pixel_ratio,
        distinct_colors_sampled: sampled_colors.len(),
        blank_screen_warning,
    }
}

/// Encode a [`FrameBuffer`] as an 8-bit RGBA PNG in memory.
pub fn encode_png_bytes(fb: &FrameBuffer) -> Result<Vec<u8>> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut buf,
        &fb.data,
        fb.width(),
        fb.height(),
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .context("failed to encode framebuffer PNG")?;
    Ok(buf.into_inner())
}

/// Options for [`run_playtest`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaytestOptions {
    /// Sequence of high-level playtest steps (defaults to `auto_advance:180` when empty).
    #[serde(default)]
    pub steps: Vec<PlaytestStep>,
    /// Optional map override (`None` boots `game.entryMap`).
    #[serde(default)]
    pub map: Option<String>,
    /// Optional starting player tile `(x, y)` override (places player in overworld).
    #[serde(default)]
    pub player_pos: Option<(i32, i32)>,
    /// UI/script language (`"en"` or `"zh"`, default `"en"`).
    #[serde(default)]
    pub lang: String,
    /// Persistent flags seeded prior to boot.
    #[serde(default)]
    pub initial_flags: HashMap<String, bool>,
    /// Persistent cross-scene variables seeded prior to boot.
    #[serde(default)]
    pub initial_vars: HashMap<String, SaveVar>,
    /// Optional deterministic RNG seed for encounters/battles during the playtest.
    #[serde(default)]
    pub seed: Option<u64>,
    /// Optional PNG output path for the final frame.
    #[serde(default)]
    pub screenshot: Option<PathBuf>,
    /// Optional directory for intermediate per-step screenshots (`step_00.png`, …).
    #[serde(default)]
    pub step_screenshots_dir: Option<PathBuf>,
    /// Optional hard cap on cumulative executed frames across all steps
    /// (including movement interpolation and map-warp settling).
    #[serde(default)]
    pub max_frames: Option<u32>,
}

/// Lower bound on the number of frames a sequence of [`PlaytestStep`]s is
/// guaranteed to execute on any map (used to fail obviously oversized scripts
/// before booting [`RunnerGame`], while [`PlaytestOptions::max_frames`] enforces
/// the exact cumulative budget during live movement and warp settling).
pub fn min_playtest_step_frames(steps: &[PlaytestStep]) -> u64 {
    let mut total = 0u64;
    for step in steps {
        let cost = match *step {
            PlaytestStep::Frames { frames } => u64::from(frames),
            PlaytestStep::Press { settle_frames, .. } => {
                1u64.saturating_add(u64::from(settle_frames))
            }
            PlaytestStep::Hold { frames, .. } => u64::from(frames),
            PlaytestStep::Move { tiles, .. } => u64::from(tiles),
            PlaytestStep::AutoAdvance { frames, .. } => u64::from(frames),
        };
        total = total.saturating_add(cost);
    }
    total
}

/// Enriched party member state in [`PlaytestSnapshot`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyMemberSnapshot {
    pub id: String,
    pub name: String,
    pub hp: u32,
    pub max_hp: u32,
    pub mp: u32,
    pub max_mp: u32,
    pub level: u8,
    pub exp: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub equipment: HashMap<String, String>,
}

/// Complete game state snapshot captured at the end of [`run_playtest`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaytestSnapshot {
    pub map: Option<String>,
    pub player: PlayerSave,
    pub money: u32,
    pub flags: BTreeMap<String, bool>,
    pub vars: BTreeMap<String, SaveVar>,
    pub party: Vec<PartyMemberSnapshot>,
    pub bag: BTreeMap<String, u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_dialogue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice_options: Option<Vec<String>>,
    pub in_battle: bool,
    pub whiteout_active: bool,
}

/// Structured result returned by [`run_playtest`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaytestReport {
    pub frames_executed: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_screenshots: Vec<String>,
    pub pixel_stats: PixelStats,
    pub save_snapshot: PlaytestSnapshot,
}

#[cfg(not(target_arch = "wasm32"))]
struct TempSaveGuard(PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl TempSaveGuard {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "dotzuki-playtest-save-{}-{n}.json",
            std::process::id()
        ));
        for slot in 0..crate::save::SAVE_SLOTS {
            let _ = std::fs::remove_file(crate::save::slot_path(&path, slot));
        }
        Self(path)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for TempSaveGuard {
    fn drop(&mut self) {
        for slot in 0..crate::save::SAVE_SLOTS {
            let _ = std::fs::remove_file(crate::save::slot_path(&self.0, slot));
        }
    }
}

/// Drive [`RunnerGame`] through `opts.steps`, returning both the structured
/// [`PlaytestReport`] and the raw PNG bytes of the final rendered frame.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_playtest_with_frame(
    project: LoadedProject,
    opts: &PlaytestOptions,
) -> Result<(PlaytestReport, Vec<u8>)> {
    let steps = if opts.steps.is_empty() {
        vec![PlaytestStep::AutoAdvance {
            frames: 180,
            cadence: 15,
        }]
    } else {
        opts.steps.clone()
    };
    if let Some(limit) = opts.max_frames {
        let min_frames = min_playtest_step_frames(&steps);
        if min_frames > u64::from(limit) {
            anyhow::bail!(
                "playtest step workload (at least {min_frames} frames) exceeds maximum frame budget ({limit} frames)"
            );
        }
    }

    let tmp_save = TempSaveGuard::new();
    let has_seed_state = !opts.initial_flags.is_empty()
        || !opts.initial_vars.is_empty()
        || opts.player_pos.is_some();
    let seed = has_seed_state.then(|| RunnerSeed {
        flags: opts.initial_flags.clone(),
        vars: opts.initial_vars.clone(),
        player_pos: opts.player_pos,
        completed_storylines: Default::default(),
    });

    let default_bag: BTreeMap<String, u32> = project
        .manifest()
        .battle
        .as_ref()
        .and_then(|b| b.items.as_ref())
        .map(|i| i.starting.iter().map(|(k, v)| (k.clone(), *v)).collect())
        .unwrap_or_default();

    let mut game = RunnerGame::new_with_seed(
        project,
        RunnerOptions {
            map: opts.map.clone(),
            lang: if opts.lang.is_empty() {
                "en".to_string()
            } else {
                opts.lang.clone()
            },
            watch: false,
            headless: true,
            pcm_audio: false,
            fresh: true,
            save_file: Some(tmp_save.0.clone()),
            rng_script: None,
            rng_seed: opts.seed,
            write_saves: false,
            external_saves: false,
        },
        seed,
    )?;

    let mut input = InputState::new();
    let mut frames_executed = 0u32;
    let mut step_screenshots = Vec::new();
    let max_frames = opts.max_frames;

    let tick_frame = |game: &mut RunnerGame,
                      input: &mut InputState,
                      mask: u16,
                      frames_executed: &mut u32|
     -> Result<()> {
        if let Some(limit) = max_frames {
            if *frames_executed >= limit {
                anyhow::bail!("playtest exceeded maximum frame budget ({limit} frames)");
            }
        }
        input.set_from_bitmask(mask);
        game.update(input);
        input.begin_frame();
        *frames_executed = frames_executed.saturating_add(1);
        Ok(())
    };

    for (step_idx, step) in steps.iter().enumerate() {
        match *step {
            PlaytestStep::Frames { frames } => {
                for _ in 0..frames {
                    tick_frame(&mut game, &mut input, 0, &mut frames_executed)?;
                }
            }
            PlaytestStep::Press {
                mask,
                settle_frames,
            } => {
                tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;
                for _ in 0..settle_frames {
                    tick_frame(&mut game, &mut input, 0, &mut frames_executed)?;
                }
                // Release buttons cleanly in logical input state even when
                // `settle_frames == 0`, so consecutive `press:A:0, press:A:0`
                // steps always generate distinct `just_pressed` edges.
                input.set_from_bitmask(0);
                input.begin_frame();
            }
            PlaytestStep::Hold { mask, frames } => {
                for _ in 0..frames {
                    tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;
                }
                // Release buttons cleanly at end of hold so a subsequent Press sees an edge.
                input.set_from_bitmask(0);
                input.begin_frame();
            }
            PlaytestStep::Move { mask, tiles } => {
                let settle_movement = |game: &mut RunnerGame,
                                       input: &mut InputState,
                                       frames_executed: &mut u32|
                 -> Result<()> {
                    let mut budget = game.move_settle_budget_frames();
                    let mut guard = 0u32;
                    while game.is_player_moving() {
                        // A warp transition may load a destination map with larger
                        // tile dimensions mid-fade; expand the budget dynamically.
                        budget = budget.max(game.move_settle_budget_frames());
                        if guard >= budget {
                            anyhow::bail!(
                                "playtest Move step did not finish settling movement/warp within {budget} frames"
                            );
                        }
                        tick_frame(game, input, 0, frames_executed)?;
                        guard += 1;
                    }
                    Ok(())
                };

                for _ in 0..tiles {
                    // Settle any already-interpolating step (e.g. from a preceding
                    // `hold:Right:1`) before counting or initiating a new `Move` tile.
                    settle_movement(&mut game, &mut input, &mut frames_executed)?;
                    let prev_tile = game.player_tile();
                    let prev_map = game.current_map_id().map(str::to_string);
                    let attempt_frames = game.current_tile_walk_frames();

                    tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;

                    if game.is_player_moving()
                        || game.player_tile() != prev_tile
                        || game.current_map_id().map(str::to_string) != prev_map
                    {
                        // Release directional input immediately once the 1-tile step
                        // initiates so interpolation (and any triggered warp transition)
                        // finishes cleanly without starting an extra step.
                        settle_movement(&mut game, &mut input, &mut frames_executed)?;
                    } else {
                        for _ in 1..attempt_frames {
                            tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;
                            if game.is_player_moving() || game.player_tile() != prev_tile {
                                settle_movement(&mut game, &mut input, &mut frames_executed)?;
                                break;
                            }
                        }
                    }
                }
                input.set_from_bitmask(0);
                input.begin_frame();
            }
            PlaytestStep::AutoAdvance { frames, cadence } => {
                for f in 0..frames {
                    let mask = if cadence > 0 && f % cadence == 0 {
                        GbButton::A.bit_mask()
                    } else {
                        0
                    };
                    tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;
                    // When `cadence == 1` (`auto_advance:N:1`), reset the
                    // logical previous-frame button state between frames so
                    // every frame registers a distinct `just_pressed(A)` edge.
                    if mask != 0 && cadence == 1 {
                        input.set_from_bitmask(0);
                        input.begin_frame();
                    }
                }
                input.set_from_bitmask(0);
                input.begin_frame();
            }
        }

        if let Some(dir) = &opts.step_screenshots_dir {
            let (sw, sh) = game.screen_size();
            let mut step_fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
            game.draw(&mut step_fb);
            let step_path = dir.join(format!("step_{step_idx:02}.png"));
            crate::headless::save_png(&step_fb, &step_path)?;
            step_screenshots.push(step_path.display().to_string());
        }
    }

    let (sw, sh) = game.screen_size();
    let mut fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
    game.draw(&mut fb);

    let screenshot_path = if let Some(path) = &opts.screenshot {
        crate::headless::save_png(&fb, path)?;
        Some(path.display().to_string())
    } else {
        None
    };
    let png_bytes = encode_png_bytes(&fb)?;
    let pixel_stats = analyze_framebuffer(&fb);

    // Capture the live in-memory state directly (slot-independent, zero disk I/O),
    // preferring live battle combatants & inventory whenever a battle is active.
    let captured_save = game.snapshot_save();

    let player = captured_save.player.clone();
    let flags: BTreeMap<String, bool> = captured_save
        .flags
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    let vars: BTreeMap<String, SaveVar> = captured_save
        .vars
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let bag: BTreeMap<String, u32> = if let Some(live_battle) = game.battle() {
        live_battle
            .inventory()
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect()
    } else if let Some(inv) = captured_save.inventory.as_ref() {
        inv.iter().map(|(k, v)| (k.clone(), *v)).collect()
    } else {
        default_bag
    };

    let party = if let Some(live_battle) = game.battle() {
        live_battle
            .party()
            .iter()
            .map(|c| PartyMemberSnapshot {
                id: c.id.clone(),
                name: c.name.clone(),
                hp: c.hp,
                max_hp: c.max_hp,
                mp: c.mp,
                max_mp: c.max_mp,
                level: c.level,
                exp: c.exp,
                status: c.status.clone(),
                equipment: c.equipment.clone(),
            })
            .collect()
    } else {
        game.live_party_info()
            .into_iter()
            .map(|m| PartyMemberSnapshot {
                id: m.id,
                name: m.name,
                hp: m.hp,
                max_hp: m.max_hp,
                mp: m.mp,
                max_mp: m.max_mp,
                level: m.level,
                exp: m.exp,
                status: m.status,
                equipment: m.equipment,
            })
            .collect()
    };

    let save_snapshot = PlaytestSnapshot {
        map: game.current_map_id().map(str::to_string),
        player,
        money: game.money(),
        flags,
        vars,
        party,
        bag,
        active_dialogue: game.dialogue_text().map(str::to_string),
        choice_options: game.choice_options().map(|opts| opts.to_vec()),
        in_battle: game.battle().is_some(),
        whiteout_active: game.whiteout_active(),
    };

    let report = PlaytestReport {
        frames_executed,
        screenshot_path,
        step_screenshots,
        pixel_stats,
        save_snapshot,
    };
    Ok((report, png_bytes))
}

/// Convenience wrapper returning only the [`PlaytestReport`].
#[cfg(not(target_arch = "wasm32"))]
pub fn run_playtest(project: LoadedProject, opts: &PlaytestOptions) -> Result<PlaytestReport> {
    let (report, _) = run_playtest_with_frame(project, opts)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::MemoryFiles;
    use std::sync::Arc;

    fn tileset_png_bytes() -> Vec<u8> {
        let mut img = image::RgbaImage::new(32, 16);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = if x < 16 {
                image::Rgba([0x4c, 0xa6, 0x52, 0xff])
            } else {
                image::Rgba([0x8a, 0x64, (y as u8) * 8 + 0x38, 0xff])
            };
        }
        let mut cur = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut cur, image::ImageFormat::Png)
            .unwrap();
        cur.into_inner()
    }

    fn build_sim_project(
        enemy_hp: u32,
        enemy_atk: u32,
        hero_skills: serde_json::Value,
    ) -> LoadedProject {
        let manifest = serde_json::json!({
            "name": "SimTest",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "config": { "mapsDir": "maps" } },
                { "id": "story", "type": "story", "config": { "scenesDir": "maps" } },
                { "id": "data", "type": "data", "config": {
                    "tables": [
                        { "id": "heroes", "dir": "heroes", "fields": ["name", "hp", "mp", "atk", "def", "spd", "element", "skills"] },
                        { "id": "monsters", "dir": "monsters", "fields": ["name", "hp", "mp", "atk", "def", "spd", "element", "skills"] },
                        { "id": "encounters", "dir": "encounters", "fields": ["name", "enemies", "trainer", "money"] },
                        { "id": "spells", "dir": "spells", "fields": ["name", "type", "element", "power", "mpCost", "accuracy"] },
                        { "id": "items", "dir": "items", "fields": ["name", "healHp", "price"] }
                    ]
                }}
            ],
            "game": { "entryMap": "Town", "scenesDir": "assets/scenes" },
            "battle": {
                "party": { "table": "heroes" },
                "enemies": { "table": "monsters" },
                "encounters": { "table": "encounters" },
                "skills": { "table": "spells" },
                "resource": "mp",
                "rules": "data/rules.ron",
                "items": { "table": "items", "healField": "healHp", "starting": { "potion": 2 } },
                "levels": { "growth": 0.10 }
            }
        });

        let rules_ron = r#"Ruleset(
            stats: ["hp", "attack", "defense", "speed"],
            types: ["Fire", "Ice", "None"],
            resources: ["mp"],
            type_chart: [
                ( atk: "Fire", def: "Ice", mult: [2, 1] ),
            ],
            effects: [
                Effect(id: "venom-sting", kind: Move, power: 20, accuracy: 100, type: "None", hooks: [
                    Hook(on: "DamagingHit", chance: [100, 100], do: [
                        InflictStatus(status: "poison", target: Target),
                    ]),
                ]),
                Effect(id: "poison", kind: Status, hooks: [
                    Hook(on: "Residual", do: [
                        DamageFraction(num: 1, den: 8, of: MaxHp, target: Target),
                    ]),
                ]),
            ],
        )"#;

        let tmx = serde_json::json!({
            "width": 6, "height": 6, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 6, "height": 6, "data": vec![1; 36] },
                { "name": "collision", "width": 6, "height": 6, "data": vec![0; 36] }
            ]
        });

        let town_scene = "game_scene Town {\n    @storyline(\"intro\") {\n        @trigger(map = \"Town\", on_enter = true)\n        @speaker(\"Guide\") {\n            \"Welcome to SimTest!\"\n        }\n        @command(\"setFlag\", \"BOOTED_TOWN\")\n    }\n}\n";

        let files = HashMap::from([
            (
                ".dotzuki-editor.json".to_string(),
                serde_json::to_vec_pretty(&manifest).unwrap(),
            ),
            ("data/rules.ron".to_string(), rules_ron.as_bytes().to_vec()),
            (
                "data/heroes/aria.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "aria", "name": "Aria",
                    "hp": 100, "mp": 24, "atk": 22, "def": 14, "spd": 15,
                    "element": "Fire", "skills": hero_skills
                }))
                .unwrap(),
            ),
            (
                "data/monsters/golem.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "golem", "name": "Ice Golem",
                    "hp": enemy_hp, "mp": 0, "atk": enemy_atk, "def": 10, "spd": 8,
                    "element": "Ice", "skills": ["tackle"]
                }))
                .unwrap(),
            ),
            (
                "data/encounters/boss-pack.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "boss-pack", "name": "Boss Pack",
                    "enemies": ["golem"], "trainer": true, "money": 50
                }))
                .unwrap(),
            ),
            (
                "data/spells/slash.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "slash", "name": "Slash", "type": "Attack",
                    "element": "None", "power": 35, "mpCost": 0, "accuracy": 100
                }))
                .unwrap(),
            ),
            (
                "data/spells/fire-bolt.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "fire-bolt", "name": "Fire Bolt", "type": "Attack",
                    "element": "Fire", "power": 50, "mpCost": 8, "accuracy": 100
                }))
                .unwrap(),
            ),
            (
                "data/spells/venom-sting.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "venom-sting", "name": "Venom Sting", "type": "Attack",
                    "element": "None", "power": 20, "mpCost": 0, "accuracy": 100
                }))
                .unwrap(),
            ),
            (
                "data/spells/tackle.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "tackle", "name": "Tackle", "type": "Attack",
                    "element": "None", "power": 30, "mpCost": 0, "accuracy": 100
                }))
                .unwrap(),
            ),
            (
                "data/items/potion.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "potion", "name": "Potion", "healHp": 60, "price": 20
                }))
                .unwrap(),
            ),
            (
                "data/maps/Town/map.tmx.json".to_string(),
                serde_json::to_vec(&tmx).unwrap(),
            ),
            (
                "data/maps/Town/tileset.png".to_string(),
                tileset_png_bytes(),
            ),
            (
                "data/maps/Town/script.scene".to_string(),
                town_scene.as_bytes().to_vec(),
            ),
            (
                "assets/scenes/main.scene".to_string(),
                b"game_scene Main { @storylines {} }".to_vec(),
            ),
        ]);

        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).expect("load sim project")
    }

    #[test]
    fn simulate_battle_is_deterministic_and_prefers_super_effective_skill() {
        let project = build_sim_project(
            90,
            14,
            serde_json::json!(["slash", "fire-bolt", "venom-sting"]),
        );
        let opts = BattleSimOptions {
            encounter_id: "boss-pack".to_string(),
            runs: 40,
            max_turns: 30,
            seed: 42,
            ..Default::default()
        };
        let r1 = simulate_battle(&project, &opts).unwrap();
        let r2 = simulate_battle(&project, &opts).unwrap();
        assert_eq!(r1.wins, r2.wins);
        assert_eq!(r1.turns_avg, r2.turns_avg);
        assert_eq!(r1.skill_usage_counts, r2.skill_usage_counts);
        assert!(r1.win_rate > 0.9, "expected high win rate: {r1:?}");
        // Fire Bolt is 2x super-effective against Ice Golem (100 eff power vs 35 Slash).
        assert!(
            r1.skill_usage_counts.get("fire-bolt").copied().unwrap_or(0) > 0,
            "AI should pick super-effective fire-bolt: {:?}",
            r1.skill_usage_counts
        );
    }

    #[test]
    fn simulate_battle_captures_ron_hook_trace_and_warns_on_overtuned_or_trivial() {
        // Force venom-sting rotation to verify RON hook trace capture.
        let project = build_sim_project(80, 10, serde_json::json!(["venom-sting"]));
        let traced = simulate_battle(
            &project,
            &BattleSimOptions {
                encounter_id: "golem".to_string(),
                runs: 10,
                skill_rotation: vec!["venom-sting".to_string()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            !traced.sample_trace.is_empty(),
            "expected RON hook trace events from venom-sting/poison"
        );
        assert!(
            traced
                .sample_trace
                .iter()
                .any(|t| t.op.contains("InflictStatus") || t.op.contains("DamageFraction")),
            "{:?}",
            traced.sample_trace
        );

        // Trivial 1-HP enemy -> avg TTK 1.0 warning.
        let trivial_proj = build_sim_project(1, 1, serde_json::json!(["slash"]));
        let trivial = simulate_battle(
            &trivial_proj,
            &BattleSimOptions {
                encounter_id: "golem".to_string(),
                runs: 20,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(trivial.win_rate, 1.0);
        assert!(
            trivial
                .balance_warnings
                .iter()
                .any(|w| w.contains("trivial encounter")),
            "{:?}",
            trivial.balance_warnings
        );

        // Overtuned 9999-HP / 999-ATK enemy -> 0% win rate warning.
        let overtuned_proj = build_sim_project(9999, 999, serde_json::json!(["slash"]));
        let overtuned = simulate_battle(
            &overtuned_proj,
            &BattleSimOptions {
                encounter_id: "golem".to_string(),
                runs: 20,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(overtuned.win_rate, 0.0);
        assert!(
            overtuned
                .balance_warnings
                .iter()
                .any(|w| w.contains("Win rate 0%")),
            "{:?}",
            overtuned.balance_warnings
        );
    }

    #[test]
    fn simulate_battle_detects_mp_exhaustion_stall_and_unknown_id() {
        // Hero ONLY knows fire-bolt (costs 8 MP, has 24 MP -> 3 casts) vs 5000 HP enemy.
        let project = build_sim_project(5000, 1, serde_json::json!(["fire-bolt"]));
        let report = simulate_battle(
            &project,
            &BattleSimOptions {
                encounter_id: "golem".to_string(),
                runs: 5,
                max_turns: 20,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(report.timeouts, 5);
        assert!(
            report
                .balance_warnings
                .iter()
                .any(|w| w.contains("ran out of MP")),
            "{:?}",
            report.balance_warnings
        );

        // Unknown encounter/enemy ID errors cleanly instead of silently falling back.
        let err = simulate_battle(
            &project,
            &BattleSimOptions {
                encounter_id: "no-such-boss".to_string(),
                runs: 5,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("no-such-boss"), "{err}");
    }

    #[test]
    fn playtest_steps_parse_and_drive_runner_with_state_and_pixels() {
        let steps =
            parse_playtest_steps("frames:10, press:A, hold:Right:16, move:Down:1, auto_advance:30")
                .unwrap();
        assert_eq!(steps.len(), 5);

        let project = build_sim_project(50, 8, serde_json::json!(["slash"]));
        let (report, png) = run_playtest_with_frame(
            project,
            &PlaytestOptions {
                steps,
                initial_flags: HashMap::from([("SEEDED_FLAG".to_string(), true)]),
                seed: Some(123),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(report.frames_executed > 50);
        assert!(!png.is_empty());
        assert_eq!(&png[0..4], b"\x89PNG");
        assert!(
            report.pixel_stats.non_black_pixel_ratio > 0.1,
            "expected non-black rendered map pixels: {:?}",
            report.pixel_stats
        );
        assert!(report.pixel_stats.blank_screen_warning.is_none());
        assert_eq!(report.save_snapshot.map.as_deref(), Some("Town"));
        assert_eq!(
            report.save_snapshot.flags.get("SEEDED_FLAG"),
            Some(&true),
            "seeded flag preserved"
        );
        assert_eq!(
            report.save_snapshot.flags.get("BOOTED_TOWN"),
            Some(&true),
            "on_enter storyline advanced and set BOOTED_TOWN"
        );
        assert_eq!(report.save_snapshot.party.len(), 1);
        assert_eq!(report.save_snapshot.party[0].id, "aria");
    }

    #[test]
    fn playtest_with_seeded_state_bypasses_title_screen_and_honors_screen_size() {
        let vs_dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/vertical-slice");
        let project = LoadedProject::load(&vs_dir).unwrap();
        let (report, png) = run_playtest_with_frame(
            project,
            &PlaytestOptions {
                steps: parse_playtest_steps("frames:10").unwrap(),
                player_pos: Some((12, 8)),
                initial_flags: HashMap::from([("HOMETOWN_INTRO_DONE".to_string(), true)]),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(!png.is_empty());
        assert_eq!(report.pixel_stats.width, 320);
        assert_eq!(report.pixel_stats.height, 240);
        assert_eq!(report.save_snapshot.map.as_deref(), Some("Hometown"));
        assert_eq!(report.save_snapshot.player.x, 12);
        assert_eq!(report.save_snapshot.player.y, 8);
        assert_eq!(
            report.save_snapshot.flags.get("HOMETOWN_INTRO_DONE"),
            Some(&true)
        );
    }

    #[test]
    fn playtest_applies_seed_vars_before_opening_and_reports_live_battle_state() {
        // Project with `titleScreen: true` whose `on_enter` storyline branches on
        // a seeded variable BEFORE suspending in a battle!
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Seed & Live Battle Sim",
                "dataRoot": "./data",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps" } },
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] },
                                { "id": "items", "dir": "items", "fields": [] }
                            ]
                        }
                    }
                ],
                "game": { "entryMap": "Arena", "titleScreen": true, "screenWidth": 400, "screenHeight": 240 },
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" },
                    "items": { "table": "items", "starting": { "antidote": 2, "potion": 2 } }
                }
            }))
            .unwrap(),
        );
        files.insert(
            "data/heroes/aria.json".into(),
            br#"{"id":"aria","name":"Aria","hp":20,"attack":12,"defense":8,"speed":15,"skills":["poke"]}"#.to_vec(),
        );
        files.insert(
            "data/heroes/bryn.json".into(),
            br#"{"id":"bryn","name":"Bryn","hp":80,"attack":14,"defense":12,"speed":10,"skills":["poke"]}"#.to_vec(),
        );
        files.insert(
            "data/monsters/boss.json".into(),
            br#"{"id":"boss","name":"Boss","hp":120,"attack":18,"defense":10,"speed":12,"skills":["smash"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/poke.json".into(),
            br#"{"id":"poke","name":"Poke","type":"damage","power":15,"accuracy":100}"#.to_vec(),
        );
        files.insert(
            "data/spells/smash.json".into(),
            br#"{"id":"smash","name":"Smash","type":"damage","power":14,"accuracy":100}"#.to_vec(),
        );
        files.insert(
            "data/items/antidote.json".into(),
            br#"{"id":"antidote","name":"Antidote","cureStatus":"poison"}"#.to_vec(),
        );
        files.insert(
            "data/items/potion.json".into(),
            br#"{"id":"potion","name":"Potion","healHp":30}"#.to_vec(),
        );
        files.insert(
            "data/maps/Arena/map.tmx.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "width": 4, "height": 4, "tilewidth": 16, "tileheight": 16,
                "tilesets": [{ "firstgid": 1, "name": "t", "tilewidth": 16, "tileheight": 16, "tilecount": 1, "columns": 1, "image": "tileset.png", "imagewidth": 16, "imageheight": 16 }],
                "layers": [{ "id": 1, "name": "ground", "type": "tilelayer", "width": 4, "height": 4, "visible": true, "opacity": 1.0, "data": [1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1] }]
            }))
            .unwrap(),
        );
        let mut tile_buf = Vec::new();
        image::write_buffer_with_format(
            &mut std::io::Cursor::new(&mut tile_buf),
            &vec![80u8; 16 * 16 * 4],
            16,
            16,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        files.insert("data/maps/Arena/tileset.png".into(), tile_buf);
        files.insert(
            "data/maps/Arena/script.scene".into(),
            br#"
game_scene Arena {
    @storyline("enter") {
        @trigger(map = "Arena", on_enter = true)
        @if (getFlag("SKIP_INTRO") && getNumVar("seedStage") == 2) {
            setFlag("SAW_SEED_BEFORE_OPENING")
        } @else {
            setFlag("TOOK_UNSEEDED_BRANCH")
        }
    }

    @storyline("fight") {
        @trigger(map = "Arena", coords = [2, 3])
        startBattle("boss")
    }
}
"#
            .to_vec(),
        );

        // #11: Battle simulator must pick `Potion` (not `Antidote`, which sorts first!)
        // and heal injured active `aria` in a 2-hero party!
        let mem = std::sync::Arc::new(crate::vfs::MemoryFiles::new(files));
        let sim_proj = LoadedProject::load_with_files(mem.clone()).unwrap();
        let sim_rep = simulate_battle(
            &sim_proj,
            &BattleSimOptions {
                encounter_id: "boss".into(),
                runs: 10,
                max_turns: 20,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            sim_rep.skill_usage_counts.contains_key("item:Potion"),
            "expected simulator to select HP-restoring Potion over Antidote: {:?}",
            sim_rep.skill_usage_counts
        );
        assert!(
            !sim_rep.skill_usage_counts.contains_key("item:Antidote"),
            "simulator must not waste Antidote for low-HP healing: {:?}",
            sim_rep.skill_usage_counts
        );

        // #8 & #9: Seeded `SKIP_INTRO=true` + `seedStage=2` must fire during
        // `on_enter` (setting `SAW_SEED_BEFORE_OPENING`), then stepping Down to
        // `(2, 3)` enters `startBattle("boss")`, takes damage on turn 1, and
        // reports live mid-battle HP (< 20) in `save_snapshot.party`!
        let play_proj = LoadedProject::load_with_files(mem).unwrap();
        let (rep, _) = run_playtest_with_frame(
            play_proj,
            &PlaytestOptions {
                steps: parse_playtest_steps("move:Down:1, auto_advance:90:8").unwrap(),
                player_pos: Some((2, 2)),
                initial_flags: HashMap::from([("SKIP_INTRO".into(), true)]),
                initial_vars: HashMap::from([("seedStage".into(), SaveVar::Number(2.0))]),
                seed: Some(7),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rep.pixel_stats.width, 400);
        assert_eq!(rep.pixel_stats.height, 240);
        assert_eq!(
            rep.save_snapshot.flags.get("SAW_SEED_BEFORE_OPENING"),
            Some(&true)
        );
        assert!(!rep.save_snapshot.flags.contains_key("TOOK_UNSEEDED_BRANCH"));
        assert!(rep.save_snapshot.in_battle);
        assert!(
            rep.save_snapshot.party[0].hp < 20,
            "mid-battle snapshot must report live battle HP, got {:?}",
            rep.save_snapshot.party[0]
        );
    }

    #[test]
    fn simulate_battle_honors_manifest_starting_party_roster() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Starting Roster Sim",
                "dataRoot": "./data",
                "activities": [
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "heroes", "starting": ["aria"] },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" },
                    "levels": { "max": 20, "expPerLevel": 100 }
                }
            }))
            .unwrap(),
        );
        // Aria alone (5 HP, 1 ATK) always wipes against the Boss; overpowered Bryn
        // (999 HP, 999 ATK) sits in `data/heroes/` as a later recruit and must NOT
        // be included unless `party_override` explicitly requests him!
        files.insert(
            "data/heroes/aria.json".into(),
            br#"{"id":"aria","name":"Aria","hp":5,"attack":1,"defense":1,"speed":1,"skills":["poke"]}"#.to_vec(),
        );
        files.insert(
            "data/heroes/bryn.json".into(),
            br#"{"id":"bryn","name":"Bryn","hp":999,"attack":999,"defense":999,"speed":999,"skills":["nuke"]}"#.to_vec(),
        );
        files.insert(
            "data/monsters/boss.json".into(),
            br#"{"id":"boss","name":"Boss","hp":120,"attack":80,"defense":30,"speed":50,"skills":["nuke"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/poke.json".into(),
            br#"{"id":"poke","name":"Poke","category":"attack","power":5}"#.to_vec(),
        );
        files.insert(
            "data/spells/nuke.json".into(),
            br#"{"id":"nuke","name":"Nuke","category":"attack","power":200}"#.to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();
        let default_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "boss".into(),
                runs: 5,
                party_level: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            default_rep.win_rate, 0.0,
            "default simulation must use manifest battle.party.starting ([aria] only), got: {default_rep:?}"
        );
        assert!(!default_rep.skill_usage_counts.contains_key("nuke"));

        // Explicit `party_override` bringing Bryn wins 100%!
        let override_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "boss".into(),
                runs: 5,
                party_override: Some(vec!["aria".into(), "bryn".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(override_rep.win_rate, 1.0);
    }

    #[test]
    fn playtest_move_steps_exact_tile_count_and_reports_suspended_scene_flags() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Exact Tile Move & Mid-Scene Flag",
                "dataRoot": "./data",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps" } }
                ],
                "game": { "entryMap": "Field" }
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Field/map.tmx.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "width": 10,
                "height": 10,
                "tilewidth": 16,
                "tileheight": 16,
                "layers": [
                    { "name": "ground", "width": 10, "height": 10, "data": vec![1u32; 100], "visible": true },
                    { "name": "collision", "width": 10, "height": 10, "data": vec![0u32; 100], "visible": false }
                ],
                "tilesets": [{ "firstgid": 1, "name": "ts", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }]
            }))
            .unwrap(),
        );
        // 16x16 single-tile PNG
        let mut img = image::RgbaImage::new(16, 16);
        for px in img.pixels_mut() {
            *px = image::Rgba([0x40, 0xA0, 0x50, 0xFF]);
        }
        let mut png_cur = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png_cur, image::ImageFormat::Png)
            .unwrap();
        files.insert("data/maps/Field/tileset.png".into(), png_cur.into_inner());
        files.insert(
            "data/maps/Field/script.scene".into(),
            br#"game_scene Field {
  @storyline("step_talk") {
    @trigger(map = "Field", coords = [5, 4])
    setFlag("SUSPENDED_FLAG_VISIBLE")
    @speaker("Guide") { "Stopped on exact tile (5, 4)!" }
  }
}
"#
            .to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();
        // Start at (2, 4), move Right 2 tiles -> must land at (4, 4) (NOT overshoot to (6, 4)!),
        // then move Right 1 more tile onto (5, 4) -> triggers `step_talk`, suspending on dialogue
        // with `SUSPENDED_FLAG_VISIBLE` immediately reported in `save_snapshot.flags`!
        let (rep_two, _) = run_playtest_with_frame(
            LoadedProject::load_with_files(std::sync::Arc::clone(proj.files())).unwrap(),
            &PlaytestOptions {
                steps: parse_playtest_steps("move:Right:2").unwrap(),
                player_pos: Some((2, 4)),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (
                rep_two.save_snapshot.player.x,
                rep_two.save_snapshot.player.y
            ),
            (4, 4),
            "move:Right:2 on 16px map must move exactly 2 tiles, not 4"
        );

        let (rep_three, _) = run_playtest_with_frame(
            proj,
            &PlaytestOptions {
                steps: parse_playtest_steps("move:Right:3").unwrap(),
                player_pos: Some((2, 4)),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (
                rep_three.save_snapshot.player.x,
                rep_three.save_snapshot.player.y
            ),
            (5, 4)
        );
        assert!(rep_three.save_snapshot.active_dialogue.is_some());
        assert_eq!(
            rep_three.save_snapshot.flags.get("SUSPENDED_FLAG_VISIBLE"),
            Some(&true),
            "suspended scene VM setFlag must be visible in playtest snapshot"
        );

        // Consecutive `press:A:0, press:A:0` steps must emit two distinct
        // `just_pressed(A)` edges even with 0 settle frames!
        let mut two_line_files: HashMap<String, Vec<u8>> = HashMap::new();
        two_line_files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Zero Settle Tap Edge Test",
                "dataRoot": "./data",
                "activities": [
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "scenes", "extension": ".scene" } }
                ]
            }))
            .unwrap(),
        );
        two_line_files.insert(
            "data/scenes/Main.scene".into(),
            br#"game_scene Main {
  @storyline("main") {
    @speaker("Guide") { "Line 1" }
    @speaker("Guide") { "Line 2" }
    setFlag("DISMISSED_BOTH_LINES")
  }
}
"#
            .to_vec(),
        );
        let tap_proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(two_line_files),
        ))
        .unwrap();
        let tap_proj_cadence1 =
            LoadedProject::load_with_files(std::sync::Arc::clone(tap_proj.files())).unwrap();
        let (tap_rep, _) = run_playtest_with_frame(
            tap_proj,
            &PlaytestOptions {
                steps: parse_playtest_steps("press:A:0, press:A:0").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            tap_rep.save_snapshot.flags.get("DISMISSED_BOTH_LINES"),
            Some(&true),
            "press:A:0, press:A:0 must dismiss both dialogue lines via two distinct button edges"
        );
        assert!(tap_rep.save_snapshot.active_dialogue.is_none());

        // `auto_advance:2:1` (cadence == 1, tapping A on every frame) must also
        // register distinct `just_pressed(A)` edges on consecutive frames!
        let (cad1_rep, _) = run_playtest_with_frame(
            tap_proj_cadence1,
            &PlaytestOptions {
                steps: parse_playtest_steps("auto_advance:2:1").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            cad1_rep.save_snapshot.flags.get("DISMISSED_BOTH_LINES"),
            Some(&true),
            "auto_advance:2:1 must dismiss both dialogue lines on consecutive frames"
        );
        assert!(cad1_rep.save_snapshot.active_dialogue.is_none());
    }

    #[test]
    fn simulate_battle_honors_explicit_skill_rotation_over_defensive_heals_and_items() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Explicit Rotation Precedence",
                "dataRoot": "./data",
                "activities": [
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] },
                                { "id": "items", "dir": "items", "fields": [] }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" },
                    "resource": "mp",
                    "items": { "table": "items", "healField": "healHp", "starting": { "potion": 3 } }
                }
            }))
            .unwrap(),
        );
        // Aria has 100 HP / 50 MP, knows both `slash` (0 MP) and `mend` (heal 50 HP),
        // AND carries 3 Potions. The Boss brings Aria below 35% HP on turn 1 (75 dmg)
        // before Aria finishes it on turn 2/3. With `skill_rotation: ["slash"]`,
        // the simulator MUST stick strictly to `slash` rather than detouring into
        // `mend` or `item:Potion` below 35% HP!
        files.insert(
            "data/heroes/aria.json".into(),
            br#"{"id":"aria","name":"Aria","hp":100,"mp":50,"attack":25,"defense":10,"speed":20,"skills":["slash","mend"]}"#.to_vec(),
        );
        files.insert(
            "data/monsters/ogre.json".into(),
            br#"{"id":"ogre","name":"Ogre","hp":65,"mp":0,"attack":85,"defense":10,"speed":10,"skills":["club"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/slash.json".into(),
            br#"{"id":"slash","name":"Slash","type":"attack","power":30,"mpCost":0,"accuracy":100}"#.to_vec(),
        );
        files.insert(
            "data/spells/mend.json".into(),
            br#"{"id":"mend","name":"Mend","type":"heal","heal":50,"mpCost":4,"accuracy":100}"#
                .to_vec(),
        );
        files.insert(
            "data/spells/club.json".into(),
            br#"{"id":"club","name":"Club","type":"attack","power":75,"mpCost":0,"accuracy":100}"#
                .to_vec(),
        );
        files.insert(
            "data/items/potion.json".into(),
            br#"{"id":"potion","name":"Potion","healHp":60}"#.to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();
        let rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "ogre".into(),
                runs: 10,
                max_turns: 15,
                skill_rotation: vec!["slash".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            rep.skill_usage_counts.get("slash").copied().unwrap_or(0) > 0,
            "expected `slash` usage: {:?}",
            rep.skill_usage_counts
        );
        assert_eq!(
            rep.skill_usage_counts.get("mend").copied().unwrap_or(0),
            0,
            "explicit skill_rotation must not be preempted by <35% HP heal skills: {:?}",
            rep.skill_usage_counts
        );
        assert_eq!(
            rep.skill_usage_counts
                .get("item:Potion")
                .copied()
                .unwrap_or(0),
            0,
            "explicit skill_rotation must not be preempted by <35% HP healing items: {:?}",
            rep.skill_usage_counts
        );
    }

    #[test]
    fn simulate_battle_applies_lower_level_override_before_learnset_unlock() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Learnset Level Override",
                "dataRoot": "./data",
                "activities": [
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" },
                    "resource": "mp",
                    "levels": { "growth": 0.10 }
                }
            }))
            .unwrap(),
        );
        // Aria is authored at record level 3 with a level-3 learnset skill `fire-bolt`.
        // Simulating at `--level 1` MUST resolve effective level 1 BEFORE unlocking
        // `learnset`, so `fire-bolt` is NOT available at level 1!
        files.insert(
            "data/heroes/aria.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "aria",
                "name": "Aria",
                "level": 3,
                "hp": 100,
                "mp": 40,
                "attack": 20,
                "defense": 10,
                "speed": 15,
                "skills": ["poke"],
                "learnset": [
                    { "level": 3, "skill": "fire-bolt" }
                ]
            }))
            .unwrap(),
        );
        files.insert(
            "data/monsters/dummy.json".into(),
            br#"{"id":"dummy","name":"Dummy","hp":50,"mp":0,"attack":5,"defense":10,"speed":5,"skills":["poke"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/poke.json".into(),
            br#"{"id":"poke","name":"Poke","type":"attack","power":20,"mpCost":0,"accuracy":100}"#
                .to_vec(),
        );
        files.insert(
            "data/spells/fire-bolt.json".into(),
            br#"{"id":"fire-bolt","name":"Fire Bolt","type":"attack","power":80,"mpCost":5,"accuracy":100}"#.to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();

        let lv1_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "dummy".into(),
                runs: 5,
                party_level: Some(1),
                skill_rotation: vec!["fire-bolt".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            lv1_rep
                .skill_usage_counts
                .get("fire-bolt")
                .copied()
                .unwrap_or(0),
            0,
            "level-3 learnset skill must not be unlocked when simulating at --level 1: {:?}",
            lv1_rep.skill_usage_counts
        );
        assert!(lv1_rep.skill_usage_counts.get("poke").copied().unwrap_or(0) > 0);

        let lv3_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "dummy".into(),
                runs: 5,
                party_level: Some(3),
                skill_rotation: vec!["fire-bolt".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            lv3_rep
                .skill_usage_counts
                .get("fire-bolt")
                .copied()
                .unwrap_or(0)
                > 0,
            "level-3 learnset skill must unlock at --level 3: {:?}",
            lv3_rep.skill_usage_counts
        );
    }

    #[test]
    fn simulate_battle_cleans_up_trace_on_init_error_and_handles_large_u32_hp() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Trace Guard & Big HP",
                "dataRoot": "./data",
                "activities": [
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" }
                }
            }))
            .unwrap(),
        );
        // 100,000,000 HP (> u32::MAX / 100 = 42,949,672) exercises u64 HP% widening
        files.insert(
            "data/heroes/titan.json".into(),
            br#"{"id":"titan","name":"Titan","hp":100000000,"attack":60000000,"defense":10,"speed":20,"skills":["smash","mend"]}"#.to_vec(),
        );
        files.insert(
            "data/monsters/colossus.json".into(),
            br#"{"id":"colossus","name":"Colossus","hp":80000000,"attack":70000000,"defense":10,"speed":10,"skills":["smash"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/smash.json".into(),
            br#"{"id":"smash","name":"Smash","type":"attack","power":10,"accuracy":100}"#.to_vec(),
        );
        files.insert(
            "data/spells/mend.json".into(),
            br#"{"id":"mend","name":"Mend","type":"heal","heal":50000000,"accuracy":100}"#.to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();

        // 1. Failing battle init (`party_override` naming nonexistent member) must
        //    NOT leave thread-local `dotzuki_rules` tracing enabled!
        let _ = dotzuki_rules::take_trace();
        let err = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "colossus".into(),
                runs: 3,
                party_override: Some(vec!["no_such_hero".into()]),
                ..Default::default()
            },
        );
        assert!(err.is_err());
        assert!(
            dotzuki_rules::take_trace().is_none(),
            "failed simulate_battle initialization must never leave thread-local tracing enabled"
        );

        // 2. Large u32 HP (> 42,949,672) must simulate without multiplication overflow!
        let big_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "colossus".into(),
                runs: 5,
                max_turns: 10,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(big_rep.runs, 5);
        assert!(dotzuki_rules::take_trace().is_none());

        // 3. Headless Monte Carlo `simulate_battle` must perform ZERO `.png`
        //    sprite reads across all runs!
        struct CountingPngFiles {
            inner: crate::vfs::MemoryFiles,
            png_reads: std::sync::atomic::AtomicUsize,
        }
        impl crate::vfs::ProjectFiles for CountingPngFiles {
            fn read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
                if path.to_ascii_lowercase().ends_with(".png") {
                    self.png_reads
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                self.inner.read(path)
            }
            fn read_bytes(&self, path: &str) -> anyhow::Result<std::borrow::Cow<'_, [u8]>> {
                if path.to_ascii_lowercase().ends_with(".png") {
                    self.png_reads
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                self.inner.read_bytes(path)
            }
            fn list(&self, prefix: &str) -> Vec<String> {
                self.inner.list(prefix)
            }
            fn exists(&self, path: &str) -> bool {
                self.inner.exists(path)
            }
        }

        let mut sprite_files = HashMap::new();
        sprite_files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "HeadlessNoSpriteReads",
                "dataRoot": "./data",
                "gfxRoot": "./gfx",
                "activities": [{
                    "id": "data",
                    "type": "data",
                    "enabled": true,
                    "config": {
                        "tables": [
                            { "id": "heroes", "dir": "heroes", "fields": [] },
                            { "id": "monsters", "dir": "monsters", "fields": [] },
                            { "id": "spells", "dir": "spells", "fields": [] }
                        ]
                    }
                }],
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" }
                }
            }))
            .unwrap(),
        );
        sprite_files.insert(
            "data/heroes/titan.json".into(),
            br#"{"id":"titan","name":"Titan","hp":80,"attack":25,"defense":10,"speed":20,"battleSprite":"battle/titan.png","skills":["smash"]}"#.to_vec(),
        );
        sprite_files.insert(
            "data/monsters/colossus.json".into(),
            br#"{"id":"colossus","name":"Colossus","hp":40,"attack":12,"defense":8,"speed":10,"battleSprite":"battle/colossus.png","skills":["smash"]}"#.to_vec(),
        );
        sprite_files.insert(
            "data/spells/smash.json".into(),
            br#"{"id":"smash","name":"Smash","type":"attack","power":20,"accuracy":100}"#.to_vec(),
        );
        // Deliberately store non-PNG sentinel bytes at the sprite paths so any
        // read attempt would both increment `png_reads` and log/fail decoding.
        sprite_files.insert("gfx/battle/titan.png".into(), b"NOT_A_PNG".to_vec());
        sprite_files.insert("gfx/battle/colossus.png".into(), b"NOT_A_PNG".to_vec());

        let counter = std::sync::Arc::new(CountingPngFiles {
            inner: crate::vfs::MemoryFiles::new(sprite_files),
            png_reads: std::sync::atomic::AtomicUsize::new(0),
        });
        let counted_proj = LoadedProject::load_with_files(
            std::sync::Arc::clone(&counter) as std::sync::Arc<dyn crate::vfs::ProjectFiles>
        )
        .unwrap();
        counter
            .png_reads
            .store(0, std::sync::atomic::Ordering::SeqCst);

        let sim_rep = simulate_battle(
            &counted_proj,
            &BattleSimOptions {
                encounter_id: "colossus".into(),
                runs: 25,
                max_turns: 20,
                party_level: Some(3),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(sim_rep.runs, 25);
        assert_eq!(
            counter.png_reads.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "simulate_battle must skip all combatant sprite PNG reads across Monte Carlo runs"
        );
    }

    #[test]
    fn playtest_move_settles_in_progress_interpolation_before_initiating_new_tile() {
        let mut files = std::collections::HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            br#"{"name":"MoveSettle","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"Field"}}"#
                .to_vec(),
        );
        files.insert(
            "data/maps/Field/map.tmx.json".into(),
            br#"{"width":8,"height":8,"tilewidth":16,"tileheight":16,"layers":[{"name":"Ground","type":"tilelayer","width":8,"height":8,"data":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":16,"tilecount":1}]}"#
                .to_vec(),
        );
        let png_bytes =
            include_bytes!("../../../examples/vertical-slice/data/maps/Clearing/tileset.png")
                .to_vec();
        files.insert("data/maps/Field/tileset.png".into(), png_bytes);
        let mem: std::sync::Arc<dyn crate::vfs::ProjectFiles> =
            std::sync::Arc::new(crate::vfs::MemoryFiles::new(files));

        let baseline = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &PlaytestOptions {
                steps: parse_playtest_steps("wait:1").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        let (sx, sy) = (
            baseline.save_snapshot.player.x,
            baseline.save_snapshot.player.y,
        );

        // `hold:Right:1` begins moving right (1/8 of a 16px tile); `move:Down:1`
        // must let that rightward step finish on `(sx + 1, sy)` and then complete
        // a full downward step onto `(sx + 1, sy + 1)`.
        let moved = run_playtest(
            LoadedProject::load_with_files(mem).unwrap(),
            &PlaytestOptions {
                steps: parse_playtest_steps("hold:Right:1,move:Down:1").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (moved.save_snapshot.player.x, moved.save_snapshot.player.y),
            (sx + 1, sy + 1),
            "expected player to settle rightward step then move 1 tile down, got {:?}",
            moved.save_snapshot.player
        );

        // Large 128×128-pixel tiles require 64 walk frames PLUS 20 warp fade
        // frames (84+ frames total > old 64-frame cap): `move:Right:1` onto a
        // warp must finish the entire walk + warp transition and report the
        // destination map!
        let mut big_tile_png = Vec::new();
        {
            let mut img = image::RgbaImage::new(128, 128);
            for px in img.pixels_mut() {
                *px = image::Rgba([0x30, 0x70, 0x90, 0xFF]);
            }
            let mut cur = std::io::Cursor::new(&mut big_tile_png);
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut cur, image::ImageFormat::Png)
                .unwrap();
        }
        let mut big_files = std::collections::HashMap::new();
        big_files.insert(
            ".dotzuki-editor.json".into(),
            br#"{"name":"BigTileWarp","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"Hall"}}"#
                .to_vec(),
        );
        for m in ["Hall", "Annex"] {
            big_files.insert(
                format!("data/maps/{m}/map.tmx.json"),
                br#"{"width":4,"height":4,"tilewidth":128,"tileheight":128,"layers":[{"name":"Ground","type":"tilelayer","width":4,"height":4,"data":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":128,"tileheight":128,"tilecount":1}]}"#
                    .to_vec(),
            );
            big_files.insert(format!("data/maps/{m}/tileset.png"), big_tile_png.clone());
        }
        big_files.insert(
            "data/maps/Hall/objects.json".into(),
            br#"{"warps":[{"x":3,"y":2,"dest_map":"Annex","dest_x":1,"dest_y":1}]}"#.to_vec(),
        );
        let big_proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(big_files),
        ))
        .unwrap();
        let warped = run_playtest(
            big_proj,
            &PlaytestOptions {
                player_pos: Some((2, 2)),
                steps: parse_playtest_steps("move:Right:1").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(warped.save_snapshot.map.as_deref(), Some("Annex"));
        assert_eq!(
            (warped.save_snapshot.player.x, warped.save_snapshot.player.y),
            (1, 1)
        );
    }

    #[test]
    fn seeded_playtests_are_reproducible_and_derive_distinct_per_battle_prng_streams() {
        // Two identical consecutive battles in one seeded playtest (`startBattle("goblin")`
        // twice, healing to full between them so starting stats/HP are 100% identical):
        // with `rng_seed`, repeated battles MUST NOT replay identical byte-0 damage/hit rolls,
        // while re-running the playtest with the same `seed` MUST reproduce the exact outcome!
        let mut files = std::collections::HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "SeededBattles",
                "dataRoot": "./data",
                "activities": [
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "scenes", "extension": ".scene" } },
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "party", "dir": "party" },
                                { "id": "enemies", "dir": "enemies" },
                                { "id": "skills", "dir": "skills" }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "party", "starting": ["hero"] },
                    "enemies": { "table": "enemies" },
                    "skills": { "table": "skills", "field": "skills" },
                    "stats": { "hp": "hp", "attack": "atk", "defense": "def", "speed": "spd" }
                }
            }))
            .unwrap(),
        );
        files.insert(
            "data/party/hero.json".into(),
            br#"{"id":"hero","name":"Hero","hp":500,"atk":45,"def":10,"spd":30,"skills":["strike"]}"#.to_vec(),
        );
        files.insert(
            "data/skills/strike.json".into(),
            br#"{"id":"strike","name":"Strike","power":40,"accuracy":70}"#.to_vec(),
        );
        files.insert(
            "data/enemies/goblin.json".into(),
            br#"{"id":"goblin","name":"Goblin","hp":120,"atk":35,"def":5,"spd":10,"skills":["strike"]}"#.to_vec(),
        );
        files.insert(
            "data/scenes/Main.scene".into(),
            br#"game_scene Main {
  @storyline("main") {
    startBattle("goblin")
    setFlag("B1_DONE")
    @if (getFlag("RUN_SECOND")) {
      startBattle("goblin")
      setFlag("B2_DONE")
    }
  }
}
"#
            .to_vec(),
        );

        let mem: std::sync::Arc<dyn crate::vfs::ProjectFiles> =
            std::sync::Arc::new(crate::vfs::MemoryFiles::new(files));

        // 1. Two runs with the same `seed: Some(77)` must produce byte-identical reports
        let opts_b1 = PlaytestOptions {
            seed: Some(77),
            steps: vec![PlaytestStep::AutoAdvance {
                frames: 600,
                cadence: 2,
            }],
            ..Default::default()
        };
        let opts_b2 = PlaytestOptions {
            seed: Some(77),
            initial_flags: HashMap::from([("RUN_SECOND".into(), true)]),
            steps: vec![PlaytestStep::AutoAdvance {
                frames: 1200,
                cadence: 2,
            }],
            ..Default::default()
        };
        let r2_first = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &opts_b2,
        )
        .unwrap();
        let r2_second = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &opts_b2,
        )
        .unwrap();
        assert_eq!(r2_first.save_snapshot.flags.get("B2_DONE"), Some(&true));
        assert_eq!(r2_first.save_snapshot.party, r2_second.save_snapshot.party);
        assert_eq!(r2_first.frames_executed, r2_second.frames_executed);

        // 2. Compare damage dealt in Battle #1 (`500 - hp1`) vs Battle #2 (`hp1 - hp2`):
        //    identical actions against identical Goblins must NOT replay identical byte-0 rolls!
        let r1_only = run_playtest(LoadedProject::load_with_files(mem).unwrap(), &opts_b1).unwrap();
        assert_eq!(r1_only.save_snapshot.flags.get("B1_DONE"), Some(&true));
        let hp_after_battle1 = r1_only.save_snapshot.party[0].hp;
        let hp_after_battle2 = r2_first.save_snapshot.party[0].hp;
        let dmg_battle1 = 500u32.saturating_sub(hp_after_battle1);
        let dmg_battle2 = hp_after_battle1.saturating_sub(hp_after_battle2);
        assert_ne!(
            dmg_battle1, dmg_battle2,
            "consecutive identical battles must draw distinct PRNG streams instead of replaying byte 0"
        );
    }

    #[test]
    fn playtest_max_frames_bounds_actual_movement_and_settling_on_large_tiles() {
        // 128×128px tile map where even a blocked `Move` tile executes 64 updates:
        // `move:Right:600` attempts 38,400 frames and MUST stop at `max_frames: Some(36_000)`.
        let mut big_files: HashMap<String, Vec<u8>> = HashMap::new();
        big_files.insert(
            ".dotzuki-editor.json".into(),
            br#"{"name":"BigTileCap","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"Big","titleScreen":false}}"#
                .to_vec(),
        );
        big_files.insert(
            "data/maps/Big/map.tmx.json".into(),
            br#"{"width":2,"height":2,"tilewidth":128,"tileheight":128,"layers":[{"name":"ground","type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]},{"name":"collision","type":"tilelayer","width":2,"height":2,"data":[0,1,0,1]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":128,"tileheight":128,"tilecount":1}]}"#
                .to_vec(),
        );
        let mut tile128 = Vec::new();
        image::write_buffer_with_format(
            &mut std::io::Cursor::new(&mut tile128),
            &vec![100u8; 128 * 128 * 4],
            128,
            128,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        big_files.insert("data/maps/Big/tileset.png".into(), tile128);
        let mem: std::sync::Arc<dyn crate::vfs::ProjectFiles> =
            std::sync::Arc::new(MemoryFiles::new(big_files));

        let err = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &PlaytestOptions {
                player_pos: Some((0, 0)),
                steps: parse_playtest_steps("move:Right:600").unwrap(),
                max_frames: Some(36_000),
                ..Default::default()
            },
        )
        .expect_err("600 blocked 128px-tile moves (38,400 frames) must exceed 36,000 max_frames");
        assert!(
            err.to_string().contains("exceeded maximum frame budget"),
            "unexpected error: {err:#}"
        );

        // An in-budget 128px-tile run (`move:Right:10` = 640 frames <= 36,000) succeeds!
        let ok = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &PlaytestOptions {
                player_pos: Some((0, 0)),
                steps: parse_playtest_steps("move:Right:10").unwrap(),
                max_frames: Some(36_000),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ok.frames_executed, 640);

        // Out-of-bounds seeded `player_pos` (including negative and `i32::MAX` overflow coords)
        // must fail cleanly before placing the actor!
        for bad_pos in [(2, 0), (100, 100), (-1, 0), (i32::MAX, i32::MIN)] {
            let pos_err = run_playtest(
                LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
                &PlaytestOptions {
                    player_pos: Some(bad_pos),
                    steps: parse_playtest_steps("frames:1").unwrap(),
                    ..Default::default()
                },
            )
            .expect_err("out-of-bounds seeded player_pos must fail");
            assert!(
                pos_err.to_string().contains("outside map 'Big' bounds"),
                "expected bounds diagnostic for {bad_pos:?}, got: {pos_err:#}"
            );
        }
    }
}
