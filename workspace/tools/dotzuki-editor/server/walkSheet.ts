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

    const findDirRects = (aliases: string[]): AnimRect[] | null => {
      for (const alias of aliases) {
        const hit = entries.find(([k]) => {
          const low = k.toLowerCase()
          return low === alias || low.endsWith(`-${alias}`) || low.endsWith(`_${alias}`)
        })
        if (hit && hit[1]?.rects?.length) return hit[1].rects!
      }
      return null
    }

    const fallbackRects = entries.find(([, v]) => v?.rects?.length)?.[1]?.rects ?? []
    const downRects = findDirRects(['s', 'south', 'down', 'front']) ?? fallbackRects
    const upRects = findDirRects(['n', 'north', 'up', 'back']) ?? downRects
    const leftRaw = findDirRects(['w', 'west', 'left'])
    const rightRaw = findDirRects(['e', 'east', 'right'])

    const pick3 = (rects: AnimRect[], mirror = false): [Img, Img, Img] => {
      if (!rects.length) {
        const blank = newImg(WALK_CELL_W, WALK_CELL_H)
        return [blank, blank, blank]
      }
      const idxs = [
        0,
        rects.length > 1 ? 1 : 0,
        rects.length > 2 ? Math.floor(rects.length / 2) + (rects.length > 3 ? 1 : 0) : 0,
      ].map(i => Math.min(rects.length - 1, i))
      return idxs.map(i => {
        const r = rects[i]!
        const raw = crop(src, r.x, r.y, r.w, r.h)
        return fitToWalkCell(mirror ? flipH(raw) : raw)
      }) as [Img, Img, Img]
    }

    const rows: Array<[Img, Img, Img]> = [
      pick3(downRects),
      pick3(upRects),
      leftRaw ? pick3(leftRaw) : rightRaw ? pick3(rightRaw, true) : pick3(downRects),
      rightRaw ? pick3(rightRaw) : leftRaw ? pick3(leftRaw, true) : pick3(downRects, true),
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
  const approxFrames = src.width > src.height ? Math.max(1, Math.round(src.width / src.height)) : 1
  const fw = Math.max(1, Math.floor(src.width / approxFrames))
  const fh = src.height
  const getFrame = (idx: number) => crop(src, Math.min(approxFrames - 1, idx) * fw, 0, fw, fh)
  const f0 = fitToWalkCell(getFrame(0))
  const f1 = fitToWalkCell(getFrame(approxFrames > 1 ? 1 : 0))
  const f2 = fitToWalkCell(getFrame(approxFrames > 2 ? 2 : 0))

  const out = newImg(WALK_CELL_W * 3, WALK_CELL_H * 4)
  for (let r = 0; r < 4; r++) {
    const mirror = r === 3 && approxFrames > 1
    blit(out, 0, r * WALK_CELL_H, mirror ? flipH(f0) : f0)
    blit(out, WALK_CELL_W, r * WALK_CELL_H, mirror ? flipH(f1) : f1)
    blit(out, WALK_CELL_W * 2, r * WALK_CELL_H, mirror ? flipH(f2) : f2)
  }
  return out
}
