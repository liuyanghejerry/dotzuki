// ── record-derived info (items / party) ───────────────────────────────────────

/// The menu/shop view of one item record: display name, recovery/revive/cure
/// fields, and price. Without a `battle.items` block every item is an unusable,
/// priceless id.
#[derive(Debug, Clone)]
pub struct ItemInfo {
    pub name: String,
    pub heal: u32,
    pub heal_mp: u32,
    pub revive: bool,
    pub revive_hp: u32,
    pub cure_status: Option<CureTarget>,
    pub equip_slot: Option<String>,
    pub equip_bonuses: EquipBonuses,
    pub price: u32,
}

impl ItemInfo {
    /// Whether this item has at least one usable effect in the Bag.
    pub fn is_usable(&self) -> bool {
        self.heal > 0 || self.heal_mp > 0 || self.revive || self.cure_status.is_some()
    }

    /// Whether this item can be equipped into an equipment slot.
    pub fn is_equippable(&self) -> bool {
        self.equip_slot.is_some()
    }

    /// Whether applying this item to `member` would change any state.
    pub fn can_apply_to(&self, member: &MemberInfo) -> bool {
        if self.revive {
            return member.hp == 0;
        }
        if member.hp == 0 {
            return false;
        }
        let can_hp = self.heal > 0 && member.hp < member.max_hp;
        let can_mp = self.heal_mp > 0 && member.mp < member.max_mp;
        let can_cure = self
            .cure_status
            .as_ref()
            .is_some_and(|c| c.matches(member.status.as_deref()));
        can_hp || can_mp || can_cure
    }
}

/// Resolve an item id against the manifest's `battle.items` table.
pub fn item_info(project: &LoadedProject, id: &str) -> ItemInfo {
    let fallback = || ItemInfo {
        name: id.to_string(),
        heal: 0,
        heal_mp: 0,
        revive: false,
        revive_hp: 0,
        cure_status: None,
        equip_slot: None,
        equip_bonuses: EquipBonuses::default(),
        price: 0,
    };
    let Some(items) = project
        .manifest()
        .battle
        .as_ref()
        .and_then(|b| b.items.as_ref())
    else {
        return fallback();
    };
    let Some(dir) = project.table_dir_rel(&items.table) else {
        return fallback();
    };
    let mp_field = items.mp_field.as_deref().unwrap_or(DEFAULT_MP_FIELD);
    let revive_field = items
        .revive_field
        .as_deref()
        .unwrap_or(DEFAULT_REVIVE_FIELD);
    let cure_field = items.cure_field.as_deref().unwrap_or(DEFAULT_CURE_FIELD);
    let equip_cfg = project
        .manifest()
        .battle
        .as_ref()
        .and_then(|b| b.equipment.as_ref());
    let slot_field = equip_cfg
        .map(|e| e.slot_field.as_str())
        .unwrap_or(DEFAULT_EQUIP_SLOT_FIELD);
    let effect_field = equip_cfg
        .map(|e| e.effect_field.as_str())
        .unwrap_or(DEFAULT_EQUIP_EFFECT_FIELD);
    match project.records.read(&dir, id) {
        Ok(rec) => {
            let heal = get_num(&rec, &items.heal_field).unwrap_or(0);
            let (revive, revive_hp) = parse_revive(&rec, revive_field, heal);
            let (equip_slot, equip_bonuses) = match parse_equip_item(&rec, slot_field, effect_field)
            {
                Some((slot, bonuses)) => (Some(slot), bonuses),
                None => (None, EquipBonuses::default()),
            };
            ItemInfo {
                name: get_str(&rec, "name").unwrap_or(id).to_string(),
                heal,
                heal_mp: get_num(&rec, mp_field).unwrap_or(0),
                revive,
                revive_hp,
                cure_status: parse_cure_target(&rec, cure_field),
                equip_slot,
                equip_bonuses,
                price: get_num(&rec, "price").unwrap_or(0),
            }
        }
        Err(e) => {
            log::warn!("item record '{id}': {e:#}");
            fallback()
        }
    }
}

/// One party member as the menu displays it: base stats from the record
/// (growth-applied when the manifest has a `battle.levels` block), current
/// HP/MP/status from the runner's persistent state.
#[derive(Debug, Clone)]
pub struct MemberInfo {
    pub id: String,
    pub name: String,
    pub hp: u32,
    pub max_hp: u32,
    pub mp: u32,
    pub max_mp: u32,
    pub status: Option<String>,
    /// Current level (1 when levels are off).
    pub level: u8,
    /// EXP progress toward the next level (0 when levels are off).
    pub exp: u32,
    /// EXP needed for the next level (`Some` only with a `levels` block).
    pub exp_to_next: Option<u32>,
    pub attack: u32,
    pub defense: u32,
    pub speed: u32,
    pub element: Option<String>,
    /// Skill display names (record ids resolved through the skills table).
    pub skills: Vec<String>,
    /// Currently equipped items (`slot` → `item_id`).
    pub equipment: std::collections::HashMap<String, String>,
}

