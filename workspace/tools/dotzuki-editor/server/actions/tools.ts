// ───────────────────────────────────────────────────────────────────────────
// Agent tool surface, backed by ProjectContext + a ChangeSet.
//
//   READ tools     — execute immediately, return project data to the model.
//   PROPOSE tools  — do NOT mutate; stage a Proposal into the ChangeSet and emit
//                    a `proposal` event. This split is the trust model: the agent
//                    can inspect freely and suggest edits, but only the human
//                    applies them.
//
// The pure impls (readToolImpls / proposeToolImpls) are exported so they can be
// unit-tested without the AI SDK; buildReadTools / buildProposeTools wrap them in
// the SDK `tool()` shape for the chat agent (streamChat).
// ───────────────────────────────────────────────────────────────────────────
import fs from 'fs'
import path from 'path'
import { createHash } from 'node:crypto'
import { PNG } from 'pngjs'
import type { ActionContext } from './types'
import type { ProjectContext } from '../context/projectContext'
import { ChangeSet, type Proposal } from './changeSet'
import { appendMemory } from './memory'
import { loadSkill, type SkillDiscoveryOptions } from './skills'
import { lintScene } from '../sceneLint'
import { lintGui } from '../guiLint'
import { checkScene } from '../sceneCheck'
import { PROJECT_TEMPLATES, activitiesFor, slugify } from '../scaffold'
import { generateAnimatedSprite, makeGenImage } from '../spriteSheet/generate'
import { encodePNG } from '../spriteSheet/image'
import { applyRunnerWalkSheetToProject, convertToRunnerWalkSheet } from '../walkSheet'
import {
  parseRulesRon, validateRulesRonText, runProjectIntegrityCheck, runBattleSimulation, runHeadlessPlaytestBridge,
} from '../rulesEngine'
import { validateTrackDefJson } from './apply'
import {
  listImageProviders, generateMapBackdrop, editMapBackdrop, traceBackdropToMap, generateTitleBackdrop,
} from '../backdropTools'

const CAP = 9000
const j = (v: unknown) => JSON.stringify(v, null, 2).slice(0, CAP)

/** Render lint findings as a compact, model-readable report. */
function fmtFindings(findings: Array<{ line: number; severity: string; message: string }>, okMsg: string): string {
  if (!findings.length) return okMsg
  return findings.map(f => `[${f.severity}] line ${f.line}: ${f.message}`).join('\n').slice(0, CAP)
}

// ── READ ────────────────────────────────────────────────────────────────────

export function readToolImpls(ctx: ActionContext) {
  const p = ctx.project
  return {
    list_characters: async () => j(p.listCharacters().map(c => ({ id: c.id, name: c.name }))),
    read_character: async ({ id }: { id: string }) => { const r = p.readStoryRecord('characters', id); return r ? j(r) : 'ERROR: not found' },
    list_quests: async () => j(p.listQuests().map(q => ({ id: q.id, name: q.name }))),
    read_quest: async ({ id }: { id: string }) => { const r = p.readStoryRecord('quests', id); return r ? j(r) : 'ERROR: not found' },
    list_scenes: async () => j(p.listScenes()),
    read_scene: async ({ path }: { path: string }) => { try { return p.readScene(path).slice(0, CAP) } catch (e) { return 'ERROR: ' + (e as Error).message } },
    scan_flags: async () => p.scanFlags().join('\n') || '(none)',
    list_tables: async () => j(p.listTables().map(t => ({ id: t.id }))),
    list_records: async ({ table }: { table: string }) => j(p.listRecords(table)),
    read_record: async ({ table, id }: { table: string; id: string }) => { const r = p.readRecord(table, id); return r ? j(r) : 'ERROR: not found' },
    list_gui: async () => p.listGui().join('\n') || '(none)',
    read_gui: async ({ name }: { name: string }) => { try { return p.readGui(name).slice(0, CAP) } catch (e) { return 'ERROR: ' + (e as Error).message } },
    list_maps: async () => p.listMaps().join('\n') || '(none)',
    inspect_map: async ({ map }: { map: string }) => {
      try { return j(p.inspectMap(map)) } catch (e) { return 'ERROR: ' + (e as Error).message }
    },
    read_rules: async () => {
      const text = p.readRulesOrNull()
      if (text === null) return `No rules.ron found at ${p.rulesRelPath()} (use propose_rules_write to create one).`
      const summary = parseRulesRon(text)
      const diagnostics = validateRulesRonText(text)
      return j({ path: p.rulesRelPath(), valid: diagnostics.length === 0, diagnostics, summary, content: text })
    },
    list_audio: async () => j(p.listAudio()),
    read_audio: async ({ file }: { file: string }) => {
      try { return p.readAudio(file).slice(0, CAP) } catch (e) { return 'ERROR: ' + (e as Error).message }
    },
    read_file: async ({ path }: { path: string }) => { try { return p.readFileSandboxed(path).slice(0, CAP) } catch (e) { return 'ERROR: ' + (e as Error).message } },
    // ── Validation + closed-loop runtime oracles ──
    validate_scene: async ({ content }: { content: string }) => {
      if (typeof content !== 'string') return 'ERROR: content must be a string'
      return fmtFindings(lintScene(p, content), 'OK: no flag/API issues found (note: this is a lint, not a full DSL compile).')
    },
    check_scene: async ({ scene, content }: { scene?: string; content: string }) => {
      if (typeof content !== 'string' || !content.trim()) return 'ERROR: content must be a non-empty string'
      const r = await checkScene(p, scene ?? '', content)
      return `[${r.source}] ${r.ok ? 'PASS' : 'FAIL'}\n${r.output}`.slice(0, CAP)
    },
    compile_gui: async ({ content }: { content: string }) => {
      if (typeof content !== 'string') return 'ERROR: content must be a string'
      return fmtFindings(lintGui(content), 'OK: structure looks valid (note: structural pre-check only; the editor runs the full WASM compile on apply).')
    },
    check_project_integrity: async ({ strict }: { strict?: boolean } = {}) => {
      try { return j(await runProjectIntegrityCheck(p, !!strict)) } catch (e) { return 'ERROR: ' + (e as Error).message }
    },
    simulate_battle_balance: async (args: {
      encounter: string
      runs?: number
      maxTurns?: number
      seed?: string | number
      level?: number
      party?: string[]
      skills?: string[]
    }) => {
      if (!args?.encounter || !String(args.encounter).trim()) return 'ERROR: encounter (encounter or enemy id) is required'
      try { return j(await runBattleSimulation(p, args)) } catch (e) { return 'ERROR: ' + (e as Error).message }
    },
    run_headless_playtest: async (args: {
      steps?: string
      frames?: number
      map?: string
      pos?: string
      flags?: Record<string, boolean>
      vars?: Record<string, string | number>
      seed?: string | number
    } = {}) => {
      try {
        const { report, screenshotBase64 } = await runHeadlessPlaytestBridge(p, args ?? {})
        if (screenshotBase64) {
          ctx.emit('playtest', {
            screenshotBase64,
            frames: report?.frames_executed ?? 0,
            map: report?.save_snapshot?.map,
            player: report?.save_snapshot?.player,
            nonBlackRatio: report?.pixel_stats?.non_black_pixel_ratio,
          })
        }
        return j({ ...report, screenshotRendered: !!screenshotBase64 })
      } catch (e) { return 'ERROR: ' + (e as Error).message }
    },
  }
}

// ── PROPOSE ───────────────────────────────────────────────────────────────────

/** Map a story kind to its on-disk dir name, tolerating the singular form the
 *  model often passes (mentions are singular: "character" → dir "characters"). */
function storyKindDir(kind: string): string {
  const k = String(kind).toLowerCase()
  if (k === 'character' || k === 'characters') return 'characters'
  if (k === 'quest' || k === 'quests') return 'quests'
  if (k === 'arc' || k === 'arcs') return 'arcs'
  return k // pass through unknown / custom story kinds
}

/** Coerce a tool's `content` arg to a pretty JSON string, validating it parses. */
function normalizeJson(content: unknown): { text: string; error?: string } {
  if (typeof content === 'string') {
    try { JSON.parse(content); return { text: content } } catch (e) { return { text: '', error: 'content is not valid JSON: ' + (e as Error).message } }
  }
  if (content && typeof content === 'object') return { text: JSON.stringify(content, null, 2) }
  return { text: '', error: 'content must be a JSON object or a JSON string' }
}

export interface MapTileOperation {
  op: 'fill_rect' | 'draw_path' | 'paint_collision_rect' | 'stamp_group'
  layer?: string
  x?: number
  y?: number
  w?: number
  h?: number
  gid?: number
  points?: Array<{ x: number; y: number }>
  width?: number
  clearCollision?: boolean
  solid?: boolean
  level?: number
  groupId?: string
  gids?: number[][]
}

