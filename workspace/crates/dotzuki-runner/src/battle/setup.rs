// ── setup (manifest + rules resolution) ─────────────────────────────────────

/// The resolved battle configuration: record directories, field mapping and
/// the type chart. Built lazily on the first `startBattle` (projects without
/// a `battle` section never pay for it, and projects that never battle never
/// fail on a broken section).
pub struct BattleSetup {
    /// The project file backend every record read goes through.
    records: std::rc::Rc<crate::records::Records>,
    /// VFS access for loading combatant battle sprites from `gfx/`.
    files: Arc<dyn crate::vfs::ProjectFiles>,
    /// Project-relative graphics root (default `"gfx"`).
    gfx_root: String,
    /// Record dirs are project-relative POSIX paths (VFS key prefixes).
    party_dir: String,
    enemies_dir: String,
    /// The encounters table's record dir (v2-d): `None` when the manifest
    /// has no `encounters` block (every battle is a single wild enemy).
    encounters_dir: Option<String>,
    skills_dir: Option<String>,
    skills_field: String,
    category_field: String,
    cost_field: String,
    equip_slot_field: String,
    equip_effect_field: String,
    stats: BattleStats,
    resource: Option<String>,
    chart: TypeChart,
    ron: Option<Arc<BattleRules>>,
    /// Effect ids actually defined in `rules.ron` (`ruleset.effects`), used to
    /// distinguish passive RON effect ids on equipment from human-readable
    /// `"effect": "ATK +6"` descriptions.
    known_effect_ids: Arc<HashSet<String>>,
    /// Battle-usable items (v2-b): `None` when the manifest has no `items`
    /// block (no Item menu).
    items: Option<ItemsSetup>,
    /// EXP/level growth (v2-c): `None` when the manifest has no `levels`
    /// block (v1 behavior — no EXP, stats never grow).
    levels: Option<LevelsSetup>,
    /// When `true` (headless Monte Carlo simulation), skip combatant sprite PNG
    /// file reads and decoding entirely.
    skip_sprites: bool,
    /// Per-(dir, id, is_party) decoded sprite cache across multiple battles on
    /// the same [`BattleSetup`].
    sprite_cache: std::sync::Mutex<HashMap<(String, String, bool), Option<BattleSprite>>>,
}

/// The resolved levels half of a [`BattleSetup`] (v2-c).
#[derive(Debug, Clone)]
pub struct LevelsSetup {
    /// Enemy record field holding the EXP reward.
    pub exp_field: String,
    /// Combatant record field holding its starting level.
    pub level_field: String,
    /// Curve base (`exp_to_next(L) = base × L^exponent`).
    pub curve_base: u32,
    /// Curve exponent.
    pub curve_exponent: u32,
    /// Stat growth per level above 1 (0.05 ⇒ +5% per level).
    pub growth: f64,
    /// Level cap.
    pub max_level: u8,
}

impl LevelsSetup {
    /// Resolve the manifest `levels` block.
    fn from_manifest(levels: &BattleLevels) -> Self {
        Self {
            exp_field: levels.exp_field.clone(),
            level_field: levels.level_field.clone(),
            curve_base: levels.curve.base,
            curve_exponent: levels.curve.exponent,
            growth: levels.growth,
            max_level: levels.max_level.clamp(1, 255) as u8,
        }
    }

    /// EXP needed to advance from `level` (`base × level^exponent`).
    pub fn exp_to_next(&self, level: u8) -> u32 {
        exp_to_next(self.curve_base, self.curve_exponent, level)
    }

    /// The growth multiplier applied to a raw stat at `level`.
    pub fn growth(&self, raw: u32, level: u8) -> u32 {
        growth_stat(raw, level, self.growth)
    }
}

/// The resolved items half of a [`BattleSetup`] (v2-b).
struct ItemsSetup {
    /// Records directory of the items table (project-relative POSIX path).
    dir: String,
    /// The record field holding the heal amount.
    heal_field: String,
    /// The record field holding the MP restore amount.
    mp_field: String,
    /// The record field marking revive items.
    revive_field: String,
    /// The record field naming cured statuses.
    cure_field: String,
    /// The starting inventory (record id → count).
    starting: HashMap<String, u32>,
}

