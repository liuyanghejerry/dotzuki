// ───────────────────────────────────────────────────────────────────────────
// debugSave.ts — Lossless GameSave ↔ Playtest Debug Drawer serialization &
// offline party maxima computation (matching dotzuki-runner's save.rs & menu.rs).
// ───────────────────────────────────────────────────────────────────────────

export interface DebugPartyMember {
  id: string
  hp: number
  mp: number
  status?: string | null
  level: number
  /** True when `"level"` was explicitly present on the save record or edited in the drawer. */
  levelExplicit?: boolean
  exp?: number
  /** Original raw member fields (e.g. `equipment`) preserved across edits. */
  _raw?: Record<string, unknown>
}

export interface DebugInventoryItem {
  id: string
  count: number
}

export interface DebugSaveState {
  version: number
  map: string
  hasMap: boolean
  player: { x: number; y: number; facing: string }
  flags: Record<string, boolean>
  vars: Record<string, string | number>
  inventory: DebugInventoryItem[]
  /** True when the source save carried an `inventory` object or user edited inventory. */
  hasInventory: boolean
  money: number
  party: DebugPartyMember[]
  /** True when the source save carried a `party` array or user edited party. */
  hasParty: boolean
  /** Full original `GameSave` JSON object so unrelated fields (`healPoint`, `partyRoster`, `objectStates`, `playTimeSecs`, `player.level`, `lang`) survive round-trips. */
  _raw: Record<string, unknown>
}

/** Parse a `GameSave` JSON object into editable `DebugSaveState` while preserving all unknown/nested fields. */
export function normalizeDebugSave(
  rawInput: unknown,
  fallbackMaps: string[] = [],
  startingInventory?: Record<string, number> | null,
): DebugSaveState {
  const raw = (rawInput && typeof rawInput === 'object' && !Array.isArray(rawInput))
    ? (rawInput as Record<string, any>)
    : {}

  const hasMap = raw.map !== null || fallbackMaps.length > 0
  const map = typeof raw.map === 'string' && raw.map
    ? raw.map
    : (fallbackMaps[0] ?? 'StartTown')

  let inventory: DebugInventoryItem[] = []
  let hasInventory = false
  if (raw.inventory && typeof raw.inventory === 'object' && !Array.isArray(raw.inventory)) {
    hasInventory = true
    inventory = Object.entries(raw.inventory)
      .map(([id, cnt]) => ({ id: String(id), count: Math.max(0, Math.floor(Number(cnt) || 0)) }))
      .filter(i => i.id.length > 0 && i.count > 0)
      .sort((a, b) => a.id.localeCompare(b.id))
  } else if (Array.isArray(raw.inventory)) {
    // Legacy draft tolerance: normalize array drafts into valid entries
    hasInventory = true
    inventory = raw.inventory
      .map((i: any) => ({ id: String(i?.id ?? ''), count: Math.max(0, Math.floor(Number(i?.count) || 0)) }))
      .filter((i: DebugInventoryItem) => i.id.length > 0 && i.count > 0)
  } else if (startingInventory && typeof startingInventory === 'object') {
    // Inventory has not yet been materialized into the save: pre-seed the UI list
    // from `manifest.battle.items.starting` while keeping `hasInventory = false`
    // so untouched saves still omit `inventory`, while adding/editing an item
    // preserves all starting supplies!
    inventory = Object.entries(startingInventory)
      .map(([id, cnt]) => ({ id: String(id), count: Math.max(0, Math.floor(Number(cnt) || 0)) }))
      .filter(i => i.id.length > 0 && i.count > 0)
      .sort((a, b) => a.id.localeCompare(b.id))
  }

  const hasParty = Array.isArray(raw.party)
  const party: DebugPartyMember[] = hasParty
    ? raw.party.map((p: any) => {
        const rawMember = (p && typeof p === 'object' && !Array.isArray(p)) ? { ...p } : {}
        const levelExplicit =
          Boolean(p && typeof p === 'object' && Object.prototype.hasOwnProperty.call(p, 'level')) &&
          p.level !== undefined &&
          p.level !== null
        return {
          id: String(p?.id ?? ''),
          hp: Math.max(0, Math.floor(Number(p?.hp) || 0)),
          mp: Math.max(0, Math.floor(Number(p?.mp) || 0)),
          status: typeof p?.status === 'string' && p.status ? p.status : null,
          level: Math.max(1, Math.floor(Number(p?.level) || 1)),
          levelExplicit,
          exp: Math.max(0, Math.floor(Number(p?.exp) || 0)),
          _raw: rawMember,
        }
      })
    : []

  const flags: Record<string, boolean> = {}
  if (raw.flags && typeof raw.flags === 'object' && !Array.isArray(raw.flags)) {
    for (const [k, v] of Object.entries(raw.flags)) {
      flags[k] = Boolean(v)
    }
  }

  const vars: Record<string, string | number> = {}
  if (raw.vars && typeof raw.vars === 'object' && !Array.isArray(raw.vars)) {
    for (const [k, v] of Object.entries(raw.vars)) {
      if (typeof v === 'number' || typeof v === 'string') {
        vars[k] = v
      }
    }
  }

  const rawClone: Record<string, unknown> = { ...raw }
  delete rawClone._raw
  delete rawClone.hasMap
  delete rawClone.hasInventory
  delete rawClone.hasParty

  return {
    version: Math.max(1, Math.floor(Number(raw.version) || 3)),
    map,
    hasMap,
    player: {
      x: Math.floor(Number(raw.player?.x) || 0),
      y: Math.floor(Number(raw.player?.y) || 0),
      facing: typeof raw.player?.facing === 'string' && raw.player.facing ? raw.player.facing : 'down',
    },
    flags,
    vars,
    inventory,
    hasInventory,
    money: Math.max(0, Math.floor(Number(raw.money) || 0)),
    party,
    hasParty,
    _raw: rawClone,
  }
}