const MAX_TILE_OPS = 256
const MAX_TILE_MAP_DIM = 512
const MAX_TILE_COORD = 4096
const MAX_TILE_EXTENT = 4096
const MAX_PATH_POINTS = 1024
const MAX_PATH_BRUSH = 64
const MAX_COLLISION_LEVEL = 15

function requireBoundedInt(
  raw: unknown,
  label: string,
  min: number,
  max: number,
  fallback?: number,
): number {
  if (raw === undefined || raw === null) {
    if (fallback !== undefined) return fallback
    throw new Error(`${label} is required`)
  }
  if (typeof raw !== 'number' || !Number.isFinite(raw) || !Number.isInteger(raw)) {
    throw new Error(`${label} must be an integer`)
  }
  if (raw < min || raw > max) {
    throw new Error(`${label} (${raw}) must be between ${min} and ${max}`)
  }
  return raw
}

/** Clip segment `(x0, y0) -> (x1, y1)` against `[minX, maxX] x [minY, maxY]`; returns false if wholly outside. */
function segmentIntersectsBox(
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  minX: number,
  minY: number,
  maxX: number,
  maxY: number,
): boolean {
  let t0 = 0
  let t1 = 1
  const dx = x1 - x0
  const dy = y1 - y0
  const clipEdge = (p: number, q: number): boolean => {
    if (p === 0) return q >= 0
    const r = q / p
    if (p < 0) {
      if (r > t1) return false
      if (r > t0) t0 = r
    } else {
      if (r < t0) return false
      if (r < t1) t1 = r
    }
    return true
  }
  return (
    clipEdge(-dx, x0 - minX) &&
    clipEdge(dx, maxX - x0) &&
    clipEdge(-dy, y0 - minY) &&
    clipEdge(dy, maxY - y0)
  )
}

function sha256Hex(bytes: Buffer): string {
  return createHash('sha256').update(bytes).digest('hex')
}

function resolveGroupStampGrid(
  groupIdRaw: string,
  tmx: any,
  project?: ProjectContext,
  mapDirAbs?: string,
): number[][] {
  if (!project) {
    throw new Error(`stamp_group: cannot resolve groupId "${groupIdRaw}" without project context`)
  }
  const tc = project.activity('tiles')?.config as { tilesDir?: string } | undefined
  if (!tc?.tilesDir) {
    throw new Error(`stamp_group: project has no tiles activity configured for groupId "${groupIdRaw}"`)
  }
  const groupsDir = path.join(project.resolveData(tc.tilesDir), 'groups')
  const gIdx = path.join(groupsDir, 'groups.json')
  if (!fs.existsSync(gIdx)) {
    throw new Error(`stamp_group: tile groups index not found for groupId "${groupIdRaw}"`)
  }
  const groups = JSON.parse(fs.readFileSync(gIdx, 'utf-8')).groups ?? []
  const hit = groups.find((g: any) => g.id === groupIdRaw || g.name === groupIdRaw)
  if (!hit) {
    throw new Error(`stamp_group: unknown groupId "${groupIdRaw}"`)
  }
  const gw = requireBoundedInt(Number(hit.w ?? 1), `group "${hit.id}".w`, 1, MAX_TILE_MAP_DIM)
  const gh = requireBoundedInt(Number(hit.h ?? 1), `group "${hit.id}".h`, 1, MAX_TILE_MAP_DIM)
  if (!mapDirAbs) {
    throw new Error(`stamp_group: map directory required to resolve atlas GIDs for "${hit.id}"`)
  }

  const tileIdsToGid = new Map<string, number>()
  const tsJson = path.join(mapDirAbs, 'tileset.tiles.json')
  if (fs.existsSync(tsJson)) {
    try {
      const tids: unknown[] = JSON.parse(fs.readFileSync(tsJson, 'utf-8')).tileIds ?? []
      tids.forEach((tid, idx) => {
        if (typeof tid === 'string' && tid) tileIdsToGid.set(tid, idx + 1)
      })
    } catch { /* ignore malformed sidecar */ }
  }

  const tileW = Number(tmx?.tilewidth) || 16
  const tileH = Number(tmx?.tileheight) || tileW
  const pixelDigestToGid = new Map<string, number>()
  const atlasFile = path.join(mapDirAbs, 'tileset.png')
  if (tileW === tileH && tileW >= 1 && tileW <= 256 && fs.existsSync(atlasFile)) {
    try {
      const atlas = PNG.sync.read(fs.readFileSync(atlasFile))
      if (atlas.width >= tileW && atlas.height >= tileW && atlas.width % tileW === 0 && atlas.height % tileW === 0) {
        const cols = atlas.width / tileW
        const rows = atlas.height / tileW
        for (let ay = 0; ay < rows; ay++) {
          for (let ax = 0; ax < cols; ax++) {
            const cell = new PNG({ width: tileW, height: tileW })
            for (let py = 0; py < tileW; py++) {
              atlas.data.copy(
                cell.data,
                py * tileW * 4,
                ((ay * tileW + py) * atlas.width + ax * tileW) * 4,
                ((ay * tileW + py) * atlas.width + (ax + 1) * tileW) * 4,
              )
            }
            const hash = sha256Hex(cell.data)
            if (!pixelDigestToGid.has(hash)) {
              pixelDigestToGid.set(hash, ay * cols + ax + 1)
            }
          }
        }
      }
    } catch { /* ignore unreadable atlas */ }
  }

  const groupPngPath = path.join(groupsDir, `${path.basename(String(hit.id))}.png`)
  const explicitIds: unknown[] | null = Array.isArray(hit.cells) && hit.cells.length === gw * gh
    ? hit.cells
    : Array.isArray(hit.tileIds) && hit.tileIds.length === gw * gh
      ? hit.tileIds
      : null

  if (fs.existsSync(groupPngPath)) {
    if (tileW !== tileH || tileW < 1 || tileW > 256) {
      throw new Error(`Component "${hit.id}" requires square map tiles between 1 and 256 pixels`)
    }
    const image = PNG.sync.read(fs.readFileSync(groupPngPath))
    if (image.width !== gw * tileW || image.height !== gh * tileW) {
      throw new Error(`Component "${hit.id}" (${image.width}x${image.height}) does not match map tile grid (${gw * tileW}x${gh * tileW})`)
    }
    const grid: number[][] = []
    for (let ry = 0; ry < gh; ry++) {
      const row: number[] = []
      for (let rx = 0; rx < gw; rx++) {
        const cell = new PNG({ width: tileW, height: tileW })
        for (let py = 0; py < tileW; py++) {
          image.data.copy(
            cell.data,
            py * tileW * 4,
            ((ry * tileW + py) * image.width + rx * tileW) * 4,
            ((ry * tileW + py) * image.width + (rx + 1) * tileW) * 4,
          )
        }
        const hasOpaqueOrAlpha = cell.data.some((v, idx) => idx % 4 === 3 && v !== 0)
        if (!hasOpaqueOrAlpha) {
          row.push(0)
          continue
        }
        const fullDigest = sha256Hex(cell.data)
        const canonicalTileId = `${hit.id}_${fullDigest.slice(0, 24)}`
        const rawRef = explicitIds ? explicitIds[ry * gw + rx] : undefined
        const gid =
          tileIdsToGid.get(canonicalTileId) ??
          (typeof rawRef === 'string' && rawRef ? tileIdsToGid.get(rawRef) : undefined) ??
          pixelDigestToGid.get(fullDigest)
        if (!gid) {
          throw new Error(
            `Component "${hit.id}" cell (${rx},${ry}) is not prepared in this map's tileset atlas — prepare the component on this map first or pass explicit \`gids\``,
          )
        }
        row.push(gid)
      }
      grid.push(row)
    }
    return grid
  }

  if (explicitIds) {
    const grid: number[][] = []
    for (let ry = 0; ry < gh; ry++) {
      const row: number[] = []
      for (let rx = 0; rx < gw; rx++) {
        const rawRef = explicitIds[ry * gw + rx]
        if (rawRef === null || rawRef === undefined || rawRef === '' || rawRef === 0) {
          row.push(0)
          continue
        }
        const gid = typeof rawRef === 'string' ? tileIdsToGid.get(rawRef) : undefined
        if (!gid) {
          throw new Error(
            `Component "${hit.id}" tile "${String(rawRef)}" is not in this map's tileset atlas — prepare the component on this map first or pass explicit \`gids\``,
          )
        }
        row.push(gid)
      }
      grid.push(row)
    }
    return grid
  }

  throw new Error(
    `Component "${hit.id}" has no resolvable PNG or tile references — prepare the component first or pass explicit \`gids\``,
  )
}

