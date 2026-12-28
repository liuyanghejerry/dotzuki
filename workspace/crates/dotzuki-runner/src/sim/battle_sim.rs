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
            battle.enable_trace();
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
            if let Some(sink) = battle.take_trace() {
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

