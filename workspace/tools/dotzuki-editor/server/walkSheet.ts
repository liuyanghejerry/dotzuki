// ───────────────────────────────────────────────────────────────────────────
// walkSheet.ts — Normalize/pack sprite strips or multi-direction sheets into
// dotzuki-runner's canonical 24×32 per-cell, 4-row (down, up, left, right)
// overworld walk sheet (`gfx/overworld/<id>/sheet.png`).
// ───────────────────────────────────────────────────────────────────────────
import { blit, flipH, newImg, resample, type Img } from './spriteSheet/image'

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
