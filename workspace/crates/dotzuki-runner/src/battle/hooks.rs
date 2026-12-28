//! RON effect hooks (battle v2-a + v2-e): skill, status, ability, held-item
//! and weather effects authored in the project's `rules.ron` (the dotzuki-rules
//! closed `Op`/`Predicate` vocabulary) and executed through the engine's
//! effect-stack interpreter, instead of the runner's hardcoded skill
//! categories. This is the "no-Rust game features" milestone for battles: a
//! new status, skill effect, ability, held item or weather is pure data.
//!
//! The shape mirrors the proven minimon/wuxia harnesses
//! (`examples/minimon/src/data.rs`, `examples/wuxia/.../data.rs`):
//!
//! * [`GenericProvider`] / [`GenericBindings`] — the game side of the stack:
//!   dynamic id types ([`StatId`]/[`StatusId`]/[`TypeId`], interned from the
//!   RON vocabularies) and the pure name↔index bindings (boosts, statuses,
//!   the type chart, volatiles, levels, the MP resource pool).
//! * A project-owned [`RulesHost`] borrowed for the duration of each event fold.
//! * [`HookState`] — the per-battle mirror: both combatants as engine
//!   [`BattlerState`]s (1v1: side 0 = player, side 1 = enemy), the effect
//!   arena, and per-action scratch. The engine turn driver sequences actions
//!   and residuals. RON hooks bind their compiled records to `CollectedHandler` and run through `run_event`.
//!
//! Naming conventions (documented in `docs/reference/project-manifest.md`):
//!
//! * RON `stats` names map onto the manifest `battle.stats` KEYS
//!   (`"hp"|"attack"|"defense"|"speed"`; the usual aliases `atk`/`def`/`spd`
//!   also resolve), so `Boost { stat: "attack" }` needs no per-game code.
//! * RON `resources` names = the manifest `battle.resource` field name (e.g.
//!   `"mp"`); the FIRST declared resource is mirrored onto the combatant's MP
//!   pool (engine resource id 0), so `cost:` / `PayResource` flow through the
//!   MP gate.
//! * RON `types` names = the `element` strings on records (as the chart
//!   already required), matched case-insensitively.
//! * The closed status vocabulary = the ids of the ruleset's `kind: Status`
//!   records, in declaration order (a `StatusId(u16)` interned per record).

use std::collections::HashMap;
use std::sync::Arc;

use dotzuki_engine::battle::rng::BattleRng as EngineRng;
use dotzuki_engine::battle::stack::{
    BattleCtx, Effect, EffectProvider, EffectState, Event, MoveContext, QueuedBoost,
};
use dotzuki_engine::battle::{
    BattleProvider, BattleState, BattlerRef, BattlerState, DamageResult, EffectResult, EnumMap,
    MoveEffect,
};
use dotzuki_rules::{
    CompiledRuleset, EffectKind, LoadError, RuleBindings, RulesHost, RulesProvider, Ruleset,
    TraceSink,
};

use super::{basic_attack, normalize_stat_key, stage_multiplier, Combatant, Skill, MAX_STAGE};

/// The `EffectId` base for the synthesized data hooks (well clear of the
/// arena-allocated volatile ids, which count up from 1; minimon/wuxia use the
/// same base).
pub const DATA_ID_BASE: u32 = 0x10_000;

// ── dynamic id types ────────────────────────────────────────────────────────

/// A stat interned from the ruleset's `stats:` list (index = list position).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatId(pub u16);

/// A status interned from the ruleset's `kind: Status` records (index =
/// declaration order among those records).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusId(pub u16);

/// A type interned from the ruleset's `types:` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeId(pub u16);

/// A game-opaque volatile (`InflictVolatile { kind, amount }`): the name is
/// the RON vocabulary, the engine never interprets it.
#[derive(Debug, Clone)]
pub struct VolatileKind {
    /// The volatile's RON name.
    pub name: String,
    /// Remaining skill actions of the holder. Zero lasts until switch or battle end.
    pub amount: u16,
}