/// A parsed encounter record (v2-d): an ordered enemy party plus the
/// trainer flag and money reward.
struct Encounter {
    /// Display name (log/diagnostics only — battles narrate the enemies).
    name: String,
    /// Ordered enemy-table record ids (validated non-empty and known).
    enemy_ids: Vec<String>,
    /// Whether this is a trainer battle (blocks Run; pays `money` on a win).
    trainer: bool,
    /// The money reward on a win (0 default; paid only when `trainer`).
    money: u32,
    /// Optional per-encounter BGM override (`"music"` field).
    music: Option<String>,
}

/// Content comparison also detects disk edits made without a file watcher.
pub(crate) struct CachedRules {
    bytes: Vec<u8>,
    chart: TypeChart,
    ron: Option<Arc<BattleRules>>,
    effect_ids: Arc<HashSet<String>>,
}

impl BattleSetup {
    /// Resolve the manifest's `battle` section against the project's data
    /// tables and rules file.
    ///
    /// # Errors
    ///
    /// Fails when the section is absent, a referenced table id names no
    /// declared data table, or the rules file exists but does not parse.
    pub fn from_project(project: &LoadedProject) -> Result<Self> {
        let section = project
            .manifest()
            .battle
            .as_ref()
            .context("manifest has no battle section")?;

        let table_dir =
            |reference: Option<&crate::manifest::BattleTableRef>, what: &str| -> Result<String> {
                let id = reference.map(|r| r.table.as_str()).with_context(|| {
                    format!("battle.{what}.table is required when a battle starts")
                })?;
                project.table_dir_rel(id).with_context(|| {
                    format!("battle.{what}.table '{id}' is not a declared data table")
                })
            };
        let party_dir = table_dir(section.party.as_ref(), "party")?;
        let enemies_dir = table_dir(section.enemies.as_ref(), "enemies")?;
        let encounters_dir = match &section.encounters {
            Some(encounters) => {
                Some(project.table_dir_rel(&encounters.table).with_context(|| {
                    format!(
                        "battle.encounters.table '{}' is not a declared data table",
                        encounters.table
                    )
                })?)
            }
            None => None,
        };
        let skills_dir = match &section.skills {
            Some(skills) => Some(project.table_dir_rel(&skills.table).with_context(|| {
                format!(
                    "battle.skills.table '{}' is not a declared data table",
                    skills.table
                )
            })?),
            None => None,
        };
        let items = match &section.items {
            Some(items) => Some(ItemsSetup {
                dir: project.table_dir_rel(&items.table).with_context(|| {
                    format!(
                        "battle.items.table '{}' is not a declared data table",
                        items.table
                    )
                })?,
                heal_field: items.heal_field.clone(),
                mp_field: items
                    .mp_field
                    .clone()
                    .unwrap_or_else(|| crate::manifest::DEFAULT_MP_FIELD.to_string()),
                revive_field: items
                    .revive_field
                    .clone()
                    .unwrap_or_else(|| crate::manifest::DEFAULT_REVIVE_FIELD.to_string()),
                cure_field: items
                    .cure_field
                    .clone()
                    .unwrap_or_else(|| crate::manifest::DEFAULT_CURE_FIELD.to_string()),
                starting: items.starting.clone(),
            }),
            None => None,
        };

        let (skills_field, category_field, cost_field) = match &section.skills {
            Some(s) => (
                s.field.clone(),
                s.category_field.clone(),
                s.cost_field.clone(),
            ),
            None => (
                crate::manifest::DEFAULT_SKILLS_FIELD.to_string(),
                crate::manifest::DEFAULT_CATEGORY_FIELD.to_string(),
                crate::manifest::DEFAULT_COST_FIELD.to_string(),
            ),
        };

        // The rules file contributes the type chart and — when it declares
        // `effects` — the compiled RON hook registry (v2-a). It is parsed
        // only when it exists; a malformed registry is a boot-time
        // error at battle start (and a `dotzuki check` diagnostic).
        let rules_rel = section.rules.as_deref().unwrap_or(DEFAULT_RULES_FILE);
        let rules_rel = join_path("", rules_rel);
        let (chart, ron, known_effect_ids) = match project.files().read_bytes(&rules_rel) {
            Ok(bytes) => {
                let mut cache = project
                    .battle_rules
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !cache
                    .as_ref()
                    .is_some_and(|old| old.bytes.as_slice() == bytes.as_ref())
                {
                    let text = std::str::from_utf8(&bytes)
                        .with_context(|| format!("{rules_rel} is not UTF-8"))?;
                    let ruleset = dotzuki_rules::Ruleset::from_ron(text)
                        .map_err(|e| anyhow::anyhow!("failed to parse {rules_rel}: {e}"))?;
                    let effect_ids: HashSet<String> =
                        ruleset.effects.iter().map(|e| e.id.clone()).collect();
                    let ron = if ruleset.effects.is_empty() {
                        None
                    } else {
                        Some(Arc::new(
                            BattleRules::compile(&ruleset, section.resource.as_deref()).map_err(
                                |e| anyhow::anyhow!("failed to compile {rules_rel}: {e}"),
                            )?,
                        ))
                    };
                    *cache = Some(CachedRules {
                        bytes: bytes.into_owned(),
                        chart: TypeChart::from_ruleset(&ruleset),
                        ron,
                        effect_ids: Arc::new(effect_ids),
                    });
                }
                let cached = cache.as_ref().expect("initialized rule cache");
                (
                    cached.chart.clone(),
                    cached.ron.clone(),
                    Arc::clone(&cached.effect_ids),
                )
            }
            Err(e) => {
                // An absent default file (battle.rules unset) is a legal
                // project — no type chart. A manifest-named file that can't
                // be read is a configuration slip: warn loudly so the chart's
                // silent absence is visible (`dotzuki check` errors on it).
                project
                    .battle_rules
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                if section.rules.is_some() {
                    log::warn!(
                        "battle.rules '{rules_rel}' could not be read ({e:#}); battles run with an empty type chart"
                    );
                }
                (TypeChart::default(), None, Arc::new(HashSet::new()))
            }
        };

        let gfx_root = join_path("", project.manifest().gfx_root.as_deref().unwrap_or("gfx"));
        let (equip_slot_field, equip_effect_field) = match &section.equipment {
            Some(eq) => (eq.slot_field.clone(), eq.effect_field.clone()),
            None => (
                crate::manifest::DEFAULT_EQUIP_SLOT_FIELD.to_string(),
                crate::manifest::DEFAULT_EQUIP_EFFECT_FIELD.to_string(),
            ),
        };

        Ok(Self {
            records: project.records.clone(),
            files: Arc::clone(project.files()),
            gfx_root,
            party_dir,
            enemies_dir,
            encounters_dir,
            skills_dir,
            skills_field,
            category_field,
            cost_field,
            equip_slot_field,
            equip_effect_field,
            stats: section.stats.clone().unwrap_or_default(),
            resource: section.resource.clone(),
            chart,
            ron,
            known_effect_ids,
            items,
            levels: section.levels.as_ref().map(LevelsSetup::from_manifest),
            skip_sprites: false,
            sprite_cache: std::sync::Mutex::new(HashMap::new()),
        })
    }

