// ── RunnerGame: shared bits ───────────────────────────────────────────────────

impl RunnerGame {
    /// The currency label (manifest `shop.currency`, default "G").
    pub(crate) fn currency(&self) -> &str {
        self.project
            .manifest()
            .shop
            .as_ref()
            .map(|s| s.currency.as_str())
            .unwrap_or(DEFAULT_CURRENCY)
    }

    /// Resolve the item ids an `openShop` command names into shelf entries
    /// (unknown ids open as name=id, price 0 — never a scene deadlock).
    pub(crate) fn build_shop_items(&self, ids: &[String]) -> Vec<ShopItem> {
        ids.iter()
            .map(|id| {
                let info = item_info(&self.project, id);
                ShopItem {
                    id: id.clone(),
                    name: info.name,
                    price: info.price,
                }
            })
            .collect()
    }

    /// Materialize the persistent inventory from the manifest's starting
    /// counts the first time menu/shop code needs it.
    pub(crate) fn ensure_inventory(&mut self) {
        if self.inventory.is_none() {
            self.inventory = Some(
                self.project
                    .manifest()
                    .battle
                    .as_ref()
                    .and_then(|b| b.items.as_ref())
                    .map(|i| i.starting.clone())
                    .unwrap_or_default(),
            );
        }
    }

    /// The active party roster: explicit `party_roster` if customized, else
    /// `battle.party.starting` from the manifest (`None` ⇒ all party records).
    pub(crate) fn active_party_roster(&self) -> Option<&[String]> {
        self.party_roster.as_deref().or_else(|| {
            self.project
                .manifest()
                .battle
                .as_ref()
                .and_then(|b| b.party.as_ref())
                .and_then(|p| p.starting.as_deref())
        })
    }

    /// Active party member ids in display/battle order (without parsing record JSON).
    pub(crate) fn active_party_ids(&self) -> Vec<String> {
        if let Some(roster) = self.active_party_roster() {
            return roster.to_vec();
        }
        self.project
            .manifest()
            .battle
            .as_ref()
            .and_then(|b| b.party.as_ref())
            .and_then(|p| self.project.table_dir_rel(&p.table))
            .map(|dir| self.project.records.ids(&dir).to_vec())
            .unwrap_or_default()
    }

    /// Materialize the persistent party state (full HP/MP, no status) the
    /// first time menu/party code needs it (e.g. a Bag heal before any battle).
    /// Level/exp seed from the records (the `levelField`, default 1 / 0).
    pub(crate) fn ensure_party_state(&mut self) {
        if self.party_state.is_none() {
            let has_levels = self
                .project
                .manifest()
                .battle
                .as_ref()
                .is_some_and(|b| b.levels.is_some());
            let members = party_info_with_roster(&self.project, None, self.active_party_roster());
            if !members.is_empty() {
                self.party_state = Some(
                    members
                        .into_iter()
                        .map(|m| PartyMemberState {
                            id: m.id,
                            hp: m.max_hp,
                            mp: m.max_mp,
                            status: None,
                            level: m.level,
                            level_explicit: has_levels,
                            exp: m.exp,
                            equipment: m.equipment,
                        })
                        .collect(),
                );
            }
        }
    }

