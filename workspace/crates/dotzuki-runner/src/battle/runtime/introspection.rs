impl Battle {
    // ── introspection (runner, tests) ───────────────────────────────────────

    /// The active player combatant.
    pub fn player(&self) -> &Combatant {
        &self.party[self.active]
    }
    /// The whole party (index 0 fights unless switched).
    pub fn party(&self) -> &[Combatant] {
        &self.party
    }
    /// The active member's index in [`party`](Self::party).
    pub fn active_index(&self) -> usize {
        self.active
    }
    /// The enemy combatant.
    pub fn enemy(&self) -> &Combatant {
        &self.enemy
    }
    /// How many enemies still wait behind the active one (v2-d encounters).
    pub fn enemies_remaining(&self) -> usize {
        self.enemies.len()
    }
    /// Whether this is a trainer battle (Run is blocked).
    pub fn is_trainer(&self) -> bool {
        self.trainer
    }
    /// The money the runner pays the player on a win (0 for wild battles).
    pub fn trainer_money(&self) -> u32 {
        self.trainer_money
    }
    /// The result, once the battle has ended (set when the last narration
    /// line is dismissed).
    pub fn outcome(&self) -> Option<BattleOutcome> {
        self.outcome
    }
    /// The full narration history.
    pub fn log(&self) -> &[String] {
        &self.log
    }
    /// The RON hook state, when this battle compiled one (tests, debug).
    pub fn hooks(&self) -> Option<&HookState> {
        self.hooks.as_ref()
    }
    /// The live inventory (record id → count).
    pub fn inventory(&self) -> &HashMap<String, u32> {
        &self.inventory
    }
    /// The currently stocked battle-usable items in the exact order shown by
    /// `Phase::Items` [`menu_items`](Self::menu_items).
    pub fn usable_battle_items(&self) -> Vec<&BattleItem> {
        self.usable_items()
            .into_iter()
            .map(|i| &self.items[i])
            .collect()
    }
    /// The persistent party state (v2-b) for the runner to keep between
    /// battles: every member's current HP/MP and status — plus level/exp
    /// (v2-c).
    pub fn party_state(&self) -> Vec<PartyMemberState> {
        self.party
            .iter()
            .map(|c| PartyMemberState {
                id: c.id.clone(),
                hp: c.hp,
                mp: c.mp,
                status: c.status.clone(),
                level: c.level,
                level_explicit: c.level_explicit,
                exp: c.exp,
                equipment: c.equipment.clone(),
            })
            .collect()
    }
    /// `true` while a player menu owns input.
    pub fn in_menu(&self) -> bool {
        !matches!(self.phase, Phase::Narrate { .. }) && self.outcome.is_none()
    }
    /// The narration line currently on screen.
    pub fn current_line(&self) -> Option<&str> {
        match &self.phase {
            Phase::Narrate { lines, .. } => lines.front().map(String::as_str),
            _ => None,
        }
    }
    /// The current menu's labels (marked `×` entries are unselectable).
    pub fn menu_items(&self) -> Vec<String> {
        match &self.phase {
            Phase::Root => self.root_items(),
            Phase::Skills => self.skill_items(),
            Phase::Party | Phase::ForcedSwitch => self.party_items(),
            Phase::Items => self.item_items(),
            Phase::ItemTarget { item_idx } => self.item_target_items(*item_idx),
            Phase::Narrate { .. } => Vec::new(),
        }
    }

    /// The root menu (Item only when the project configures usable items;
    /// Run always — v2-d).
    fn root_items(&self) -> Vec<String> {
        let mut items = vec!["Fight".to_string(), "Party".to_string()];
        if !self.items.is_empty() {
            items.push("Item".to_string());
        }
        items.push("Run".to_string());
        items
    }

    /// The skill-menu labels (name + cost; unaffordable entries are marked).
    fn skill_items(&self) -> Vec<String> {
        self.player()
            .skills
            .iter()
            .map(|s| {
                let label = if s.cost > 0 {
                    format!("{} {}MP", s.name, s.cost)
                } else {
                    s.name.clone()
                };
                if s.cost > self.player().mp {
                    format!("× {label}")
                } else {
                    label
                }
            })
            .collect()
    }

    /// The party-list labels (name + HP + status; the active member and
    /// fainted members are marked `×` and cannot be picked).
    fn party_items(&self) -> Vec<String> {
        self.party
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut label = format!("{} {}/{}", c.name, c.hp, c.max_hp);
                if let Some(status) = &c.status {
                    label.push_str(&format!(" ({status})"));
                }
                if i == self.active || c.hp == 0 {
                    format!("× {label}")
                } else {
                    label
                }
            })
            .collect()
    }

    /// The item-list labels (name + count) for items still in the inventory.
    fn item_items(&self) -> Vec<String> {
        self.usable_items()
            .iter()
            .map(|&i| {
                let item = &self.items[i];
                let count = self.inventory.get(&item.id).copied().unwrap_or(0);
                format!("{} ×{count}", item.name)
            })
            .collect()
    }

    /// Whether `item` may target `member` in the battle party target picker.
    fn item_can_target(&self, item: &BattleItem, member: &Combatant) -> bool {
        if item.revive {
            member.hp == 0
        } else {
            member.hp > 0
        }
    }

    /// Default initial cursor index when opening the party target picker for `item`.
    fn default_item_target(&self, item: &BattleItem) -> usize {
        if item.revive {
            return self.first_fainted();
        }
        // Prefer the first living ally who actually benefits from the item,
        // falling back to the active fighter (or first living ally).
        if let Some(idx) = self.party.iter().position(|c| {
            c.hp > 0
                && ((item.heal > 0 && c.hp < c.max_hp)
                    || (item.heal_mp > 0 && c.mp < c.max_mp)
                    || item
                        .cure_status
                        .as_ref()
                        .is_some_and(|cure| cure.matches(c.status.as_deref())))
        }) {
            return idx;
        }
        if self.party.get(self.active).is_some_and(|c| c.hp > 0) {
            self.active
        } else {
            self.party.iter().position(|c| c.hp > 0).unwrap_or(0)
        }
    }

    /// The target-list labels for a battle item (revive items highlight fainted
    /// allies; HP/MP/cure items highlight living allies and show relevant pools).
    fn item_target_items(&self, item_idx: usize) -> Vec<String> {
        let Some(item) = self.items.get(item_idx) else {
            return Vec::new();
        };
        self.party
            .iter()
            .map(|c| {
                let mut label = format!("{} {}/{}", c.name, c.hp, c.max_hp);
                if item.heal_mp > 0 && c.max_mp > 0 {
                    label.push_str(&format!(" {}MP", c.mp));
                }
                if let Some(st) = &c.status {
                    label.push_str(&format!(" ({st})"));
                }
                if self.item_can_target(item, c) {
                    label
                } else {
                    format!("× {label}")
                }
            })
            .collect()
    }

    /// The first fainted party index a revive item may target.
    fn first_fainted(&self) -> usize {
        self.party.iter().position(|c| c.hp == 0).unwrap_or(0)
    }

    /// Indexes into `items` of the items with a positive inventory count.
    fn usable_items(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.inventory.get(&item.id).copied().unwrap_or(0) > 0)
            .map(|(i, _)| i)
            .collect()
    }

    /// The first party index a switch may target (living, not active).
    fn first_switchable(&self) -> usize {
        self.party
            .iter()
            .enumerate()
            .position(|(i, c)| i != self.active && c.hp > 0)
            .unwrap_or(0)
    }

    /// Move a cursor over `n` entries with Up/Down.
    fn move_cursor(&mut self, input: &InputState, n: usize) {
        let n = n.max(1);
        if input.is_just_pressed(GbButton::Up) {
            self.cursor = (self.cursor + n - 1) % n;
            if n > 1 {
                self.sfx_queue.push("cursor");
            }
        } else if input.is_just_pressed(GbButton::Down) {
            self.cursor = (self.cursor + 1) % n;
            if n > 1 {
                self.sfx_queue.push("cursor");
            }
        }
    }

}