/// The provider's species payload: defending element plus cached stat ids so
/// `handler_speed`, `turn_order_rank`, and `calculate_damage` run in O(1)
/// with zero TLS lookups.
#[derive(Debug, Clone, Default)]
pub struct SpeciesData {
    /// The combatant's `element` field (defending side of chart lookups).
    pub element: Option<String>,
    /// Number of declared stats in the compiled ruleset (bounds check for `apply_queued_boost`).
    pub stats_len: usize,
    /// Cached interned `StatId` for `"attack"` (if declared in `rules.stats`).
    pub attack_stat: Option<StatId>,
    /// Cached interned `StatId` for `"defense"` (if declared in `rules.stats`).
    pub defense_stat: Option<StatId>,
    /// Cached interned `StatId` for `"speed"` (if declared in `rules.stats`).
    pub speed_stat: Option<StatId>,
}

// ── the provider ────────────────────────────────────────────────────────────

/// The generic battle provider: dynamic ids + the runner's standard formula.
/// The stack never drives a turn loop here (the runner's own loop fires the
/// events), so `select_move`/`apply_move_effect`/`create_monster` are inert
/// stubs; `calculate_damage` mirrors the runner formula for completeness.
#[derive(Debug, Default, Clone, Copy)]
pub struct GenericProvider;

/// One battler's effective stat (raw × stage multiplier) for a cached `StatId`.
fn eff_stat_id(b: &BattlerState<GenericProvider>, stat: Option<StatId>) -> u32 {
    let Some(id) = stat else {
        return 1;
    };
    let raw = u32::from(b.stats.get(id).copied().unwrap_or(1));
    let stage = b.stat_stages.get(id).copied().unwrap_or(0);
    stage_multiplier(raw, stage)
}

fn find_stat_id(stat_names: &[String], key: &str) -> Option<StatId> {
    stat_names
        .iter()
        .position(|s| normalize_stat_key(s) == key)
        .map(|idx| StatId(idx as u16))
}

impl BattleProvider for GenericProvider {
    type Monster = ();
    type Move = Skill;
    type Ability = ();
    type Status = StatusId;
    type Stat = StatId;
    type Species = SpeciesData;
    type Type = TypeId;
    type Item = ();

    /// The runner's standard formula with the variance byte and crit flag
    /// given (the stack driver's shape). The runner's own loop precomputes
    /// damage itself (`damage_roll` → `ctx.mv.damage`); this mirrors it.
    fn calculate_damage(
        &self,
        move_: &Skill,
        attacker: &BattlerState<Self>,
        defender: &BattlerState<Self>,
        random: u8,
        is_critical: bool,
    ) -> DamageResult {
        let base = move_.power as u64 * eff_stat_id(attacker, attacker.species.attack_stat) as u64
            / eff_stat_id(defender, defender.species.defense_stat).max(1) as u64;
        let varied = base * (85 + u64::from(random % 16)) / 100;
        let after_crit = if is_critical { varied * 3 / 2 } else { varied };
        DamageResult {
            damage: after_crit.max(1).min(u64::from(u16::MAX)) as u16,
            effectiveness: 1.0,
            is_miss: false,
        }
    }

    fn select_move(&self, battler: &BattlerState<Self>, _state: &BattleState<Self>) -> Self::Move {
        battler.moves.first().cloned().unwrap_or_else(basic_attack)
    }

    fn apply_move_effect(
        &self,
        _effect: MoveEffect,
        _user: &mut BattlerState<Self>,
        _target: &mut BattlerState<Self>,
    ) -> EffectResult {
        EffectResult::NoEffect
    }

    fn create_monster(&self, species: Self::Species, level: u8) -> BattlerState<Self> {
        BattlerState::new(species, 1, 1, EnumMap::default(), Vec::new()).with_level(level)
    }
}

impl EffectProvider for GenericProvider {
    type EffectStateKind = VolatileKind;

    fn handler_speed(state: &BattleState<Self>, who: BattlerRef) -> u32 {
        let party = if who.side == 0 {
            &state.player_battlers
        } else {
            &state.opponent_battlers
        };
        party
            .get(who.slot as usize)
            .map(|b| eff_stat_id(b, b.species.speed_stat))
            .unwrap_or(0)
    }