    /// Resolve the manifest's `battle` section in headless simulation mode,
    /// skipping presentation-only combatant sprite PNG reads and decoding.
    pub fn from_project_headless(project: &LoadedProject) -> Result<Self> {
        let mut setup = Self::from_project(project)?;
        setup.skip_sprites = true;
        Ok(setup)
    }

    /// Build a battle with a FRESH party state (every member at full HP/MP,
    /// no status) and the manifest's starting inventory. Convenience for
    /// tests and tools; the runner calls [`start_with`](Self::start_with).
    ///
    /// # Errors
    ///
    /// Fails when the party table holds no readable record.
    pub fn start(&self, enemy_id: &str, rng: Box<dyn BattleRng>) -> Result<Battle> {
        self.start_with(enemy_id, rng, None, None)
    }

    /// Build a battle: the WHOLE party table (sorted by record id) against
    /// `enemy_id`. Resolution order (v2-d): when the manifest has an
    /// `encounters` block AND `enemy_id` names an encounter record, the
    /// enemy side is that record's ordered enemy party (a queue) with its
    /// trainer flag and money reward; otherwise `enemy_id` names an enemy
    /// record (a single implicitly-wild enemy); an id in NEITHER table falls
    /// back to the first enemy record with a warning. `party_state`
    /// (runner-owned, from the previous battle or a save) re-applies current
    /// HP/MP/status per member id — base stats always come fresh from the
    /// records; `inventory` overrides the manifest's `items.starting`
    /// counts. The first LIVING member leads; a party with no living member
    /// arms an immediate loss.
    ///
    /// # Errors
    ///
    /// Fails when the party table holds no readable record, or when the
    /// encounter record is malformed (no `enemies` list, or an enemy id in
    /// it that names no enemy record).
    pub fn start_with(
        &self,
        enemy_id: &str,
        rng: Box<dyn BattleRng>,
        party_state: Option<&[PartyMemberState]>,
        inventory: Option<&HashMap<String, u32>>,
    ) -> Result<Battle> {
        self.start_with_roster(enemy_id, rng, party_state, inventory, None)
    }

