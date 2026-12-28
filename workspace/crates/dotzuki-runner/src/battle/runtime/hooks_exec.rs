impl Battle {
    // ── RON effect hooks (v2-a) ─────────────────────────────────────────────

    /// Fire a status, weather, switch-in or held-item residual from a single
    /// record through the single synchronized hook boundary.
    fn fire_record_synced(
        &mut self,
        id: &str,
        event: Event,
        who: BattlerRef,
        lines: &mut VecDeque<String>,
        residual: bool,
    ) {
        let hooks = self
            .hooks
            .as_ref()
            .expect("record events require hook state");
        let rules = Arc::clone(&hooks.rules);
        let effects: Vec<_> = rules
            .record(id)
            .filter(|hook| hook.event == event)
            .collect();
        self.fire_synced(event, &effects, who, who, RelayVar::Unit, lines, residual);
    }

    /// Single canonical boundary for executing RON effect hooks against
    /// `Combatant`: returns immediately when no hook subscribes to `event`,
    /// otherwise syncs live `Combatant` state into the engine mirror, runs
    /// `run_event` plus bounded `TryBoost` cascades, narrates state diffs, and
    /// applies mirror pool deltas back to `Combatant` (preserving full `u32`
    /// HP/MP pools above `u16::MAX`).
    #[allow(clippy::too_many_arguments)]
    fn fire_synced(
        &mut self,
        event: Event,
        effects: &[&CompiledHook],
        target: BattlerRef,
        source: BattlerRef,
        relay: RelayVar,
        lines: &mut VecDeque<String>,
        residual: bool,
    ) -> RelayVar {
        if !effects.iter().any(|h| h.event == event) {
            return relay;
        }
        self.sync_to_mirrors();
        let (before, baselines) = {
            let hooks = self.hooks.as_ref().expect("fire requires hook state");
            (
                snap_mirrors(hooks),
                [
                    hooks::PoolBaseline::from_mirror(&hooks.state.player_battlers[0]),
                    hooks::PoolBaseline::from_mirror(&hooks.state.opponent_battlers[0]),
                ],
            )
        };
        let out = self.fire(event, effects, target, source, relay);
        self.narrate_diffs(&before, lines, residual);
        self.sync_from_mirrors_delta(baselines);
        out
    }

    /// Enable per-battle rules-interpreter tracing (no TLS or global state).
    pub fn enable_trace(&mut self) {
        if let Some(hooks) = self.hooks.as_mut() {
            hooks.trace = Some(dotzuki_rules::TraceSink::default());
        }
    }

    /// Disable per-battle rules-interpreter tracing and return collected steps.
    pub fn take_trace(&mut self) -> Option<dotzuki_rules::TraceSink> {
        self.hooks.as_mut().and_then(|hooks| hooks.trace.take())
    }

    /// Collect all participating handlers into one ordered relay fold.
    fn fire(
        &mut self,
        event: Event,
        effects: &[&CompiledHook],
        target: BattlerRef,
        source: BattlerRef,
        relay: RelayVar,
    ) -> RelayVar {
        let hooks = self.hooks.as_mut().expect("fire requires hook state");
        let mut adapter = hooks::RngAdapter(self.rng.as_mut());
        let mut ctx = BattleCtx::new(
            &mut hooks.state,
            &mut hooks.effects,
            &mut hooks.mv,
            &mut adapter,
        )
        .with_host(&hooks.rules.host)
        .with_pending_boosts(&mut hooks.pending_boosts);
        if let Some(sink) = hooks.trace.as_mut() {
            ctx = ctx.with_observer(sink);
        }
        let handlers = effects
            .iter()
            .filter(|h| h.event == event)
            .map(|h| {
                let host_who = match h.resolver {
                    ResolverKind::Ability | ResolverKind::Item => match h.holder {
                        HookHolder::Attacker => source,
                        HookHolder::Defender => target,
                    },
                    _ => source,
                };
                CollectedHandler::from_hook(
                    &ctx,
                    h.id,
                    h.effect_type,
                    &h.event_hook(),
                    dotzuki_engine::battle::stack::EffectHost::Battler(host_who),
                    target,
                    source,
                )
            })
            .collect();
        let out = run_event(&mut ctx, handlers, relay, false);
        drop(ctx);
        self.drain_pending_boosts();
        out
    }

    /// Drain deferred `QueueTryBoost` requests through active `Event::TryBoost`
    /// hooks in bounded waves so Intimidate/Clear Body/Defiant cascades match
    /// `StackDriver::drain_pending_boosts` (`HookScope::Direct`: field hooks
    /// and living battlers on either `boost.target` or `boost.source`).
    fn drain_pending_boosts(&mut self) {
        let mut try_boost_entries: Vec<(
            dotzuki_engine::battle::stack::EffectId,
            dotzuki_engine::battle::stack::EffectType,
            dotzuki_engine::battle::stack::EventHook<hooks::GenericProvider>,
            dotzuki_engine::battle::stack::EffectHost,
        )> = Vec::new();
        for _ in 0..dotzuki_engine::battle::stack::driver::MAX_BOOST_CASCADE_WAVES {
            let empty = self
                .hooks
                .as_ref()
                .expect("drain requires hook state")
                .pending_boosts
                .is_empty();
            if empty {
                break;
            }
            // Re-collect live TryBoost sources per wave (skipping KO'd battlers
            // and honoring status/ability/item/passive/weather changes made by
            // an earlier wave).
            try_boost_entries.clear();
            {
                let hooks = self.hooks.as_ref().expect("drain requires hook state");
                let rules = &hooks.rules;
                let mut push_record =
                    |id: &str, host: dotzuki_engine::battle::stack::EffectHost| {
                        for h in rules.record(id) {
                            if h.event == Event::TryBoost {
                                try_boost_entries.push((
                                    h.id,
                                    h.effect_type,
                                    h.event_hook(),
                                    host,
                                ));
                            }
                        }
                    };
                for (side, owner) in [
                    (Side::Player, &self.party[self.active]),
                    (Side::Enemy, &self.enemy),
                ] {
                    let mirror = hooks.battler(side);
                    if mirror.hp == 0 {
                        continue;
                    }
                    let host = dotzuki_engine::battle::stack::EffectHost::Battler(
                        HookState::battler_ref(side),
                    );
                    let mut seen: Vec<&str> = Vec::new();
                    if let Some(id) = owner.ability.as_deref() {
                        seen.push(id);
                        push_record(id, host);
                    }
                    if let Some(id) = owner.held_item.as_deref() {
                        if !seen.contains(&id) {
                            seen.push(id);
                            push_record(id, host);
                        }
                    }
                    for p in &owner.passive_effects {
                        if !seen.contains(&p.as_str()) {
                            seen.push(p.as_str());
                            push_record(p.as_str(), host);
                        }
                    }
                    if let Some(st) = owner.status.as_deref() {
                        if !seen.contains(&st) {
                            seen.push(st);
                            push_record(st, host);
                        }
                    }
                }
                if let Some(weather) = self.weather.as_deref() {
                    push_record(weather, dotzuki_engine::battle::stack::EffectHost::Field);
                }
            }

            let hooks = self.hooks.as_mut().expect("drain requires hook state");
            let wave = std::mem::take(&mut hooks.pending_boosts);
            for boost in wave {
                let mut adapter = hooks::RngAdapter(self.rng.as_mut());
                let mut ctx = BattleCtx::new(
                    &mut hooks.state,
                    &mut hooks.effects,
                    &mut hooks.mv,
                    &mut adapter,
                )
                .with_host(&hooks.rules.host)
                .with_pending_boosts(&mut hooks.pending_boosts);
                if let Some(sink) = hooks.trace.as_mut() {
                    ctx = ctx.with_observer(sink);
                }
                // Match engine `HookScope::Direct` semantics: field hooks and
                // active hosts matching either `boost.target` or `boost.source`.
                let handlers: Vec<_> = try_boost_entries
                    .iter()
                    .filter(|(_, _, _, host)| match host {
                        dotzuki_engine::battle::stack::EffectHost::Battler(who) => {
                            *who == boost.target || *who == boost.source
                        }
                        dotzuki_engine::battle::stack::EffectHost::Side(s) => {
                            *s == boost.target.side || *s == boost.source.side
                        }
                        dotzuki_engine::battle::stack::EffectHost::Field => true,
                    })
                    .map(|(id, eff_type, ev_hook, host)| {
                        CollectedHandler::from_hook(
                            &ctx,
                            *id,
                            *eff_type,
                            ev_hook,
                            *host,
                            boost.target,
                            boost.source,
                        )
                    })
                    .collect();
                let verdict = run_event(
                    &mut ctx,
                    handlers,
                    RelayVar::Int(i64::from(boost.stages)),
                    false,
                );
                drop(ctx);
                if !matches!(verdict, RelayVar::Bool(false) | RelayVar::Unit) {
                    let applied = match verdict {
                        RelayVar::Int(v) => dotzuki_engine::battle::stack::QueuedBoost {
                            stages: v.clamp(i64::from(i8::MIN), i64::from(i8::MAX)) as i8,
                            ..boost
                        },
                        _ => boost,
                    };
                    let _ = dotzuki_engine::battle::stack::EffectProvider::apply_queued_boost(
                        &hooks::GenericProvider,
                        &mut hooks.state,
                        applied,
                    );
                }
            }
        }
        self.hooks
            .as_mut()
            .expect("drain requires hook state")
            .pending_boosts
            .clear();
    }

    /// Copy the live pools (HP/MP/stats/stages/status) into the engine mirrors.
    fn sync_to_mirrors(&mut self) {
        let Some(hooks) = &mut self.hooks else { return };
        let (stat_names, status_names, has_resource) = (
            &hooks.rules.compiled().stats,
            &hooks.rules.status_names,
            hooks.rules.has_resource,
        );
        hooks::sync_to_mirror(
            &self.party[self.active],
            &mut hooks.state.player_battlers[0],
            stat_names,
            status_names,
            has_resource,
        );
        hooks::sync_to_mirror(
            &self.enemy,
            &mut hooks.state.opponent_battlers[0],
            stat_names,
            status_names,
            has_resource,
        );
    }

    /// Copy the pools back from the engine mirrors after a fire using signed
    /// deltas so `Combatant` pools above `u16::MAX` are preserved.
    fn sync_from_mirrors_delta(&mut self, baselines: [hooks::PoolBaseline; 2]) {
        let Some(hooks) = &mut self.hooks else { return };
        let (stat_names, status_names, has_resource) = (
            &hooks.rules.compiled().stats,
            &hooks.rules.status_names,
            hooks.rules.has_resource,
        );
        hooks::sync_from_mirror_delta(
            &hooks.state.player_battlers[0],
            &mut self.party[self.active],
            baselines[0],
            stat_names,
            status_names,
            has_resource,
        );
        hooks::sync_from_mirror_delta(
            &hooks.state.opponent_battlers[0],
            &mut self.enemy,
            baselines[1],
            stat_names,
            status_names,
            has_resource,
        );
    }

    /// Narrate the state changes a fire produced (status inflicted/cured,
    /// stat stages, HP/MP moved) by diffing the mirror snapshots. `residual`
    /// flavors HP loss as the status chip ("… is hurt by poison!").
    fn narrate_diffs(
        &mut self,
        before: &[MirrorSnap; 2],
        lines: &mut VecDeque<String>,
        residual: bool,
    ) {
        let names = [self.player().name.clone(), self.enemy.name.clone()];
        let Some(hooks) = &self.hooks else { return };
        let produced = diff_lines(hooks, before, [&names[0], &names[1]], residual);
        for line in produced {
            narrate(&mut self.log, lines, line);
        }
    }

    /// Resolve a landed skill through the move, ability and held-item hooks.
    fn perform_ron(
        &mut self,
        side: Side,
        skill: &Skill,
        effects: &[&CompiledHook],
        lines: &mut VecDeque<String>,
    ) {
        let (attacker, defender) = match side {
            Side::Player => (self.player(), &self.enemy),
            Side::Enemy => (&self.enemy, self.player()),
        };
        let subscribes = |event| effects.iter().any(|effect| effect.event == event);
        let eff_atk = attacker.eff_attack();
        let eff_def = defender.eff_defense();
        let def_element = defender.element.clone();
        let source = HookState::battler_ref(side);
        let target = HookState::battler_ref(match side {
            Side::Player => Side::Enemy,
            Side::Enemy => Side::Player,
        });

        self.hooks.as_mut().unwrap().mv = Default::default();

        // BeforeMove gate — only when the record subscribes. Relay starts
        // `Bool(true)`; a `Fail` (`VetoIf` / unaffordable `PayResource`)
        // yields `Bool(false)`, a silent veto `Unit`.
        if subscribes(Event::BeforeMove) {
            let out = self.fire_synced(
                Event::BeforeMove,
                effects,
                target,
                source,
                RelayVar::Bool(true),
                lines,
                false,
            );
            match out {
                RelayVar::Bool(false) => {
                    narrate(&mut self.log, lines, "But it failed!".to_string());
                    return;
                }
                RelayVar::Unit => {
                    return;
                }
                _ => {}
            }
        }

        // When the record subscribes to `Effectiveness` the hooks own the
        // scaling (author `ApplyTypeChart` for the chart); otherwise the v1
        // direct chart application applies in the precompute.
        let has_effectiveness_hooks = subscribes(Event::Effectiveness);

        let deals_damage = if skill.ron {
            skill.power > 0
        } else {
            matches!(skill.category, SkillCategory::Damage)
        };
        if deals_damage {
            let mult = if has_effectiveness_hooks {
                (1, 1)
            } else {
                self.chart
                    .mult(skill.element.as_deref(), def_element.as_deref())
            };
            let roll = damage_roll(skill.power, eff_atk, eff_def, mult, self.rng.as_mut());
            let was_crit = roll.crit;
            let mut eff_sign: i8 = if !has_effectiveness_hooks && roll.mult_num > roll.mult_den {
                1
            } else if !has_effectiveness_hooks && roll.mult_num < roll.mult_den {
                -1
            } else {
                0
            };
            self.hooks.as_mut().unwrap().mv.damage = roll.damage.min(u32::from(u16::MAX)) as u16;
            if roll.crit {
                narrate(&mut self.log, lines, "Critical hit!".to_string());
            }
            if !has_effectiveness_hooks {
                if roll.mult_num > roll.mult_den {
                    narrate(&mut self.log, lines, "It's super effective!".to_string());
                } else if roll.mult_num < roll.mult_den {
                    narrate(&mut self.log, lines, "It's not very effective…".to_string());
                }
            }

            // ModifyDamage fold (ScaleRelay/SetDamage ride here).
            let in_damage = self.hooks.as_ref().unwrap().mv.damage;
            let out = self.fire_synced(
                Event::ModifyDamage,
                effects,
                target,
                source,
                RelayVar::Damage(in_damage),
                lines,
                false,
            );
            match out {
                RelayVar::Damage(d) => self.hooks.as_mut().unwrap().mv.damage = d,
                RelayVar::Bool(false) => {
                    narrate(&mut self.log, lines, "But it failed!".to_string());
                    return;
                }
                RelayVar::Unit => {
                    return;
                }
                _ => {}
            }

            // Effectiveness fold (ApplyTypeChart; effectiveness narrated from
            // what the fold actually did to the number).
            if has_effectiveness_hooks {
                let in_damage = self.hooks.as_ref().unwrap().mv.damage;
                let out = self.fire_synced(
                    Event::Effectiveness,
                    effects,
                    target,
                    source,
                    RelayVar::Damage(in_damage),
                    lines,
                    false,
                );
                match out {
                    RelayVar::Damage(d) => {
                        self.hooks.as_mut().unwrap().mv.damage = d;
                        if d > in_damage {
                            eff_sign = 1;
                            narrate(&mut self.log, lines, "It's super effective!".to_string());
                        } else if d < in_damage {
                            eff_sign = -1;
                            narrate(&mut self.log, lines, "It's not very effective…".to_string());
                        }
                    }
                    RelayVar::Bool(false) => {
                        narrate(&mut self.log, lines, "But it failed!".to_string());
                        return;
                    }
                    RelayVar::Unit => {
                        return;
                    }
                    _ => {}
                }
            }

            // The Damage fold (absorb / floor / veto hooks), then apply.
            let in_damage = self.hooks.as_ref().unwrap().mv.damage;
            let out = self.fire_synced(
                Event::Damage,
                effects,
                target,
                source,
                RelayVar::Damage(in_damage),
                lines,
                false,
            );
            let final_damage = match out {
                RelayVar::Damage(d) => d,
                RelayVar::Bool(false) => {
                    narrate(&mut self.log, lines, "But it failed!".to_string());
                    return;
                }
                RelayVar::Unit => {
                    return;
                }
                _ => in_damage,
            };
            // Apply directly to the authoritative Combatant (preserving full u32 HP).
            let target_side = match side {
                Side::Player => Side::Enemy,
                Side::Enemy => Side::Player,
            };
            match target_side {
                Side::Player => {
                    let c = &mut self.party[self.active];
                    c.hp = c.hp.saturating_sub(u32::from(final_damage));
                }
                Side::Enemy => {
                    self.enemy.hp = self.enemy.hp.saturating_sub(u32::from(final_damage));
                }
            }
            self.hooks.as_mut().unwrap().mv.last_damage = final_damage;
            self.sync_to_mirrors();
            self.trigger_attack_fx(
                side,
                target_side,
                VfxKind::for_skill(skill),
                Some(u32::from(final_damage)),
                was_crit,
                eff_sign,
            );
            narrate(&mut self.log, lines, format!("{final_damage} damage!"));
        } else if skill.ron {
            let target_side = match side {
                Side::Player => Side::Enemy,
                Side::Enemy => Side::Player,
            };
            let vfx_kind = VfxKind::for_skill(skill);
            let fx_target = match vfx_kind {
                VfxKind::Heal | VfxKind::Buff => side,
                _ => target_side,
            };
            self.trigger_attack_fx(side, fx_target, vfx_kind, None, false, 0);
        }

        if !skill.ron && !matches!(skill.category, SkillCategory::Damage) {
            self.apply_table_skill(side, skill, lines);
        }

        // DamagingHit (secondary effects: InflictStatus riders etc.) — fired
        // after any landed hit, damaging or not, so a power-0 status skill's
        // riders still run.
        let last_damage = self.hooks.as_ref().unwrap().mv.last_damage;
        self.fire_synced(
            Event::DamagingHit,
            effects,
            target,
            source,
            RelayVar::Damage(last_damage),
            lines,
            false,
        );

        // AfterMove (per-action cleanup: self-chips, volatiles).
        self.fire_synced(
            Event::AfterMove,
            effects,
            target,
            source,
            RelayVar::Unit,
            lines,
            false,
        );
    }

    /// Whether the skill's RON record subscribes to `event`.
    fn subscribes(&self, skill_id: &str, event: Event) -> bool {
        self.hooks
            .as_ref()
            .is_some_and(|h| h.subscribes(skill_id, event))
    }

    /// The end-of-action residual: the acting combatant's status record's
    /// `Residual` hooks (poison chip etc., v2-a), its held-item record's
    /// `Residual` hooks (Leftovers-style heal, v2-e), and the active
    /// weather's `FieldResidual` hooks with this side as the target (v2-e —
    /// so on a full round each side ticks once). No-op without hooks.
    fn residual(
        &mut self,
        side: Side,
        last_existing_effect: Option<EffectId>,
        lines: &mut VecDeque<String>,
    ) {
        if self.hooks.is_none() {
            return;
        }
        let who = HookState::battler_ref(side);

        // 1. The persistent status's residual (v2-a) — read directly from the
        //    authoritative Combatant (no pre-sync needed).
        let status_id = match side {
            Side::Player => self.party[self.active].status.clone(),
            Side::Enemy => self.enemy.status.clone(),
        };
        if let Some(source_id) = status_id {
            self.fire_record_synced(&source_id, Event::Residual, who, lines, true);
        }

        // 2. The held item's + equipped passive items' residuals (v2-e).
        let mut item_ids: Vec<String> = Vec::new();
        {
            let owner = match side {
                Side::Player => &self.party[self.active],
                Side::Enemy => &self.enemy,
            };
            if let Some(held) = &owner.held_item {
                item_ids.push(held.clone());
            }
            for eff in &owner.passive_effects {
                if !item_ids.contains(eff) {
                    item_ids.push(eff.clone());
                }
            }
        }
        for item_id in item_ids {
            self.fire_record_synced(&item_id, Event::Residual, who, lines, false);
        }

        // 3. The weather's field residual (v2-e).
        if let Some(weather) = self.weather.clone() {
            self.fire_record_synced(&weather, Event::FieldResidual, who, lines, false);
        }

        // A positive amount counts the holder's completed actions. Zero denotes
        // an untimed volatile, which still clears on switch or battle end.
        if let (Some(hooks), Some(last)) = (&mut self.hooks, last_existing_effect) {
            hooks.effects.retain_mut(|effect| {
                if effect.host != who || effect.id.0 > last.0 || effect.kind.amount == 0 {
                    return true;
                }
                effect.kind.amount -= 1;
                effect.kind.amount != 0
            });
        }
    }

}