    /// The runner collects from the compiled registry directly (per-record),
    /// never through the resolvers.
    fn effect_for_move(&self, _m: &Self::Move) -> Option<&'static Effect<Self>> {
        None
    }

    /// See [`effect_for_move`](Self::effect_for_move).
    fn effect_for_status(&self, _s: &Self::Status) -> Option<&'static Effect<Self>> {
        None
    }

    /// `(-priority, -effective speed)`; skills carry no priority (v1), so the
    /// priority tier is 0.
    fn turn_order_rank(
        &self,
        state: &BattleState<Self>,
        who: BattlerRef,
        _action: &Self::Move,
    ) -> (i32, i32) {
        let b = if who.side == 0 {
            &state.player_battlers[who.slot as usize]
        } else {
            &state.opponent_battlers[who.slot as usize]
        };
        (0, -(eff_stat_id(b, b.species.speed_stat) as i32))
    }

    fn apply_queued_boost(&self, state: &mut BattleState<Self>, boost: QueuedBoost) -> bool {
        let party = if boost.target.side == 0 {
            &mut state.player_battlers
        } else {
            &mut state.opponent_battlers
        };
        let Some(b) = party.get_mut(boost.target.slot as usize) else {
            return false;
        };
        if boost.stat_index >= b.species.stats_len {
            return false;
        }
        let id = StatId(boost.stat_index as u16);
        let cur = b.stat_stages.get(id).copied().unwrap_or(0);
        b.stat_stages.set(
            id,
            cur.saturating_add(boost.stages)
                .clamp(-MAX_STAGE, MAX_STAGE),
        );
        true
    }
}

impl RulesProvider for GenericProvider {
    type Bindings = GenericBindings;

    fn with_rules_host<R>(read: impl FnOnce(Option<&RulesHost<Self>>) -> R) -> R {
        read(None)
    }

    fn rules_host() -> Option<&'static RulesHost<GenericProvider>> {
        None
    }
}

// ── the bindings ────────────────────────────────────────────────────────────

/// The generic [`RuleBindings`]: holds the compiled vocabulary metadata it
/// needs for pure `BattlerState` ops (`stats_len` and `types`), and borrows
/// [`RulesHost<GenericProvider>`] directly from [`BattleCtx::host`] for chart
/// lookups. Zero TLS, zero `static mut`, zero `Box::leak`.
#[derive(Debug, Default, Clone)]
pub struct GenericBindings {
    stats_len: usize,
    types: Arc<[String]>,
}

impl GenericBindings {
    /// Build bindings tied to one compiled ruleset's vocabularies.
    pub fn from_compiled(compiled: &CompiledRuleset) -> Self {
        Self {
            stats_len: compiled.stats.len(),
            types: Arc::from(compiled.types.as_slice()),
        }
    }
}

impl RuleBindings<GenericProvider> for GenericBindings {
    fn apply_boost(
        &self,
        b: &mut BattlerState<GenericProvider>,
        stat_index: usize,
        stages: i8,
    ) -> bool {
        if stat_index >= self.stats_len {
            return false;
        }
        let id = StatId(stat_index as u16);
        let cur = b.stat_stages.get(id).copied().unwrap_or(0);
        b.stat_stages
            .set(id, (cur + stages).clamp(-MAX_STAGE, MAX_STAGE));
        true
    }

    fn set_status(&self, b: &mut BattlerState<GenericProvider>, status_index: usize) -> bool {
        b.status = Some(StatusId(status_index as u16));
        true
    }

    fn has_type(&self, b: &BattlerState<GenericProvider>, type_index: usize) -> bool {
        match (self.types.get(type_index), &b.species.element) {
            (Some(name), Some(element)) => name.eq_ignore_ascii_case(element),
            _ => false,
        }
    }

