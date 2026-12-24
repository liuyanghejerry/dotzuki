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
        return {
          id: String(p?.id ?? ''),
          hp: Math.max(0, Math.floor(Number(p?.hp) || 0)),
          mp: Math.max(0, Math.floor(Number(p?.mp) || 0)),
          status: typeof p?.status === 'string' && p.status ? p.status : null,
          level: Math.max(1, Math.floor(Number(p?.level) || 1)),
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
      if (lv !== 1) base.level = lv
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

function joinPosix(a: string, b: string): string {
  const ca = a.replace(/^\.\/+/, '').replace(/^\/+|\/+$/g, '')
  const cb = b.replace(/^\.\/+/, '').replace(/^\/+|\/+$/g, '')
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
  const resField: string | null = typeof manifest.battle.resource === 'string' && manifest.battle.resource
    ? manifest.battle.resource
    : 'mp'
  const hasLevels = Boolean(manifest.battle.levels)
  const growth = typeof manifest.battle.levels?.growth === 'number'
    ? manifest.battle.levels.growth
    : 0.1

  const growStat = (raw: number, level: number): number => {
    if (!hasLevels) return raw
    const lv = Math.max(1, level)
    return Math.max(0, Math.floor(raw * (1 + growth * (lv - 1))))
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
        eqHp += Math.trunc(Number(itemRec.hpBonus ?? itemRec.hp_bonus ?? 0) || 0)
        eqMp += Math.trunc(Number(itemRec.mpBonus ?? itemRec.mp_bonus ?? 0) || 0)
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
    const dataRoot = String(manifest.dataRoot ?? 'data')
    const acts = Array.isArray(manifest.activities) ? manifest.activities : []
    const mapAct =
      acts.find((a: any) => a?.type === 'map' && a?.enabled !== false) ??
      acts.find((a: any) => a?.type === 'map')
    const mapsDirCfg =
      typeof mapAct?.config?.mapsDir === 'string' && mapAct.config.mapsDir.trim()
        ? mapAct.config.mapsDir.trim()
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