/** Serialize `DebugSaveState` back into valid `dotzuki_runner::GameSave` JSON. */
export function serializeDebugSave(state: DebugSaveState): string {
  const rawPlayer = (state._raw?.player && typeof state._raw.player === 'object' && !Array.isArray(state._raw.player))
    ? (state._raw.player as Record<string, unknown>)
    : {}

  const out: Record<string, unknown> = {
    ...state._raw,
    version: state.version,
    map: state.hasMap ? state.map : null,
    player: {
      ...rawPlayer,
      x: Math.floor(Number(state.player.x) || 0),
      y: Math.floor(Number(state.player.y) || 0),
      facing: state.player.facing || 'down',
    },
    flags: { ...state.flags },
    money: Math.max(0, Math.floor(Number(state.money) || 0)),
  }

  if (Object.keys(state.vars).length > 0) {
    out.vars = { ...state.vars }
  } else {
    delete out.vars
  }

  if (state.hasInventory) {
    const invMap: Record<string, number> = {}
    for (const item of state.inventory) {
      const id = item.id.trim()
      const qty = Math.floor(Number(item.count) || 0)
      if (id && qty > 0) {
        invMap[id] = (invMap[id] ?? 0) + qty
      }
    }
    out.inventory = invMap
  } else {
    delete out.inventory
  }

  if (state.hasParty || state.party.length > 0) {
    out.party = state.party.map(m => {
      const base: Record<string, unknown> = {
        ...(m._raw ?? {}),
        id: m.id,
        hp: Math.max(0, Math.floor(Number(m.hp) || 0)),
        mp: Math.max(0, Math.floor(Number(m.mp) || 0)),
      }
      if (m.status) {
        base.status = m.status
      } else {
        delete base.status
      }
      const lv = Math.max(1, Math.floor(Number(m.level) || 1))
      const rawHadExplicitLevel = Boolean(
        m._raw &&
          Object.prototype.hasOwnProperty.call(m._raw, 'level') &&
          m._raw.level !== undefined &&
          m._raw.level !== null,
      )
      if (lv !== 1 || m.levelExplicit || rawHadExplicitLevel) base.level = lv
      else delete base.level

      const exp = Math.max(0, Math.floor(Number(m.exp) || 0))
      if (exp > 0) base.exp = exp
      else delete base.exp

      return base
    })
  } else {
    delete out.party
  }

  return JSON.stringify(out)
}