    /// The chart fold for the in-flight move type vs the defender's element,
    /// read from the borrowed `RulesHost` in `ctx.host`. An untyped defender
    /// is neutral.
    fn type_chart_mult(
        &self,
        ctx: &BattleCtx<'_, GenericProvider>,
        move_type_index: usize,
        defender: BattlerRef,
    ) -> (u32, u32) {
        let Some(element) = &ctx.battler(defender).species.element else {
            return (1, 1);
        };
        let Some(host) = ctx
            .host
            .and_then(|h| h.downcast_ref::<RulesHost<GenericProvider>>())
        else {
            return (1, 1);
        };
        let Some(def) = host
            .compiled
            .types
            .iter()
            .position(|t| t.eq_ignore_ascii_case(element))
        else {
            return (1, 1);
        };
        host.compiled.chart_mult(move_type_index, def)
    }

    fn make_volatile(&self, name: &str, amount: u16) -> Option<VolatileKind> {
        Some(VolatileKind {
            name: name.to_string(),
            amount,
        })
    }

    fn has_volatile(
        &self,
        ctx: &BattleCtx<'_, GenericProvider>,
        who: BattlerRef,
        name: &str,
    ) -> bool {
        ctx.effects
            .iter()
            .any(|e| e.host == who && e.kind.name == name)
    }

    fn battler_level(&self, b: &BattlerState<GenericProvider>) -> u16 {
        u16::from(b.level)
    }

    fn has_status(&self, b: &BattlerState<GenericProvider>, status_index: usize) -> bool {
        b.status == Some(StatusId(status_index as u16))
    }

    fn has_any_status(&self, b: &BattlerState<GenericProvider>) -> bool {
        b.status.is_some()
    }

    // Resource ops use the defaults: resource index ↔ engine id is the
    // identity, and the pool lives on `BattlerState.resources` (id 0 = the
    // manifest resource — mirrored from the combatant's MP by the runner).
}

// ── compile / validate ──────────────────────────────────────────────────────

/// The closed status vocabulary: the ruleset's `kind: Status` record ids, in
/// declaration order. Supplied to the loader at compile so
/// `InflictStatus(status: "...")` / `TargetHasStatus("...")` validate at LOAD.
pub fn status_index_of(ruleset: &Ruleset, name: &str) -> Option<usize> {
    ruleset
        .effects
        .iter()
        .filter(|r| r.kind == EffectKind::Status)
        .position(|r| r.id == name)
}

/// The status record ids in declaration order (`StatusId(idx)` → record id —
/// the residual pass's effect source and the narrator's display name).
pub fn status_names(ruleset: &Ruleset) -> Vec<String> {
    ruleset
        .effects
        .iter()
        .filter(|r| r.kind == EffectKind::Status)
        .map(|r| r.id.clone())
        .collect()
}

/// Compile a [`Ruleset`] into the generic registry, validating every name
/// against the closed vocabulary NOW (unknown event/op/stat/type/resource/
/// status ⇒ [`LoadError`] at load, never mid-battle).
pub fn compile_ruleset(ruleset: &Ruleset) -> Result<CompiledRuleset, LoadError> {
    let bindings = GenericBindings::default();
    CompiledRuleset::compile::<GenericProvider, GenericBindings>(
        ruleset,
        DATA_ID_BASE,
        &bindings,
        |name| status_index_of(ruleset, name),
    )
}

/// The `kind: Move` records' override map (skill id → [`RonMove`]). `cost:`
/// entries naming the manifest `resource` become the skill's MP cost
/// (summed); a record with no `cost:` leaves the table record's cost in
/// place.
pub fn ron_moves(ruleset: &Ruleset, resource: Option<&str>) -> HashMap<String, RonMove> {
    ruleset
        .effects
        .iter()
        .filter(|r| r.kind == EffectKind::Move)
        .map(|rec| {
            let cost = if rec.cost.is_empty() {
                None
            } else {
                resource.map(|res| {
                    rec.cost
                        .iter()
                        .filter(|c| c.resource == res)
                        .map(|c| u32::from(c.amount))
                        .sum()
                })
            };
            (
                rec.id.clone(),
                RonMove {
                    power: rec.power,
                    accuracy: rec.accuracy,
                    mtype: rec.mtype.clone(),
                    cost,
                },
            )
        })
        .collect()
}