/// The party as the menu displays it: every record of the party table
/// (sorted by id), stats via the manifest's `battle` field mapping — with
/// the level-growth multiplier when a `levels` block is present (level from
/// the persistent state, else the record's `levelField`, default 1) — and
/// current HP/MP/status from `state` (full when no battle/save produced one
/// yet). Empty when the project has no battle section / party table.
/// Roster-aware party member details: when `roster` is `Some`, lists
/// only those member ids in that exact order; when `None`, falls back to the
/// manifest's `battle.party.starting` list or all records of the party table.
pub fn party_info_with_roster(
    project: &LoadedProject,
    state: Option<&[PartyMemberState]>,
    roster: Option<&[String]>,
) -> Vec<MemberInfo> {
    let Some(battle) = project.manifest().battle.as_ref() else {
        return Vec::new();
    };
    let Some(party_ref) = battle.party.as_ref() else {
        return Vec::new();
    };
    let Some(dir) = project.table_dir_rel(&party_ref.table) else {
        return Vec::new();
    };
    let stats = battle.stats.clone().unwrap_or_default();
    let skills_field = battle
        .skills
        .as_ref()
        .map(|s| s.field.clone())
        .unwrap_or_else(|| DEFAULT_SKILLS_FIELD.to_string());
    let skills_dir = battle
        .skills
        .as_ref()
        .and_then(|s| project.table_dir_rel(&s.table));
    let table_ids;
    let ids: &[String] = match roster.or(party_ref.starting.as_deref()) {
        Some(custom) => custom,
        None => {
            table_ids = project.records.ids(&dir);
            &table_ids
        }
    };
    let mut out = Vec::new();
    for id in ids.iter() {
        let Ok(rec) = project.records.read(&dir, id) else {
            continue;
        };
        let cur = state.and_then(|s| s.iter().find(|m| &m.id == id));
        // Share effective-level resolution with `BattleSetup` so `learnset`
        // skills unlock identically in `MenuView::Party` even when the
        // project omits a `battle.levels` growth block.
        let level = resolve_combatant_level(
            &rec,
            battle.levels.as_ref().map(|l| l.level_field.as_str()),
            cur.and_then(|m| m.effective_saved_level(battle.levels.is_some())),
            None,
        );
        let (exp, exp_to_next) = match &battle.levels {
            Some(levels) => (
                cur.map(|m| m.exp).unwrap_or(0),
                Some(exp_to_next(levels.curve.base, levels.curve.exponent, level)),
            ),
            None => (0, None),
        };
        let grown = |raw: u32| match &battle.levels {
            Some(levels) => growth_stat(raw, level, levels.growth),
            None => raw,
        };
        let equipment = cur.map(|m| m.equipment.clone()).unwrap_or_default();
        let mut eq_bonuses = EquipBonuses::default();
        if !equipment.is_empty() {
            let mut keys: Vec<&String> = equipment.keys().collect();
            keys.sort();
            for k in keys {
                if let Some(item_id) = equipment.get(k) {
                    let info = item_info(project, item_id);
                    eq_bonuses.add(&info.equip_bonuses);
                }
            }
        }
        let max_hp = apply_stat_bonus(
            grown(get_num(&rec, &stats.hp).unwrap_or(1)),
            eq_bonuses.hp,
            1,
        );
        let max_mp = apply_stat_bonus(
            grown(
                battle
                    .resource
                    .as_deref()
                    .and_then(|f| get_num(&rec, f))
                    .unwrap_or(0),
            ),
            eq_bonuses.mp,
            0,
        );
        out.push(MemberInfo {
            name: get_str(&rec, "name").unwrap_or(&id).to_string(),
            hp: cur.map(|m| m.hp.min(max_hp)).unwrap_or(max_hp),
            max_hp,
            mp: cur.map(|m| m.mp.min(max_mp)).unwrap_or(max_mp),
            max_mp,
            status: cur.and_then(|m| m.status.clone()),
            level,
            exp,
            exp_to_next,
            attack: apply_stat_bonus(
                grown(get_num(&rec, &stats.attack).unwrap_or(1)),
                eq_bonuses.attack,
                1,
            ),
            defense: apply_stat_bonus(
                grown(get_num(&rec, &stats.defense).unwrap_or(1)),
                eq_bonuses.defense,
                1,
            ),
            speed: apply_stat_bonus(
                grown(get_num(&rec, &stats.speed).unwrap_or(1)),
                eq_bonuses.speed,
                1,
            ),
            element: get_str(&rec, "element").map(str::to_string),
            skills: skill_names(
                &rec,
                &skills_field,
                level,
                &project.records,
                skills_dir.as_deref(),
            ),
            equipment,
            id: id.clone(),
        });
    }
    out
}

/// A record's skill display names: the configured skills field's ids plus any
/// `learnset` skills unlocked up to `level`, resolved through the skills table
/// using the same acceptance rules as [`BattleSetup`] (skipping entries when
/// the skills table or skill record is missing); the built-in Attack when empty.
fn skill_names(
    rec: &serde_json::Value,
    field: &str,
    level: u8,
    records: &crate::records::Records,
    skills_dir: Option<&str>,
) -> Vec<String> {
    let mut ids_seen = Vec::new();
    let mut names = Vec::new();
    if let Some(dir) = skills_dir {
        let mut push_id = |id: &str| {
            if ids_seen.iter().any(|s| s == id) {
                return;
            }
            let Ok(skill_rec) = records.read(dir, id) else {
                return;
            };
            ids_seen.push(id.to_string());
            let name = get_str(&skill_rec, "name")
                .map(str::to_string)
                .unwrap_or_else(|| id.to_string());
            names.push(name);
        };
        if let Some(ids) = rec.get(field).and_then(|v| v.as_array()) {
            for id in ids.iter().filter_map(|v| v.as_str()) {
                push_id(id);
            }
        }
        for (req_lv, skill_id) in parse_learnset_entries(rec) {
            if req_lv <= level {
                push_id(&skill_id);
            }
        }
    }
    if names.is_empty() {
        names.push(BASIC_ATTACK_NAME.to_string());
    }
    names
}