/** Deep-clone `DebugSaveState` so baseline snapshots stay isolated from draft v-model edits. */
export function cloneDebugSave(state: DebugSaveState): DebugSaveState {
  return {
    version: state.version,
    map: state.map,
    hasMap: state.hasMap,
    player: { ...state.player },
    flags: { ...state.flags },
    vars: { ...state.vars },
    inventory: state.inventory.map(i => ({ ...i })),
    hasInventory: state.hasInventory,
    money: state.money,
    party: state.party.map(p => ({
      ...p,
      _raw: p._raw ? { ...p._raw } : undefined,
    })),
    hasParty: state.hasParty,
    _raw: { ...state._raw },
  }
}

function inventoryCountsMap(items: DebugInventoryItem[]): Map<string, number> {
  const counts = new Map<string, number>()
  for (const item of items) {
    const id = item.id.trim()
    const qty = Math.max(0, Math.floor(Number(item.count) || 0))
    if (id && qty > 0) {
      counts.set(id, (counts.get(id) ?? 0) + qty)
    }
  }
  return counts
}

/** Return true when `draft` has any unapplied drawer edits relative to `baseline`. */
export function hasDebugSaveEdits(
  draft: DebugSaveState,
  baseline: DebugSaveState | null,
): boolean {
  if (!baseline) return true

  const flagKeys = new Set([...Object.keys(baseline.flags), ...Object.keys(draft.flags)])
  for (const k of flagKeys) {
    const inBase = Object.prototype.hasOwnProperty.call(baseline.flags, k)
    const inDraft = Object.prototype.hasOwnProperty.call(draft.flags, k)
    if (inBase !== inDraft || Boolean(draft.flags[k]) !== Boolean(baseline.flags[k])) {
      return true
    }
  }

  const varKeys = new Set([...Object.keys(baseline.vars), ...Object.keys(draft.vars)])
  for (const k of varKeys) {
    const inBase = Object.prototype.hasOwnProperty.call(baseline.vars, k)
    const inDraft = Object.prototype.hasOwnProperty.call(draft.vars, k)
    if (inBase !== inDraft || draft.vars[k] !== baseline.vars[k]) {
      return true
    }
  }

  const draftMoney = Math.max(0, Math.floor(Number(draft.money) || 0))
  const baseMoney = Math.max(0, Math.floor(Number(baseline.money) || 0))
  if (draftMoney !== baseMoney) return true

  if (draft.hasInventory !== baseline.hasInventory) return true
  const baseInv = inventoryCountsMap(baseline.inventory)
  const draftInv = inventoryCountsMap(draft.inventory)
  if (baseInv.size !== draftInv.size) return true
  for (const [id, qty] of draftInv) {
    if (baseInv.get(id) !== qty) return true
  }

  const baseParty = new Map(baseline.party.map(m => [m.id, m]))
  for (const edited of draft.party) {
    const baseM = baseParty.get(edited.id)
    if (!baseM) return true
    if (Math.max(1, Math.floor(Number(edited.level) || 1)) !== Math.max(1, Math.floor(Number(baseM.level) || 1))) return true
    if (Boolean(edited.levelExplicit) !== Boolean(baseM.levelExplicit)) return true
    if (Math.max(0, Math.floor(Number(edited.hp) || 0)) !== Math.max(0, Math.floor(Number(baseM.hp) || 0))) return true
    if (Math.max(0, Math.floor(Number(edited.mp) || 0)) !== Math.max(0, Math.floor(Number(baseM.mp) || 0))) return true
    if ((edited.status ?? null) !== (baseM.status ?? null)) return true
  }

  return false
}

/**
 * Merge ONLY the fields in `draft` that actually changed relative to `baseline`
 * into a fresh `live` export, so concurrent gameplay progress (newly earned
 * flags, variables, loot, money, or party HP/MP/EXP) is never rolled back.
 */