export function applyMapTileOperations(
  tmx: any,
  operations: MapTileOperation[],
  project?: ProjectContext,
  mapDirAbs?: string,
): void {
  const W = Number(tmx?.width)
  const H = Number(tmx?.height)
  if (!Number.isInteger(W) || !Number.isInteger(H) || W <= 0 || H <= 0 || W > MAX_TILE_MAP_DIM || H > MAX_TILE_MAP_DIM) {
    throw new Error(`map.tmx.json has invalid or oversized width/height (${tmx?.width}x${tmx?.height})`)
  }
  if (!Array.isArray(operations) || operations.length > MAX_TILE_OPS) {
    throw new Error(`operations must contain between 1 and ${MAX_TILE_OPS} items`)
  }
  if (!Array.isArray(tmx.layers)) tmx.layers = []

  const ensureLayer = (name: string): number[] => {
    let l = tmx.layers.find((x: any) => x?.name === name)
    if (!l) {
      const nextId = Math.max(1, ...(tmx.layers.map((x: any) => Number(x?.id) || 0))) + 1
      l = {
        id: nextId,
        name,
        type: 'tilelayer',
        width: W,
        height: H,
        opacity: 1,
        visible: true,
        x: 0,
        y: 0,
        data: new Array<number>(W * H).fill(0),
      }
      if (/^collision\d*$/.test(name)) {
        tmx.layers.push(l)
      } else {
        const colIdx = tmx.layers.findIndex((x: any) => /^collision\d*$/.test(String(x?.name)))
        if (colIdx >= 0) tmx.layers.splice(colIdx, 0, l)
        else tmx.layers.push(l)
      }
      tmx.nextlayerid = Math.max(Number(tmx.nextlayerid) || 1, nextId + 1)
    }
    if (!Array.isArray(l.data)) l.data = new Array<number>(W * H).fill(0)
    while (l.data.length < W * H) l.data.push(0)
    return l.data as number[]
  }

  const setCell = (data: number[], cx: number, cy: number, val: number) => {
    if (cx < 0 || cx >= W || cy < 0 || cy >= H) return
    data[cy * W + cx] = Math.max(0, Math.floor(val))
  }

  for (const op of operations) {
    if (!op || typeof op !== 'object') throw new Error('Invalid map tile operation')
    if (op.op === 'fill_rect') {
      const data = ensureLayer(op.layer || 'ground')
      const x0 = requireBoundedInt(op.x, 'fill_rect.x', -MAX_TILE_COORD, MAX_TILE_COORD, 0)
      const y0 = requireBoundedInt(op.y, 'fill_rect.y', -MAX_TILE_COORD, MAX_TILE_COORD, 0)
      const rw = requireBoundedInt(op.w, 'fill_rect.w', 1, MAX_TILE_EXTENT, 1)
      const rh = requireBoundedInt(op.h, 'fill_rect.h', 1, MAX_TILE_EXTENT, 1)
      const gid = requireBoundedInt(op.gid, 'fill_rect.gid', 0, 1_000_000, 0)
      const xStart = Math.max(0, x0)
      const yStart = Math.max(0, y0)
      const xEnd = Math.min(W, x0 + rw)
      const yEnd = Math.min(H, y0 + rh)
      for (let cy = yStart; cy < yEnd; cy++) {
        for (let cx = xStart; cx < xEnd; cx++) {
          setCell(data, cx, cy, gid)
        }
      }
    } else if (op.op === 'draw_path') {
      const pts = Array.isArray(op.points) ? op.points : []
      if (pts.length < 1 || pts.length > MAX_PATH_POINTS) {
        throw new Error(`draw_path requires between 1 and ${MAX_PATH_POINTS} points in \`points\``)
      }
      for (let pi = 0; pi < pts.length; pi++) {
        const pt = pts[pi]
        if (!pt || typeof pt !== 'object') throw new Error(`draw_path.points[${pi}] must be {x, y}`)
        requireBoundedInt(pt.x, `draw_path.points[${pi}].x`, -MAX_TILE_COORD, MAX_TILE_COORD)
        requireBoundedInt(pt.y, `draw_path.points[${pi}].y`, -MAX_TILE_COORD, MAX_TILE_COORD)
      }
      const data = ensureLayer(op.layer || 'ground')
      const colData = op.clearCollision !== false ? ensureLayer('collision') : null
      const brush = requireBoundedInt(op.width, 'draw_path.width', 1, MAX_PATH_BRUSH, 1)
      const gid = requireBoundedInt(op.gid, 'draw_path.gid', 0, 1_000_000, 1)
      const half = Math.floor((brush - 1) / 2)
      const minVisX = -brush
      const minVisY = -brush
      const maxVisX = W + brush
      const maxVisY = H + brush
      const paintBrush = (px: number, py: number) => {
        const bx0 = Math.max(0, px - half)
        const by0 = Math.max(0, py - half)
        const bx1 = Math.min(W, px - half + brush)
        const by1 = Math.min(H, py - half + brush)
        for (let cy = by0; cy < by1; cy++) {
          for (let cx = bx0; cx < bx1; cx++) {
            setCell(data, cx, cy, gid)
            if (colData) setCell(colData, cx, cy, 0)
          }
        }
      }
      if (pts.length === 1) {
        paintBrush(pts[0]!.x, pts[0]!.y)
      } else {
        for (let i = 0; i < pts.length - 1; i++) {
          let x0 = pts[i]!.x
          let y0 = pts[i]!.y
          const x1 = pts[i + 1]!.x
          const y1 = pts[i + 1]!.y
          if (!segmentIntersectsBox(x0, y0, x1, y1, minVisX, minVisY, maxVisX, maxVisY)) {
            continue
          }
          const dx = Math.abs(x1 - x0)
          const sx = x0 < x1 ? 1 : -1
          const dy = -Math.abs(y1 - y0)
          const sy = y0 < y1 ? 1 : -1
          let err = dx + dy
          for (;;) {
            paintBrush(x0, y0)
            if (x0 === x1 && y0 === y1) break
            const e2 = 2 * err
            if (e2 >= dy) { err += dy; x0 += sx }
            if (e2 <= dx) { err += dx; y0 += sy }
          }
        }
      }
    } else if (op.op === 'paint_collision_rect') {
      const lvl = requireBoundedInt(op.level, 'paint_collision_rect.level', 0, MAX_COLLISION_LEVEL, 0)
      const layerName = lvl === 0 ? 'collision' : `collision${lvl}`
      const colData = ensureLayer(layerName)
      const x0 = requireBoundedInt(op.x, 'paint_collision_rect.x', -MAX_TILE_COORD, MAX_TILE_COORD, 0)
      const y0 = requireBoundedInt(op.y, 'paint_collision_rect.y', -MAX_TILE_COORD, MAX_TILE_COORD, 0)
      const rw = requireBoundedInt(op.w, 'paint_collision_rect.w', 1, MAX_TILE_EXTENT, 1)
      const rh = requireBoundedInt(op.h, 'paint_collision_rect.h', 1, MAX_TILE_EXTENT, 1)
      const val = op.solid !== false ? 1 : 0
      const xStart = Math.max(0, x0)
      const yStart = Math.max(0, y0)
      const xEnd = Math.min(W, x0 + rw)
      const yEnd = Math.min(H, y0 + rh)
      for (let cy = yStart; cy < yEnd; cy++) {
        for (let cx = xStart; cx < xEnd; cx++) {
          setCell(colData, cx, cy, val)
        }
      }
    } else if (op.op === 'stamp_group') {
      const data = ensureLayer(op.layer || 'ground')
      const x0 = requireBoundedInt(op.x, 'stamp_group.x', -MAX_TILE_COORD, MAX_TILE_COORD, 0)
      const y0 = requireBoundedInt(op.y, 'stamp_group.y', -MAX_TILE_COORD, MAX_TILE_COORD, 0)
      const fromComponent = !Array.isArray(op.gids) && Boolean(op.groupId)
      const grid: number[][] | null = Array.isArray(op.gids)
        ? op.gids
        : op.groupId
          ? resolveGroupStampGrid(op.groupId, tmx, project, mapDirAbs)
          : null
      if (!grid || !grid.length || grid.length > MAX_TILE_MAP_DIM) {
        throw new Error('stamp_group requires `gids` (1..512 rows) or a known `groupId` in the tile library')
      }
      const markSolid = op.solid ?? fromComponent
      const colData = markSolid ? ensureLayer('collision') : null
      const ryStart = Math.max(0, -y0)
      const ryEnd = Math.min(grid.length, H - y0)
      for (let ry = ryStart; ry < ryEnd; ry++) {
        const row = grid[ry] ?? []
        if (row.length > MAX_TILE_MAP_DIM) {
          throw new Error(`stamp_group.gids[${ry}] exceeds maximum width (${MAX_TILE_MAP_DIM})`)
        }
        const rxStart = Math.max(0, -x0)
        const rxEnd = Math.min(row.length, W - x0)
        for (let rx = rxStart; rx < rxEnd; rx++) {
          const g = requireBoundedInt(row[rx] ?? 0, `stamp_group.gids[${ry}][${rx}]`, 0, 1_000_000)
          if (fromComponent) {
            if (g > 0) setCell(data, x0 + rx, y0 + ry, g)
          } else {
            setCell(data, x0 + rx, y0 + ry, g)
          }
          if (colData && g > 0) setCell(colData, x0 + rx, y0 + ry, 1)
        }
      }
    } else {
      throw new Error(`Unknown map tile operation "${(op as any).op}"`)
    }
  }
}