    /// Build a battle using `roster` when `Some` (ordered active party member
    /// ids), or all records of the party table when `None`.
    pub fn start_with_roster(
        &self,
        enemy_id: &str,
        rng: Box<dyn BattleRng>,
        party_state: Option<&[PartyMemberState]>,
        inventory: Option<&HashMap<String, u32>>,
        roster: Option<&[String]>,
    ) -> Result<Battle> {
        self.start_with_roster_and_levels(enemy_id, rng, party_state, inventory, roster, None, None)
    }

    /// Build a battle using optional `roster`, explicit per-member level
    /// overrides (`party_level_overrides`, resolved before `learnset` skill
    /// unlocking even when lowering below a record's authored level), and an
    /// optional wild-enemy level override (`enemy_level_override`).
    #[allow(clippy::too_many_arguments)]
    pub fn start_with_roster_and_levels(
        &self,
        enemy_id: &str,
        rng: Box<dyn BattleRng>,
        party_state: Option<&[PartyMemberState]>,
        inventory: Option<&HashMap<String, u32>>,
        roster: Option<&[String]>,
        party_level_overrides: Option<&HashMap<String, u8>>,
        enemy_level_override: Option<u8>,
    ) -> Result<Battle> {
        let table_ids;
        let ids: &[String] = match roster {
            Some(custom) => custom,
            None => {
                table_ids = self.records.ids(&self.party_dir);
                &table_ids
            }
        };
        if ids.is_empty() {
            anyhow::bail!("party table {} has no active members", self.party_dir);
        }
        let mut party = Vec::with_capacity(ids.len());
        for id in ids.iter() {
            let state = party_state.and_then(|states| states.iter().find(|s| &s.id == id));
            let level_override = party_level_overrides.and_then(|m| m.get(id).copied());
            let saved_level = state.and_then(|s| s.effective_saved_level(self.levels.is_some()));
            let mut c = self.load_combatant_with_side_and_level(
                &self.party_dir,
                id,
                true,
                saved_level,
                level_override,
            )?;
            c.level_explicit = self.levels.is_some()
                || state.is_some_and(|s| s.level_explicit)
                || level_override.is_some_and(|lv| lv > 0);
            if let Some(state) = state {
                // v2-c: effective level + grown stats + learnset skills were
                // already resolved above before unlocking; sync persistent EXP.
                if self.levels.is_some() {
                    c.exp = state.exp;
                }
                if !state.equipment.is_empty() {
                    c.equipment = state.equipment.clone();
                    let bonuses = self.equipment_bonuses(&c.equipment);
                    c.max_hp = apply_stat_bonus(c.max_hp, bonuses.hp, 1);
                    c.max_mp = apply_stat_bonus(c.max_mp, bonuses.mp, 0);
                    c.attack = apply_stat_bonus(c.attack, bonuses.attack, 1);
                    c.defense = apply_stat_bonus(c.defense, bonuses.defense, 1);
                    c.speed = apply_stat_bonus(c.speed, bonuses.speed, 1);
                    for eff in bonuses.effects {
                        if !c.passive_effects.contains(&eff) {
                            c.passive_effects.push(eff);
                        }
                    }
                }
                c.hp = state.hp.min(c.max_hp);
                c.mp = state.mp.min(c.max_mp);
                c.status = state.status.clone();
            }
            party.push(c);
        }
        let active = party.iter().position(|c| c.hp > 0).unwrap_or(0);

        // v2-d: an encounter record takes precedence over a single-enemy
        // lookup; both miss ⇒ the v1 first-record fallback.
        let (enemy, rest, trainer, money, encounter_music) = match self.load_encounter(enemy_id)? {
            Some(encounter) => {
                let mut enemies = Vec::with_capacity(encounter.enemy_ids.len());
                for (idx, id) in encounter.enemy_ids.iter().enumerate() {
                    let lv_ovr = if idx == 0 { enemy_level_override } else { None };
                    enemies.push(self.load_combatant_with_side_and_level(
                        &self.enemies_dir,
                        id,
                        false,
                        None,
                        lv_ovr,
                    )?);
                }
                let mut enemies = enemies.into_iter();
                let first = enemies.next().expect("encounter enemies non-empty");
                let money = if encounter.trainer {
                    encounter.money
                } else {
                    0
                };
                log::info!(
                    "encounter '{}' ({}): {} enemies, trainer {}",
                    enemy_id,
                    encounter.name,
                    encounter.enemy_ids.len(),
                    encounter.trainer
                );
                (
                    first,
                    enemies.collect(),
                    encounter.trainer,
                    money,
                    encounter.music,
                )
            }
            None => {
                let enemy_id = if self.records.contains(&self.enemies_dir, enemy_id) {
                    enemy_id.to_string()
                } else {
                    let fallback = self
                        .records
                        .ids(&self.enemies_dir)
                        .first()
                        .cloned()
                        .with_context(|| {
                            format!("enemies table {} has no records", self.enemies_dir)
                        })?;
                    log::warn!(
                        "unknown enemy id '{enemy_id}' — using first enemy record '{fallback}'"
                    );
                    fallback
                };
                (
                    self.load_combatant_with_side_and_level(
                        &self.enemies_dir,
                        &enemy_id,
                        false,
                        None,
                        enemy_level_override,
                    )?,
                    Vec::new(),
                    false,
                    0,
                    None,
                )
            }
        };

        let items = self.load_items();
        let inventory = inventory.cloned().unwrap_or_else(|| {
            self.items
                .as_ref()
                .map(|i| i.starting.clone())
                .unwrap_or_default()
        });

        log::info!(
            "battle: {} (hp {}, party of {}) vs {} (hp {})",
            party[active].name,
            party[active].max_hp,
            party.len(),
            enemy.name,
            enemy.max_hp
        );
        let hook_state = self
            .ron
            .as_ref()
            .map(|rules| HookState::new(Arc::clone(rules), &party[active], &enemy));
        let mut battle = Battle::full(
            party,
            active,
            enemy,
            items,
            inventory,
            self.chart.clone(),
            rng,
            hook_state,
        );
        battle.set_levels(self.levels.clone());
        battle.set_enemy_party(rest, trainer, money);
        battle.set_encounter_music(encounter_music);
        if battle.has_custom_sprites() {
            battle.start_entry_transition();
        }
        if battle.party.iter().all(|c| c.hp == 0) {
            battle.arm_loss();
        }
        Ok(battle)
    }