export function mergeDebugSaveEdits(
  live: DebugSaveState,
  draft: DebugSaveState,
  baseline: DebugSaveState | null,
): DebugSaveState {
  if (!baseline) {
    live.flags = { ...draft.flags }
    live.vars = { ...draft.vars }
    live.money = Math.max(0, Math.floor(Number(draft.money) || 0))
    if (draft.hasInventory) {
      live.hasInventory = true
      live.inventory = draft.inventory.map(i => ({ ...i }))
    }
    if (draft.hasParty && draft.party.length > 0) {
      live.hasParty = true
      for (const edited of draft.party) {
        const hit = live.party.find(p => p.id === edited.id)
        if (hit) {
          const nextLv = Math.max(1, Math.floor(Number(edited.level) || 1))
          if (nextLv !== hit.level || edited.levelExplicit) {
            hit.levelExplicit = true
          }
          hit.level = nextLv
          hit.hp = Math.max(0, Math.floor(Number(edited.hp) || 0))
          hit.mp = Math.max(0, Math.floor(Number(edited.mp) || 0))
          hit.status = edited.status ?? null
        }
      }
    }
    return live
  }

  // 1. Flags: apply only added, toggled, or deleted keys relative to baseline.
  const flagKeys = new Set([...Object.keys(baseline.flags), ...Object.keys(draft.flags)])
  for (const k of flagKeys) {
    const inBase = Object.prototype.hasOwnProperty.call(baseline.flags, k)
    const inDraft = Object.prototype.hasOwnProperty.call(draft.flags, k)
    if (inBase && !inDraft) {
      delete live.flags[k]
    } else if (inDraft && (!inBase || Boolean(draft.flags[k]) !== Boolean(baseline.flags[k]))) {
      live.flags[k] = Boolean(draft.flags[k])
    }
  }

  // 2. Variables: apply only added, edited, or deleted keys relative to baseline.
  const varKeys = new Set([...Object.keys(baseline.vars), ...Object.keys(draft.vars)])
  for (const k of varKeys) {
    const inBase = Object.prototype.hasOwnProperty.call(baseline.vars, k)
    const inDraft = Object.prototype.hasOwnProperty.call(draft.vars, k)
    if (inBase && !inDraft) {
      delete live.vars[k]
    } else if (inDraft && (!inBase || draft.vars[k] !== baseline.vars[k])) {
      live.vars[k] = draft.vars[k]!
    }
  }

  // 3. Money: overwrite only when edited relative to baseline.
  const draftMoney = Math.max(0, Math.floor(Number(draft.money) || 0))
  const baseMoney = Math.max(0, Math.floor(Number(baseline.money) || 0))
  if (draftMoney !== baseMoney) {
    live.money = draftMoney
  }

  // 4. Inventory: apply per-item edits/removals without discarding untouched live items.
  const baseInv = inventoryCountsMap(baseline.inventory)
  const draftInv = inventoryCountsMap(draft.inventory)
  const allItemIds = new Set([...baseInv.keys(), ...draftInv.keys()])
  const changedItems: Array<{ id: string; qty: number | null }> = []
  for (const id of allItemIds) {
    const b = baseInv.get(id) ?? null
    const d = draftInv.get(id) ?? null
    if (b !== d) changedItems.push({ id, qty: d })
  }
  if (changedItems.length > 0 || (draft.hasInventory && !baseline.hasInventory)) {
    live.hasInventory = true
    const liveInv = inventoryCountsMap(live.inventory)
    for (const { id, qty } of changedItems) {
      if (qty === null || qty <= 0) {
        liveInv.delete(id)
      } else {
        liveInv.set(id, qty)
      }
    }
    live.inventory = [...liveInv.entries()]
      .map(([id, count]) => ({ id, count }))
      .sort((a, b) => a.id.localeCompare(b.id))
  }

  // 5. Party: overwrite only individual member fields that differed from baseline.
  const baseParty = new Map(baseline.party.map(m => [m.id, m]))
  let partyTouched = false
  for (const edited of draft.party) {
    const baseM = baseParty.get(edited.id)
    const edLv = Math.max(1, Math.floor(Number(edited.level) || 1))
    const edHp = Math.max(0, Math.floor(Number(edited.hp) || 0))
    const edMp = Math.max(0, Math.floor(Number(edited.mp) || 0))
    const edStatus = edited.status ?? null
    const lvDirty =
      !baseM ||
      edLv !== Math.max(1, Math.floor(Number(baseM.level) || 1)) ||
      (Boolean(edited.levelExplicit) && !Boolean(baseM.levelExplicit))
    const hpDirty = !baseM || edHp !== Math.max(0, Math.floor(Number(baseM.hp) || 0))
    const mpDirty = !baseM || edMp !== Math.max(0, Math.floor(Number(baseM.mp) || 0))
    const statusDirty = !baseM || edStatus !== (baseM.status ?? null)
    if (!lvDirty && !hpDirty && !mpDirty && !statusDirty) continue
    partyTouched = true
    const hit = live.party.find(p => p.id === edited.id)
    if (hit) {
      if (lvDirty) {
        hit.level = edLv
        hit.levelExplicit = true
      }
      if (hpDirty) hit.hp = edHp
      if (mpDirty) hit.mp = edMp
      if (statusDirty) hit.status = edStatus
    }
  }
  if (partyTouched) {
    live.hasParty = true
  }

  return live
}