export function proposeToolImpls(ctx: ActionContext, cs: ChangeSet) {
  const p = ctx.project
  // `after` rides along so the client review tray can apply the proposal (the
  // server-side ChangeSet is per-run and gone once the stream ends).
  const emit = (pr: Proposal) =>
    ctx.emit('proposal', { id: pr.id, target: pr.target, title: pr.title, rationale: pr.rationale, diff: pr.diff, before: pr.before, after: pr.after, op: pr.op })

  return {
    propose_story_edit: async ({ kind, id, content, rationale }: { kind: string; id: string; content: unknown; rationale?: string }) => {
      const norm = normalizeJson(content)
      if (norm.error) return 'ERROR: ' + norm.error
      const storyKind = storyKindDir(kind)
      const cur = p.readStoryRecord(storyKind, id)
      const before = cur ? JSON.stringify(cur, null, 2) : null
      const pr = cs.add({ target: { kind: 'story', storyKind, id, path: `${storyKind}/${id}` }, title: `${before ? 'Edit' : 'Create'} ${storyKind} "${id}"`, rationale, before, after: norm.text })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_data_edit: async ({ table, id, content, rationale }: { table: string; id: string; content: unknown; rationale?: string }) => {
      const norm = normalizeJson(content)
      if (norm.error) return 'ERROR: ' + norm.error
      const cur = p.readRecord(table, id)
      const before = cur ? JSON.stringify(cur, null, 2) : null
      const pr = cs.add({ target: { kind: 'data', table, id, path: `${table}/${id}` }, title: `${before ? 'Edit' : 'Create'} ${table} "${id}"`, rationale, before, after: norm.text })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_scene_write: async ({ scene, content, rationale }: { scene: string; content: string; rationale?: string }) => {
      if (typeof content !== 'string' || !content.trim()) return 'ERROR: content must be a non-empty string'
      // resolveSceneRel (not sceneTargetRel): tolerate the stem, the list_scenes
      // `path`, "<stem>/script", "<stem>.scene", etc. — resolve an existing scene
      // to its real file so revising it is an Edit, not a stray Create.
      const targetRel = p.resolveSceneRel(scene)
      const before = p.readDataFileOrNull(targetRel)
      const pr = cs.add({ target: { kind: 'scene', scene, path: targetRel }, title: `${before ? 'Edit' : 'Create'} scene "${scene}"`, rationale, before, after: content })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_gui_write: async ({ name, content, rationale }: { name: string; content: string; rationale?: string }) => {
      if (typeof content !== 'string' || !content.trim()) return 'ERROR: content must be a non-empty string'
      let before: string | null = null
      try { before = p.readGui(name) } catch { /* new file */ }
      const pr = cs.add({ target: { kind: 'gui', name, path: name }, title: `${before ? 'Edit' : 'Create'} gui "${name}"`, rationale, before, after: content })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_map_edit: async ({ map, content, rationale }: { map: string; content: unknown; rationale?: string }) => {
      if (!map || typeof map !== 'string') return 'ERROR: map (the map directory name) is required'
      const norm = normalizeJson(content)
      if (norm.error) return 'ERROR: ' + norm.error
      let before: string | null = null
      try { before = p.readMapObjectsOrNull(map) } catch (e) { return 'ERROR: ' + (e as Error).message }
      const pr = cs.add({ target: { kind: 'map', map, path: `maps/${map}/objects.json` }, title: `${before ? 'Edit' : 'Create'} objects.json for map "${map}"`, rationale, before, after: norm.text })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_rules_write: async ({ content, rationale }: { content: string; rationale?: string }) => {
      if (typeof content !== 'string' || !content.trim()) return 'ERROR: content must be a non-empty rules.ron string'
      const diags = validateRulesRonText(content)
      if (diags.length > 0) {
        return 'ERROR: rules.ron validation failed:\n' + diags.map(d => `- ${d}`).join('\n')
      }
      const rel = p.rulesRelPath()
      const before = p.readRulesOrNull()
      const pr = cs.add({
        target: { kind: 'rules', path: rel },
        title: `${before ? 'Edit' : 'Create'} battle rules (${rel})`,
        rationale,
        before,
        after: content,
      })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_map_tiles_edit: async ({ map, operations, rationale }: { map: string; operations: MapTileOperation[]; rationale?: string }) => {
      if (!map || typeof map !== 'string') return 'ERROR: map (the map directory name) is required'
      if (!Array.isArray(operations) || operations.length === 0) return 'ERROR: operations must be a non-empty array'
      let tmxAbs: string
      try { tmxAbs = p.mapTmxPath(map) } catch (e) { return 'ERROR: ' + (e as Error).message }
      if (!fs.existsSync(tmxAbs) || !fs.statSync(tmxAbs).isFile()) {
        return `ERROR: map "${map}" has no tilemap (map.tmx.json) — create one first with propose_map_create or trace_backdrop_to_map`
      }
      const before = fs.readFileSync(tmxAbs, 'utf-8')
      let tmx: any
      try { tmx = JSON.parse(before) } catch (e) { return 'ERROR: invalid map.tmx.json: ' + (e as Error).message }
      try {
        applyMapTileOperations(tmx, operations, p, path.dirname(tmxAbs))
      } catch (e) {
        return 'ERROR: ' + (e as Error).message
      }
      const after = JSON.stringify(tmx, null, 2)
      const mapsDir = ((p.activity('map')?.config ?? {}) as { mapsDir?: string }).mapsDir ?? 'maps'
      const pr = cs.add({
        target: { kind: 'map-tiles', map, path: `${mapsDir}/${map}/map.tmx.json` },
        title: `Edit tilemap of map "${map}" (${operations.length} op${operations.length === 1 ? '' : 's'})`,
        rationale,
        before,
        after,
      })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_audio_write: async ({ file, content, rationale }: { file: string; content: unknown; rationale?: string }) => {
      if (!file || typeof file !== 'string') return 'ERROR: file (e.g. "music/Town.json" or "sfx/Hit.json") is required'
      const norm = normalizeJson(content)
      if (norm.error) return 'ERROR: ' + norm.error
      const parsed = JSON.parse(norm.text)
      const trackErr = validateTrackDefJson(parsed)
      if (trackErr) {
        return 'ERROR: ' + trackErr
      }
      let relFile = file.trim().replace(/\\/g, '/').replace(/^\/+/, '')
      if (!relFile.endsWith('.json')) relFile += '.json'
      if (!relFile.includes('/')) relFile = `${parsed.kind === 'sfx' ? 'sfx' : 'music'}/${relFile}`
      let abs: string
      try { abs = p.audioTrackPath(relFile, parsed.kind) } catch (e) { return 'ERROR: ' + (e as Error).message }
      const before = fs.existsSync(abs) && fs.statSync(abs).isFile() ? fs.readFileSync(abs, 'utf-8') : null
      const relPath = path.relative(p.root, abs).replace(/\\/g, '/')
      const pr = cs.add({
        target: { kind: 'audio', file: relFile, path: relPath },
        title: `${before ? 'Edit' : 'Create'} audio track "${parsed.id}"`,
        rationale,
        before,
        after: norm.text,
      })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    // ── Project-level proposals (project creation / config / new maps) ──
    draft_project_scaffold: async ({ name, dir, templateId, summary }: { name: string; dir?: string; templateId: string; summary?: string }) => {
      if (!name || !String(name).trim()) return 'ERROR: name is required'
      const tpl = PROJECT_TEMPLATES.find(t => t.id === templateId)
      if (!tpl) return `ERROR: unknown templateId "${templateId}" — use one of: ${PROJECT_TEMPLATES.map(t => t.id).join(', ')}`
      const dirName = dir && String(dir).trim() ? String(dir).trim() : slugify(String(name).trim())
      if (!path.isAbsolute(dirName) && !/^[a-z0-9][a-z0-9-]*$/.test(dirName)) {
        return `ERROR: invalid dir "${dirName}" — use a lowercase slug (letters, digits, dashes) or an absolute path`
      }
      // No disk writes here: the structured payload rides in `after`; applying
      // the proposal runs the real scaffold. `activities` is review-tray metadata.
      const payload = {
        name: String(name).trim(), dir: dirName, templateId,
        dataRoot: './data', gfxRoot: './gfx',
        activities: activitiesFor(tpl).map(a => ({ id: a.id, label: a.label })),
      }
      const after = JSON.stringify(payload, null, 2)
      const pr = cs.add({ target: { kind: 'project-scaffold', dir: dirName, name: payload.name, path: dirName }, title: `Create project "${payload.name}"`, rationale: summary, before: null, after })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_project_config: async ({ config, rationale }: { config: unknown; rationale?: string }) => {
      if (!p) return 'ERROR: no project is open'
      const norm = normalizeJson(config)
      if (norm.error) return 'ERROR: ' + norm.error
      const parsed = JSON.parse(norm.text)
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed) || !Array.isArray(parsed.activities)) {
        return 'ERROR: config must be a JSON object with an `activities` array (the COMPLETE new .dotzuki-editor.json)'
      }
      const file = p.configFile()
      const before = fs.existsSync(file) ? fs.readFileSync(file, 'utf-8') : null
      const after = JSON.stringify(parsed, null, 2)
      const pr = cs.add({ target: { kind: 'project-config', path: '.dotzuki-editor.json' }, title: `${before ? 'Edit' : 'Create'} project config (.dotzuki-editor.json)`, rationale, before, after })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_map_create: async ({ name, width, height, rationale }: { name: string; width?: number; height?: number; rationale?: string }) => {
      if (!p) return 'ERROR: no project is open'
      if (!name || !/^[A-Za-z0-9_-]+$/.test(String(name))) return 'ERROR: a valid map name (A–Z, 0–9, _-) is required'
      const mapsDir = ((p.activity('map')?.config ?? {}) as { mapsDir?: string }).mapsDir ?? 'maps'
      if (
        p.readDataFileOrNull(path.join(mapsDir, name, 'map.json')) !== null ||
        p.readDataFileOrNull(path.join(mapsDir, name, 'objects.json')) !== null ||
        p.readDataFileOrNull(path.join(mapsDir, name, 'map.tmx.json')) !== null
      ) {
        return `ERROR: map "${name}" already exists — use propose_map_edit to change its objects.json`
      }
      const clamp = (v: unknown) => Math.max(1, Math.min(512, Math.floor(Number(v) || 0)))
      const payload: Record<string, unknown> = { name }
      // Optional tilemap dimensions: when present, applying also creates a blank
      // map.tmx.json (ground + collision layers) so the map is immediately editable.
      if (Number(width) > 0 || Number(height) > 0) {
        payload.width = clamp(Number(width) || 20)
        payload.height = clamp(Number(height) || 18)
      }
      const after = JSON.stringify(payload, null, 2)
      const pr = cs.add({ target: { kind: 'map-create', map: name, path: `${mapsDir}/${name}/` }, title: `Create map "${name}"`, rationale, before: null, after })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
    propose_tilemap_delete: async ({ map, rationale }: { map: string; rationale?: string }) => {
      if (!p) return 'ERROR: no project is open'
      if (!map || !/^[A-Za-z0-9_-]+$/.test(String(map))) return 'ERROR: a valid map name (A–Z, 0–9, _-) is required'
      const mapsDir = ((p.activity('map')?.config ?? {}) as { mapsDir?: string }).mapsDir ?? 'maps'
      const tmxRel = path.join(mapsDir, String(map), 'map.tmx.json')
      const before = p.readDataFileOrNull(tmxRel)
      if (before === null) return `ERROR: map "${map}" has no tilemap (map.tmx.json) — nothing to delete`
      // op:'delete' — applying removes the whole tilemap artifact set (the tmx +
      // per-map tileset files); the diff renders `before` fully struck out so the
      // author can see exactly what is being discarded.
      const pr = cs.add({
        target: { kind: 'map-tilemap', map: String(map), path: `${mapsDir}/${map}/map.tmx.json` },
        title: `Delete tilemap of map "${map}"`, rationale, before, after: '', op: 'delete',
      })
      emit(pr); return { ok: true, proposalId: pr.id }
    },
  }
}

// ── ACT — map/reference-image skills (execute immediately, NOT proposals) ────
// These create or overwrite REGENERABLE art assets (source.png, a traced
// tilemap derived from it), the same as the editor's ✨ Backdrop / 🗺 Trace
// buttons — there is no text diff to review. Image calls need a configured
// image provider whose key is present in the browser (sent as ctx.imageProviders);
// list_image_providers lets the agent check availability first.

export function actToolImpls(ctx: ActionContext) {
  const p = ctx.project
  /** First credentialed image provider sent by the client, or throw. */
  const genImage = () => {
    const list = ctx.imageProviders ?? []
    if (!list.length) throw new Error('No image provider available: configure one in Settings → Image providers and save its key in the browser first.')
    return makeGenImage(list[0].profile, list[0].apiKey)
  }
  // Like the READ tools, failures surface as 'ERROR: …' strings, never throws.
  const act = (fn: (...args: any[]) => Promise<unknown>) => async (...args: any[]) => {
    try { return await fn(...args) } catch (e) { return 'ERROR: ' + (e as Error).message }
  }
  return {
    list_image_providers: async () => {
      const configured = listImageProviders()
      if (!configured.length) return '(none configured — Settings → Image providers)'
      const have = new Set((ctx.imageProviders ?? []).map(x => x.profile.id))
      return j(configured.map(x => ({ id: x.id, kind: x.kind, model: x.model, credentialAvailable: have.has(x.id) })))
    },
    generate_map_backdrop: act(async ({ map, prompt }: { map: string; prompt: string }) => {
      const r = await generateMapBackdrop(p, map, prompt, genImage())
      ctx.emit('backdrop', { map, rel: r.rel, kind: 'generated' })
      return `OK: wrote map reference image ${r.rel} (${r.width}x${r.height})`
    }),
    edit_map_backdrop: act(async ({ map, prompt }: { map: string; prompt: string }) => {
      const r = await editMapBackdrop(p, map, prompt, genImage())
      ctx.emit('backdrop', { map, rel: r.rel, kind: 'edited' })
      return `OK: edited map reference image ${r.rel} (${r.width}x${r.height})`
    }),
    trace_backdrop_to_map: act(async ({ map, quantize, colors, pixelize, overwrite }: { map: string; quantize?: boolean; colors?: number; pixelize?: boolean; overwrite?: boolean }) => {
      const r = traceBackdropToMap(p, map, { quantize, colors, pixelize, overwrite })
      ctx.emit('backdrop', { map, kind: 'traced', width: r.width, height: r.height, tiles: r.tiles })
      return `OK: traced ${r.map} into a ${r.width}x${r.height} tilemap (tile size ${r.tileSize}, ${r.tiles} unique tiles in the library)`
    }),
    generate_title_backdrop: act(async ({ prompt }: { prompt: string }) => {
      const r = await generateTitleBackdrop(p, prompt, genImage())
      ctx.emit('backdrop', { map: null, rel: r.rel, kind: 'title' })
      return `OK: wrote title background ${r.rel} (${r.width}x${r.height})`
    }),
    generate_walk_sprite: act(async ({ targetId, description, styleKey }: { targetId: string; description: string; styleKey?: string }) => {
      const safeId = String(targetId ?? '').trim()
      if (!/^[A-Za-z0-9_-]+$/.test(safeId)) {
        throw new Error('targetId must contain only letters, digits, _ or - (e.g. "player" or an NPC id)')
      }
      if (!description || !String(description).trim()) {
        throw new Error('description is required')
      }
      const list = ctx.imageProviders ?? []
      if (!list.length) {
        throw new Error('No image provider available: configure one in Settings → Image providers and save its key in the browser first.')
      }
      const { profile, apiKey } = list[0]!
      const anim = await generateAnimatedSprite(
        {
          profile,
          apiKey,
          character: safeId,
          description: String(description).trim(),
          styleKey: styleKey || 'pixel',
          cellSize: 64,
          states: [
            { name: 'walk-s', frames: 3, fps: 8, loop: true, action: 'walking cycle', facing: 's' },
            { name: 'walk-n', frames: 3, fps: 8, loop: true, action: 'walking cycle', facing: 'n' },
            { name: 'walk-w', frames: 3, fps: 8, loop: true, action: 'walking cycle', facing: 'w' },
            { name: 'walk-e', frames: 3, fps: 8, loop: true, action: 'walking cycle', facing: 'e', mirrorOf: 'walk-w' },
          ],
        },
        genImage(),
      )
      const walkSheet = convertToRunnerWalkSheet(anim.sheet, anim.manifest)
      const applied = applyRunnerWalkSheetToProject(
        p.root,
        p.config() as any,
        safeId,
        walkSheet,
      )
      ctx.emit('backdrop', { rel: applied.spritePath, kind: 'walk-sprite', targetId: safeId })
      return {
        ok: true,
        targetId: safeId,
        spritePath: applied.spritePath,
        updatedPaths: applied.updatedPaths,
        width: applied.width,
        height: applied.height,
      }
    }),
  }
}

export async function buildActTools(ctx: ActionContext): Promise<Record<string, any>> {
  const { tool } = await import('ai')
  const { z } = await import('zod')
  const impl = actToolImpls(ctx)
  const mapName = z.string().describe('Map directory name (see list_maps)')
  return {
    list_image_providers: tool({
      description: 'List the configured IMAGE-generation providers (id, kind, model) and whether the browser has a saved key for each. Call this BEFORE any generate_*/edit_* image tool to check availability.',
      inputSchema: z.object({}),
      execute: impl.list_image_providers,
    }),
    generate_map_backdrop: tool({
      description: 'Generate an AI art-reference image (source.png) for a map from a text prompt, using the configured image provider. EXECUTES IMMEDIATELY (overwrites source.png) — it is a regenerable art asset, not a reviewable proposal. Describe the scene in detail (terrain, colors, landmarks).',
      inputSchema: z.object({ map: mapName, prompt: z.string() }),
      execute: impl.generate_map_backdrop,
    }),
    edit_map_backdrop: tool({
      description: 'AI-edit a map\'s existing reference image source.png (multimodal; keep the same size/pixel style). EXECUTES IMMEDIATELY (overwrites source.png). Requires the map to already have a source.png — generate one first if not.',
      inputSchema: z.object({ map: mapName, prompt: z.string() }),
      execute: impl.edit_map_backdrop,
    }),
    trace_backdrop_to_map: tool({
      description: 'Turn a map\'s reference image source.png straight into a REAL editable tilemap: slice into the map\'s tile-size grid, dedupe identical cells into the tile library, assemble tileset.png, and fill the ground layer. EXECUTES IMMEDIATELY. Needs a tiles activity. Pass `overwrite: true` to replace an existing map.tmx.json. Optional quantize (flatten colors, default 16) / pixelize reduce unique-tile explosion.',
      inputSchema: z.object({
        map: mapName,
        quantize: z.boolean().optional(),
        colors: z.number().min(2).max(64).optional(),
        pixelize: z.boolean().optional(),
        overwrite: z.boolean().optional(),
      }),
      execute: impl.trace_backdrop_to_map,
    }),
    generate_title_backdrop: tool({
      description: 'Generate a widescreen title-screen background image (title activity\'s bgImage). EXECUTES IMMEDIATELY (overwrites).',
      inputSchema: z.object({ prompt: z.string() }),
      execute: impl.generate_title_backdrop,
    }),
    generate_walk_sprite: tool({
      description: 'Generate a 4-direction (down/up/left/right) × 3-frame 24×32 overworld walk sprite sheet via the PerfectPixel AI sprite pipeline and save it directly to `<gfxRoot>/overworld/<targetId>/sheet.png` (use `targetId: "player"` for the hero, or an NPC id matching `objects.json`). EXECUTES IMMEDIATELY. Requires a configured image provider.',
      inputSchema: z.object({
        targetId: z.string().describe('Target character id ("player" for hero, or NPC id)'),
        description: z.string().describe('Visual appearance brief (outfit, colors, silhouette)'),
        styleKey: z.string().optional(),
      }),
      execute: impl.generate_walk_sprite,
    }),
  }
}

// ── PLAN (UI-only: publishes the agent's working checklist, mutates nothing) ──

export async function buildPlanTools(ctx: ActionContext): Promise<Record<string, any>> {
  const { tool } = await import('ai')
  const { z } = await import('zod')
  return {
    update_plan: tool({
      description: 'Publish or update your working plan for a MULTI-STEP task so the user can watch progress. Call it once when you begin a task with several steps, and AGAIN each time a step starts or finishes. Keep 2–6 concise steps; mark exactly the one in progress as "active", finished ones "done". Mutates nothing.',
      inputSchema: z.object({
        steps: z.array(z.object({
          title: z.string(),
          status: z.enum(['pending', 'active', 'done']).optional(),
        })).min(1).max(12),
      }),
      execute: async ({ steps }: { steps: Array<{ title: string; status?: string }> }) => {
        const norm = steps.map(s => ({ title: String(s.title), status: s.status ?? 'pending' }))
        ctx.emit('plan', { steps: norm })
        return { ok: true, steps: norm.length }
      },
    }),
  }
}

// ── MEMORY (auto-executing, like the READ tools) ──────────────────────────────
// The assistant's own memory is NOT project content, so it never goes through
// the proposal tray: remember_fact writes immediately. Registered in BOTH tool
// sets (in-project and creation mode).

export function memoryToolImpl(ctx: ActionContext, homeDir?: string) {
  return {
    remember_fact: async ({ fact, scope }: { fact: string; scope?: 'project' | 'global' }) => {
      try {
        const r = appendMemory(ctx.project ?? null, scope ?? 'project', fact, homeDir)
        return `OK: saved to ${r.scope} memory (${r.file})`
      } catch (e) { return 'ERROR: ' + (e as Error).message }
    },
  }
}

export async function buildMemoryTools(ctx: ActionContext): Promise<Record<string, any>> {
  const { tool } = await import('ai')
  const { z } = await import('zod')
  const impl = memoryToolImpl(ctx)
  return {
    remember_fact: tool({
      description: 'Save one durable fact to your assistant memory (read back into your system prompt on later turns). Call this when the user reveals a lasting preference — genre/setting tastes, naming style, workflow habits — or explicitly asks you to remember something. `scope`: "project" (default; this game only) or "global" (all projects; forced when no project is open). Executes immediately — this is your own memory, NOT a project edit, so it is never staged for review.',
      inputSchema: z.object({ fact: z.string().max(500), scope: z.enum(['project', 'global']).optional() }),
      execute: impl.remember_fact,
    }),
  }
}

// ── SKILLS (auto-executing, like the READ tools) ──────────────────────────────
// Skills (project skills/ + .agents/skills/, user ~/.agents/skills/) load on
// demand: the system prompt lists name/description only; load_skill pulls the
// full instructions into context. Reading instructions mutates nothing, so no
// proposal staging. Skills are project content — registered only in-project.

export function skillToolImpls(ctx: ActionContext, skillOpts: SkillDiscoveryOptions = {}) {
  return {
    load_skill: async ({ name }: { name: string }) => {
      if (!ctx.project) return 'ERROR: no project is open'
      try {
        const r = loadSkill(ctx.project, name, skillOpts)
        if (!r) return `ERROR: skill "${name}" not found — call it with one of the names listed in the system prompt's Skills section`
        // read_file is sandboxed to the project root; a user-global skill's
        // bundled files live outside it and are not reachable by any tool.
        if (path.isAbsolute(r.skillDirectory)) {
          return { ...r, note: 'This is a user-global skill outside the project root — read_file CANNOT reach its bundled files; follow the instructions above only.' }
        }
        return r
      } catch (e) { return 'ERROR: ' + (e as Error).message }
    },
  }
}

export async function buildSkillTools(ctx: ActionContext, skillOpts: SkillDiscoveryOptions = {}): Promise<Record<string, any>> {
  const { tool } = await import('ai')
  const { z } = await import('zod')
  const impl = skillToolImpls(ctx, skillOpts)
  return {
    load_skill: tool({
      description: 'Load a skill to get its full specialized instructions (from the project skills/ or .agents/skills/ dir, or the user-global ~/.agents/skills/). Call this when the user\'s request matches a skill listed in the system prompt\'s Skills section. The result includes `skillDirectory` — for project-local skills, read bundled sibling files (scripts/, references/, templates/…) with read_file using paths relative to it.',
      inputSchema: z.object({ name: z.string().describe('The skill name, exactly as listed in the Skills section') }),
      execute: impl.load_skill,
    }),
  }
}

// ── EXEC (opt-in, Settings → AI assistant behavior → allowCodeExecution) ─────
// run_command executes ARBITRARY shell commands with cwd = the project root.
// This deliberately punches through the read/propose trust model (the command
// can write files directly), which is why it is registered only when the
// author explicitly enables it, and why the default is OFF.

/** Bounds for run_command: default/max timeout and combined output cap. */
const EXEC_DEFAULT_TIMEOUT_MS = 30_000
const EXEC_MAX_TIMEOUT_MS = 120_000

export function execToolImpls(ctx: ActionContext) {
  return {
    run_command: async ({ command, timeoutMs }: { command: string; timeoutMs?: number }) => {
      if (!ctx.project) return 'ERROR: no project is open'
      if (!command || !String(command).trim()) return 'ERROR: command must be a non-empty string'
      const timeout = Math.max(1000, Math.min(EXEC_MAX_TIMEOUT_MS, Math.floor(Number(timeoutMs) || EXEC_DEFAULT_TIMEOUT_MS)))
      try {
        const { exec } = await import('child_process')
        const run = new Promise<{ code: number; stdout: string; stderr: string }>((resolve) => {
          exec(String(command), { cwd: ctx.project!.root, timeout, maxBuffer: 4 * 1024 * 1024 }, (err, stdout, stderr) => {
            // exec's err is non-null on a non-zero exit AND on timeout/signal —
            // the numeric exit code (or lack of one) is what the model needs.
            const code = err ? (typeof (err as any).code === 'number' ? (err as any).code : -1) : 0
            resolve({ code, stdout: String(stdout), stderr: String(stderr) })
          })
        })
        const r = await run
        return {
          exitCode: r.code,
          stdout: r.stdout.slice(-CAP),
          stderr: r.stderr.slice(-CAP),
          ...(r.code === -1 ? { note: 'process did not exit normally (timeout or signal)' } : {}),
        }
      } catch (e) { return 'ERROR: ' + (e as Error).message }
    },
  }
}

export async function buildExecTools(ctx: ActionContext): Promise<Record<string, any>> {
  const { tool } = await import('ai')
  const { z } = await import('zod')
  const impl = execToolImpls(ctx)
  return {
    run_command: tool({
      description: 'Execute a shell command with cwd = the project root (default 30s timeout, max 120s; stdout/stderr truncated). Enabled by the author in Settings → AI assistant behavior. Use it for builds, compile checks, and skill-bundled scripts — for editing project content prefer the propose_* tools so the author can review the change.',
      inputSchema: z.object({
        command: z.string().describe('The shell command to run (bash), executed in the project root'),
        timeoutMs: z.number().optional(),
      }),
      execute: impl.run_command,
    }),
  }
}

// ── SDK tool() wrappers (for the chat agent) ──────────────────────────────────

export async function buildReadTools(ctx: ActionContext): Promise<Record<string, any>> {
  const { tool } = await import('ai')
  const { z } = await import('zod')
  const impl = readToolImpls(ctx)
  const tools: Record<string, any> = {
    list_characters: tool({ description: 'List all characters (id + name).', inputSchema: z.object({}), execute: impl.list_characters }),
    read_character: tool({ description: 'Read a full character record by id.', inputSchema: z.object({ id: z.string() }), execute: impl.read_character }),
    list_quests: tool({ description: 'List all quests (id + name).', inputSchema: z.object({}), execute: impl.list_quests }),
    read_quest: tool({ description: 'Read a full quest record by id.', inputSchema: z.object({ id: z.string() }), execute: impl.read_quest }),
    list_scenes: tool({ description: 'List `.scene` files: { stem, names, path }.', inputSchema: z.object({}), execute: impl.list_scenes }),
    read_scene: tool({ description: 'Read a scene file by its scenesDir-relative path.', inputSchema: z.object({ path: z.string() }), execute: impl.read_scene }),
    scan_flags: tool({ description: 'List the EVENT_ flags known in this game.', inputSchema: z.object({}), execute: impl.scan_flags }),
    list_tables: tool({ description: 'List data table ids.', inputSchema: z.object({}), execute: impl.list_tables }),
    list_records: tool({ description: 'List all records in a data table.', inputSchema: z.object({ table: z.string() }), execute: impl.list_records }),
    read_record: tool({ description: 'Read a single data record by table + id.', inputSchema: z.object({ table: z.string(), id: z.string() }), execute: impl.read_record }),
    list_gui: tool({ description: 'List `.gui`, `.theme`, and `.style` layout files.', inputSchema: z.object({}), execute: impl.list_gui }),
    read_gui: tool({ description: 'Read a `.gui` / `.theme` / `.style` file by name.', inputSchema: z.object({ name: z.string() }), execute: impl.read_gui }),
    list_maps: tool({ description: 'List map directory names.', inputSchema: z.object({}), execute: impl.list_maps }),
    inspect_map: tool({ description: 'Inspect a map\'s dimensions, layers, ASCII walkability/entity grid (\'.\'=walkable, \'#\'=collision, \'N\'=NPC, \'W\'=Warp, \'S\'=Sign, \'E\'=EncounterZone), objects.json, and available building groups.', inputSchema: z.object({ map: z.string() }), execute: impl.inspect_map }),
    read_rules: tool({ description: 'Read and validate the project\'s declarative battle rules (`rules.ron`), including parsed stats, types, resources, type_chart multipliers, and effects.', inputSchema: z.object({}), execute: impl.read_rules }),
    list_audio: tool({ description: 'List chiptune audio tracks (`music/*.json` and `sfx/*.json`).', inputSchema: z.object({}), execute: impl.list_audio }),
    read_audio: tool({ description: 'Read a chiptune audio track JSON file by relative path (e.g. "music/Town.json") or track id.', inputSchema: z.object({ file: z.string() }), execute: impl.read_audio }),
    read_file: tool({ description: 'Read a UTF-8 project file (path relative to project root).', inputSchema: z.object({ path: z.string() }), execute: impl.read_file }),
    validate_scene: tool({ description: 'Lint a draft `.scene` buffer: dangling/orphan EVENT_ flags and hallucinated game.* calls. A quick pre-check; for the full gate use check_scene.', inputSchema: z.object({ content: z.string() }), execute: impl.validate_scene }),
    check_scene: tool({ description: 'Compile-check a DRAFT `.scene` buffer WITHOUT saving it: runs the project scene compiler when configured (real errors), else the deterministic lint. The response starts with `[compile] PASS/FAIL` or `[lint] PASS/FAIL`. Run this on your draft and FIX every FAIL/error, iterating until it PASSES, BEFORE calling propose_scene_write. `scene` = the target stem (used only for messages).', inputSchema: z.object({ scene: z.string().optional(), content: z.string() }), execute: impl.check_scene }),
    compile_gui: tool({ description: 'Structural pre-check of a draft `.gui` buffer: unbalanced { } [ ] ( ) and missing top-level block. Run this on your draft BEFORE propose_gui_write to catch truncated/broken output.', inputSchema: z.object({ content: z.string() }), execute: impl.compile_gui }),
    check_project_integrity: tool({
      description: 'Run deep `dotzuki check` across the entire project: compiles all `.scene`/`.gui` DSL files, validates `rules.ron`, checks data-table schemas & foreign keys, verifies map warps/collision/sprites/encounter zones, and scans `.scene` AST calls for broken references.',
      inputSchema: z.object({ strict: z.boolean().optional() }),
      execute: impl.check_project_integrity,
    }),
    simulate_battle_balance: tool({
      description: 'Run the Monte Carlo battle balance simulator (`dotzuki simulate battle`) against an encounter or enemy id (default 200 runs). Returns win/wipe/timeout rates, turn distribution (min/avg/p95), remaining HP%, skill usage counts, and automated balance warnings.',
      inputSchema: z.object({
        encounter: z.string().describe('Encounter id or enemy record id'),
        runs: z.number().min(1).max(2000).optional(),
        maxTurns: z.number().min(1).max(500).optional(),
        seed: z.union([z.string(), z.number()]).optional().describe('Optional 64-bit PRNG seed (decimal string or safe integer)'),
        level: z.number().min(1).max(100).optional(),
        party: z.array(z.string()).optional(),
        skills: z.array(z.string()).optional(),
      }),
      execute: impl.simulate_battle_balance,
    }),
    run_headless_playtest: tool({
      description: 'Run a deterministic scripted headless playtest (`dotzuki simulate playtest`), render the final screen preview into the assistant panel, and return the save snapshot (map, player x/y/facing, flags, vars, party HP/MP, bag, money) plus pixel stats (`non_black_pixel_ratio` to detect blank screens). `steps` syntax: comma-separated `frames:60,press:A,hold:Right:16,auto_advance:120`.',
      inputSchema: z.object({
        steps: z.string().optional(),
        frames: z.number().min(1).max(3600).optional(),
        map: z.string().optional(),
        pos: z.string().optional().describe('Optional "x,y" override'),
        flags: z.record(z.string(), z.boolean()).optional(),
        vars: z.record(z.string(), z.union([z.string(), z.number()])).optional(),
        seed: z.union([z.string(), z.number()]).optional().describe('Optional 64-bit PRNG seed (decimal string or safe integer)'),
      }),
      execute: impl.run_headless_playtest,
    }),
  }
  // Story tools only exist when the project declares a story activity —
  // otherwise their impls throw "No story activity / storiesDir configured",
  // and the model may reach for them when a DATA table is what it wants.
  if (!ctx.project?.storyConfig()?.storiesDir) {
    delete tools.list_characters
    delete tools.read_character
    delete tools.list_quests
    delete tools.read_quest
  }
  return tools
}

export async function buildProposeTools(ctx: ActionContext, cs: ChangeSet): Promise<Record<string, any>> {
  const { tool } = await import('ai')
  const { z } = await import('zod')
  const impl = proposeToolImpls(ctx, cs)
  const note = ' Does NOT apply — it stages the edit for human review. Never claim you applied it.'
  const tools: Record<string, any> = {
    propose_story_edit: tool({
      description: 'Propose creating/replacing a story record. `kind` is one of "characters" | "quests" | "arcs"; `content` = the COMPLETE new record as a JSON string.' + note,
      inputSchema: z.object({ kind: z.string(), id: z.string(), content: z.string(), rationale: z.string().optional() }),
      execute: impl.propose_story_edit,
    }),
    propose_data_edit: tool({
      description: 'Propose creating/replacing a data-table record. `content` = the COMPLETE new record as a JSON string.' + note,
      inputSchema: z.object({ table: z.string(), id: z.string(), content: z.string(), rationale: z.string().optional() }),
      execute: impl.propose_data_edit,
    }),
    propose_scene_write: tool({
      description: 'Propose writing a `.scene` DSL file for a scene/map. `scene` = the scene STEM from list_scenes (e.g. "ChenManor"), NOT its `path`/filename. To REVISE an existing scene, pass its existing stem and the file is replaced IN PLACE (an Edit); a new stem creates a new scene. `content` = the COMPLETE file text.' + note,
      inputSchema: z.object({
        scene: z.string().describe('Scene stem from list_scenes (e.g. "ChenManor") — not the path or filename. Pass an existing stem to edit that scene in place; a new stem creates a new scene.'),
        content: z.string(),
        rationale: z.string().optional(),
      }),
      execute: impl.propose_scene_write,
    }),
    propose_gui_write: tool({
      description: 'Propose writing a `.gui` layout file. `content` = the COMPLETE file text.' + note,
      inputSchema: z.object({ name: z.string(), content: z.string(), rationale: z.string().optional() }),
      execute: impl.propose_gui_write,
    }),
    propose_map_edit: tool({
      description: 'Propose editing a map\'s `objects.json` (NPC placements, warps, signs, random encounter zones). `map` = the map directory name (see list_maps); `content` = the COMPLETE new objects.json as a JSON string.' + note,
      inputSchema: z.object({ map: z.string(), content: z.string(), rationale: z.string().optional() }),
      execute: impl.propose_map_edit,
    }),
    propose_rules_write: tool({
      description: 'Propose writing the project\'s declarative battle rules (`rules.ron`). Validates RON syntax and the closed `dotzuki-rules` vocabulary before staging; fix any reported errors before re-proposing.' + note,
      inputSchema: z.object({ content: z.string(), rationale: z.string().optional() }),
      execute: impl.propose_rules_write,
    }),
    propose_map_tiles_edit: tool({
      description: 'Propose structured tile & collision edits on a map\'s `map.tmx.json` (use `inspect_map` first to see dimensions and walkability). Operations run in order: `fill_rect` ({ op:"fill_rect", layer?, x, y, w, h, gid }), `draw_path` ({ op:"draw_path", layer?, points:[{x,y},...], width?, gid, clearCollision? }), `paint_collision_rect` ({ op:"paint_collision_rect", x, y, w, h, solid, level? }), or `stamp_group` ({ op:"stamp_group", layer?, x, y, groupId?, gids?, solid? }).' + note,
      inputSchema: z.object({
        map: z.string(),
        operations: z.array(z.object({
          op: z.enum(['fill_rect', 'draw_path', 'paint_collision_rect', 'stamp_group']),
          layer: z.string().optional(),
          x: z.number().int().min(-MAX_TILE_COORD).max(MAX_TILE_COORD).optional(),
          y: z.number().int().min(-MAX_TILE_COORD).max(MAX_TILE_COORD).optional(),
          w: z.number().int().min(1).max(MAX_TILE_EXTENT).optional(),
          h: z.number().int().min(1).max(MAX_TILE_EXTENT).optional(),
          gid: z.number().int().min(0).max(1_000_000).optional(),
          points: z.array(z.object({
            x: z.number().int().min(-MAX_TILE_COORD).max(MAX_TILE_COORD),
            y: z.number().int().min(-MAX_TILE_COORD).max(MAX_TILE_COORD),
          })).max(MAX_PATH_POINTS).optional(),
          width: z.number().int().min(1).max(MAX_PATH_BRUSH).optional(),
          clearCollision: z.boolean().optional(),
          solid: z.boolean().optional(),
          level: z.number().int().min(0).max(MAX_COLLISION_LEVEL).optional(),
          groupId: z.string().optional(),
          gids: z.array(z.array(z.number().int().min(0).max(1_000_000)).max(MAX_TILE_MAP_DIM)).max(MAX_TILE_MAP_DIM).optional(),
        })).min(1).max(MAX_TILE_OPS),
        rationale: z.string().optional(),
      }),
      execute: impl.propose_map_tiles_edit,
    }),
    propose_audio_write: tool({
      description: 'Propose creating/replacing a chiptune audio track JSON file (`music/<id>.json` or `sfx/<id>.json`). `content` must be a complete TrackDef JSON string with `id`, `kind` ("music"|"sfx"), `tempo`?, and `channels` array.' + note,
      inputSchema: z.object({ file: z.string(), content: z.string(), rationale: z.string().optional() }),
      execute: impl.propose_audio_write,
    }),
    draft_project_scaffold: scaffoldTool(tool, z, impl, note),
    propose_project_config: tool({
      description: 'Propose replacing the project config `.dotzuki-editor.json`. `config` = the COMPLETE new config as a JSON string: { name: string, dataRoot: string (e.g. "./data"), gfxRoot?: string (e.g. "./gfx"), activities: [{ id, type, label?, icon?, enabled?, config }] }. Preserve unrelated fields from the current config (read it first with read_file).' + note,
      inputSchema: z.object({ config: z.string(), rationale: z.string().optional() }),
      execute: impl.propose_project_config,
    }),
    propose_map_create: tool({
      description: 'Propose creating a NEW map directory (map.json with default size, empty warps/npcs). `name` = the new map directory name (A–Z, 0–9, _-). Optionally pass `width`/`height` (1–512) to also create a blank editable tilemap (map.tmx.json) for it. For an existing map use propose_map_edit instead.' + note,
      inputSchema: z.object({
        name: z.string(),
        width: z.number().min(1).max(512).optional(),
        height: z.number().min(1).max(512).optional(),
        rationale: z.string().optional(),
      }),
      execute: impl.propose_map_create,
    }),
    propose_tilemap_delete: tool({
      description: 'Propose DELETING a map\'s authored tilemap: its map.tmx.json plus the per-map tileset artifacts (tileset.png, tileset.tiles.json). `map` = the map directory name (see list_maps). The map itself (map.json, objects.json, script.scene, source.png) is KEPT — this only clears the editable tilemap, e.g. to re-trace a backdrop or rebuild it from scratch. Refuses when the map has no tilemap. The diff shows the whole tilemap struck out.' + note,
      inputSchema: z.object({ map: z.string(), rationale: z.string().optional() }),
      execute: impl.propose_tilemap_delete,
    }),
  }
  // Same story-activity gate as buildReadTools: without a story activity there
  // is nowhere for a story record to land, so hide the tool entirely.
  if (!ctx.project?.storyConfig()?.storiesDir) delete tools.propose_story_edit
  return tools
}

/** Shared draft_project_scaffold tool definition (in-project + creation mode). */
function scaffoldTool(tool: any, z: any, impl: ReturnType<typeof proposeToolImpls>, note: string) {
  return tool({
    description: 'Draft scaffolding a NEW dotzuki-editor project (used in creation mode when no project is open, or to spin up a sibling project). `name` = display name, `dir` = folder slug (lowercase letters/digits/dashes; derived from the name when omitted) or absolute path, `templateId` = one of "empty" | "wuxia" | "dotzuki", `summary` = a short rationale for the review card. The result is pure editor content: .dotzuki-editor.json + data/ (maps, tables, tiles) + gfx/ + assets/scenes/main.scene — no Rust workspace, no build step.' + note,
    inputSchema: z.object({
      name: z.string(),
      dir: z.string().optional(),
      templateId: z.enum(['empty', 'wuxia', 'dotzuki']),
      summary: z.string().optional(),
    }),
    execute: impl.draft_project_scaffold,
  })
}

/**
 * Creation-mode tool surface (no project open): the agent can only draft a
 * project scaffold and publish a plan — every read/propose tool that needs a
 * ProjectContext is excluded. The caller adds buildPlanTools.
 */
export async function buildScaffoldTools(ctx: ActionContext, cs: ChangeSet): Promise<Record<string, any>> {
  const { tool } = await import('ai')
  const { z } = await import('zod')
  const impl = proposeToolImpls(ctx, cs)
  const note = ' Does NOT apply — it stages the edit for human review. Never claim you applied it.'
  return { draft_project_scaffold: scaffoldTool(tool, z, impl, note) }
}
