//! The `StackDriver` — the fixed per-turn firing sequence (design §2).
//!
//! Replaces `BattleDriver::execute_turn` for stack-based games. Per turn it:
//! resolves order (with a speed-tie draw), then for each actor fires the move
//! pipeline as a sequence of [`Event`]s through the mover's registered
//! [`Effect`](super::event::Effect), and fires **per-mover** residual with the
//! first-mover-faint short-circuit (the Gen-1 structural choice, design §2 gap
//! #1). All randomness flows through `ctx.rng` at the points the events fire, so
//! the byte-stream draw order is auditable and pinnable to a legacy oracle
//! (design §4).

use alloc::vec::Vec;
use core::ops::ControlFlow;

use crate::battle::rng::BattleRng;
use crate::battle::{BattleAction, BattleProvider, BattleState, BattlerRef, EnumMap};

use super::ctx::{BattleCtx, EffectProvider, EffectState, MoveContext, QueuedBoost};
use super::dispatch::{collect_from_effect, collect_handlers, run_event, CollectedHandler};
use super::event::{EffectId, Event, RelayVar};
use super::log::{TurnEvent, TurnLog};

/// Hard cap on chained `TryBoost` cascade waves to prevent infinite reactive
/// loops (e.g. two handlers endlessly queueing boosts at each other).
pub const MAX_BOOST_CASCADE_WAVES: usize = 16;

/// Which side moved first this turn, surfaced for the caller / parity oracle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstMover {
    /// The player (side 0) moved first.
    Player,
    /// The opponent (side 1) moved first.
    Opponent,
}

/// An actor executes its action and then applies its end-of-action effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnPhase {
    Action,
    Residual,
}

/// The outcome of one stack-driven turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StackTurnResult {
    /// Who moved first.
    pub first: FirstMover,
    /// Whether the second mover's action was cancelled (first-mover faint or the
    /// move KO'd the defender — design §2 step 2d).
    pub second_cancelled: bool,
}

/// The stateless stack-based turn driver (design §2).
pub struct StackDriver;

impl StackDriver {
    /// Drive player and opponent actions in initiative order. The host resolves
    /// each phase with its own rules. A break skips the rest of that actor's
    /// phases and returns the unspent action, if any, for a forced replacement.
    /// A missing action lets the host resume a partially resolved round.
    pub fn drive_turn<A, B>(
        first: FirstMover,
        [player, opponent]: [Option<A>; 2],
        mut resolve: impl FnMut(BattlerRef, TurnPhase, &mut A) -> ControlFlow<B>,
    ) -> ControlFlow<(B, Option<(BattlerRef, A)>)> {
        let player = player.map(|action| (BattlerRef::PLAYER, action));
        let opponent = opponent.map(|action| (BattlerRef::OPPONENT, action));
        let ordered = match first {
            FirstMover::Player => [player, opponent],
            FirstMover::Opponent => [opponent, player],
        };
        let mut remaining = ordered.into_iter().flatten();
        while let Some((actor, mut action)) = remaining.next() {
            for phase in [TurnPhase::Action, TurnPhase::Residual] {
                if let ControlFlow::Break(reason) = resolve(actor, phase, &mut action) {
                    return ControlFlow::Break((reason, remaining.next()));
                }
            }
        }
        ControlFlow::Continue(())
    }

