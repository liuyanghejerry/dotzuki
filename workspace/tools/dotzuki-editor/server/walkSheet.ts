// ───────────────────────────────────────────────────────────────────────────
// walkSheet.ts — Normalize/pack sprite strips or multi-direction sheets into
// dotzuki-runner's canonical 24×32 per-cell, 4-row (down, up, left, right)
// overworld walk sheet (`gfx/overworld/<id>/sheet.png`).
// ───────────────────────────────────────────────────────────────────────────
import fs from 'fs'
import path from 'path'
import { blit, encodePNG, flipH, newImg, resample, type Img } from './spriteSheet/image'

export const WALK_CELL_W = 24
export const WALK_CELL_H = 32
export const WALK_ROWS = ['down', 'up', 'left', 'right'] as const

function crop(src: Img, sx: number, sy: number, sw: number, sh: number): Img {
  const out = newImg(Math.max(1, sw), Math.max(1, sh))
  for (let y = 0; y < sh; y++) {
    const py = sy + y
    if (py < 0 || py >= src.height) continue
    for (let x = 0; x < sw; x++) {
      const px = sx + x
      if (px < 0 || px >= src.width) continue
      const si = (py * src.width + px) * 4
      const di = (y * out.width + x) * 4
      out.data[di] = src.data[si]
      out.data[di + 1] = src.data[si + 1]
      out.data[di + 2] = src.data[si + 2]
      out.data[di + 3] = src.data[si + 3]
    }
  }
  return out
}

/** Fit an arbitrary frame cell into a 24×32 foot-anchored walk cell. */
export function fitToWalkCell(frame: Img): Img {
  if (frame.width === WALK_CELL_W && frame.height === WALK_CELL_H) return frame
  const scale = Math.min(WALK_CELL_W / Math.max(1, frame.width), WALK_CELL_H / Math.max(1, frame.height))
  const rw = Math.max(1, Math.min(WALK_CELL_W, Math.round(frame.width * scale)))
  const rh = Math.max(1, Math.min(WALK_CELL_H, Math.round(frame.height * scale)))
  const scaled = resample(frame, rw, rh)
  const cell = newImg(WALK_CELL_W, WALK_CELL_H)
  const ox = Math.floor((WALK_CELL_W - rw) / 2)
  const oy = WALK_CELL_H - rh // foot-anchored
  blit(cell, ox, oy, scaled)
  return cell
}

interface AnimRect { x: number; y: number; w: number; h: number }
interface AnimManifestLike {
  sheet?: { cellWidth?: number; cellHeight?: number }
  animations?: Record<string, { rects?: AnimRect[] }>
}

type CanonicalDir =
  | 'north-west'
  | 'north-east'
  | 'south-west'
  | 'south-east'
  | 'north'
  | 'south'
  | 'west'
  | 'east'

const DIRECTION_SUFFIX_TOKENS: ReadonlyArray<readonly [string, CanonicalDir]> = [
  // Compound diagonals MUST be matched before single-word cardinals so
  // `walk-north-east` / `walk_south_west` never match `east` / `west`.
  ['north-west', 'north-west'],
  ['northwest', 'north-west'],
  ['up-left', 'north-west'],
  ['upleft', 'north-west'],
  ['nw', 'north-west'],
  ['north-east', 'north-east'],
  ['northeast', 'north-east'],
  ['up-right', 'north-east'],
  ['upright', 'north-east'],
  ['ne', 'north-east'],
  ['south-west', 'south-west'],
  ['southwest', 'south-west'],
  ['down-left', 'south-west'],
  ['downleft', 'south-west'],
  ['sw', 'south-west'],
  ['south-east', 'south-east'],
  ['southeast', 'south-east'],
  ['down-right', 'south-east'],
  ['downright', 'south-east'],
  ['se', 'south-east'],
  // Cardinals
  ['south', 'south'],
  ['down', 'south'],
  ['front', 'south'],
  ['s', 'south'],
  ['north', 'north'],
  ['up', 'north'],
  ['back', 'north'],
  ['n', 'north'],
  ['west', 'west'],
  ['left', 'west'],
  ['w', 'west'],
  ['east', 'east'],
  ['right', 'east'],
  ['e', 'east'],
]

