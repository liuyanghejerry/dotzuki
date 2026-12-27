//! The two-layer-debugging trace (doc 11 §5, last bullet): "the interpreter
//! **must** log `(EffectId, Event, op, relay before/after)` from day one or the
//! data author is pushed back into Rust." A wrong outcome may be in the data OR
//! the primitive; this trace tells them apart.
//!
//! The trace is **opt-in**: callers attach a [`TraceSink`] to
//! [`BattleCtx::observer`](dotzuki_engine::battle::stack::BattleCtx::observer)
//! (no TLS, no `static mut`, no `unsafe`). It records NO entropy — it never
//! draws RNG, never reads a clock, and never affects draw order.

use alloc::vec::Vec;

use dotzuki_engine::battle::stack::{EffectId, Event, QueuedBoost, RelayVar};

use crate::model::Op;

/// One deferred `TryBoost` sub-event emitted by [`Op::QueueTryBoost`] for the
/// outer driver to dispatch through the target's `Event::TryBoost` handlers
/// (Phase 2 nested-veto cascade).
///
/// Re-exported directly from [`dotzuki_engine::battle::stack::QueuedBoost`].
pub type PendingBoost = QueuedBoost;

/// One recorded interpreter step (doc 11 §5).
#[derive(Debug, Clone, PartialEq)]
pub struct TraceEvent {
    /// The firing hook's synthesized id (the `source_effect`).
    pub effect: EffectId,
    /// The closed event being folded.
    pub event: Event,
    /// The op that ran (cloned for inspection).
    pub op: Op,
    /// The relay BEFORE the op.
    pub before: RelayVar,
    /// The relay AFTER the op (the op's `HandlerResult` applied locally).
    pub after: RelayVar,
}

/// A collector of [`TraceEvent`]s, passed via
/// [`BattleCtx::observer`](dotzuki_engine::battle::stack::BattleCtx::observer).
#[derive(Debug, Default, Clone)]
pub struct TraceSink {
    /// The recorded steps, in fold order.
    pub events: Vec<TraceEvent>,
}

/// Record one step directly into `sink`. Pure: no RNG, no clock, no draw-order
/// effect.
pub(crate) fn record_into(
    sink: &mut TraceSink,
    effect: EffectId,
    event: Event,
    op: &Op,
    before: RelayVar,
    after: RelayVar,
) {
    sink.events.push(TraceEvent {
        effect,
        event,
        op: op.clone(),
        before,
        after,
    });
}