    /// Recruit `id` into the active party (at `level_override` when `> 0`),
    /// returning `true` if newly added to the active roster.
    pub(crate) fn join_party(&mut self, id: &str, level_override: u8) -> bool {
        let (stats, levels, resource, rec) = {
            let Some(battle) = self.project.manifest().battle.as_ref() else {
                return false;
            };
            let Some(party_ref) = battle.party.as_ref() else {
                return false;
            };
            let Some(dir) = self.project.table_dir_rel(&party_ref.table) else {
                return false;
            };
            let Ok(rec) = self.project.records.read(&dir, id) else {
                log::warn!("joinParty('{id}'): no such record in party table");
                return false;
            };
            (
                battle.stats.clone().unwrap_or_default(),
                battle.levels.clone(),
                battle.resource.clone(),
                rec,
            )
        };
        self.ensure_party_state();
        let mut roster = self.active_party_ids();
        if roster.iter().any(|m| m == id) {
            return false;
        }
        roster.push(id.to_string());
        self.party_roster = Some(roster);

        let party = self.party_state.get_or_insert_with(Vec::new);
        if let Some(existing) = party.iter_mut().find(|m| m.id == id) {
            if level_override > 0 {
                existing.level = level_override;
                existing.level_explicit = true;
            }
            return true;
        }
        let level = resolve_combatant_level(
            &rec,
            levels.as_ref().map(|l| l.level_field.as_str()),
            None,
            Some(level_override),
        );
        let grown = |raw: u32| match &levels {
            Some(levels) => growth_stat(raw, level.max(1), levels.growth),
            None => raw,
        };
        let max_hp = grown(get_num(&rec, &stats.hp).unwrap_or(1));
        let max_mp = grown(
            resource
                .as_deref()
                .and_then(|f| get_num(&rec, f))
                .unwrap_or(0),
        );
        party.push(PartyMemberState {
            id: id.to_string(),
            hp: max_hp,
            mp: max_mp,
            status: None,
            level: level.max(1),
            level_explicit: level_override > 0 || levels.is_some(),
            exp: 0,
            equipment: std::collections::HashMap::new(),
        });
        true
    }

    /// Remove `id` from the active party roster while preserving its persistent
    /// state in `party_state` so rejoining retains level/EXP.
    pub(crate) fn leave_party(&mut self, id: &str) -> bool {
        self.ensure_party_state();
        let mut roster = self.active_party_ids();
        let before = roster.len();
        roster.retain(|m| m != id);
        if roster.len() == before {
            return false;
        }
        self.party_roster = Some(roster);
        true
    }

    /// Configured equipment slot ids (from `battle.equipment.slots` or defaults).
    pub(crate) fn equip_slots(&self) -> Vec<String> {
        self.project
            .manifest()
            .battle
            .as_ref()
            .and_then(|b| b.equipment.as_ref())
            .map(|e| e.slots.clone())
            .unwrap_or_else(|| {
                DEFAULT_EQUIP_SLOTS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect()
            })
    }

    /// Equip `item_id` onto party member `member_id`, decrementing the bag by 1
    /// and returning any previously equipped item in that slot to the bag.
    pub fn equip_item(&mut self, member_id: &str, item_id: &str) -> bool {
        let info = item_info(&self.project, item_id);
        let Some(slot) = info.equip_slot else {
            return false;
        };
        self.ensure_party_state();
        self.ensure_inventory();
        let inv = self
            .inventory
            .get_or_insert_with(std::collections::HashMap::new);
        let count = inv.get(item_id).copied().unwrap_or(0);
        if count == 0 {
            return false;
        }
        let Some(party) = &mut self.party_state else {
            return false;
        };
        let Some(member) = party.iter_mut().find(|m| m.id == member_id) else {
            return false;
        };
        if count == 1 {
            inv.remove(item_id);
        } else {
            inv.insert(item_id.to_string(), count - 1);
        }
        if let Some(prev) = member.equipment.insert(slot, item_id.to_string()) {
            *inv.entry(prev).or_insert(0) += 1;
        }
        true
    }

    /// Unequip `slot` from `member_id`, returning the removed item id to the bag.
    pub fn unequip_slot(&mut self, member_id: &str, slot: &str) -> Option<String> {
        self.ensure_party_state();
        self.ensure_inventory();
        let party = self.party_state.as_mut()?;
        let member = party.iter_mut().find(|m| m.id == member_id)?;
        let removed = member.equipment.remove(slot)?;
        let inv = self
            .inventory
            .get_or_insert_with(std::collections::HashMap::new);
        *inv.entry(removed.clone()).or_insert(0) += 1;
        Some(removed)
    }

    /// Inventory entries with a positive count, sorted by item id.
    fn bag_entries(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .inventory
            .as_ref()
            .map(|inv| {
                inv.iter()
                    .filter(|(_, count)| **count > 0)
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default();
        ids.sort();
        ids
    }
}