function decodeBase64Json(b64: string | undefined): any | null {
  if (!b64) return null
  try {
    const binary = typeof atob === 'function'
      ? decodeURIComponent(Array.from(atob(b64), c => '%' + c.charCodeAt(0).toString(16).padStart(2, '0')).join(''))
      : Buffer.from(b64, 'base64').toString('utf-8')
    return JSON.parse(binary)
  } catch {
    return null
  }
}

function normalizePosixPart(seg: string): string {
  const s = seg.replace(/^\.\/+/, '').replace(/^\/+|\/+$/g, '')
  return s === '.' ? '' : s
}

function joinPosix(a: string, b: string): string {
  const ca = normalizePosixPart(a)
  const cb = normalizePosixPart(b)
  if (!ca) return cb
  if (!cb) return ca
  return `${ca}/${cb}`
}

/** Extract `battle.items.starting` counts from a base64 project bundle (`bundleFiles`). */
export function extractBundleStartingInventory(
  bundleFiles: Record<string, string> | null,
): Record<string, number> | null {
  if (!bundleFiles) return null
  const manifest = decodeBase64Json(bundleFiles['.dotzuki-editor.json'])
  const starting = manifest?.battle?.items?.starting
  if (!starting || typeof starting !== 'object' || Array.isArray(starting)) return null
  const out: Record<string, number> = {}
  for (const [id, rawCount] of Object.entries(starting)) {
    const cnt = Math.floor(Number(rawCount) || 0)
    if (id && cnt > 0) out[id] = cnt
  }
  return out
}

function readSignedBonus(
  rec: Record<string, any>,
  topKeys: readonly string[],
  subKeys: readonly string[],
): number {
  for (const k of topKeys) {
    if (rec[k] !== undefined && rec[k] !== null) {
      const n = Number(rec[k])
      if (Number.isFinite(n) && Math.round(n) !== 0) return Math.round(n)
    }
  }
  const nested = rec.bonuses
  if (nested && typeof nested === 'object' && !Array.isArray(nested)) {
    for (const k of subKeys) {
      if ((nested as Record<string, any>)[k] !== undefined && (nested as Record<string, any>)[k] !== null) {
        const n = Number((nested as Record<string, any>)[k])
        if (Number.isFinite(n) && Math.round(n) !== 0) return Math.round(n)
      }
    }
  }
  return 0
}

/**
 * Compute exact level-grown and equipment-adjusted `(maxHp, maxMp)` for each
 * party member directly from the base64 project bundle (`bundleFiles`),
 * mirroring `dotzuki_runner::game::menu::party_info_with_roster` 1:1.
 */
