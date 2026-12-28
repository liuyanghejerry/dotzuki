//! The side registry (doc 11 §2): compile a [`Ruleset`] into runtime
//! [`Effect`](dotzuki_engine::battle::stack::Effect)s + a map from the synthesized
//! [`EffectId`] to the compiled op-list the [`interpret`](crate::interpret)
//! bridge reads.
//!
//! ## Option A — minimal engine surface (doc 11 §2.2)
//!
//! The loader mints one distinct [`EffectId`] per `(effect, event)` hook and
//! registers each as its own tiny runtime `Effect` **through the existing
//! defaulted resolvers** (`effect_for_move` / `_status` / `_ability` / `_item` /
//! `field_effects`) or direct `CollectedHandler::from_hook` collection. Each
//! `Effect` has hooks whose `call` is `interpret::<P>` and whose **owning
//! effect id** keys the op-list. Host context, trace observation, and deferred
//! `TryBoost` queues flow through `BattleCtx` (`host` / `observer` /
//! `pending_boosts`) and `EffectProvider::apply_queued_boost`.
//!
//! The game reaches the compiled registry through the **game-side**
//! [`RulesProvider`] trait (which *extends* `EffectProvider`).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;
use dotzuki_engine::hash::HashMap;

use dotzuki_engine::battle::stack::{
    Effect, EffectId, EffectProvider, EffectType, Event, EventHook, HookScope,
};
use dotzuki_engine::battle::BattleValue;

use crate::bindings::RuleBindings;
use crate::interp::interpret;
use crate::model::{EffectKind, LoadError, Op, Ruleset};

/// Which defaulted resolver hosts a compiled effect (doc 11 §1, §2.2 Option A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolverKind {
    /// `effect_for_move`.
    Move,
    /// `effect_for_status`.
    Status,
    /// `effect_for_ability`.
    Ability,
    /// `effect_for_item`.
    Item,
    /// `field_effects`.
    Weather,
}

impl ResolverKind {
    /// The resolver host for an [`EffectKind`].
    pub fn from_kind(kind: EffectKind) -> Self {
        match kind {
            EffectKind::Move => ResolverKind::Move,
            EffectKind::Status => ResolverKind::Status,
            EffectKind::Ability => ResolverKind::Ability,
            EffectKind::Item => ResolverKind::Item,
            EffectKind::Weather => ResolverKind::Weather,
        }
    }
}

/// One compiled hook program (doc 11 §2): the closed op-list + its ordering +
/// the optional RNG gate. The driver / interpreter reads this by `EffectId`.
#[derive(Debug, Clone)]
pub struct CompiledHook {
    /// Participant owning this ability or held-item hook during move resolution.
    pub holder: crate::HookHolder,
    /// The synthesized id keying this hook (the engine threads it as
    /// `source_effect`).
    pub id: EffectId,
    /// Which closed event this hook fires on.
    pub event: Event,
    /// `on<Event>Order`; LOW first.
    pub order: u32,
    /// `on<Event>Priority`; HIGH first.
    pub priority: i32,
    /// Optional `(num, den)` RNG gate — drawn unconditionally so draw order is a
    /// pure function of the op-list (doc 11 §4.1).
    pub chance: Option<(u32, u32)>,
    /// The interned, bound op-list (chart/stat/status names already validated to
    /// indices at compile).
    pub ops: Vec<Op>,
    /// The in-flight move type chart index for this effect (for `ApplyTypeChart`,
    /// recovered from `source_effect`), if the record carried a `type:`.
    pub move_type_index: Option<usize>,
    /// The engine effect category (sub_order feed).
    pub effect_type: EffectType,
    /// The original effect id string (for tracing/diagnostics).
    pub source_id: String,
    /// Which resolver hosts the owning effect.
    pub resolver: ResolverKind,
}

impl CompiledHook {
    /// Interpreter entry point and ordering metadata for borrowed or static dispatch.
    pub fn event_hook<P: RulesProvider>(&self) -> EventHook<P> {
        EventHook {
            event: self.event,
            call: interpret::<P>,
            order: self.order,
            priority: self.priority,
            sub_order: None,
        }
    }