/// Full closed-vocabulary validation of a `rules.ron` text (the `dotzuki check`
/// path): parse + compile. Returns one diagnostic per problem (empty = clean).
pub fn validate_ruleset(rules_text: &str) -> Vec<String> {
    match Ruleset::from_ron(rules_text) {
        Err(e) => vec![e.to_string()],
        Ok(ruleset) => match compile_ruleset(&ruleset) {
            Ok(_) => Vec::new(),
            Err(e) => vec![e.to_string()],
        },
    }
}

// ── the per-battle hook state ───────────────────────────────────────────────

/// A `kind: Move` RON record's overrides for the matching skill-table record.
/// Fields left `None` fall back to the table record.
#[derive(Debug, Clone, Default)]
pub struct RonMove {
    /// Base power override.
    pub power: Option<u32>,
    /// Accuracy override.
    pub accuracy: Option<u32>,
    /// Attacking element override (the record's `type:`).
    pub mtype: Option<String>,
    /// Resource cost override (the record's `cost:` entries naming the
    /// manifest resource, summed).
    pub cost: Option<u32>,
}

/// Rules shared by all battles using this revision of a project.
pub struct BattleRules {
    pub(super) host: RulesHost<GenericProvider>,
    // IDs assigned by declaration order. Lookup borrows op-lists in the host.
    by_record: HashMap<String, Vec<dotzuki_engine::battle::stack::EffectId>>,
    pub move_records: HashMap<String, RonMove>,
    pub status_names: Vec<String>,
    pub has_resource: bool,
}

impl BattleRules {
    /// Compile the immutable definitions once. Mutable HP, stages and volatiles belong to each battle.
    pub fn compile(ruleset: &Ruleset, resource: Option<&str>) -> Result<Self, LoadError> {
        let compiled = compile_ruleset(ruleset)?;
        let mut by_record = HashMap::<_, Vec<_>>::new();
        for hook in compiled.hooks.values() {
            by_record
                .entry(hook.source_id.clone())
                .or_default()
                .push(hook.id);
        }
        for ids in by_record.values_mut() {
            ids.sort_by_key(|id| id.0);
        }
        let bindings = GenericBindings::from_compiled(&compiled);
        Ok(Self {
            host: RulesHost::new(compiled, bindings),
            by_record,
            move_records: ron_moves(ruleset, resource),
            status_names: status_names(ruleset),
            has_resource: resource.is_some(),
        })
    }

    pub fn compiled(&self) -> &CompiledRuleset {
        &self.host.compiled
    }

    pub(super) fn record(&self, id: &str) -> impl Iterator<Item = &dotzuki_rules::CompiledHook> {
        self.by_record
            .get(id)
            .into_iter()
            .flatten()
            .map(|&id| &self.host.compiled.hooks[&id])
    }
}

/// Per-battle mirrors and scratch, bound to one immutable project revision.
pub struct HookState {
    pub rules: Arc<BattleRules>,
    /// The engine-side battle state (the interpreter's mutation target).
    pub state: BattleState<GenericProvider>,
    /// The live volatile arena.
    pub effects: Vec<EffectState<GenericProvider>>,
    /// Per-action scratch (`damage`, `last_damage`).
    pub mv: MoveContext,
    /// Optional per-battle rules trace collector (zero TLS).
    pub trace: Option<TraceSink>,
    /// Per-battle deferred `TryBoost` queue (zero TLS).
    pub pending_boosts: Vec<QueuedBoost>,
}

impl HookState {
    pub fn new(rules: Arc<BattleRules>, player: &Combatant, enemy: &Combatant) -> Self {
        let mirror = |c| {
            mirror_of(
                c,
                &rules.compiled().stats,
                &rules.status_names,
                rules.has_resource,
            )
        };
        Self {
            state: BattleState::new(vec![mirror(player)], vec![mirror(enemy)]),
            effects: Vec::new(),
            mv: MoveContext::default(),
            trace: None,
            pending_boosts: Vec::new(),
            rules,
        }
    }

    /// The battler ref of one side (1v1: slot 0).
    pub fn battler_ref(side: super::Side) -> BattlerRef {
        match side {
            super::Side::Player => BattlerRef::PLAYER,
            super::Side::Enemy => BattlerRef::OPPONENT,
        }
    }