export function computeBundlePartyMaxima(
  bundleFiles: Record<string, string> | null,
  party: DebugPartyMember[],
): Map<string, { maxHp: number; maxMp: number }> {
  const result = new Map<string, { maxHp: number; maxMp: number }>()
  if (!bundleFiles || !party.length) return result

  const manifest = decodeBase64Json(bundleFiles['.dotzuki-editor.json'])
  if (!manifest?.battle?.party?.table) return result

  const dataRoot = String(manifest.dataRoot ?? 'data')
  const tables: Array<{ id: string; dir: string }> = []
  for (const act of manifest.activities ?? []) {
    if (act?.type === 'data' && Array.isArray(act.config?.tables)) {
      for (const t of act.config.tables) {
        if (t?.id && t?.dir) tables.push({ id: String(t.id), dir: String(t.dir) })
      }
    }
  }
  const tableDir = (tableId: string | undefined): string | null => {
    if (!tableId) return null
    const hit = tables.find(t => t.id === tableId)
    return joinPosix(dataRoot, hit ? hit.dir : tableId)
  }

  const partyDir = tableDir(manifest.battle.party.table)
  if (!partyDir) return result
  const itemsDir = tableDir(manifest.battle.items?.table)

  const hpField = String(manifest.battle.stats?.hp ?? 'hp')
  // Match `party_info_with_roster`: absent `battle.resource` => 0 base MP (no default "mp" lookup).
  const resField: string | null =
    typeof manifest.battle.resource === 'string' && manifest.battle.resource.trim()
      ? manifest.battle.resource.trim()
      : null
  const hasLevels = Boolean(manifest.battle.levels)
  // Match `manifest::DEFAULT_GROWTH` (0.05 = +5% per level above 1) and `growth_stat` (+1e-9 epsilon).
  const growth = typeof manifest.battle.levels?.growth === 'number'
    ? manifest.battle.levels.growth
    : 0.05

  const growStat = (raw: number, level: number): number => {
    if (!hasLevels) return raw
    const lv = Math.max(1, level)
    return Math.max(0, Math.floor(raw * (1 + growth * (lv - 1)) + 1e-9))
  }

  for (const member of party) {
    const rec = decodeBase64Json(bundleFiles[`${partyDir}/${member.id}.json`])
    if (!rec) continue

    let eqHp = 0
    let eqMp = 0
    const equipment = member._raw?.equipment
    if (itemsDir && equipment && typeof equipment === 'object' && !Array.isArray(equipment)) {
      for (const slot of Object.keys(equipment).sort()) {
        const itemId = (equipment as Record<string, unknown>)[slot]
        if (typeof itemId !== 'string' || !itemId) continue
        const itemRec = decodeBase64Json(bundleFiles[`${itemsDir}/${itemId}.json`])
        if (!itemRec) continue
        eqHp += readSignedBonus(itemRec, ['hpBonus', 'bonusHp', 'hp_bonus'], ['hp', 'maxHp'])
        eqMp += readSignedBonus(itemRec, ['mpBonus', 'bonusMp', 'mp_bonus'], ['mp', 'maxMp'])
      }
    }

    const baseHp = Math.max(1, Math.floor(Number(rec[hpField]) || 1))
    const baseMp = resField ? Math.max(0, Math.floor(Number(rec[resField]) || 0)) : 0
    const maxHp = Math.max(1, growStat(baseHp, member.level) + eqHp)
    const maxMp = Math.max(0, growStat(baseMp, member.level) + eqMp)
    result.set(member.id, { maxHp, maxMp })
  }

  return result
}

/**
 * Discover playable maps (`<mapsPrefix>/<MapId>/map.tmx.json`) from a base64
 * project bundle, honoring `dataRoot` and the map activity's `config.mapsDir`
 * identically to `dotzuki_runner::LoadedProject::maps_dir_rel`.
 */