    /// Translate [`HookHolder`] into [`HookScope`] for SDK [`EffectProvider::hook_scope`]
    /// implementations driving `collect_handlers` (including `Event::OnMiss`).
    pub const fn hook_scope(&self) -> HookScope {
        match self.resolver {
            ResolverKind::Ability | ResolverKind::Item
                if matches!(
                    self.event,
                    Event::BeforeMove
                        | Event::ModifyMove
                        | Event::ModifyType
                        | Event::ModifyCritRatio
                        | Event::Accuracy
                        | Event::Invulnerability
                        | Event::ModifyDamage
                        | Event::Effectiveness
                        | Event::TryHit
                        | Event::Damage
                        | Event::DamagingHit
                        | Event::AfterMove
                        | Event::OnMiss
                ) =>
            {
                match self.holder {
                    crate::HookHolder::Attacker => HookScope::Source,
                    crate::HookHolder::Defender => HookScope::Target,
                }
            }
            _ => HookScope::Direct,
        }
    }
}

/// A compiled ruleset: the synthesized-id → [`CompiledHook`] map plus the
/// interned `types`/`stats` vocabularies (doc 11 §2 side registry). Built once at
/// load, addressed by `EffectId`, so a hot-reload swaps the map between turns
/// without invalidating in-flight engine `EffectState` (doc 11 §4.2).
#[derive(Debug, Clone)]
pub struct CompiledRuleset {
    /// `EffectId` → compiled hook (the interpreter's lookup; doc 11 §2).
    pub hooks: HashMap<EffectId, CompiledHook>,
    /// Interned type names (index = chart index).
    pub types: Vec<String>,
    /// Interned stat names (index = stat index).
    pub stats: Vec<String>,
    /// Interned resource names (index = resource index; the MP/SP/mana cost gate,
    /// doc 13 §4). The game binding maps each ↔ the engine's opaque resource id.
    pub resources: Vec<String>,
    /// Per-move resource cost: the move record's `source_id` → the list of
    /// `(resource_index, amount)` it costs (doc 13 §4). The game reads this to
    /// implement [`BattleProvider::move_cost`](dotzuki_engine::battle::BattleProvider::move_cost)
    /// so the engine's cost gate fires. Empty for a move with no `cost:`.
    pub move_costs: HashMap<String, Vec<(usize, BattleValue)>>,
    /// Status-name → the GAME's status index (resolved at compile via the
    /// game-supplied `status_index_of`). The RON `stats:` list does NOT carry
    /// statuses; this map is the closed status vocabulary the interpreter reads.
    pub statuses: HashMap<String, usize>,
    /// The interned type chart (doc 12 §2): `(atk_type_index, def_type_index)` →
    /// `(num, den)`, keyed by the ruleset's `types:` intern indices. Omitted pairs
    /// default to `(1, 1)` at lookup via [`chart_mult`](CompiledRuleset::chart_mult).
    /// The DATA layer OWNS the chart here — a hot-reload of the RON `type_chart`
    /// rebuilds this map and the binding reads it, so the relation is genuinely
    /// data-driven (not a hardcoded native const). Built once at compile; an
    /// unknown type name in an edge is a [`LoadError`](crate::LoadError::UnknownType).
    pub type_chart: HashMap<(usize, usize), (u32, u32)>,
}

impl CompiledRuleset {
    /// The game status index for a status name (the interpreter's `InflictStatus`
    /// lookup), validated at compile.
    pub fn status_index(&self, name: &str) -> Option<usize> {
        self.statuses.get(name).copied()
    }

    /// The interned chart multiplier `(num, den)` for an attacker-type index vs a
    /// defender-type index (the indices are the ruleset's `types:` positions).
    /// Omitted pairs default to `(1, 1)` (neutral) — doc 12 §2. Pure; no RNG. The
    /// game binding folds the product over a defender's type(s) and applies ONE
    /// `scale` (doc 12 §5.3), so the data path owns the relation end to end.
    pub fn chart_mult(&self, atk_type_index: usize, def_type_index: usize) -> (u32, u32) {
        self.type_chart
            .get(&(atk_type_index, def_type_index))
            .copied()
            .unwrap_or((1, 1))
    }
}

impl CompiledRuleset {
    /// Compile a [`Ruleset`], minting one [`EffectId`] per hook starting at
    /// `id_base` (doc 11 §2.2 Option A). **All closed-vocabulary binding happens
    /// here**: every `on:` event, every `HasType`/`StatIs`/chart type name, every
    /// `chance` fraction is validated NOW — an unknown name/op is a [`LoadError`]
    /// at LOAD, never at battle time (doc 11 §4.2).
    ///
    /// `bindings` resolves status/stat names to indices (defense-in-depth: the
    /// loader also pre-validates names against the ruleset's `stats:` list, but
    /// status names are the game's vocabulary, so the binding is the authority).
    pub fn compile<P, B>(
        ruleset: &Ruleset,
        id_base: u32,
        bindings: &B,
        status_index_of: impl Fn(&str) -> Option<usize>,
    ) -> Result<Self, LoadError>
    where
        P: EffectProvider,
        B: RuleBindings<P>,
    {
        let _ = bindings; // bindings authority is exercised via status_index_of/stat list
        Self::compile_standalone(ruleset, id_base, status_index_of)
    }