function parseAnimationDirection(rawKey: string): CanonicalDir | null {
  const norm = rawKey.trim().toLowerCase().replace(/_/g, '-')
  for (const [token, dir] of DIRECTION_SUFFIX_TOKENS) {
    if (norm === token || norm.endsWith(`-${token}`)) return dir
  }
  return null
}

/**
 * Convert an animated sprite sheet (plus optional `manifest.json` from
 * `AnimatedSpriteGen`) or a `SpriteStudio` sheet into a `dotzuki-runner`-ready
 * 4-row (`down`, `up`, `left`, `right`) × 3-column (`stand`, `walk1`, `walk2`)
 * 72×128 RGBA PNG (or 5-column 120×128 if the source already has 4×5 cells).
 */
export function convertToRunnerWalkSheet(src: Img, manifest?: AnimManifestLike | null): Img {
  // Fast path: already a 4-row × (3..5)-col 24×32 SpriteStudio overworld sheet.
  if (
    !manifest &&
    src.height === WALK_CELL_H * 4 &&
    src.width % WALK_CELL_W === 0 &&
    src.width >= WALK_CELL_W * 3
  ) {
    return src
  }

  // Case 1: AnimatedSpriteGen sheet with manifest.animations
  if (manifest?.animations && Object.keys(manifest.animations).length > 0) {
    const anims = manifest.animations
    const entries = Object.entries(anims)
    const parsedEntries = entries.map(([k, v]) => ({
      dir: parseAnimationDirection(k),
      rects: v?.rects ?? [],
    }))

    const findDirRects = (dir: CanonicalDir): AnimRect[] | null => {
      const hit = parsedEntries.find(e => e.dir === dir && e.rects.length > 0)
      return hit ? hit.rects : null
    }

    const fallbackRects = parsedEntries.find(e => e.rects.length > 0)?.rects ?? []
    const downRects = findDirRects('south') ?? fallbackRects
    const upRects = findDirRects('north') ?? downRects
    const leftRaw = findDirRects('west')
    const rightRaw = findDirRects('east')

    const pick3 = (rects: AnimRect[], mirror = false): [Img, Img, Img] => {
      if (!rects.length) {
        const blank = newImg(WALK_CELL_W, WALK_CELL_H)
        return [blank, blank, blank]
      }
      const len = rects.length
      const idxs: [number, number, number] =
        len === 1
          ? [0, 0, 0]
          : len === 2
            ? [0, 1, 0]
            : len === 3
              ? [0, 1, 2]
              : [0, 1, Math.min(len - 1, Math.floor(len / 2) + 1)]
      return idxs.map(i => {
        const r = rects[i]!
        const raw = crop(src, r.x, r.y, r.w, r.h)
        return fitToWalkCell(mirror ? flipH(raw) : raw)
      }) as [Img, Img, Img]
    }

    // Undirected side-view walk presets (e.g. default AnimatedSpriteGen "walk")
    // face right: use the un-mirrored frames for the `right` row (row 3) and
    // mirror horizontally (`flipH`) for the `left` row (row 2).
    const rows: Array<[Img, Img, Img]> = [
      pick3(downRects),
      pick3(upRects),
      leftRaw ? pick3(leftRaw) : rightRaw ? pick3(rightRaw, true) : pick3(downRects, true),
      rightRaw ? pick3(rightRaw) : leftRaw ? pick3(leftRaw, true) : pick3(downRects),
    ]

    const out = newImg(WALK_CELL_W * 3, WALK_CELL_H * 4)
    rows.forEach((cols, r) => {
      cols.forEach((cell, c) => {
        blit(out, c * WALK_CELL_W, r * WALK_CELL_H, cell)
      })
    })
    return out
  }

  // Case 2: Generic 4-row grid of arbitrary cell size (cellH >= 16, 3..6 cols)
  if (src.height >= 64 && src.height % 4 === 0 && src.width >= Math.floor(src.height / 4)) {
    const cellH = Math.floor(src.height / 4)
    const approxCols = Math.max(1, Math.round(src.width / cellH))
    const cellW = Math.max(1, Math.floor(src.width / approxCols))
    if (approxCols >= 3 && approxCols <= 6 && Math.abs(cellW * approxCols - src.width) <= 4) {
      const targetCols = Math.min(5, approxCols)
      const out = newImg(WALK_CELL_W * targetCols, WALK_CELL_H * 4)
      for (let r = 0; r < 4; r++) {
        for (let c = 0; c < targetCols; c++) {
          const cell = fitToWalkCell(crop(src, c * cellW, r * cellH, cellW, cellH))
          blit(out, c * WALK_CELL_W, r * WALK_CELL_H, cell)
        }
      }
      return out
    }
  }

  // Case 3: Single horizontal strip (1 row of N frames) or single frame -> replicate into 4 rows
  const approxFrames =
    src.height === WALK_CELL_H && src.width >= WALK_CELL_W && src.width % WALK_CELL_W === 0
      ? src.width / WALK_CELL_W
      : src.width > src.height
        ? Math.max(1, Math.round(src.width / src.height))
        : 1
  const fw = Math.max(1, Math.floor(src.width / approxFrames))
  const fh = src.height
  const getFrame = (idx: number) => crop(src, Math.min(approxFrames - 1, idx) * fw, 0, fw, fh)
  const f0 = fitToWalkCell(getFrame(0))
  const f1 = fitToWalkCell(getFrame(approxFrames > 1 ? 1 : 0))
  const f2 = fitToWalkCell(getFrame(approxFrames > 2 ? 2 : 0))

  // Row 2 is `left` and Row 3 is `right`: single-row side-view strips face right
  // by default, so mirror row 2 (`left`) and keep row 3 (`right`) un-mirrored.
  const out = newImg(WALK_CELL_W * 3, WALK_CELL_H * 4)
  for (let r = 0; r < 4; r++) {
    const mirror = r === 2
    blit(out, 0, r * WALK_CELL_H, mirror ? flipH(f0) : f0)
    blit(out, WALK_CELL_W, r * WALK_CELL_H, mirror ? flipH(f1) : f1)
    blit(out, WALK_CELL_W * 2, r * WALK_CELL_H, mirror ? flipH(f2) : f2)
  }
  return out
}