    /// The engine battler for a side.
    pub fn battler(&self, side: super::Side) -> &BattlerState<GenericProvider> {
        let r = Self::battler_ref(side);
        if r.side == 0 {
            &self.state.player_battlers[r.slot as usize]
        } else {
            &self.state.opponent_battlers[r.slot as usize]
        }
    }

    /// Whether this record subscribes to the event in this battle's ruleset.
    pub fn subscribes(&self, id: &str, event: Event) -> bool {
        self.rules.record(id).any(|h| h.event == event)
    }
}

/// The runner's byte-stream rng as the engine's rng trait (one `next_u8` per
/// `byte`, so a scripted stream replays a battle exactly — accuracy, variance,
/// crit, then the hooks' `chance` gates, in fire order).
pub struct RngAdapter<'a>(pub &'a mut dyn super::BattleRng);

impl EngineRng for RngAdapter<'_> {
    fn next_u8(&mut self) -> u8 {
        self.0.byte()
    }
}

// ── Combatant ↔ BattlerState mirroring ──────────────────────────────────────
//
// The v1 `Combatant` stays the loop/UI authority for HP/MP/stages; the mirror
// is the interpreter's mutation target. The runner syncs Combatant → mirror
// before an action's event sequence and mirror → Combatant after, so v1 paths
// (a non-RON skill mid-battle) and hook paths never diverge. The non-volatile
// status rides the same sync as the record-id string on the Combatant (v2-b:
// statuses persist on the party member across switches and battles); an id
// outside the RON `kind: Status` vocabulary reads as no status. HP/MP clamp
// into the engine's u16.

/// A combatant's raw stat by RON stat name (canonical key mapping).
fn raw_stat(c: &Combatant, name: &str) -> u32 {
    match normalize_stat_key(name).as_str() {
        "hp" => c.max_hp,
        "defense" => c.defense,
        "speed" => c.speed,
        _ => c.attack,
    }
}

/// The mirror status for a combatant's status record id (unknown ids drop —
/// a status name outside the ruleset's `kind: Status` vocabulary can't be
/// interpreted).
fn status_id_of(status: &Option<String>, status_names: &[String]) -> Option<StatusId> {
    status
        .as_ref()
        .and_then(|name| status_names.iter().position(|n| n == name))
        .map(|idx| StatusId(idx as u16))
}

/// Build the engine mirror of a combatant (its CURRENT pools — HP/MP/stages
/// and status; used at battle start and on switch-in).
pub fn mirror_of(
    c: &Combatant,
    stat_names: &[String],
    status_names: &[String],
    has_resource: bool,
) -> BattlerState<GenericProvider> {
    let mut b = BattlerState::new(
        SpeciesData {
            element: c.element.clone(),
            stats_len: stat_names.len(),
            attack_stat: find_stat_id(stat_names, "attack"),
            defense_stat: find_stat_id(stat_names, "defense"),
            speed_stat: find_stat_id(stat_names, "speed"),
        },
        c.hp.min(u32::from(u16::MAX)) as u16,
        c.max_hp.min(u32::from(u16::MAX)) as u16,
        EnumMap::default(),
        c.skills.clone(),
    )
    .with_level(c.level);
    b.status = status_id_of(&c.status, status_names);
    sync_to_mirror(c, &mut b, stat_names, status_names, has_resource);
    b
}

/// Copy the mutable pools (HP/MP/levels/stats/stages/status) Combatant →
/// mirror.
pub fn sync_to_mirror(
    c: &Combatant,
    b: &mut BattlerState<GenericProvider>,
    stat_names: &[String],
    status_names: &[String],
    has_resource: bool,
) {
    b.hp = c.hp.min(u32::from(u16::MAX)) as u16;
    b.max_hp = c.max_hp.min(u32::from(u16::MAX)) as u16;
    b.level = c.level;
    b.status = status_id_of(&c.status, status_names);
    for (i, name) in stat_names.iter().enumerate() {
        let id = StatId(i as u16);
        b.stats
            .set(id, raw_stat(c, name).min(u32::from(u16::MAX)) as u16);
        b.stat_stages.set(id, c.stages.get(name));
    }
    if has_resource {
        b.resources.set(
            0,
            c.mp.min(u32::from(u16::MAX)) as u16,
            c.max_mp.min(u32::from(u16::MAX)) as u16,
        );
    }
}