    /// Provider-independent closed-vocabulary compilation of a [`Ruleset`].
    ///
    /// Validates every `type_chart` edge, `Effect` field, `Cost` resource,
    /// `Hook` event/chance, and nested `Op`/`Predicate` against the ruleset's
    /// declared `types`/`stats`/`resources` and `status_index_of`.
    pub fn compile_standalone(
        ruleset: &Ruleset,
        id_base: u32,
        status_index_of: impl Fn(&str) -> Option<usize>,
    ) -> Result<Self, LoadError> {
        let mut hooks = HashMap::default();
        let mut statuses: HashMap<String, usize> = HashMap::default();
        let mut move_costs: HashMap<String, Vec<(usize, BattleValue)>> = HashMap::default();
        let mut next_id = id_base;

        // Intern the type chart NOW (doc 12 §2): every edge's atk/def names must
        // be in `types:` — an unknown name is a LOAD error, never a battle-time
        // surprise. The DATA layer owns the chart; a hot-reload rebuilds this map.
        let mut type_chart: HashMap<(usize, usize), (u32, u32)> = HashMap::default();
        for edge in &ruleset.type_chart {
            let a = ruleset
                .type_index(&edge.atk)
                .ok_or_else(|| LoadError::UnknownType(edge.atk.clone()))?;
            let d = ruleset
                .type_index(&edge.def)
                .ok_or_else(|| LoadError::UnknownType(edge.def.clone()))?;
            if edge.mult.den == 0 {
                return Err(LoadError::BadChance(edge.mult.num, edge.mult.den));
            }
            type_chart.insert((a, d), (edge.mult.num, edge.mult.den));
        }

        for rec in &ruleset.effects {
            if rec.id.trim().is_empty() {
                return Err(LoadError::Ron(
                    "Effect record requires a non-empty `id`".to_string(),
                ));
            }
            let effect_type = crate::model::parse_kind(rec.kind);
            let resolver = ResolverKind::from_kind(rec.kind);
            let move_type_index = match &rec.mtype {
                Some(name) => Some(
                    ruleset
                        .type_index(name)
                        .ok_or_else(|| LoadError::UnknownType(name.clone()))?,
                ),
                None => None,
            };

            // Intern the move's resource cost NOW (doc 13 §4): each `cost:` entry's
            // resource name must be in `resources:` — an unknown name is a LOAD
            // error, never a battle-time surprise. Stored by the record's id so the
            // game's `move_cost` hook can read it.
            if !rec.cost.is_empty() {
                let mut costs = Vec::with_capacity(rec.cost.len());
                for c in &rec.cost {
                    let idx = ruleset
                        .resource_index(&c.resource)
                        .ok_or_else(|| LoadError::UnknownResource(c.resource.clone()))?;
                    costs.push((idx, c.amount));
                }
                move_costs.insert(rec.id.clone(), costs);
            }

            for hook in &rec.hooks {
                // Parse the event to the closed enum NOW (unknown ⇒ load error).
                let event = crate::model::parse_event(&hook.on)?;

                // Validate the chance fraction NOW.
                let chance = match hook.chance {
                    Some(r) => {
                        if r.den == 0 {
                            return Err(LoadError::BadChance(r.num, r.den));
                        }
                        Some((r.num, r.den))
                    }
                    None => None,
                };

                // Validate every name referenced by an op NOW, and recursively
                // intern every status name into the closed `statuses` vocabulary
                // — covering top-level ops, `RepeatHits` `final_hit` rider ops,
                // and arbitrarily nested `Predicate::Not(...)` guards in one
                // shared pass so validation and interning can never diverge.
                for op in &hook.ops {
                    validate_and_intern_op(op, ruleset, &status_index_of, &mut statuses)?;
                }

                let id = EffectId(next_id);
                next_id += 1;
                hooks.insert(
                    id,
                    CompiledHook {
                        id,
                        event,
                        order: hook.order,
                        priority: hook.priority,
                        chance,
                        ops: hook.ops.clone(),
                        move_type_index,
                        effect_type,
                        holder: hook.holder,
                        source_id: rec.id.clone(),
                        resolver,
                    },
                );
            }
        }

        Ok(CompiledRuleset {
            hooks,
            types: ruleset.types.clone(),
            stats: ruleset.stats.clone(),
            resources: ruleset.resources.clone(),
            move_costs,
            statuses,
            type_chart,
        })
    }