    /// Execute exactly one full battle turn.
    ///
    /// `actions[0]` is the player's chosen action, `actions[1]` the opponent's.
    /// `effects` is the live per-effect-state arena (kept sorted by id); the
    /// driver does not allocate it so per-turn state (toxic counters, …)
    /// persists across turns.
    ///
    /// The firing sequence (design §2):
    /// 1. resolve order → speed-tie draw (via `turn_order_key`)
    /// 2. for actor in [first, second]:
    ///    a. `BeforeMove` gate (may abort — status draws here)
    ///    b. if it acts: `ModifyCritRatio`(+crit draw) → `Accuracy`(+acc draw)
    ///       → `ModifyDamage`(+dmg roll) → `Damage`/`DamagingHit`
    ///    c. fire `Residual` + faint-check FOR THIS ACTOR (per-mover)
    ///    d. if this actor's residual KO'd it, or the move KO'd the defender →
    ///       STOP (cancel the second move)
    pub fn execute_turn<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        actions: [BattleAction<P>; 2],
        rng: &mut dyn BattleRng,
    ) -> StackTurnResult {
        Self::execute_turn_inner(
            provider, state, effects, actions, rng, None, None, None, None,
        )
    }

    /// Execute a turn with an explicit per-battle `host` (e.g. `&RulesHost<P>`)
    /// and optional mutable `observer` (e.g. `&mut TraceSink`), threading both
    /// into every handler dispatch and `drain_pending_boosts` wave.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_turn_with<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        actions: [BattleAction<P>; 2],
        rng: &mut dyn BattleRng,
        host: Option<&dyn core::any::Any>,
        observer: Option<&mut dyn core::any::Any>,
    ) -> StackTurnResult {
        Self::execute_turn_inner(
            provider, state, effects, actions, rng, None, None, host, observer,
        )
    }

    /// Like [`execute_turn`](Self::execute_turn) but also returns a generic
    /// [`TurnLog`] narrating the turn (move used / miss / crit / damage / heal /
    /// status / stat change / faint, in order) for a frontend to render.
    ///
    /// **ADDITIVE + DEFAULTED:** this runs the SAME turn as `execute_turn` — the
    /// identical `rng` draw order and identical final [`BattleState`] — and merely
    /// records a structural before/after diff at the driver's existing event sites.
    /// `execute_turn` is `execute_turn_logged` with the log discarded; the no-log
    /// path is byte-identical (it allocates nothing and observes nothing).
    pub fn execute_turn_logged<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        actions: [BattleAction<P>; 2],
        rng: &mut dyn BattleRng,
    ) -> (StackTurnResult, TurnLog<P>) {
        let mut log = TurnLog::new();
        let result = Self::execute_turn_inner(
            provider,
            state,
            effects,
            actions,
            rng,
            Some(&mut log),
            None,
            None,
            None,
        );
        (result, log)
    }

    /// Like [`execute_turn_logged`](Self::execute_turn_logged), additionally
    /// threading explicit `host` and `observer` references into every dispatch.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_turn_logged_with<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        actions: [BattleAction<P>; 2],
        rng: &mut dyn BattleRng,
        host: Option<&dyn core::any::Any>,
        observer: Option<&mut dyn core::any::Any>,
    ) -> (StackTurnResult, TurnLog<P>) {
        let mut log = TurnLog::new();
        let result = Self::execute_turn_inner(
            provider,
            state,
            effects,
            actions,
            rng,
            Some(&mut log),
            None,
            host,
            observer,
        );
        (result, log)
    }

    /// Execute a logged turn with a frontend action immediately before each actor.
    /// Ordering uses the selected actions before the callback; a cancelled second
    /// actor never invokes it. The callback may replace state/effects, for example
    /// when a trainer item or switch replaces that actor's selected move.
    pub fn execute_turn_logged_with_before_action<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        actions: [BattleAction<P>; 2],
        rng: &mut dyn BattleRng,
        before_action: &mut dyn FnMut(
            &mut BattleState<P>,
            &mut Vec<EffectState<P>>,
            BattlerRef,
            &mut BattleAction<P>,
            &mut dyn BattleRng,
        ),
    ) -> (StackTurnResult, TurnLog<P>) {
        let mut log = TurnLog::new();
        let result = Self::execute_turn_inner(
            provider,
            state,
            effects,
            actions,
            rng,
            Some(&mut log),
            Some(before_action),
            None,
            None,
        );
        (result, log)
    }

    /// The shared turn body. `log` is `None` for the plain path (zero observation,
    /// byte-identical) and `Some` for the logged path (snapshot + diff at each
    /// event site). All recording is gated behind `log`, so the `None` path runs
    /// exactly the original sequence.
    #[allow(clippy::too_many_arguments)]
    fn execute_turn_inner<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        actions: [BattleAction<P>; 2],
        rng: &mut dyn BattleRng,
        mut log: Option<&mut TurnLog<P>>,
        mut before_action: Option<
            &mut dyn FnMut(
                &mut BattleState<P>,
                &mut Vec<EffectState<P>>,
                BattlerRef,
                &mut BattleAction<P>,
                &mut dyn BattleRng,
            ),
        >,
        host: Option<&dyn core::any::Any>,
        mut observer: Option<&mut dyn core::any::Any>,
    ) -> StackTurnResult {
        // ── 1. Turn order (draws the order/speed-tie byte first, like pokered
        //       turn_order.rs:41 / move_execution draw order §4). ──
        let first = Self::resolve_first_mover(provider, state, &actions, rng);
        let mut mv = MoveContext::default();
        let result = Self::drive_turn(first, actions.map(Some), |actor, phase, selected| {
            let target = Self::opposing(actor);
            let obs = match &mut observer {
                Some(o) => Some(&mut **o),
                None => None,
            };
            match phase {
                TurnPhase::Action => {
                    if let Some(callback) = before_action.as_deref_mut() {
                        callback(state, effects, actor, selected, rng);
                    }
                    let forced = provider.forced_action(effects, actor, selected);
                    let pre = Self::snap_pair(state, target, actor, &log);
                    mv = MoveContext::default();
                    Self::resolve_action(
                        provider,
                        state,
                        effects,
                        &mut mv,
                        actor,
                        forced.as_ref().unwrap_or(selected),
                        rng,
                        log.as_deref_mut(),
                        host,
                        obs,
                    );
                    if let Some(log) = log.as_deref_mut() {
                        Self::diff_pair(log, state, [target, actor], pre);
                    }
                }
                TurnPhase::Residual => {
                    let fainted = Self::residual_and_faint(
                        provider,
                        state,
                        effects,
                        &mut mv,
                        actor,
                        rng,
                        log.as_deref_mut(),
                        host,
                        obs,
                    );
                    if fainted || Self::is_fainted(state, target) {
                        return ControlFlow::Break(());
                    }
                }
            }
            ControlFlow::Continue(())
        });
        StackTurnResult {
            first,
            second_cancelled: matches!(result, ControlFlow::Break(((), Some(_)))),
        }
    }

    /// Drain deferred [`QueuedBoost`] sub-events through `Event::TryBoost` in
    /// bounded waves (up to [`MAX_BOOST_CASCADE_WAVES`]).
    ///
    /// Each queued boost dispatches `Event::TryBoost` across all live sources
    /// via [`collect_handlers`] with `RelayVar::Int(boost.stages as i64)`. If
    /// no handler vetoes (`Bool(false)` / `Unit`), the provider applies the
    /// folded stage delta (honoring handlers that modify the relay integer via
    /// [`EffectProvider::apply_queued_boost`]). Any reactive handler (e.g.
    /// Defiant) that pushes follow-up boosts into `ctx.pending_boosts` runs in
    /// the subsequent wave. Residual items remaining after
    /// [`MAX_BOOST_CASCADE_WAVES`] are cleared so they never leak into later
    /// dispatches.
    #[allow(clippy::too_many_arguments)]
    pub fn drain_pending_boosts<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        mv: &mut MoveContext,
        rng: &mut dyn BattleRng,
        pending: &mut Vec<QueuedBoost>,
        host: Option<&dyn core::any::Any>,
        mut observer: Option<&mut dyn core::any::Any>,
    ) {
        let mut waves = 0usize;
        while !pending.is_empty() && waves < MAX_BOOST_CASCADE_WAVES {
            waves += 1;
            let batch = core::mem::take(pending);
            for boost in batch {
                let mut ctx = BattleCtx::new(state, effects, mv, rng);
                ctx.host = host;
                ctx.observer = match &mut observer {
                    Some(obs) => Some(&mut **obs),
                    None => None,
                };
                ctx.pending_boosts = Some(pending);
                let mut hs: Vec<CollectedHandler<P>> = Vec::new();
                collect_handlers(
                    &ctx,
                    provider,
                    None,
                    Event::TryBoost,
                    boost.target,
                    boost.source,
                    &mut hs,
                );
                let verdict =
                    run_event(&mut ctx, hs, RelayVar::Int(i64::from(boost.stages)), false);
                let applied = match verdict {
                    RelayVar::Bool(false) | RelayVar::Unit => None,
                    RelayVar::Int(v) => Some(QueuedBoost {
                        stages: v.clamp(i64::from(i8::MIN), i64::from(i8::MAX)) as i8,
                        ..boost
                    }),
                    _ => Some(boost),
                };
                if let Some(effective) = applied {
                    provider.apply_queued_boost(ctx.state, effective);
                }
            }
        }
        // Never leave unconsumed boosts behind when hitting the wave cap.
        pending.clear();
    }

    /// Resolve a single actor's `Fight` action through the event chain
    /// (design §2 step 2a/2b). Switch/UseItem/Run/Nothing are no-ops for the
    /// POC slice (one damaging move per side).
    #[allow(clippy::too_many_arguments)]
    fn resolve_action<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        mv: &mut MoveContext,
        actor: BattlerRef,
        action: &BattleAction<P>,
        rng: &mut dyn BattleRng,
        log: Option<&mut TurnLog<P>>,
        host: Option<&dyn core::any::Any>,
        mut observer: Option<&mut dyn core::any::Any>,
    ) {
        let mut pending_boosts: Vec<QueuedBoost> = Vec::new();
        {
            let obs = match &mut observer {
                Some(o) => Some(&mut **o),
                None => None,
            };
            Self::resolve_action_body(
                provider,
                state,
                effects,
                mv,
                actor,
                action,
                rng,
                log,
                host,
                obs,
                &mut pending_boosts,
            );
        }
        if !pending_boosts.is_empty() {
            Self::drain_pending_boosts(
                provider,
                state,
                effects,
                mv,
                rng,
                &mut pending_boosts,
                host,
                observer,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_action_body<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        mv: &mut MoveContext,
        actor: BattlerRef,
        action: &BattleAction<P>,
        rng: &mut dyn BattleRng,
        mut log: Option<&mut TurnLog<P>>,
        host: Option<&dyn core::any::Any>,
        observer: Option<&mut dyn core::any::Any>,
        pending_boosts: &mut Vec<QueuedBoost>,
    ) {
        let move_ = match action {
            BattleAction::Fight { move_ } => move_.clone(),
            _ => return,
        };
        let Some(eff) = provider.effect_for_move(&move_) else {
            return;
        };
        let target = Self::opposing(actor);

        let mut ctx = BattleCtx::new(state, effects, mv, rng);
        ctx.host = host;
        ctx.observer = observer;
        ctx.pending_boosts = Some(pending_boosts);

        // 2a. BeforeMove gate (status draws here — para full-para in the POC).
        // The gate handler returns `Fail`/`FailSilent` to abort the move; a
        // `Bool(false)` relay means "cannot act".
        let gate = Self::fire(
            &mut ctx,
            eff,
            Event::BeforeMove,
            target,
            actor,
            RelayVar::Bool(true),
        );
        if matches!(gate, RelayVar::Bool(false) | RelayVar::Unit) {
            if let Some(l) = log.as_deref_mut() {
                l.push(TurnEvent::Blocked { actor });
            }
            return;
        }

        let move_ = provider.resolved_move(ctx.state, ctx.effects, actor, &move_);
        let Some(eff) = provider.effect_for_move(&move_) else {
            return;
        };

        // 2a′. RESOURCE COST GATE (doc 13 §4 — the MP/SP/mana cost check). Fires
        // AFTER the `BeforeMove` status gate has allowed the move, and BEFORE the
        // crit/accuracy/damage draws, so a move the actor CANNOT pay is prevented
        // (the existing `BeforeMove`/`Fail` prevention path: an early `return`,
        // identical in shape to a fully-paralyzed abort) and consumes NONE of the
        // crit/acc/damage rng either. The check and the deduction are PURE
        // ARITHMETIC — they touch no `rng`. With the default empty cost and the
        // empty-by-default `ResourcePool`, this whole block is INERT (an empty
        // loop), so every existing battle and the stack-parity draw sequence are
        // byte-identical.
        let costs = provider.move_cost(&move_);
        if !costs.is_empty() {
            let actor_b = ctx.battler(actor);
            if !costs
                .iter()
                .all(|(id, amt)| actor_b.can_pay_resource(*id, *amt))
            {
                if let Some(l) = log.as_deref_mut() {
                    l.push(TurnEvent::Blocked { actor });
                }
                return; // cannot pay → move prevented (no rng consumed)
            }
            for (id, amt) in costs {
                ctx.battler_mut(actor).pay_resource(*id, *amt);
            }
        }

        // The move passed the BeforeMove gate + the resource cost → it executes.
        // Record it (the *effective* move; a lock-in override is already resolved
        // by the driver before resolve_action is called). Gated behind `log`.
        if let Some(l) = log.as_deref_mut() {
            l.push(TurnEvent::MoveUsed {
                actor,
                move_: move_.clone(),
            });
        }

        // 2b. crit → accuracy → damage. Crit is drawn BEFORE accuracy
        // (design §4, bug-critical), guaranteed by the FIRE ORDER here — not by
        // handler priority.
        //
        // INVARIANT (DO NOT SWAP THESE TWO `fire` CALLS): `ModifyCritRatio`
        // MUST fire before `Accuracy`, so the crit byte is drawn before the
        // accuracy byte (matching pokered's `MoveRandoms` field order). An audit
        // agent previously swapped these and broke Gen-1 fidelity silently. This
        // ordering is pinned by a STANDING DRAW-ORDER GUARD in pokered-core:
        // `battle::stack_parity::assert_crit_drawn_before_accuracy` (test
        // `crit_is_drawn_before_accuracy`). Swapping these lines makes that test
        // FAIL loudly.
        ctx.mv.is_critical = false;
        Self::fire(
            &mut ctx,
            eff,
            Event::ModifyCritRatio,
            target,
            actor,
            RelayVar::Unit,
        );

        let acc = Self::fire(
            &mut ctx,
            eff,
            Event::Accuracy,
            target,
            actor,
            RelayVar::Bool(true),
        );
        if matches!(acc, RelayVar::Bool(false)) {
            ctx.mv.move_missed = true;
            if let Some(l) = log.as_deref_mut() {
                l.push(TurnEvent::Missed { actor });
            }
            // ── on:Miss seam (blueprint 15 §3 + dual-kernel passive alignment).
            //    Fire `OnMiss` across the move AND all live ability/item/volatile/
            //    side/field sources via `collect_handlers`. When a game leaves the
            //    extra resolvers defaulted, `collect_handlers` reduces to identity
            //    with `collect_from_effect` (zero RNG drawn, byte-identical stream);
            //    when a game implements ability/item resolvers, both move self-crash
            //    and attacker/defender miss-reactive passives participate with each
            //    holder's true `EffectHost`.
            Self::fire_all(
                &mut ctx,
                provider,
                Some(eff),
                Event::OnMiss,
                target,
                actor,
                RelayVar::Unit,
            );
            return; // missed
        }

        Self::fire(
            &mut ctx,
            eff,
            Event::ModifyDamage,
            target,
            actor,
            RelayVar::Unit,
        );

        // ── Effectiveness fold (design doc 12 §1.1). Inert at 1× when no handler
        //    subscribes (the empty-`hs` `run_event` returns the relay unchanged,
        //    dispatch.rs `for h in hs` never runs), so the write-back is an
        //    identity no-op and every existing game/test is byte-identical.
        //    - lift the formula-computed number into the Damage lane,
        //    - let handlers fold it via `RelayVar::scale` (chart 2×, 1/2×; 0× = immune),
        //    - write back so the apply at the next line stays the single source of
        //      truth (the number still lives in `ctx.mv.damage`).
        //    Fires AFTER `ModifyDamage` (screen/item/weather precede the chart) and
        //    BEFORE `DamagingHit` (on-hit reactions see the post-effectiveness number).
        let eff_in = RelayVar::Damage(ctx.mv.damage);
        let eff_out = Self::fire(&mut ctx, eff, Event::Effectiveness, target, actor, eff_in);
        ctx.mv.damage = eff_out.as_damage(); // non-Damage relay ⇒ 0 (event.rs as_damage)

        // The hit landed → record a crit if the crit pipeline flagged one. ("Critical
        // hit!" text shows only on a connecting hit, never on a miss — hence here,
        // past the miss return, not at ModifyCritRatio.)
        if ctx.mv.is_critical {
            if let Some(l) = log.as_deref_mut() {
                l.push(TurnEvent::Crit { actor });
            }
        }

        // ── Damage-application fold (`Event::Damage`, taxonomy Group C). A defender
        //    effect may INTERCEPT the incoming HP loss before it lands — Substitute
        //    absorbs it into a proxy HP pool (returning `Set(Damage(0))`), Endure /
        //    Sturdy floor it to 1, Disguise zeroes the first hit. Fires AFTER the
        //    effectiveness fold (the number is final) and BEFORE the hp write.
        //
        //    The FOLDED number is what lands on hp — but `ctx.mv.{damage,last_damage}`
        //    keep the MOVE's real (pre-fold) damage, because the DamagingHit riders read
        //    the number the MOVE dealt, not the post-sink residual: recoil/drain via
        //    `last_damage`, multi-hit re-hits via `damage`, Counter's recorder. (A sub
        //    that absorbs 120 still owes 30 recoil / 60 drain / a 120 second hit.)
        //
        //    ADDITIVE + DEFAULTED: with NO `Damage` subscriber the fold returns the relay
        //    unchanged, so `folded == pre` and this is byte-identical to a plain apply
        //    (`ctx.mv.damage` is never rewritten, no rng drawn, no state change).
        let pre = ctx.mv.damage;
        let folded = Self::fire(
            &mut ctx,
            eff,
            Event::Damage,
            target,
            actor,
            RelayVar::Damage(pre),
        )
        .as_damage();
        if folded > 0 {
            ctx.battler_mut(target).take_damage(folded);
        }
        // `last_damage` = the damage the MOVE dealt (to the mon OR its sink), for the
        // recoil/drain `LastDamage` reads — matching the oracle, which bases them on the
        // real formula number even against a Substitute.
        if pre > 0 {
            ctx.mv.last_damage = pre;
        }
        Self::fire(
            &mut ctx,
            eff,
            Event::DamagingHit,
            target,
            actor,
            RelayVar::Damage(pre),
        );
    }

    /// Fire one event through one effect's hooks and return the folded relay.
    fn fire<P: EffectProvider>(
        ctx: &mut BattleCtx<'_, P>,
        eff: &'static super::event::Effect<P>,
        ev: Event,
        target: BattlerRef,
        source: BattlerRef,
        relay: RelayVar,
    ) -> RelayVar {
        let mut hs: Vec<CollectedHandler<P>> = Vec::new();
        collect_from_effect(ctx, eff, ev, target, source, &mut hs);
        run_event(ctx, hs, relay, false)
    }

    /// Fire one event across `src_eff` and all live volatile/ability/item/side/field
    /// sources via [`collect_handlers`], returning the folded relay.
    fn fire_all<P: EffectProvider>(
        ctx: &mut BattleCtx<'_, P>,
        provider: &P,
        src_eff: Option<&'static super::event::Effect<P>>,
        ev: Event,
        target: BattlerRef,
        source: BattlerRef,
        relay: RelayVar,
    ) -> RelayVar {
        let mut hs: Vec<CollectedHandler<P>> = Vec::new();
        collect_handlers(ctx, provider, src_eff, ev, target, source, &mut hs);
        run_event(ctx, hs, relay, false)
    }

    /// Per-mover residual (design §2 step 2c): fire `Residual` on the acting
    /// side's host, then report whether the acting battler fainted.
    ///
    /// Two generic, game-agnostic residual sources fire, in this fixed order:
    ///   1. the actor's **non-volatile status** effect (`effect_for_status`) — the
    ///      slice-1 route (Gen-1 burn/poison live in the `status` byte);
    ///   2. each **live volatile** hosted on the actor (`effect_for_volatile`),
    ///      walked in the arena's stable `id` order (design §3.4: every live
    ///      effect contributes its handlers).
    ///
    /// The engine fixes only this *source* order (status sources, then volatile
    /// sources in arena order) and the per-effect hook `order` within each
    /// `run_event`; it knows NOTHING of which volatile is toxic vs leech, the
    /// `/16`, or the "status damage then leech" Gen-1 sequencing. The game makes
    /// the ASM order hold by stamping its volatiles' arena ids (toxic < leech) and
    /// hook `order` values — so a single `if gen==1` never enters the engine.
    #[allow(clippy::too_many_arguments)]
    fn residual_and_faint<P: EffectProvider>(
        provider: &P,
        state: &mut BattleState<P>,
        effects: &mut Vec<EffectState<P>>,
        mv: &mut MoveContext,
        actor: BattlerRef,
        rng: &mut dyn BattleRng,
        mut log: Option<&mut TurnLog<P>>,
        host: Option<&dyn core::any::Any>,
        mut observer: Option<&mut dyn core::any::Any>,
    ) -> bool {
        use super::log::HpChangeCause;
        let opp = Self::opposing(actor);

        // 1. Non-volatile status residual (burn/poison) → `Status(s)`.
        let status = state_status(state, actor);
        if let Some(s) = status {
            if let Some(eff) = provider.effect_for_status(&s) {
                let pre = Self::snap_pair(state, actor, opp, &log);
                let mut pending_boosts: Vec<QueuedBoost> = Vec::new();
                {
                    let mut ctx = BattleCtx::new(state, effects, mv, rng);
                    ctx.host = host;
                    ctx.observer = match &mut observer {
                        Some(o) => Some(&mut **o),
                        None => None,
                    };
                    ctx.pending_boosts = Some(&mut pending_boosts);
                    Self::fire(&mut ctx, eff, Event::Residual, actor, actor, RelayVar::Unit);
                }
                if !pending_boosts.is_empty() {
                    let obs = match &mut observer {
                        Some(o) => Some(&mut **o),
                        None => None,
                    };
                    Self::drain_pending_boosts(
                        provider,
                        state,
                        effects,
                        mv,
                        rng,
                        &mut pending_boosts,
                        host,
                        obs,
                    );
                }
                if let Some(l) = log.as_deref_mut() {
                    let cause = HpChangeCause::Status(s.clone());
                    if let Some(p) = &pre[0] {
                        Self::emit_diff(l, state, actor, p, Some(cause.clone()));
                    }
                    if let Some(p) = &pre[1] {
                        Self::emit_diff(l, state, opp, p, Some(cause));
                    }
                }
            }
        }

        // 2. Volatile residuals, in the arena's stable id order → `Volatile`.
        let mut volatiles: Vec<(
            EffectId,
            P::EffectStateKind,
            &'static super::event::Effect<P>,
        )> = effects
            .iter()
            .filter(|e| e.host == actor)
            .filter_map(|e| {
                provider
                    .effect_for_volatile(&e.kind)
                    .map(|eff| (e.id, e.kind.clone(), eff))
            })
            .collect();
        volatiles.sort_by_key(|(id, _, _)| *id);
        for (_id, kind, eff) in volatiles {
            let pre = Self::snap_pair(state, actor, opp, &log);
            let mut pending_boosts: Vec<QueuedBoost> = Vec::new();
            {
                let mut ctx = BattleCtx::new(state, effects, mv, rng);
                ctx.host = host;
                ctx.observer = match &mut observer {
                    Some(o) => Some(&mut **o),
                    None => None,
                };
                ctx.pending_boosts = Some(&mut pending_boosts);
                Self::fire(&mut ctx, eff, Event::Residual, actor, actor, RelayVar::Unit);
            }
            if !pending_boosts.is_empty() {
                let obs = match &mut observer {
                    Some(o) => Some(&mut **o),
                    None => None,
                };
                Self::drain_pending_boosts(
                    provider,
                    state,
                    effects,
                    mv,
                    rng,
                    &mut pending_boosts,
                    host,
                    obs,
                );
            }
            if let Some(l) = log.as_deref_mut() {
                // Both the actor's Damaged AND the opponent's paired Healed (Leech Seed's
                // drain-to-source) carry the SAME volatile kind.
                if let Some(p) = &pre[0] {
                    Self::emit_diff(
                        l,
                        state,
                        actor,
                        p,
                        Some(HpChangeCause::Volatile(kind.clone())),
                    );
                }
                if let Some(p) = &pre[1] {
                    Self::emit_diff(
                        l,
                        state,
                        opp,
                        p,
                        Some(HpChangeCause::Volatile(kind.clone())),
                    );
                }
            }
        }

        Self::is_fainted(state, actor)
    }

    /// Determine the first mover from the provider's RNG-free
    /// [`turn_order_rank`](EffectProvider::turn_order_rank), drawing **exactly
    /// one** byte iff the ranks tie (the single turn-order RNG site, mirroring
    /// pokered's `order_random` coin flip — design §2/§4). On a tie, `byte < 128`
    /// keeps the player first (matching `turn_order.rs:41`).
    fn resolve_first_mover<P: EffectProvider>(
        provider: &P,
        state: &BattleState<P>,
        actions: &[BattleAction<P>; 2],
        rng: &mut dyn BattleRng,
    ) -> FirstMover {
        let player_move = move_of(&actions[0]);
        let enemy_move = move_of(&actions[1]);
        let player_rank = match player_move {
            Some(m) => provider.turn_order_rank(state, BattlerRef::PLAYER, &m),
            None => (0, 0),
        };
        let enemy_rank = match enemy_move {
            Some(m) => provider.turn_order_rank(state, BattlerRef::OPPONENT, &m),
            None => (0, 0),
        };
        match player_rank.cmp(&enemy_rank) {
            core::cmp::Ordering::Less => FirstMover::Player,
            core::cmp::Ordering::Greater => FirstMover::Opponent,
            core::cmp::Ordering::Equal => {
                // Exact tie → ONE coin-flip byte (the only turn-order draw).
                if rng.next_u8() < 128 {
                    FirstMover::Player
                } else {
                    FirstMover::Opponent
                }
            }
        }
    }

    fn opposing(who: BattlerRef) -> BattlerRef {
        BattlerRef::new(if who.side == 0 { 1 } else { 0 }, who.slot)
    }

    // ── Turn-event log helpers (P6a). All read-only over `state`; only invoked on
    //    the logged path (`execute_turn_logged`). The plain `execute_turn` passes
    //    `None`, so `snap_pair` returns empty snapshots and `diff_pair`/`emit_diff`
    //    are never reached — the no-log path is byte-identical. ──

    /// Snapshot a battler's loggable state, or `None` if the slot is absent.
    fn snapshot<P: EffectProvider>(state: &BattleState<P>, who: BattlerRef) -> Option<Snap<P>> {
        let party = if who.side == 0 {
            &state.player_battlers
        } else {
            &state.opponent_battlers
        };
        party.get(who.slot as usize).map(|b| Snap {
            hp: b.hp,
            status: b.status.clone(),
            stages: b.stat_stages.clone(),
        })
    }

    /// Snapshot an ordered pair of battlers iff `log` is active; else two `None`s
    /// (so the plain path allocates/clones nothing).
    fn snap_pair<P: EffectProvider>(
        state: &BattleState<P>,
        a: BattlerRef,
        b: BattlerRef,
        log: &Option<&mut TurnLog<P>>,
    ) -> [Option<Snap<P>>; 2] {
        if log.is_none() {
            return [None, None];
        }
        [Self::snapshot(state, a), Self::snapshot(state, b)]
    }

    /// Emit the diff for an ordered pair against their pre-action snapshots.
    fn diff_pair<P: EffectProvider>(
        log: &mut TurnLog<P>,
        state: &BattleState<P>,
        order: [BattlerRef; 2],
        pre: [Option<Snap<P>>; 2],
    ) {
        for (who, p) in order.into_iter().zip(pre.into_iter()) {
            if let Some(p) = p {
                Self::emit_diff(log, state, who, &p, None); // move-phase HP change: no cause
            }
        }
    }

    /// Push the structural [`TurnEvent`]s implied by `who`'s state change since
    /// `pre`: HP delta (damage/heal), status delta, stat-stage deltas, then faint.
    fn emit_diff<P: EffectProvider>(
        log: &mut TurnLog<P>,
        state: &BattleState<P>,
        who: BattlerRef,
        pre: &Snap<P>,
        cause: Option<super::log::HpChangeCause<P>>,
    ) {
        let Some(post) = Self::snapshot(state, who) else {
            return;
        };
        // HP delta — tagged with `cause` (None for move damage/heal, Some for a residual).
        if post.hp < pre.hp {
            log.push(TurnEvent::Damaged {
                target: who,
                amount: pre.hp - post.hp,
                cause,
            });
        } else if post.hp > pre.hp {
            log.push(TurnEvent::Healed {
                target: who,
                amount: post.hp - pre.hp,
                cause,
            });
        }
        // Non-volatile status delta.
        if pre.status != post.status {
            match (&pre.status, &post.status) {
                (None, Some(s)) => log.push(TurnEvent::StatusInflicted {
                    target: who,
                    status: s.clone(),
                }),
                (Some(s), None) => log.push(TurnEvent::StatusCured {
                    target: who,
                    status: s.clone(),
                }),
                // A status replaced by a different one: report the new one inflicted.
                (Some(_), Some(s)) => log.push(TurnEvent::StatusInflicted {
                    target: who,
                    status: s.clone(),
                }),
                (None, None) => {}
            }
        }
        // Stat-stage deltas: keys present after, then keys that were cleared.
        for (stat, &after) in post.stages.iter() {
            let before = pre.stages.get(*stat).copied().unwrap_or(0);
            if after != before {
                log.push(TurnEvent::StatChanged {
                    target: who,
                    stat: *stat,
                    delta: after - before,
                });
            }
        }
        for (stat, &before) in pre.stages.iter() {
            if post.stages.get(*stat).is_none() && before != 0 {
                log.push(TurnEvent::StatChanged {
                    target: who,
                    stat: *stat,
                    delta: -before,
                });
            }
        }
        // Faint last — after the damage that caused it.
        if pre.hp > 0 && post.hp == 0 {
            log.push(TurnEvent::Fainted { who });
        }
    }

    fn is_fainted<P: EffectProvider>(state: &BattleState<P>, who: BattlerRef) -> bool {
        let party = if who.side == 0 {
            &state.player_battlers
        } else {
            &state.opponent_battlers
        };
        party
            .get(who.slot as usize)
            .map(|b| b.hp == 0)
            .unwrap_or(true)
    }
}

/// A before-action snapshot of one battler's loggable state (P6a). Taken only on
/// the logged path; diffed against the post-action state to derive [`TurnEvent`]s.
struct Snap<P: BattleProvider + ?Sized> {
    hp: crate::battle::BattleValue,
    status: Option<P::Status>,
    stages: EnumMap<P::Stat, i8>,
}

/// Extract the chosen move from a `Fight` action (other actions have no move).
fn move_of<P: BattleProvider + ?Sized>(action: &BattleAction<P>) -> Option<P::Move> {
    match action {
        BattleAction::Fight { move_ } => Some(move_.clone()),
        _ => None,
    }
}

fn state_status<P: EffectProvider>(state: &BattleState<P>, who: BattlerRef) -> Option<P::Status> {
    let party = if who.side == 0 {
        &state.player_battlers
    } else {
        &state.opponent_battlers
    };
    party.get(who.slot as usize).and_then(|b| b.status.clone())
}