export function discoverBundleMaps(
  bundleFiles: Record<string, string> | null,
): string[] {
  if (!bundleFiles) return []
  const manifest = decodeBase64Json(bundleFiles['.dotzuki-editor.json'])
  let mapsPrefix: string | null = null
  if (manifest) {
    const dataRoot = typeof manifest.dataRoot === 'string' ? manifest.dataRoot : 'data'
    const acts = Array.isArray(manifest.activities) ? manifest.activities : []
    const mapAct = acts.find((a: any) => a?.type === 'map')
    const mapsDirCfg =
      typeof mapAct?.config?.mapsDir === 'string'
        ? mapAct.config.mapsDir
        : 'maps'
    mapsPrefix = joinPosix(dataRoot, mapsDirCfg)
  }

  const maps = new Set<string>()
  for (const rawKey of Object.keys(bundleFiles)) {
    const key = rawKey.replace(/^\.?\//, '')
    if (mapsPrefix !== null) {
      const prefixWithSlash = mapsPrefix ? `${mapsPrefix}/` : ''
      if (!key.startsWith(prefixWithSlash)) continue
      const rest = key.slice(prefixWithSlash.length)
      const m = /^([^/]+)\/map\.tmx\.json$/.exec(rest)
      if (m?.[1]) maps.add(m[1])
    } else {
      const m = /(?:^|\/)maps\/([^/]+)\/map\.tmx\.json$/.exec(key)
      if (m?.[1]) maps.add(m[1])
    }
  }
  return [...maps].sort()
}

const MAX_SUPPORTED_SAVE_VERSION = 3

/**
 * Pre-validate whether a persisted `GameSave` JSON string can be restored
 * against `bundleFiles` (matching `RunnerGame::parse_valid_save` /
 * `resume_from`), so a map rename/deletion during hot-reload or reboot suspends
 * save overwriting instead of replacing the player's progress with a fresh boot.
 */
export function canRestoreSaveAgainstBundle(
  saveJson: string | null | undefined,
  bundleFiles: Record<string, string> | null,
): { ok: true } | { ok: false; reason: string } {
  if (!saveJson) return { ok: true }
  let parsed: any
  try {
    parsed = JSON.parse(saveJson)
  } catch {
    return { ok: false, reason: 'Saved playtest progress is not valid JSON.' }
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return { ok: false, reason: 'Saved playtest progress must be a JSON object.' }
  }
  if (typeof parsed.version !== 'number' || !Number.isInteger(parsed.version) || parsed.version > MAX_SUPPORTED_SAVE_VERSION) {
    return {
      ok: false,
      reason: `Saved playtest progress uses unsupported save format version "${String(parsed.version)}".`,
    }
  }
  if (bundleFiles) {
    const maps = discoverBundleMaps(bundleFiles)
    const manifest = decodeBase64Json(bundleFiles['.dotzuki-editor.json'])
    const hasConfiguredEntryMap =
      typeof manifest?.game?.entryMap === 'string' && manifest.game.entryMap.trim().length > 0
    if (parsed.map !== null && parsed.map !== undefined) {
      if (typeof parsed.map !== 'string' || !parsed.map.trim()) {
        return {
          ok: false,
          reason: 'Saved playtest progress has an invalid map name.',
        }
      }
      if (!maps.includes(parsed.map)) {
        return {
          ok: false,
          reason: `Saved map "${parsed.map}" no longer exists in the project.`,
        }
      }
    } else if (maps.length > 0 || hasConfiguredEntryMap) {
      return {
        ok: false,
        reason: 'Saved playtest progress has no map name for this map-based project.',
      }
    }
  }
  return { ok: true }
}

/**
 * Verify that the booted WASM runner actually accepted `saveJson` before
 * re-enabling `persistSave()`. Uses `runner.boot_save_restored()` when the WASM
 * package exposes it, and falls back to `runner.import_save(saveJson)` on
 * older WASM packages when `game.titleScreen` is disabled (or `resumeImmediately`
 * was requested).
 */
export function verifyRunnerSaveRestoration(
  runner: {
    boot_save_restored?: () => boolean | undefined
    import_save?: (json: string) => boolean
  },
  saveJson: string | null | undefined,
  bundleFiles: Record<string, string> | null,
  resumeImmediately: boolean,
): { ok: true } | { ok: false; reason: string } {
  if (!saveJson || !saveJson.trim()) return { ok: true }

  if (resumeImmediately) {
    if (typeof runner.import_save === 'function' && !runner.import_save(saveJson)) {
      return {
        ok: false,
        reason: 'Failed to restore saved playtest progress into the updated bundle.',
      }
    }
    return { ok: true }
  }

  if (typeof runner.boot_save_restored === 'function') {
    if (runner.boot_save_restored() === false) {
      return {
        ok: false,
        reason: 'The runtime rejected restoring the saved playtest state (for example, a damaged tileset or map asset).',
      }
    }
    return { ok: true }
  }

  // Compatibility fallback for older prebuilt WASM packages lacking `boot_save_restored`:
  // when `game.titleScreen` is not enabled, re-verify via `import_save(saveJson)`.
  const manifest = bundleFiles ? decodeBase64Json(bundleFiles['.dotzuki-editor.json']) : null
  const hasTitleScreen = Boolean(manifest?.game?.titleScreen)
  if (!hasTitleScreen && typeof runner.import_save === 'function') {
    if (!runner.import_save(saveJson)) {
      return {
        ok: false,
        reason: 'The runtime rejected restoring the saved playtest state.',
      }
    }
  }
  return { ok: true }
}

/**
 * Whether live Playtest Debug Drawer mutations are currently safe to execute.
 * Mutations are rejected while loading, after a boot/hot-reload error, while
 * save persistence is suspended to protect an un-restored save, while no live
 * WASM runner exists, or while gameplay is in a transient state.
 */
export function canMutateLiveDebugState(opts: {
  status: 'loading' | 'running' | 'error'
  saveSuspended: boolean
  hasRunner: boolean
  debugTransient: boolean
}): boolean {
  return (
    opts.status === 'running' &&
    !opts.saveSuspended &&
    opts.hasRunner &&
    !opts.debugTransient
  )
}

export type PartyStatField = 'level' | 'hp' | 'mp'

/**
 * Apply a Debug Drawer warp target onto a fresh `live` export: resets player
 * elevation (`player.level`) when changing maps or coordinates, and clears
 * map-specific `activeWeather` / `activeAmbientTint` overrides when changing
 * maps while retaining persistent `scriptedWeather` / `scriptedAmbientTint`.
 */
export function applyDebugWarp(
  live: DebugSaveState,
  target: { map: string; x: number; y: number; facing?: string },
): void {
  const nextX = Math.floor(Number(target.x) || 0)
  const nextY = Math.floor(Number(target.y) || 0)
  const mapChanged = !live.hasMap || live.map !== target.map
  const coordsChanged = nextX !== live.player.x || nextY !== live.player.y

  live.hasMap = true
  live.map = target.map
  live.player = {
    x: nextX,
    y: nextY,
    facing: target.facing || 'down',
  }

  if (mapChanged || coordsChanged) {
    if (live._raw.player && typeof live._raw.player === 'object' && !Array.isArray(live._raw.player)) {
      const nextRawPlayer = { ...(live._raw.player as Record<string, unknown>) }
      delete nextRawPlayer.level
      live._raw.player = nextRawPlayer
    }
  }

  if (mapChanged) {
    delete live._raw.activeWeather
    delete live._raw.activeAmbientTint
    delete live._raw.npcStates
  }
}

/**
 * Apply a single edited party stat (`level`, `hp`, or `mp`) onto a fresh
 * `live` export without overwriting the member's other two fields (which may
 * have changed in gameplay while the input was focused).
 */
export function applyPartyMemberFieldEdit(
  live: DebugSaveState,
  memberId: string,
  field: PartyStatField,
  rawValue: number,
): boolean {
  const hit = live.party.find(m => m.id === memberId)
  if (!hit) return false
  live.hasParty = true
  if (field === 'level') {
    hit.level = Math.max(1, Math.floor(Number(rawValue) || 1))
    hit.levelExplicit = true
  } else if (field === 'hp') {
    hit.hp = Math.max(0, Math.floor(Number(rawValue) || 0))
  } else {
    hit.mp = Math.max(0, Math.floor(Number(rawValue) || 0))
  }
  return true
}

export type LanguageChangeAction =
  | { kind: 'in-place' }
  | { kind: 'reboot'; save: string | null; resumeImmediately: boolean }
  | { kind: 'defer' }

export function bundleHasTitleScreen(bundleFiles: Record<string, string> | null): boolean {
  const manifest = bundleFiles ? decodeBase64Json(bundleFiles['.dotzuki-editor.json']) : null
  return Boolean(manifest?.game?.titleScreen)
}

/**
 * Decide how `PlayActivity.changeLanguage()` should switch locales without
 * discarding unsaved mid-step / mid-dialogue / mid-battle progress.
 */
export function resolveLanguageChangeAction(opts: {
  hasRunner: boolean
  supportsInPlaceSetLang: boolean
  exportedSave: string | null
  saveSuspended: boolean
  hasLiveSession: boolean
}): LanguageChangeAction {
  if (!opts.hasRunner) {
    return { kind: 'reboot', save: null, resumeImmediately: false }
  }
  if (opts.supportsInPlaceSetLang) {
    return { kind: 'in-place' }
  }
  if (!opts.saveSuspended && opts.exportedSave) {
    return { kind: 'reboot', save: opts.exportedSave, resumeImmediately: true }
  }
  if (opts.hasLiveSession) {
    return { kind: 'defer' }
  }
  return { kind: 'reboot', save: null, resumeImmediately: false }
}