    /// Validate a self-contained zero-Rust [`Ruleset`], resolving status names
    /// against the ruleset's own `kind: Status` records (in declaration order).
    pub fn validate_self_contained(ruleset: &Ruleset) -> Result<Self, LoadError> {
        let status_names: Vec<&str> = ruleset
            .effects
            .iter()
            .filter(|e| e.kind == EffectKind::Status)
            .map(|e| e.id.as_str())
            .collect();
        Self::compile_standalone(ruleset, 0x10_000, |name| {
            status_names.iter().position(|&s| s == name)
        })
    }

    /// The compiled hook for an `EffectId` (the interpreter's lookup).
    pub fn hook(&self, id: EffectId) -> Option<&CompiledHook> {
        self.hooks.get(&id)
    }

    /// The resource cost of the move with record id `source_id`, as interned
    /// `(resource_index, amount)` pairs (doc 13 §4). Empty for a move with no
    /// `cost:`. The game maps each `resource_index` to its engine resource id (via
    /// the binding) to build [`BattleProvider::move_cost`](dotzuki_engine::battle::BattleProvider::move_cost).
    pub fn move_cost(&self, source_id: &str) -> &[(usize, BattleValue)] {
        self.move_costs
            .get(source_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Collect matching compiled hooks for one explicit record `source_id` and
    /// `event` directly as
    /// [`CollectedHandler`](dotzuki_engine::battle::stack::CollectedHandler)s
    /// with **zero `Box::leak`**, honoring `HookScope` matching and skipping
    /// KO'd battler hosts (`hp == 0`).
    ///
    /// For `HookScope::Direct` hooks hosted on a battler, `target` is set to
    /// that holder battler (matching `dispatch::push_matching`).
    #[allow(clippy::too_many_arguments)]
    pub fn collect_handlers_for_record<P>(
        &self,
        ctx: &dotzuki_engine::battle::stack::BattleCtx<'_, P>,
        source_id: &str,
        event: Event,
        host: dotzuki_engine::battle::stack::EffectHost,
        event_target: dotzuki_engine::battle::BattlerRef,
        event_source: dotzuki_engine::battle::BattlerRef,
        out: &mut Vec<dotzuki_engine::battle::stack::CollectedHandler<P>>,
    ) where
        P: RulesProvider,
    {
        use dotzuki_engine::battle::stack::EffectHost;
        if let EffectHost::Battler(who) = host {
            if ctx.battler(who).hp == 0 {
                return;
            }
        }
        let direct_target = match host {
            EffectHost::Battler(who) => who,
            _ => event_target,
        };
        for h in self.hooks.values() {
            if h.event != event || h.source_id != source_id {
                continue;
            }
            let scope = h.hook_scope();
            let matches = match (scope, host) {
                (HookScope::Any, _) => true,
                (HookScope::Direct, EffectHost::Battler(who)) => {
                    who == event_target || who == event_source
                }
                (HookScope::Direct, EffectHost::Side(side)) => {
                    side == event_target.side || side == event_source.side
                }
                (HookScope::Direct, EffectHost::Field) => true,
                (HookScope::Source, EffectHost::Battler(who)) => who == event_source,
                (HookScope::Source, _) => false,
                (HookScope::Target, EffectHost::Battler(who)) => who == event_target,
                (HookScope::Target, _) => false,
                (HookScope::Foe, EffectHost::Battler(who)) => who.side != event_target.side,
                (HookScope::Foe, EffectHost::Side(side)) => side != event_target.side,
                (HookScope::Foe, EffectHost::Field) => false,
                (HookScope::Ally, EffectHost::Battler(who)) => who.side == event_target.side,
                (HookScope::Ally, EffectHost::Side(side)) => side == event_target.side,
                (HookScope::Ally, EffectHost::Field) => false,
            };
            if !matches {
                continue;
            }
            let target = if scope == HookScope::Direct {
                direct_target
            } else {
                event_target
            };
            let hook = h.event_hook::<P>();
            out.push(dotzuki_engine::battle::stack::CollectedHandler::from_hook(
                ctx,
                h.id,
                h.effect_type,
                &hook,
                host,
                target,
                event_source,
            ));
        }
    }

    /// Build the `&'static`-shaped per-hook [`Effect`] registry that the game's
    /// defaulted resolvers hand back to the engine. Because the engine requires
    /// `&'static [EventHook]`, the caller leaks these once at load (a deliberate
    /// one-time leak — the registry lives for the whole battle; doc 11 §4.2 notes
    /// a reload swaps the map, not in-flight state). Each `Effect` has ONE hook
    /// whose `call` is `interpret::<P>` and whose id keys the op-list.
    ///
    /// Prefer [`collect_handlers_for_record`](Self::collect_handlers_for_record)
    /// when calling `run_event` directly without `&'static Effect` trait stubs.
    pub fn build_effects<P>(&self) -> Vec<&'static Effect<P>>
    where
        P: RulesProvider,
    {
        let mut out = Vec::with_capacity(self.hooks.len());
        for h in self.hooks.values() {
            let hook = h.event_hook::<P>();
            let leaked_hooks: &'static [EventHook<P>] = Box::leak(vec![hook].into_boxed_slice());
            let eff: &'static Effect<P> = Box::leak(Box::new(Effect {
                id: h.id,
                kind: h.effect_type,
                hooks: leaked_hooks,
            }));
            out.push(eff);
        }
        out
    }
}