    /// Parse the encounter record `id` (v2-d): `None` when the manifest has
    /// no encounters table or the id names no record in it. An `enemies`
    /// list that is missing/empty or references an unknown enemy record is a
    /// hard error (a clear battle-start failure, never a silent fallback).
    fn load_encounter(&self, id: &str) -> Result<Option<Encounter>> {
        let Some(dir) = &self.encounters_dir else {
            return Ok(None);
        };
        if !self.records.contains(dir, id) {
            return Ok(None);
        }
        let record = self.records.read(dir, id)?;
        let enemy_ids: Vec<String> = record
            .get("enemies")
            .and_then(|v| v.as_array())
            .map(|ids| {
                ids.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if enemy_ids.is_empty() {
            anyhow::bail!("encounter '{id}' has no 'enemies' list (or it is empty)");
        }
        for enemy_id in &enemy_ids {
            if !self.records.contains(&self.enemies_dir, enemy_id) {
                anyhow::bail!(
                    "encounter '{id}' references unknown enemy id '{enemy_id}' \
                     (no record in the enemies table)"
                );
            }
        }
        Ok(Some(Encounter {
            name: get_str(&record, "name").unwrap_or(id).to_string(),
            enemy_ids,
            trainer: record
                .get("trainer")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            money: get_num(&record, "money").unwrap_or(0),
            music: get_str(&record, "music")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        }))
    }

    /// The battle-usable items: every record of the items table with a
    /// positive heal, MP restore, revive flag, or status cure (sorted by id).
    /// Empty when the manifest has no `items` block.
    fn load_items(&self) -> Vec<BattleItem> {
        let Some(items) = &self.items else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for id in self.records.ids(&items.dir).iter() {
            let record = match self.records.read(&items.dir, id) {
                Ok(record) => record,
                Err(e) => {
                    log::warn!("item record '{id}' skipped: {e:#}");
                    continue;
                }
            };
            let heal = get_num(&record, &items.heal_field).unwrap_or(0);
            let heal_mp = get_num(&record, &items.mp_field).unwrap_or(0);
            let (revive, revive_hp) = parse_revive(&record, &items.revive_field, heal);
            let cure_status = parse_cure_target(&record, &items.cure_field);
            let item = BattleItem {
                name: get_str(&record, "name").unwrap_or(&id).to_string(),
                id: id.clone(),
                heal,
                heal_mp,
                revive,
                revive_hp,
                cure_status,
            };
            if item.is_usable() {
                out.push(item);
            }
        }
        out
    }

    /// The `kind: Move` RON record overriding skill `id`, if any.
    fn ron_move(&self, id: &str) -> Option<&hooks::RonMove> {
        self.ron.as_ref()?.move_records.get(id)
    }

    /// Load one combatant record from `dir` (stats via the field mapping,
    /// skills via the skills table; full HP/MP). With a `levels` block the
    /// stats carry the level-growth multiplier (the record's `levelField`,
    /// default 1 ⇒ ×1) and the enemy side reads its `expField` reward.
    #[allow(dead_code)]
    fn load_combatant(&self, dir: &str, id: &str) -> Result<Combatant> {
        self.load_combatant_with_side(dir, id, false)
    }

    fn load_combatant_with_side(&self, dir: &str, id: &str, is_party: bool) -> Result<Combatant> {
        self.load_combatant_with_side_and_level(dir, id, is_party, None, None)
    }

    fn load_combatant_with_side_and_level(
        &self,
        dir: &str,
        id: &str,
        is_party: bool,
        saved_level: Option<u8>,
        level_override: Option<u8>,
    ) -> Result<Combatant> {
        let record = self.records.read(dir, id)?;
        let level = resolve_combatant_level(
            &record,
            self.levels.as_ref().map(|l| l.level_field.as_str()),
            saved_level,
            level_override,
        );
        let stat = |field: &str| get_num(&record, field).unwrap_or(1);
        let base = BaseStats {
            max_hp: stat(&self.stats.hp),
            max_mp: self
                .resource
                .as_deref()
                .map(|f| get_num(&record, f).unwrap_or(0))
                .unwrap_or(0),
            attack: stat(&self.stats.attack),
            defense: stat(&self.stats.defense),
            speed: stat(&self.stats.speed),
        };
        let grown = |raw: u32| match &self.levels {
            Some(levels) => levels.growth(raw, level),
            None => raw,
        };
        let (max_hp, mp) = (grown(base.max_hp), grown(base.max_mp));
        let exp_reward = self
            .levels
            .as_ref()
            .and_then(|l| get_num(&record, &l.exp_field))
            .unwrap_or(0);
        let learnset = self.load_learnset(&record);
        let sprite = self.load_battle_sprite(dir, id, &record, is_party);
        let base_skills = self.load_authored_skills(&record);
        let synthetic_basic = base_skills.is_empty();
        let skills = if synthetic_basic {
            vec![basic_attack()]
        } else {
            base_skills.clone()
        };
        let mut combatant = Combatant {
            id: id.to_string(),
            name: get_str(&record, "name").unwrap_or(id).to_string(),
            element: get_str(&record, "element").map(str::to_string),
            hp: max_hp,
            max_hp,
            attack: grown(base.attack),
            defense: grown(base.defense),
            speed: grown(base.speed),
            level,
            level_explicit: false,
            base,
            exp: 0,
            exp_reward,
            stages: Stages::default(),
            mp,
            max_mp: mp,
            skills,
            base_skills,
            synthetic_basic,
            equipment: HashMap::new(),
            status: None,
            ability: get_str(&record, "ability").map(str::to_string),
            held_item: get_str(&record, "heldItem").map(str::to_string),
            passive_effects: Vec::new(),
            learnset,
            sprite,
        };
        let _ = combatant.unlock_skills_up_to_level();
        Ok(combatant)
    }

    fn load_learnset(&self, record: &serde_json::Value) -> Vec<(u8, Skill)> {
        let Some(skills_dir) = &self.skills_dir else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (lv, skill_id) in parse_learnset_entries(record) {
            match self.records.read(skills_dir, &skill_id) {
                Ok(rec) => out.push((lv, skill_from_record(&skill_id, &rec, self))),
                Err(e) => log::warn!("unknown learnset skill id '{skill_id}' skipped: {e:#}"),
            }
        }
        out
    }

    fn load_battle_sprite(
        &self,
        dir: &str,
        id: &str,
        record: &serde_json::Value,
        is_party: bool,
    ) -> Option<BattleSprite> {
        if self.skip_sprites {
            return None;
        }
        let cache_key = (dir.to_string(), id.to_string(), is_party);
        if let Some(cached) = self
            .sprite_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&cache_key)
            .cloned()
        {
            return cached;
        }
        let explicit_frames = get_num(record, "battleFrames").filter(|&n| n >= 1);
        let slug = id.replace('-', "_");
        let mut candidates: Vec<String> = Vec::new();
        let field_keys: &[&str] = if is_party {
            &["backSprite", "battleSprite", "sprite", "portrait"]
        } else {
            &["battleSprite", "frontSprite", "sprite", "portrait"]
        };
        for &key in field_keys {
            if let Some(val) = get_str(record, key)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                self.push_sprite_candidates(&mut candidates, val, key == "portrait");
            }
        }
        if is_party {
            for stem in [id, slug.as_str()] {
                candidates.push(join_path(
                    &self.gfx_root,
                    &format!("battle/{stem}_back.png"),
                ));
                candidates.push(join_path(
                    &self.gfx_root,
                    &format!("heroes/{stem}_back.png"),
                ));
                candidates.push(join_path(&self.gfx_root, &format!("battle/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("heroes/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("monsters/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("portraits/{stem}.png")));
            }
        } else {
            for stem in [id, slug.as_str()] {
                candidates.push(join_path(&self.gfx_root, &format!("battle/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("monsters/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("heroes/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("portraits/{stem}.png")));
            }
        }
        let mut seen = HashSet::new();
        let mut decoded = None;
        for path in candidates {
            if !seen.insert(path.clone()) {
                continue;
            }
            if let Ok(bytes) = self.files.read_bytes(&path) {
                match BattleSprite::from_png_bytes(&bytes, explicit_frames) {
                    Ok(sprite) => {
                        decoded = Some(sprite);
                        break;
                    }
                    Err(e) => log::warn!("invalid battle sprite '{path}': {e:#}"),
                }
            }
        }
        self.sprite_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(cache_key, decoded.clone());
        decoded
    }

    fn push_sprite_candidates(&self, out: &mut Vec<String>, raw: &str, is_portrait_field: bool) {
        let clean = raw.trim_start_matches("./").trim_start_matches('/');
        let has_png = clean.to_ascii_lowercase().ends_with(".png");
        if has_png {
            out.push(clean.to_string());
            out.push(join_path(&self.gfx_root, clean));
        } else {
            out.push(format!("{clean}.png"));
            out.push(join_path(&self.gfx_root, &format!("{clean}.png")));
            if is_portrait_field {
                out.push(join_path(&self.gfx_root, &format!("portraits/{clean}.png")));
            }
            out.push(join_path(&self.gfx_root, &format!("battle/{clean}.png")));
            out.push(join_path(&self.gfx_root, &format!("monsters/{clean}.png")));
            out.push(join_path(&self.gfx_root, &format!("heroes/{clean}.png")));
            out.push(join_path(&self.gfx_root, &format!("{clean}/sheet.png")));
        }
    }

    /// Sum stat bonuses and verified passive RON effects from a member's equipped items.
    fn equipment_bonuses(&self, equipment: &HashMap<String, String>) -> EquipBonuses {
        let mut total = EquipBonuses::default();
        let Some(items) = &self.items else {
            return total;
        };
        let slot_field = &self.equip_slot_field;
        let effect_field = &self.equip_effect_field;
        let mut slots: Vec<&String> = equipment.keys().collect();
        slots.sort();
        for slot in slots {
            if let Some(item_id) = equipment.get(slot) {
                if let Ok(rec) = self.records.read(&items.dir, item_id) {
                    if let Some((_, mut bonuses)) = parse_equip_item(&rec, slot_field, effect_field)
                    {
                        // Only treat `effect` as a passive RON effect if that ID
                        // actually exists in `ruleset.effects`; human-readable
                        // strings like `"ATK +6"` stay UI-only.
                        bonuses
                            .effects
                            .retain(|id| self.known_effect_ids.contains(id));
                        if bonuses
                            .effect
                            .as_ref()
                            .is_some_and(|id| !self.known_effect_ids.contains(id))
                        {
                            bonuses.effect = None;
                        }
                        total.add(&bonuses);
                    }
                }
            }
        }
        total
    }

    /// Explicitly authored starting skills from the configured `skills` field
    /// (empty when no skills table is configured or no valid skill IDs are listed,
    /// allowing `Combatant` to distinguish synthesized `basic_attack()` fallbacks
    /// from an explicitly authored `"basic"` skill record).
    fn load_authored_skills(&self, record: &serde_json::Value) -> Vec<Skill> {
        let Some(skills_dir) = &self.skills_dir else {
            return Vec::new();
        };
        let mut skills = Vec::new();
        if let Some(ids) = record.get(&self.skills_field).and_then(|v| v.as_array()) {
            for id in ids {
                let Some(id) = id.as_str() else {
                    continue;
                };
                match self.records.read(skills_dir, id) {
                    Ok(rec) => skills.push(skill_from_record(id, &rec, self)),
                    Err(e) => log::warn!("unknown skill id '{id}' skipped: {e:#}"),
                }
            }
        }
        skills
    }
}

/// A record's numeric field (accepts ints and floats); `None` when missing
/// or not a number.
pub(crate) fn get_num(record: &serde_json::Value, field: &str) -> Option<u32> {
    match record.get(field)? {
        serde_json::Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .map(|v| v.min(u32::MAX as u64) as u32),
        _ => None,
    }
}

/// A record's string field; `None` when missing or not a string.
pub(crate) fn get_str<'a>(record: &'a serde_json::Value, field: &str) -> Option<&'a str> {
    record.get(field).and_then(|v| v.as_str())
}