function inside(dir: string, file: string): boolean {
  const rel = path.relative(dir, file)
  return rel !== '..' && !rel.startsWith('..' + path.sep) && !path.isAbsolute(rel)
}

function physicalPath(file: string): string {
  if (fs.existsSync(file)) return fs.realpathSync(file)
  if (fs.lstatSync(file, { throwIfNoEntry: false })?.isSymbolicLink()) {
    throw new Error('Broken symbolic link')
  }
  return path.join(physicalPath(path.dirname(file)), path.basename(file))
}

function resolveSafeInRoot(rootDir: string, relPosix: string): string {
  const abs = path.resolve(rootDir, relPosix)
  if (
    (abs !== rootDir && !inside(rootDir, abs)) ||
    !inside(physicalPath(rootDir), physicalPath(abs))
  ) {
    throw new Error('Access denied')
  }
  return abs
}

function normalizeNpcSpriteStem(rawSprite: string): string {
  let s = rawSprite.trim().replace(/\\/g, '/').replace(/^\.\//, '')
  if (s.toLowerCase().startsWith('gfx/')) s = s.slice(4)
  if (s.toLowerCase().startsWith('overworld/')) s = s.slice('overworld/'.length)
  if (/\/sheet\.png$/i.test(s)) s = s.slice(0, -'/sheet.png'.length)
  else if (/\.png$/i.test(s)) s = s.slice(0, -4)
  return s
}

function resolveBareSpriteRel(gfxRoot: string, stem: string): string {
  const candidates = [
    `${stem}.png`,
    `overworld/${stem}.png`,
    `overworld/${stem}/sheet.png`,
    `${stem}/sheet.png`,
  ]
  for (const cand of candidates) {
    try {
      const abs = resolveSafeInRoot(gfxRoot, cand)
      if (fs.existsSync(abs) && fs.statSync(abs).isFile()) return cand
    } catch {
      /* ignore unsafe candidate */
    }
  }
  return path.posix.join('overworld', stem, 'sheet.png')
}

function resolveExplicitSpriteRel(projectRoot: string, gfxRoot: string, spriteRef: string): string | null {
  const norm = spriteRef.trim().replace(/\\/g, '/').replace(/^\.\//, '')
  if (!norm || norm.startsWith('/') || norm.includes('..')) return null
  if (/\.png$/i.test(norm)) {
    // Mirror `dotzuki_runner::game::walk_sheet_candidates`: `<gfx_root>/<trimmed>`
    // is probed first, followed by project-root `<trimmed>` when prefixed with `gfx/`.
    try {
      const absPrimary = resolveSafeInRoot(gfxRoot, norm)
      if (fs.existsSync(absPrimary) || !norm.toLowerCase().startsWith('gfx/')) {
        return norm
      }
    } catch {
      return null
    }
    const fromProject = path.resolve(projectRoot, norm)
    const relToGfx = path.relative(gfxRoot, fromProject).split(path.sep).join('/')
    if (relToGfx && !relToGfx.startsWith('..') && !path.isAbsolute(relToGfx)) {
      try {
        resolveSafeInRoot(gfxRoot, relToGfx)
        return relToGfx
      } catch {
        return null
      }
    }
    return norm
  }
  return resolveBareSpriteRel(gfxRoot, norm)
}

export interface ApplyWalkSheetConfig {
  dataRoot?: string
  gfxRoot?: string
  activities?: Array<{ type?: string; config?: Record<string, any> }>
}

export interface ApplyWalkSheetResult {
  spritePath: string
  updatedPaths: string[]
  width: number
  height: number
}

/**
 * Write a normalized 24×32×4 runner walk sheet so it takes effect immediately at
 * runtime, honoring `dotzuki_runner::game::walk_sheet_candidates` precedence
 * (existing flat `overworld/<id>.png` vs `overworld/<id>/sheet.png`, and explicit
 * `.png` paths in map `objects.json`).
 */
export function applyRunnerWalkSheetToProject(
  projectRoot: string,
  cfg: ApplyWalkSheetConfig,
  rawTargetId: string,
  walkSheet: Img,
): ApplyWalkSheetResult {
  const targetId = String(rawTargetId || 'player').trim()
  if (!/^[A-Za-z0-9_-]+$/.test(targetId)) {
    throw new Error('targetId must contain only letters, digits, _ or - (e.g. "player" or an NPC id)')
  }
  const gfxRoot = path.resolve(projectRoot, cfg.gfxRoot ?? './gfx')
  const dataRoot = path.resolve(projectRoot, cfg.dataRoot ?? './data')

  const targetRels: string[] = []
  const unassignedNpcs: Array<{ objectsAbs: string; obj: Record<string, any>; npcs: any[] }> = []

  if (targetId === 'player') {
    targetRels.push('overworld/player/sheet.png')
  } else {
    const mapRootDirs: string[] = []
    for (const act of Array.isArray(cfg.activities) ? cfg.activities : []) {
      const ac = act?.config ?? {}
      if (act?.type === 'map') {
        mapRootDirs.push(path.resolve(dataRoot, typeof ac.mapsDir === 'string' ? ac.mapsDir : 'maps'))
      } else if (act?.type === 'story') {
        mapRootDirs.push(path.resolve(dataRoot, typeof ac.scenesDir === 'string' ? ac.scenesDir : 'maps'))
      }
    }
    if (mapRootDirs.length === 0) {
      mapRootDirs.push(path.resolve(dataRoot, 'maps'))
    }

    const seenObjects = new Set<string>()
    const lowerTarget = targetId.toLowerCase()
    for (const mapsRoot of mapRootDirs) {
      if (!fs.existsSync(mapsRoot)) continue
      let entries: fs.Dirent[]
      try {
        entries = fs.readdirSync(mapsRoot, { withFileTypes: true })
      } catch {
        continue
      }
      for (const entry of entries) {
        if (!entry.isDirectory()) continue
        const objectsAbs = path.join(mapsRoot, entry.name, 'objects.json')
        if (!fs.existsSync(objectsAbs)) continue
        let realObj: string
        try {
          realObj = physicalPath(objectsAbs)
          if (!inside(physicalPath(mapsRoot), realObj) || !inside(physicalPath(projectRoot), realObj)) {
            continue
          }
        } catch {
          continue
        }
        if (seenObjects.has(realObj)) continue
        seenObjects.add(realObj)

        let parsed: Record<string, any>
        try {
          parsed = JSON.parse(fs.readFileSync(realObj, 'utf-8'))
        } catch {
          continue
        }
        if (!Array.isArray(parsed?.npcs)) continue
        const matchedEmpty: any[] = []
        for (const npc of parsed.npcs) {
          if (!npc || typeof npc !== 'object') continue
          const idMatch = npc.id !== undefined && String(npc.id) === targetId
          const nameMatch = typeof npc.name === 'string' && npc.name.trim().toLowerCase() === lowerTarget
          const rawSprite = typeof npc.sprite === 'string' ? npc.sprite.trim() : ''
          const spriteMatch = rawSprite !== '' && normalizeNpcSpriteStem(rawSprite).toLowerCase() === lowerTarget
          if (!idMatch && !nameMatch && !spriteMatch) continue

          if (rawSprite !== '') {
            const resolved = resolveExplicitSpriteRel(projectRoot, gfxRoot, rawSprite)
            if (resolved && !targetRels.includes(resolved)) {
              targetRels.push(resolved)
            }
          } else {
            matchedEmpty.push(npc)
          }
        }
        if (matchedEmpty.length > 0) {
          unassignedNpcs.push({ objectsAbs: realObj, obj: parsed, npcs: matchedEmpty })
        }
      }
    }

    if (targetRels.length === 0) {
      targetRels.push(resolveBareSpriteRel(gfxRoot, targetId))
    }
  }

  const pngBytes = encodePNG(walkSheet)
  const cols = Math.max(1, Math.round(walkSheet.width / WALK_CELL_W))
  const rows = Math.max(1, Math.round(walkSheet.height / WALK_CELL_H))

  for (const rel of targetRels) {
    const absOut = resolveSafeInRoot(gfxRoot, rel)
    fs.mkdirSync(path.dirname(absOut), { recursive: true })
    fs.writeFileSync(absOut, pngBytes)

    const stemMetaRel = rel.replace(/\.png$/i, '.json')
    const metaAbs = resolveSafeInRoot(gfxRoot, stemMetaRel)
    if (cols !== 3 || rows !== 4 || fs.existsSync(metaAbs)) {
      fs.writeFileSync(
        metaAbs,
        JSON.stringify({ frameWidth: WALK_CELL_W, frameHeight: WALK_CELL_H, cols, rows }, null, 2) + '\n',
      )
    }
  }

  const primarySprite = targetRels[0]!
  for (const pending of unassignedNpcs) {
    for (const npc of pending.npcs) {
      npc.sprite = primarySprite
    }
    fs.writeFileSync(pending.objectsAbs, JSON.stringify(pending.obj, null, 2) + '\n', 'utf-8')
  }

  return {
    spritePath: primarySprite,
    updatedPaths: targetRels,
    width: walkSheet.width,
    height: walkSheet.height,
  }
}