/// Recursively validate every closed-vocabulary name referenced by `p` AND
/// intern any status names (`TargetHasStatus` / `SourceHasStatus`, including
/// inside nested `Predicate::Not`) into `statuses`.
fn validate_and_intern_pred(
    p: &crate::model::Predicate,
    ruleset: &Ruleset,
    status_index_of: &impl Fn(&str) -> Option<usize>,
    statuses: &mut HashMap<String, usize>,
) -> Result<(), LoadError> {
    use crate::model::Predicate;
    match p {
        Predicate::HasType(t) => ruleset
            .type_index(t)
            .map(|_| ())
            .ok_or_else(|| LoadError::UnknownType(t.to_string())),
        Predicate::StatIs(s) => ruleset
            .stat_index(s)
            .map(|_| ())
            .ok_or_else(|| LoadError::UnknownStat(s.to_string())),
        Predicate::RelayIntLt(_) => Ok(()),
        Predicate::HasVolatile(_) | Predicate::MoveTypeIsDefenderType => Ok(()),
        Predicate::TargetHasStatus(s) | Predicate::SourceHasStatus(s) => {
            let idx = status_index_of(s).ok_or_else(|| LoadError::UnknownStatus(s.to_string()))?;
            statuses.insert(s.clone(), idx);
            Ok(())
        }
        Predicate::LevelGE | Predicate::SelfHpBelow { .. } | Predicate::TargetHasAnyStatus => {
            Ok(())
        }
        Predicate::Not(inner) => {
            validate_and_intern_pred(inner, ruleset, status_index_of, statuses)
        }
        Predicate::CounterGE { .. } | Predicate::CounterEQ { .. } => Ok(()),
    }
}