/// Snapshot of one mirror's clamped `u16` pools captured right before an event
/// fold so [`sync_from_mirror_delta`] preserves full `u32` `Combatant` pools.
#[derive(Debug, Clone, Copy)]
pub struct PoolBaseline {
    pub hp: u16,
    pub max_hp: u16,
    pub mp: u16,
    pub max_mp: u16,
}

impl PoolBaseline {
    /// Capture the current `u16` pool values from a mirror battler.
    pub fn from_mirror(b: &BattlerState<GenericProvider>) -> Self {
        Self {
            hp: b.hp,
            max_hp: b.max_hp,
            mp: b.resources.current(0).unwrap_or(0),
            max_mp: b.resources.max(0).unwrap_or(0),
        }
    }
}

/// Apply mirror mutations back onto the authoritative `u32` `Combatant` using
/// signed deltas relative to `pre` so pools above `u16::MAX` are never truncated.
pub fn sync_from_mirror_delta(
    b: &BattlerState<GenericProvider>,
    c: &mut Combatant,
    pre: PoolBaseline,
    stat_names: &[String],
    status_names: &[String],
    has_resource: bool,
) {
    let max_hp_delta = i64::from(b.max_hp) - i64::from(pre.max_hp);
    if max_hp_delta > 0 {
        c.max_hp = c.max_hp.saturating_add(max_hp_delta as u32);
    } else if max_hp_delta < 0 {
        c.max_hp = c.max_hp.saturating_sub((-max_hp_delta) as u32);
    }
    let hp_delta = i64::from(b.hp) - i64::from(pre.hp);
    if hp_delta > 0 {
        c.hp = c.hp.saturating_add(hp_delta as u32).min(c.max_hp);
    } else if hp_delta < 0 {
        c.hp = c.hp.saturating_sub((-hp_delta) as u32);
    }
    c.hp = c.hp.min(c.max_hp);
    c.status = b
        .status
        .as_ref()
        .and_then(|id| status_names.get(id.0 as usize).cloned());
    for (i, name) in stat_names.iter().enumerate() {
        let id = StatId(i as u16);
        if let Some(stage) = b.stat_stages.get(id) {
            c.stages.set(name, *stage);
        }
    }
    if has_resource {
        let cur_mp = b.resources.current(0).unwrap_or(0);
        let cur_max_mp = b.resources.max(0).unwrap_or(0);
        let max_mp_delta = i64::from(cur_max_mp) - i64::from(pre.max_mp);
        if max_mp_delta > 0 {
            c.max_mp = c.max_mp.saturating_add(max_mp_delta as u32);
        } else if max_mp_delta < 0 {
            c.max_mp = c.max_mp.saturating_sub((-max_mp_delta) as u32);
        }
        let mp_delta = i64::from(cur_mp) - i64::from(pre.mp);
        if mp_delta > 0 {
            c.mp = c.mp.saturating_add(mp_delta as u32).min(c.max_mp);
        } else if mp_delta < 0 {
            c.mp = c.mp.saturating_sub((-mp_delta) as u32);
        }
        c.mp = c.mp.min(c.max_mp);
    }
}

/// Copy the pools back mirror → Combatant (after each event fire).
pub fn sync_from_mirror(
    b: &BattlerState<GenericProvider>,
    c: &mut Combatant,
    stat_names: &[String],
    status_names: &[String],
    has_resource: bool,
) {
    c.hp = u32::from(b.hp);
    c.max_hp = u32::from(b.max_hp);
    c.status = b
        .status
        .as_ref()
        .and_then(|id| status_names.get(id.0 as usize).cloned());
    for (i, name) in stat_names.iter().enumerate() {
        let id = StatId(i as u16);
        if let Some(stage) = b.stat_stages.get(id) {
            c.stages.set(name, *stage);
        }
    }
    if has_resource {
        c.mp = u32::from(b.resources.current(0).unwrap_or(0));
        c.max_mp = u32::from(b.resources.max(0).unwrap_or(0));
    }
}