/// Recursively validate every closed-vocabulary name referenced by `op` (and any
/// nested `RepeatHits` `final_hit` rider ops) AND intern all referenced status
/// names into `statuses`.
fn validate_and_intern_op(
    op: &Op,
    ruleset: &Ruleset,
    status_index_of: &impl Fn(&str) -> Option<usize>,
    statuses: &mut HashMap<String, usize>,
) -> Result<(), LoadError> {
    let check_stat = |name: &str| -> Result<(), LoadError> {
        ruleset
            .stat_index(name)
            .map(|_| ())
            .ok_or_else(|| LoadError::UnknownStat(name.to_string()))
    };
    let check_resource = |name: &str| -> Result<(), LoadError> {
        ruleset
            .resource_index(name)
            .map(|_| ())
            .ok_or_else(|| LoadError::UnknownResource(name.to_string()))
    };
    match op {
        Op::DealMoveDamage | Op::ApplyTypeChart | Op::SetRelay(_) | Op::AddRelay(_) => Ok(()),
        Op::ClampRelay { .. } => Ok(()),
        Op::DamageFraction { unless, .. } | Op::HealFraction { unless, .. } => {
            if let Some(p) = unless {
                validate_and_intern_pred(p, ruleset, status_index_of, statuses)?;
            }
            Ok(())
        }
        Op::InflictStatus { status, .. } => {
            let idx =
                status_index_of(status).ok_or_else(|| LoadError::UnknownStatus(status.clone()))?;
            statuses.insert(status.clone(), idx);
            Ok(())
        }
        // The volatile `kind` is the game's RUNTIME vocabulary (resolved by the
        // binding's `make_volatile`, exactly like `HasVolatile` is resolved by
        // `has_volatile`) — not an interned name, so nothing to validate at load.
        Op::InflictVolatile { .. } => Ok(()),
        Op::Boost { stat, .. } | Op::QueueTryBoost { stat, .. } => check_stat(stat),
        Op::ScaleRelay { when, .. } => {
            for p in when {
                validate_and_intern_pred(p, ruleset, status_index_of, statuses)?;
            }
            Ok(())
        }
        Op::VetoIf { cond, .. } => {
            validate_and_intern_pred(cond, ruleset, status_index_of, statuses)
        }
        Op::PayResource { resource, .. } => check_resource(resource),
        // SetHp's `when` guards may carry predicates (OHKO's `LevelGE`).
        Op::SetHp { when, .. } => {
            for p in when {
                validate_and_intern_pred(p, ruleset, status_index_of, statuses)?;
            }
            Ok(())
        }
        Op::SetDamage { .. }
        | Op::DamageCurrentHpFraction { .. }
        | Op::RemoveStatus { .. }
        | Op::SetCounter { .. }
        | Op::AddCounter { .. } => Ok(()),
        // RepeatHits: recurse into `final_hit` ops for both validation AND status
        // interning so a rider-only `InflictStatus` or `Not(TargetHasStatus)`
        // resolves at runtime.
        Op::RepeatHits { final_hit, .. } => {
            if let crate::model::FinalHitRider::OnFinal { ops, .. } = final_hit {
                for nested in ops {
                    validate_and_intern_op(nested, ruleset, status_index_of, statuses)?;
                }
            }
            Ok(())
        }
    }
}

/// The **game-side** bridge trait (doc 11 §2.2 Option A) — extends
/// [`EffectProvider`] with the two things the zero-capture
/// [`interpret`](crate::interpret) `fn` needs but cannot capture: the compiled
/// op-list registry and the game binding. **This adds NO method to any engine
/// trait** — it is an additive game-side super-trait, so the engine is untouched.
pub trait RulesProvider: EffectProvider {
    /// The game binding resolving interned indices ↔ concrete `P::Stat`/`P::Status`
    /// and supplying the chart fold.
    type Bindings: RuleBindings<Self>;

    /// Optional static compiled ruleset (returns `None` for providers that
    /// borrow their [`RulesHost`] via `BattleCtx::host` instead of globals).
    fn compiled(&self) -> Option<&CompiledRuleset>
    where
        Self: Sized,
    {
        Self::rules_host().map(|h| &h.compiled)
    }

    /// Optional static game binding (returns `None` for providers that borrow
    /// their [`RulesHost`] via `BattleCtx::host`).
    fn bindings(&self) -> Option<&Self::Bindings>
    where
        Self: Sized,
    {
        Self::rules_host().map(|h| &h.bindings)
    }

    /// Borrow the active registry and bindings for one interpreter call. A provider
    /// with project-owned rules can supply a scoped borrow here. Static providers
    /// use [`Self::rules_host`] through the default implementation.
    fn with_rules_host<R>(read: impl FnOnce(Option<&RulesHost<Self>>) -> R) -> R
    where
        Self: Sized,
    {
        read(Self::rules_host())
    }

    /// The process-lifetime host, for providers that install a static ruleset.
    fn rules_host() -> Option<&'static RulesHost<Self>>
    where
        Self: Sized;
}

/// The compiled registry and binding that the zero-capture
/// [`interpret`](crate::interpret) `fn` reaches without capturing (doc 11 §2.2).
/// A game installs one once (e.g. in a `OnceLock`) and returns it from
/// [`RulesProvider::rules_host`].
pub struct RulesHost<P: RulesProvider> {
    /// The compiled side registry.
    pub compiled: CompiledRuleset,
    /// The game binding.
    pub bindings: P::Bindings,
}

impl<P: RulesProvider> RulesHost<P> {
    /// Bundle a compiled registry + binding.
    pub fn new(compiled: CompiledRuleset, bindings: P::Bindings) -> Self {
        Self { compiled, bindings }
    }

    /// The compiled hook for an `EffectId`.
    pub fn hook(&self, id: EffectId) -> Option<&CompiledHook> {
        self.compiled.hook(id)
    }
}
