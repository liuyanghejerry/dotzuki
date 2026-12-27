use crate::{FrameBuffer, TILE_SIZE};
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

// Tile $FF is the solid-black battle transition tile (the original loads it at character-RAM tile $7F)
const BLACK_TILE: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BattleTransitionKind {
    DoubleCircle,
    Spiral { outward: bool },
    Circle,
    SpiralTrainerStronger,
    HorizontalStripes,
    Shrink,
    VerticalStripes,
    Split,
}

// ── Circle arc data ─────────────────────────────────────────────────
//
// Five per-row (fill_count, skip_count) pair tables for the circle wipe,
// terminated by -1 ($FF). The classic circle-arc renderer interprets one
// pair per tilemap row: fill N tiles toward the screen edge, step one row,
// then move the row start M tiles back toward the arc center.
const CIRCLE_DATA_1: &[u8] = &[2, 3, 5, 4, 9, 0xFF];
const CIRCLE_DATA_2: &[u8] = &[1, 1, 2, 2, 4, 2, 4, 2, 3, 0xFF];
const CIRCLE_DATA_3: &[u8] = &[2, 1, 3, 1, 4, 1, 4, 1, 4, 1, 3, 1, 2, 1, 1, 1, 1, 0xFF];
const CIRCLE_DATA_4: &[u8] = &[4, 1, 4, 0, 3, 1, 3, 0, 2, 1, 2, 0, 1, 0xFF];
const CIRCLE_DATA_5: &[u8] = &[4, 0, 3, 0, 3, 0, 2, 0, 2, 0, 1, 0, 1, 0, 1, 0xFF];

// Half-circle side constants (the original's `halves` const block).
const CIRCLE_LEFT: u8 = 0;
const CIRCLE_RIGHT: u8 = 1;

/// One `half_circle` macro entry: quadrant x, circle data, target coord.
struct HalfCircleEntry {
    quadrant_x: u8,
    data: &'static [u8],
    x: i16,
    y: i16,
}

// HalfCircle1 — the top half of the circle wipe.
const HALF_CIRCLE_1: [HalfCircleEntry; 10] = [
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_1,
        x: 18,
        y: 6,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_2,
        x: 19,
        y: 3,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_3,
        x: 18,
        y: 0,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_4,
        x: 14,
        y: 0,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_5,
        x: 10,
        y: 0,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_5,
        x: 9,
        y: 0,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_4,
        x: 5,
        y: 0,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_3,
        x: 1,
        y: 0,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_2,
        x: 0,
        y: 3,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_1,
        x: 1,
        y: 6,
    },
];

// HalfCircle2 — the bottom half of the circle wipe.
const HALF_CIRCLE_2: [HalfCircleEntry; 10] = [
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_1,
        x: 1,
        y: 11,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_2,
        x: 0,
        y: 14,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_3,
        x: 1,
        y: 17,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_4,
        x: 5,
        y: 17,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_LEFT,
        data: CIRCLE_DATA_5,
        x: 9,
        y: 17,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_5,
        x: 10,
        y: 17,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_4,
        x: 14,
        y: 17,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_3,
        x: 18,
        y: 17,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_2,
        x: 19,
        y: 14,
    },
    HalfCircleEntry {
        quadrant_x: CIRCLE_RIGHT,
        data: CIRCLE_DATA_1,
        x: 18,
        y: 11,
    },
];

/// State machine for battle screen-wipe transitions.
/// Faithful to the original screen-wipe routines — writing tile $FF to
/// specific tilemap positions at 60fps.
///
/// Copy-based transitions (Shrink/Split) additionally redirect each tile to
/// a shifted source tile (`src`), reproducing the original tile-copy pass:
/// the overworld visibly compresses toward / splits away from the center
/// instead of being eaten by growing black borders.
#[derive(Debug, Clone)]
pub struct BattleTransitionState {
    kind: BattleTransitionKind,
    /// Flattened tile grid (row-major): 0 = show (shifted) overworld pixel,
    /// 1 = black tile. index = row * width_tiles + col
    tiles: Vec<u8>,
    /// Per-tile source tile coordinate in the overworld frame. Identity for
    /// pure-wipe transitions; Shrink/Split shift these the way the original
    /// tile-copy pass does. (Black tiles ignore this.)
    src: Vec<(u8, u8)>,
    width_tiles: usize,
    height_tiles: usize,
    done: bool,
    /// Generic frame counter / step index
    frame: u8,
    /// Secondary counter
    counter: u8,
    /// Generic position trackers
    x: i16,
    y: i16,
    dir: u8,
    /// Half-circle entry index (0..10) and which half (Circle only).
    hc_step: usize,
    hc_half: u8,
    /// Spiral direction state
    spiral_dir: u8,
    spiral_x: i16,
    spiral_y: i16,
}

/// Minimal tile-level framebuffer view used by transition wipes.
///
/// Implemented for the engine's RGBA [`FrameBuffer`] and for the packed
/// indexed [`crate::IndexedFrameBuffer`]. Copies are clipped to both surfaces.
pub trait TransitionFb {
    /// (width, height) in pixels.
    fn size(&self) -> (usize, usize);
    /// Fill the 8×8 tile at tile coordinates (`tx`, `ty`) with black.
    /// Out-of-bounds tiles are clamped to the visible area.
    fn tile_black(&mut self, tx: usize, ty: usize);
    /// Copy the 8×8 tile at tile coordinates (`stx`, `sty`) of `src` into
    /// tile (`tx`, `ty`) of `self`. Out-of-bounds areas are clamped.
    fn tile_copy(&mut self, tx: usize, ty: usize, src: &Self, stx: usize, sty: usize);
    /// Paint a contiguous horizontal run. The default preserves tile-level callbacks.
    fn black_run(&mut self, tx: usize, ty: usize, count: usize) {
        for dx in 0..count {
            self.tile_black(tx + dx, ty);
        }
    }
    /// Copy adjacent tiles from one source row into one destination row.
    fn copy_run(&mut self, tx: usize, ty: usize, src: &Self, sx: usize, sy: usize, count: usize) {
        for dx in 0..count {
            self.tile_copy(tx + dx, ty, src, sx + dx, sy);
        }
    }
}

impl TransitionFb for FrameBuffer {
    fn size(&self) -> (usize, usize) {
        (self.width as usize, self.height as usize)
    }
    fn tile_black(&mut self, tx: usize, ty: usize) {
        let (w, h) = self.size();
        let px = tx.saturating_mul(TILE_SIZE as usize);
        let py = ty.saturating_mul(TILE_SIZE as usize);
        if px >= w || py >= h {
            return;
        }
        for dy in 0..TILE_SIZE as usize {
            let y = py + dy;
            if y >= h {
                break;
            }
            for dx in 0..TILE_SIZE as usize {
                let x = px + dx;
                if x >= w {
                    break;
                }
                let off = (y * w + x) * 4;
                self.data[off] = 0;
                self.data[off + 1] = 0;
                self.data[off + 2] = 0;
            }
        }
    }
    fn tile_copy(&mut self, tx: usize, ty: usize, src: &Self, stx: usize, sty: usize) {
        self.copy_run(tx, ty, src, stx, sty, 1);
    }
    fn copy_run(&mut self, tx: usize, ty: usize, src: &Self, stx: usize, sty: usize, count: usize) {
        let Some(rect) = TileBlit::clipped(self.size(), src.size(), (tx, ty), (stx, sty), count)
        else {
            return;
        };
        for (to, from) in rect.rows(self.width as usize, src.width as usize) {
            self.data[4 * to..4 * (to + rect.w)]
                .copy_from_slice(&src.data[4 * from..4 * (from + rect.w)]);
        }
    }
}

impl<C: crate::palette::ColorIndex, const LINEAR: bool> TransitionFb
    for crate::IndexedFrameBuffer<C, LINEAR>
{
    fn size(&self) -> (usize, usize) {
        (self.width(), self.height())
    }
    fn tile_black(&mut self, tx: usize, ty: usize) {
        self.black_run(tx, ty, 1);
    }
    fn black_run(&mut self, tx: usize, ty: usize, count: usize) {
        // Index 3 is black (GbColor::Black); the palette maps it to the
        // darkest shade at present time.
        let px = tx.saturating_mul(TILE_SIZE as usize);
        let py = ty.saturating_mul(TILE_SIZE as usize);
        if px >= self.width() || py >= self.height() {
            return;
        }
        let width = count
            .saturating_mul(TILE_SIZE as usize)
            .min(self.width() - px);
        self.fill_rect(px as u32, py as u32, width as u32, TILE_SIZE, C::from_u8(3));
    }
    fn tile_copy(&mut self, tx: usize, ty: usize, src: &Self, stx: usize, sty: usize) {
        self.copy_run(tx, ty, src, stx, sty, 1);
    }
    fn copy_run(&mut self, tx: usize, ty: usize, src: &Self, stx: usize, sty: usize, count: usize) {
        let Some(rect) = TileBlit::clipped(self.size(), src.size(), (tx, ty), (stx, sty), count)
        else {
            return;
        };
        self.copy_tile_rows(src, rect.x, rect.y, rect.sx, rect.sy, rect.w, rect.h);
    }
}

impl<C: crate::palette::ColorIndex, const LINEAR: bool> TransitionFb
    for crate::RgbaIndexedFrameBuffer<C, LINEAR>
{
    fn size(&self) -> (usize, usize) {
        (self.width() as usize, self.height() as usize)
    }
    fn tile_black(&mut self, tx: usize, ty: usize) {
        self.black_run(tx, ty, 1);
    }
    fn black_run(&mut self, tx: usize, ty: usize, count: usize) {
        self.indexed_mut().black_run(tx, ty, count);
    }
    fn tile_copy(&mut self, tx: usize, ty: usize, src: &Self, stx: usize, sty: usize) {
        self.copy_run(tx, ty, src, stx, sty, 1);
    }
    fn copy_run(&mut self, tx: usize, ty: usize, src: &Self, stx: usize, sty: usize, count: usize) {
        self.indexed_mut()
            .copy_run(tx, ty, src.indexed(), stx, sty, count);
    }
}

#[derive(Clone, Copy)]
struct TileBlit {
    x: usize,
    y: usize,
    sx: usize,
    sy: usize,
    w: usize,
    h: usize,
}

impl TileBlit {
    fn clipped(
        dst: (usize, usize),
        src: (usize, usize),
        to: (usize, usize),
        from: (usize, usize),
        count: usize,
    ) -> Option<Self> {
        let tile = TILE_SIZE as usize;
        let (x, y) = (to.0.saturating_mul(tile), to.1.saturating_mul(tile));
        let (sx, sy) = (from.0.saturating_mul(tile), from.1.saturating_mul(tile));
        let w = count
            .saturating_mul(tile)
            .min(dst.0.saturating_sub(x))
            .min(src.0.saturating_sub(sx));
        let h = tile
            .min(dst.1.saturating_sub(y))
            .min(src.1.saturating_sub(sy));
        (w > 0 && h > 0).then_some(Self { x, y, sx, sy, w, h })
    }

    fn rows(self, dst_stride: usize, src_stride: usize) -> impl Iterator<Item = (usize, usize)> {
        (0..self.h).map(move |row| {
            (
                (self.y + row) * dst_stride + self.x,
                (self.sy + row) * src_stride + self.sx,
            )
        })
    }
}

/// Immutable four-colour wipe source, four row-major indices per byte, plus the display palette.
pub struct CompactTransitionSnapshot {
    width: usize,
    height: usize,
    pixels: Box<[u8]>,
    palette: crate::palette::Palette<crate::palette::GbColor>,
}

const UNPACK: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let b = i as u8;
        table[i] = u32::from_ne_bytes([b & 3, (b >> 2) & 3, (b >> 4) & 3, b >> 6]);
        i += 1;
    }
    table
};

impl CompactTransitionSnapshot {
    /// Capture the current linear framebuffer, including any active palette fade.
    pub fn capture(source: &crate::LinearRgbaIndexedFrameBuffer) -> Self {
        let pixels = source
            .indices()
            .chunks(4)
            .map(|group| {
                group
                    .iter()
                    .enumerate()
                    .fold(0, |byte, (i, &index)| byte | ((index & 3) << (2 * i)))
            })
            .collect();
        Self {
            width: source.width() as usize,
            height: source.height() as usize,
            pixels,
            palette: *source.display_palette(),
        }
    }

    /// Storage used by the pixel data, excluding the palette.
    pub fn packed_len(&self) -> usize {
        self.pixels.len()
    }

    fn expand(&self, mut start: usize, mut dst: &mut [u8]) {
        while start % 4 != 0 && !dst.is_empty() {
            dst[0] = UNPACK[self.pixels[start / 4] as usize].to_ne_bytes()[start % 4];
            start += 1;
            dst = &mut dst[1..];
        }
        let src = &self.pixels[start / 4..];
        let count = dst.len() / 4;
        let (whole, tail) = dst.split_at_mut(count * 4);
        if whole.as_ptr().cast::<u32>().is_aligned() {
            // SAFETY: the address is word-aligned, the length is a multiple of four,
            // and all u32 bit patterns are valid. The index framebuffer owns this memory.
            let words =
                unsafe { core::slice::from_raw_parts_mut(whole.as_mut_ptr().cast::<u32>(), count) };
            for (word, &byte) in words.iter_mut().zip(src) {
                *word = UNPACK[byte as usize];
            }
        } else {
            for (group, &byte) in whole.chunks_exact_mut(4).zip(src) {
                group.copy_from_slice(&UNPACK[byte as usize].to_ne_bytes());
            }
        }
        if !tail.is_empty() {
            tail.copy_from_slice(&UNPACK[src[count] as usize].to_ne_bytes()[..tail.len()]);
        }
    }

    fn restore_indices(&self, dst: &mut crate::LinearRgbaIndexedFrameBuffer) {
        let stride = dst.width() as usize;
        let rows = self.height.min(dst.height() as usize);
        let width = self.width.min(stride);
        if stride == self.width {
            self.expand(0, &mut dst.indices_mut()[..width * rows]);
        } else if width > 0 {
            for (y, row) in dst.indices_mut().chunks_mut(stride).take(rows).enumerate() {
                self.expand(y * self.width, &mut row[..width]);
            }
        }
    }

    /// Restore the common pixel rectangle and reinstate the captured display palette.
    pub fn restore(&self, dst: &mut crate::LinearRgbaIndexedFrameBuffer) {
        self.restore_indices(dst);
        dst.set_palette(self.palette);
    }

    /// Draw a wipe using the destination's current display palette.
    pub fn render(
        &self,
        transition: &BattleTransitionState,
        dst: &mut crate::LinearRgbaIndexedFrameBuffer,
    ) -> bool {
        let size = dst.size();
        let grid = (
            transition.width_tiles.saturating_mul(TILE_SIZE as usize),
            transition.height_tiles.saturating_mul(TILE_SIZE as usize),
        );
        // Fully covered, whole-tile sources can decode each destination pixel once.
        // With clipped source tiles the uncovered part retains its identity pixel.
        let direct =
            size.0 <= grid.0 && size.1 <= grid.1 && self.width >= grid.0 && self.height >= grid.1;
        if !direct {
            self.restore_indices(dst);
        }
        transition.visit_runs(|tx, ty, count, source| match source {
            None => dst.black_run(tx, ty, count),
            Some((sx, sy)) if direct || (sx, sy) != (tx, ty) => {
                if let Some(rect) =
                    TileBlit::clipped(size, (self.width, self.height), (tx, ty), (sx, sy), count)
                {
                    for (to, from) in rect.rows(size.0, self.width) {
                        self.expand(from, &mut dst.indices_mut()[to..to + rect.w]);
                    }
                }
            }
            _ => {}
        })
    }
}

impl BattleTransitionState {
    pub fn new(kind: BattleTransitionKind, width_tiles: usize, height_tiles: usize) -> Self {
        let w = width_tiles;
        let h = height_tiles;
        let mut src = Vec::with_capacity(w * h);
        for ty in 0..h {
            for tx in 0..w {
                src.push((tx as u8, ty as u8));
            }
        }
        Self {
            kind,
            tiles: vec![0u8; w * h],
            src,
            width_tiles: w,
            height_tiles: h,
            done: false,
            frame: 0,
            counter: 0,
            x: 0,
            y: 0,
            dir: 0,
            hc_step: 0,
            hc_half: 0,
            spiral_dir: 3,
            spiral_x: 10,
            spiral_y: 10,
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn tick(&mut self) {
        if self.done {
            return;
        }
        match self.kind {
            BattleTransitionKind::DoubleCircle => self.tick_double_circle(),
            BattleTransitionKind::Spiral { outward } => {
                if outward {
                    self.tick_spiral_outward()
                } else {
                    self.tick_spiral_inward()
                }
            }
            BattleTransitionKind::Circle => self.tick_circle(),
            BattleTransitionKind::SpiralTrainerStronger => self.tick_spiral_outward(),
            BattleTransitionKind::HorizontalStripes => self.tick_horizontal_stripes(),
            BattleTransitionKind::Shrink => self.tick_shrink(),
            BattleTransitionKind::VerticalStripes => self.tick_vertical_stripes(),
            BattleTransitionKind::Split => self.tick_split(),
        }
    }

    /// Render the transition onto `dest_fb`.
    /// `source_fb` is the overworld frame to wipe away.
    /// Returns true when the screen is fully blacked (for downstream silhouette slide).
    ///
    /// Generic over [`TransitionFb`]: the RGBA engine buffer and the packed
    /// 2bpp indexed buffer both implement it (tile-granular copies, so the
    /// indexed variant moves 16 bytes per tile instead of 256).
    pub fn render<F: TransitionFb>(&self, source_fb: &F, dest_fb: &mut F) -> bool {
        self.visit_runs(|tx, ty, count, source| match source {
            Some((sx, sy)) => dest_fb.copy_run(tx, ty, source_fb, sx, sy, count),
            None => dest_fb.black_run(tx, ty, count),
        })
    }

    /// Shrink and Split shift adjacent tiles together. Combine each contiguous
    /// source span so clipping, row addressing and unpacking run once per span.
    fn visit_runs(
        &self,
        mut paint: impl FnMut(usize, usize, usize, Option<(usize, usize)>),
    ) -> bool {
        let mut all_black = true;
        for ty in 0..self.height_tiles {
            let row = ty * self.width_tiles;
            let mut tx = 0;
            while tx < self.width_tiles {
                let black = self.tiles[row + tx] != 0;
                let (sx, sy) = self.src[row + tx];
                let mut end = tx + 1;
                while end < self.width_tiles && (self.tiles[row + end] != 0) == black {
                    if !black {
                        let (next_x, next_y) = self.src[row + end];
                        if next_y != sy || next_x as usize != sx as usize + (end - tx) {
                            break;
                        }
                    }
                    end += 1;
                }
                all_black &= black;
                paint(
                    tx,
                    ty,
                    end - tx,
                    (!black).then_some((sx as usize, sy as usize)),
                );
                tx = end;
            }
        }
        all_black
    }

    #[cfg(test)]
    fn all_black(&self) -> bool {
        for &t in &self.tiles {
            if t == 0 {
                return false;
            }
        }
        true
    }

    fn fill_black(&mut self) {
        self.tiles.fill(BLACK_TILE);
    }

    // ── Spirals ─────────────────────────────────────────────────────

    fn tick_spiral_inward(&mut self) {
        // Inward spiral wipe: walks an inward spiral from the top-left
        // corner, writing $FF (black) at every tile until the screen is
        // filled. The original bursts ~7 tiles per ~3-frame delay, giving
        // roughly 2-3 tiles per 60Hz frame; we match that by stepping a
        // small batch per tick.
        // Algorithm: start at (0,0) heading down, turn counter-clockwise
        // (down → right → up → left → down …) whenever the next cell is
        // off-screen or already black. This produces a true inward spiral
        // wipe instead of the previous "left column then snap-to-black" jump.
        const TILES_PER_TICK: u8 = 3;
        // Counter-clockwise rotation order starting with "down".
        const DIRECTIONS: [(i16, i16); 4] = [
            (0, 1),  // 0: down
            (1, 0),  // 1: right
            (0, -1), // 2: up
            (-1, 0), // 3: left
        ];

        let w = self.width_tiles as i16;
        let h = self.height_tiles as i16;

        // First entry: start at (0,0) heading down.
        if self.frame == 0 {
            self.x = 0;
            self.y = 0;
            self.dir = 0;
            self.frame = 1;
        }

        for _ in 0..TILES_PER_TICK {
            // Plot current tile.
            if self.x >= 0 && self.y >= 0 {
                self.set_tile(self.x as usize, self.y as usize);
            }

            // Try to advance in the current direction; turn until we find a
            // free cell. If we can't find one after a full rotation the
            // spiral has filled the screen.
            let mut moved = false;
            for _ in 0..4 {
                let (dx, dy) = DIRECTIONS[self.dir as usize];
                let nx = self.x + dx;
                let ny = self.y + dy;
                let in_bounds = nx >= 0 && nx < w && ny >= 0 && ny < h;
                if in_bounds && self.tiles[ny as usize * self.width_tiles + nx as usize] == 0 {
                    self.x = nx;
                    self.y = ny;
                    moved = true;
                    break;
                }
                self.dir = (self.dir + 1) % 4;
            }

            if !moved {
                self.fill_black();
                self.done = true;
                return;
            }
        }
    }

    fn tick_spiral_outward(&mut self) {
        // Each write probes the cell on the left of the current heading.
        // An unfilled cell starts the next arm; an already black cell keeps
        // the current heading. Probing ahead instead makes a bounded cycle.
        const DIRECTIONS: [(i16, i16); 4] = [(0, -1), (-1, 0), (0, 1), (1, 0)];
        for _ in 0..3 {
            let turn = (self.spiral_dir + 1) & 3;
            let (dx, dy) = DIRECTIONS[turn as usize];
            let px = self.spiral_x + dx;
            let py = self.spiral_y + dy;
            let filled = px >= 0
                && py >= 0
                && (px as usize) < self.width_tiles
                && (py as usize) < self.height_tiles
                && self.tiles[py as usize * self.width_tiles + px as usize] == BLACK_TILE;
            let direction = if filled { self.spiral_dir } else { turn };
            let (dx, dy) = DIRECTIONS[direction as usize];
            self.spiral_x += dx;
            self.spiral_y += dy;
            self.spiral_dir = direction;
            if self.spiral_x >= 0 && self.spiral_y >= 0 {
                self.set_tile(self.spiral_x as usize, self.spiral_y as usize);
            }
        }
        // The byte-stream transition runs 120 batches of three writes,
        // then clears the whole screen, including cells outside the spiral.
        self.frame += 1;
        if self.frame == 120 {
            self.fill_black();
            self.done = true;
        }
    }

    // ── Circle / DoubleCircle ───────────────────────────────────────

    /// Draw one `half_circle` arc entry (the classic circle-arc renderer).
    /// `quadrant_y` selects the row-step direction (0 = down for HalfCircle1,
    /// 1 = up for HalfCircle2).
    fn draw_arc(&mut self, entry: &HalfCircleEntry, quadrant_y: u8) {
        let fill_dir: i16 = if entry.quadrant_x == CIRCLE_RIGHT {
            1
        } else {
            -1
        };
        let row_dir: i16 = if quadrant_y == 0 { 1 } else { -1 };
        let mut x = entry.x;
        let mut y = entry.y;
        let mut i = 0;
        loop {
            // Fill `fill` tiles toward the screen edge. The row start is
            // preserved (the original saves and restores it) — the fill
            // does NOT move the persistent cursor.
            let fill = entry.data[i];
            i += 1;
            let row_start_x = x;
            for _ in 0..fill {
                if x >= 0 && y >= 0 {
                    self.set_tile(x as usize, y as usize);
                }
                x += fill_dir;
            }
            x = row_start_x;
            // Step one row toward the arc interior.
            y += row_dir;
            let skip = entry.data[i];
            i += 1;
            if skip == 0xFF {
                break; // -1 terminator
            }
            // Move the next row's start back toward the arc center.
            for _ in 0..skip {
                x -= fill_dir;
            }
        }
    }

    fn tick_circle(&mut self) {
        // Circle wipe — plays the top half-circle fully, then the bottom
        // half-circle. One arc entry per step, with a ~3-frame delay
        // between entries.
        if self.counter > 0 {
            self.counter -= 1;
            return;
        }
        let entry = if self.hc_half == 0 {
            &HALF_CIRCLE_1[self.hc_step]
        } else {
            &HALF_CIRCLE_2[self.hc_step]
        };
        self.draw_arc(entry, self.hc_half);
        self.hc_step += 1;
        if self.hc_step >= 10 {
            if self.hc_half == 0 {
                self.hc_half = 1;
                self.hc_step = 0;
                self.counter = 2; // ~3-frame delay
            } else {
                self.fill_black();
                self.done = true;
            }
        } else {
            self.counter = 2; // ~3-frame delay
        }
    }

    fn tick_double_circle(&mut self) {
        // Double circle wipe — animates BOTH half circles at the same time:
        // one entry from each per ~3-frame delay.
        if self.counter > 0 {
            self.counter -= 1;
            return;
        }
        self.draw_arc(&HALF_CIRCLE_1[self.hc_step], 0);
        self.draw_arc(&HALF_CIRCLE_2[self.hc_step], 1);
        self.hc_step += 1;
        if self.hc_step >= 10 {
            self.fill_black();
            self.done = true;
        } else {
            self.counter = 2; // ~3-frame delay
        }
    }

    // ── Horizontal Stripes ──────────────────────────────────────────

    fn tick_horizontal_stripes(&mut self) {
        // Horizontal-stripes wipe.
        // Works on columns. Left side starts at (0,0), right at (19,1).
        // Each tick: fill every SCREEN_HEIGHT/2 row in current column, move inward.
        // ~3 frames between every column transfer (matching the original).
        if self.counter > 0 {
            self.counter -= 1;
            return;
        }
        let col = self.frame as usize;
        if col >= self.width_tiles {
            self.fill_black();
            self.done = true;
            return;
        }

        // Left column: every 2nd row
        for row in (0..self.height_tiles).step_by(2) {
            self.set_tile(col, row);
        }
        // Right column: every 2nd row (offset by 1)
        let rcol = self.width_tiles - 1 - col;
        for row in (1..self.height_tiles).step_by(2) {
            self.set_tile(rcol, row);
        }

        self.frame += 1;
        self.counter = 3; // ~3-frame delay
    }

    // ── Vertical Stripes ────────────────────────────────────────────

    fn tick_vertical_stripes(&mut self) {
        // Vertical-stripes wipe.
        // Works on rows. Top starts at (0,0), bottom at (1,17).
        // Each tick: fill every SCREEN_WIDTH/2 col in current row, move inward.
        if self.counter > 0 {
            self.counter -= 1;
            return;
        }
        let row = self.frame as usize;
        if row >= self.height_tiles {
            self.fill_black();
            self.done = true;
            return;
        }

        // Top row: every 2nd column
        for col in (0..self.width_tiles).step_by(2) {
            self.set_tile(col, row);
        }
        // Bottom row: every 2nd column
        let brow = self.height_tiles - 1 - row;
        for col in (0..self.width_tiles).step_by(2) {
            self.set_tile(col, brow);
        }

        self.frame += 1;
        self.counter = 3;
    }

    // ── Shrink ──────────────────────────────────────────────────────

    /// Copy one tile's (black-flag, source-tile) pair — the equivalent of
    /// the original tilemap byte copy, which also carries already-black tiles.
    fn copy_tile(&mut self, sx: usize, sy: usize, dx: usize, dy: usize) {
        let s = sy * self.width_tiles + sx;
        let d = dy * self.width_tiles + dx;
        self.tiles[d] = self.tiles[s];
        self.src[d] = self.src[s];
    }

    fn tick_shrink(&mut self) {
        // Shrink wipe: 9 steps (SCREEN_HEIGHT/2), ~6 frames between steps.
        // Each step tile-COPIES rows/columns one tile toward the screen
        // center, so the overworld visibly COMPRESSES; the freed outer
        // row/column is filled with tile $FF.
        if self.counter > 0 {
            self.counter -= 1;
            return;
        }
        let step = self.frame as usize;
        let w = self.width_tiles;
        let h = self.height_tiles;
        if step >= h / 2 {
            self.fill_black();
            self.done = true;
            return;
        }

        let rmid = h / 2; // 9
        let cmid = w / 2; // 10

        // Vertical pass: top half rows shift DOWN one row
        // (rows 0..7 copied into 1..8), bottom half rows shift UP one row
        // (rows 10..17 copied into 9..16).
        for y in (1..rmid).rev() {
            for x in 0..w {
                self.copy_tile(x, y - 1, x, y);
            }
        }
        for y in rmid..(h - 1) {
            for x in 0..w {
                self.copy_tile(x, y + 1, x, y);
            }
        }
        // Freed outer rows are blacked.
        for x in 0..w {
            self.set_tile(x, 0);
            self.set_tile(x, h - 1);
        }

        // Horizontal pass: left half cols shift RIGHT one col
        // (cols 0..8 copied into 1..9), right half cols shift LEFT one col
        // (cols 11..19 copied into 10..18).
        for x in (1..cmid).rev() {
            for y in 0..h {
                self.copy_tile(x - 1, y, x, y);
            }
        }
        for x in cmid..(w - 1) {
            for y in 0..h {
                self.copy_tile(x + 1, y, x, y);
            }
        }
        // Freed outer columns are blacked.
        for y in 0..h {
            self.set_tile(0, y);
            self.set_tile(w - 1, y);
        }

        self.frame += 1;
        self.counter = 5; // ~6 frames between steps
    }

    // ── Split ───────────────────────────────────────────────────────

    fn tick_split(&mut self) {
        // Split wipe: 9 steps, ~6 frames between steps. Each step
        // tile-COPIES rows/columns one tile AWAY from the center, so the
        // overworld visibly SPLITS apart; the freed center row/column is
        // filled with tile $FF.
        if self.counter > 0 {
            self.counter -= 1;
            return;
        }
        let step = self.frame as usize;
        let w = self.width_tiles;
        let h = self.height_tiles;
        if step >= h / 2 {
            self.fill_black();
            self.done = true;
            return;
        }

        let rmid = h / 2; // 9
        let cmid = w / 2; // 10

        // Vertical pass: bottom half rows shift DOWN one row
        // (rows 9..16 copied into 10..17), top half rows shift UP one row
        // (rows 1..8 copied into 0..7).
        for y in ((rmid + 1)..h).rev() {
            for x in 0..w {
                self.copy_tile(x, y - 1, x, y);
            }
        }
        for y in 0..(rmid - 1) {
            for x in 0..w {
                self.copy_tile(x, y + 1, x, y);
            }
        }
        // Freed center rows are blacked.
        for x in 0..w {
            self.set_tile(x, rmid - 1);
            self.set_tile(x, rmid);
        }

        // Horizontal pass: right half cols shift RIGHT one col
        // (cols 10..18 copied into 11..19), left half cols shift LEFT one
        // col (cols 1..9 copied into 0..8).
        for x in ((cmid + 1)..w).rev() {
            for y in 0..h {
                self.copy_tile(x - 1, y, x, y);
            }
        }
        for x in 0..(cmid - 1) {
            for y in 0..h {
                self.copy_tile(x + 1, y, x, y);
            }
        }
        // Freed center columns are blacked.
        for y in 0..h {
            self.set_tile(cmid - 1, y);
            self.set_tile(cmid, y);
        }

        self.frame += 1;
        self.counter = 5; // 6 frames between steps (3 + 3)
    }

    // ── Helpers ─────────────────────────────────────────────────────

    fn set_tile(&mut self, x: usize, y: usize) {
        if x < self.width_tiles && y < self.height_tiles {
            self.tiles[y * self.width_tiles + x] = BLACK_TILE;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rgba;
    use dotzuki_engine::render_config::RenderConfig;

    #[test]
    fn compact_snapshots_restore_palette_and_match_every_wipe_step() {
        use BattleTransitionKind::*;
        for (width, height) in [(157u32, 141u32), (160, 144)] {
            let config = RenderConfig::new(width, height);
            let mut source = crate::LinearRgbaIndexedFrameBuffer::new(config, Rgba::WHITE);
            for (i, pixel) in source.indices_mut().iter_mut().enumerate() {
                *pixel = ((i.wrapping_mul(17) ^ (i >> 3) ^ (i >> 7)) & 3) as u8;
            }
            source.apply_bgp(0x1b);
            let snapshot = CompactTransitionSnapshot::capture(&source);
            assert_eq!(
                snapshot.packed_len(),
                (width as usize * height as usize).div_ceil(4)
            );
            let standard =
                crate::LinearRgbaIndexedFrameBuffer::new(RenderConfig::new(160, 144), Rgba::BLACK);
            assert_eq!(
                CompactTransitionSnapshot::capture(&standard).packed_len(),
                5760
            );
            let mut actual = crate::LinearRgbaIndexedFrameBuffer::new(config, Rgba::BLACK);
            snapshot.restore(&mut actual);
            assert_eq!(source.indices(), actual.indices());
            assert_eq!(source.display_palette(), actual.display_palette());
            actual.reset_palette();
            let dest_palette = *actual.display_palette();
            let mut indexed = crate::LinearRgbaIndexedFrameBuffer::new(config, Rgba::BLACK);
            let mut expected = crate::LinearRgbaIndexedFrameBuffer::new(config, Rgba::BLACK);
            for kind in [
                DoubleCircle,
                Spiral { outward: false },
                Spiral { outward: true },
                Circle,
                SpiralTrainerStronger,
                HorizontalStripes,
                Shrink,
                VerticalStripes,
                Split,
            ] {
                let mut wipe = BattleTransitionState::new(kind, 20, 18);
                for _ in 0..600 {
                    expected.indices_mut().copy_from_slice(source.indices());
                    indexed.indices_mut().copy_from_slice(source.indices());
                    for (i, &tile) in wipe.tiles.iter().enumerate() {
                        let (tx, ty) = (i % 20, i / 20);
                        if tile != 0 {
                            expected.tile_black(tx, ty);
                        } else {
                            let (sx, sy) = wipe.src[i];
                            expected.tile_copy(tx, ty, &source, sx as usize, sy as usize);
                        }
                    }
                    let black = wipe.all_black();
                    assert_eq!(wipe.render(&source, &mut indexed), black);
                    assert_eq!(indexed.indices(), expected.indices(), "{kind:?}");
                    assert_eq!(snapshot.render(&wipe, &mut actual), black);
                    assert_eq!(actual.indices(), expected.indices(), "{kind:?}");
                    assert_eq!(*actual.display_palette(), dest_palette);
                    if wipe.is_done() {
                        break;
                    }
                    wipe.tick();
                }
                assert!(wipe.is_done(), "{kind:?}");
            }
            // Different row strides and an odd output tail exercise clipped expansion.
            for (w, h) in [(8, 5), (163, 146)] {
                let mut clipped =
                    crate::LinearRgbaIndexedFrameBuffer::new(RenderConfig::new(w, h), Rgba::BLACK);
                snapshot.restore(&mut clipped);
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let expected = if x < width as usize && y < height as usize {
                            source.indices()[y * width as usize + x]
                        } else {
                            3
                        };
                        assert_eq!(clipped.indices()[y * w as usize + x], expected);
                    }
                }
            }
        }
    }

    #[test]
    fn indexed_tile_rows_clip_both_origins_and_preserve_the_other_bits() {
        use crate::palette::{ColorIndex, GbaColor};
        fn check<const LINEAR: bool>() {
            let mut src =
                crate::IndexedFrameBuffer::<GbaColor, LINEAR>::new(13, 11, GbaColor::from_u8(0));
            for y in 0..11 {
                for x in 0..13 {
                    src.set_pixel(x, y, GbaColor::from_u8((x + y * 3) as u8));
                }
            }
            for (tx, ty, sx, sy, count) in [
                (0, 0, 1, 1, 1),
                (1, 1, 0, 0, 1),
                (0, 0, 0, 0, 1),
                (0, 0, 0, 0, 3),
                (99, 99, 0, 0, 1),
                (0, 0, usize::MAX, 0, 1),
            ] {
                let clear = GbaColor::from_u8(15);
                let mut dst = crate::IndexedFrameBuffer::<GbaColor, LINEAR>::new(11, 13, clear);
                let mut expected = dst.clone();
                // Reference each source pixel independently, including clipped spans.
                for dy in 0..8 {
                    for dx in 0..(8 * count) {
                        let x = sx.saturating_mul(8usize).saturating_add(dx);
                        let y = sy * 8 + dy;
                        if x < src.width() && y < src.height() {
                            let pixel = src.get_pixel(x as u32, y as u32).unwrap();
                            expected.set_pixel((tx * 8 + dx) as u32, (ty * 8 + dy) as u32, pixel);
                        }
                    }
                }
                dst.copy_run(tx, ty, &src, sx, sy, count);
                for y in 0..13 {
                    for x in 0..11 {
                        assert_eq!(dst.get_pixel(x, y), expected.get_pixel(x, y));
                    }
                }
            }
        }
        check::<true>();
        check::<false>();
    }

    fn tile_is_black(state: &BattleTransitionState, x: usize, y: usize) -> bool {
        state.tiles[y * state.width_tiles + x] != 0
    }

    fn src_of(state: &BattleTransitionState, x: usize, y: usize) -> (u8, u8) {
        state.src[y * state.width_tiles + x]
    }

    #[test]
    fn outward_spiral_starts_by_turning_into_the_unfilled_left_cell() {
        let mut state =
            BattleTransitionState::new(BattleTransitionKind::Spiral { outward: true }, 20, 18);
        state.tick();
        for (x, y) in [(10, 9), (9, 9), (9, 10)] {
            assert!(tile_is_black(&state, x, y));
        }
        assert!(!tile_is_black(&state, 10, 10));
        assert!(!tile_is_black(&state, 11, 10));
        state.tick();
        for (x, y) in [(10, 10), (11, 10), (11, 9)] {
            assert!(tile_is_black(&state, x, y));
        }
    }

    #[test]
    fn outward_spiral_finishes_at_the_fixed_batch_count() {
        for kind in [
            BattleTransitionKind::Spiral { outward: true },
            BattleTransitionKind::SpiralTrainerStronger,
        ] {
            let mut state = BattleTransitionState::new(kind, 20, 18);
            for _ in 0..119 {
                state.tick();
                assert!(!state.is_done());
            }
            state.tick();
            assert!(state.is_done());
            assert!(state.all_black());
            state.tick();
            assert!(state.all_black());
        }
    }

    #[test]
    fn test_battle_transition_state_new() {
        let state = BattleTransitionState::new(BattleTransitionKind::Circle, 20, 18);
        assert_eq!(state.tiles.len(), 360); // width_tiles * height_tiles
        assert_eq!(state.width_tiles, 20);
        assert_eq!(state.height_tiles, 18);
        assert!(!state.is_done());
        // Source map starts as the identity.
        assert_eq!(src_of(&state, 5, 7), (5, 7));
    }

    #[test]
    fn test_battle_transition_state_set_tile() {
        let mut state = BattleTransitionState::new(BattleTransitionKind::Circle, 20, 18);
        state.set_tile(0, 0);
        assert_eq!(state.tiles[0], 1); // BLACK_TILE at index 0
    }

    // ── Circle arc rendering ──────────────────────────────────────

    #[test]
    fn test_circle_first_arc_entry() {
        // First HalfCircle1 entry: (CIRCLE_RIGHT, CircleData1, 18, 6),
        // quadrant_y=0 (rows step down). CircleData1 = fill 2 / skip 3 /
        // fill 5 / skip 4 / fill 9 / end.
        let mut state = BattleTransitionState::new(BattleTransitionKind::Circle, 20, 18);
        state.tick();
        // Row 6: fill 2 from (18,6) rightward → (18,6), (19,6)
        assert!(tile_is_black(&state, 18, 6));
        assert!(tile_is_black(&state, 19, 6));
        assert!(!tile_is_black(&state, 17, 6));
        // Row 7: row start 18, skip 3 → fill 5 from (15,7) → 15..=19
        assert!(tile_is_black(&state, 15, 7));
        assert!(tile_is_black(&state, 19, 7));
        assert!(!tile_is_black(&state, 14, 7));
        // Row 8: row start 15, skip 4 → fill 9 from (11,8) → 11..=19
        assert!(tile_is_black(&state, 11, 8));
        assert!(tile_is_black(&state, 19, 8));
        assert!(!tile_is_black(&state, 10, 8));
        // Nothing else yet.
        assert!(!tile_is_black(&state, 0, 0));
        assert!(!tile_is_black(&state, 10, 10));
        assert!(!state.is_done());
    }

    #[test]
    fn test_double_circle_first_tick_draws_both_halves() {
        // DoubleCircle draws one entry from EACH half per step.
        let mut state = BattleTransitionState::new(BattleTransitionKind::DoubleCircle, 20, 18);
        state.tick();
        // Top-half entry: (CIRCLE_RIGHT, CircleData1, 18, 6) — same as Circle.
        assert!(tile_is_black(&state, 18, 6));
        assert!(tile_is_black(&state, 15, 7));
        assert!(tile_is_black(&state, 11, 8));
        // Bottom-half entry: (CIRCLE_LEFT, CircleData1, 1, 11), rows step UP.
        // Row 11: fill 2 leftward from (1,11) → (1,11), (0,11)
        assert!(tile_is_black(&state, 1, 11));
        assert!(tile_is_black(&state, 0, 11));
        assert!(!tile_is_black(&state, 2, 11));
        // Row 10: row start 1, skip 3 (toward center = +x for LEFT) → fill 5
        // leftward from (4,10) → 0..=4
        assert!(tile_is_black(&state, 4, 10));
        assert!(tile_is_black(&state, 0, 10));
        assert!(!tile_is_black(&state, 5, 10));
        // Row 9: row start 4, skip 4 → fill 9 leftward from (8,9) → 0..=8
        assert!(tile_is_black(&state, 8, 9));
        assert!(tile_is_black(&state, 0, 9));
        assert!(!tile_is_black(&state, 9, 9));
    }

    #[test]
    fn test_circle_completes_fully_black() {
        // 20 arc entries (10 per half) × 3 frames per entry.
        let mut state = BattleTransitionState::new(BattleTransitionKind::Circle, 20, 18);
        let mut ticks = 0;
        while !state.is_done() && ticks < 120 {
            state.tick();
            ticks += 1;
        }
        assert!(state.is_done());
        assert!(ticks <= 20 * 3, "took {ticks} ticks");
        assert!(state.all_black());
    }

    #[test]
    fn test_double_circle_completes_fully_black() {
        // 10 steps (both halves simultaneously) × 3 frames per step.
        let mut state = BattleTransitionState::new(BattleTransitionKind::DoubleCircle, 20, 18);
        let mut ticks = 0;
        while !state.is_done() && ticks < 60 {
            state.tick();
            ticks += 1;
        }
        assert!(state.is_done());
        assert!(ticks <= 10 * 3, "took {ticks} ticks");
        assert!(state.all_black());
    }

    // ── Shrink / Split tile copies ───────────────────────────────

    #[test]
    fn test_shrink_first_step_compresses_toward_center() {
        let mut state = BattleTransitionState::new(BattleTransitionKind::Shrink, 20, 18);
        state.tick();
        // Freed outer rows/columns are black.
        for x in 0..20 {
            assert!(tile_is_black(&state, x, 0), "row 0, col {x}");
            assert!(tile_is_black(&state, x, 17), "row 17, col {x}");
        }
        for y in 0..18 {
            assert!(tile_is_black(&state, 0, y), "col 0, row {y}");
            assert!(tile_is_black(&state, 19, y), "col 19, row {y}");
        }
        // Interior shifts one tile toward the center — vertically first,
        // then horizontally on the shifted content (original order: vertical
        // top/bottom, then horizontal left/right). So dest (5,1) shows the
        // tile that was at (4,0): up one row, then left one column.
        assert_eq!(src_of(&state, 5, 1), (4, 0));
        assert_eq!(src_of(&state, 5, 8), (4, 7));
        assert_eq!(src_of(&state, 5, 9), (4, 10));
        assert_eq!(src_of(&state, 5, 16), (4, 17));
        assert_eq!(src_of(&state, 1, 5), (0, 4));
        assert_eq!(src_of(&state, 9, 5), (8, 4));
        assert_eq!(src_of(&state, 10, 5), (11, 4));
        assert_eq!(src_of(&state, 18, 5), (19, 4));
        assert!(!state.is_done());
    }

    #[test]
    fn test_split_first_step_pushes_away_from_center() {
        let mut state = BattleTransitionState::new(BattleTransitionKind::Split, 20, 18);
        state.tick();
        // Freed CENTER rows/columns are black.
        for x in 0..20 {
            assert!(tile_is_black(&state, x, 8), "row 8, col {x}");
            assert!(tile_is_black(&state, x, 9), "row 9, col {x}");
        }
        for y in 0..18 {
            assert!(tile_is_black(&state, 9, y), "col 9, row {y}");
            assert!(tile_is_black(&state, 10, y), "col 10, row {y}");
        }
        // Interior shifts one tile AWAY from the center — vertically first,
        // then horizontally on the shifted content (same ordering as
        // Shrink). Dest (5,0) shows the tile that was at (6,1): down one
        // row, then right one column.
        assert_eq!(src_of(&state, 5, 0), (6, 1));
        assert_eq!(src_of(&state, 5, 7), (6, 8));
        assert_eq!(src_of(&state, 5, 10), (6, 9));
        assert_eq!(src_of(&state, 5, 17), (6, 16));
        assert_eq!(src_of(&state, 0, 5), (1, 6));
        assert_eq!(src_of(&state, 8, 5), (9, 6));
        assert_eq!(src_of(&state, 11, 5), (10, 6));
        assert_eq!(src_of(&state, 19, 5), (18, 6));
        assert!(!state.is_done());
    }

    #[test]
    fn test_shrink_completes_fully_black() {
        // 9 steps × 6 frames between steps.
        let mut state = BattleTransitionState::new(BattleTransitionKind::Shrink, 20, 18);
        let mut ticks = 0;
        while !state.is_done() && ticks < 120 {
            state.tick();
            ticks += 1;
        }
        assert!(state.is_done());
        assert!(ticks <= 9 * 6 + 1, "took {ticks} ticks");
        assert!(state.all_black());
    }

    #[test]
    fn test_split_completes_fully_black() {
        let mut state = BattleTransitionState::new(BattleTransitionKind::Split, 20, 18);
        let mut ticks = 0;
        while !state.is_done() && ticks < 120 {
            state.tick();
            ticks += 1;
        }
        assert!(state.is_done());
        assert!(ticks <= 9 * 6 + 1, "took {ticks} ticks");
        assert!(state.all_black());
    }

    #[test]
    fn test_shrink_render_copies_source_pixels() {
        // The render must blit the SHIFTED overworld content, not a mask.
        let mut state = BattleTransitionState::new(BattleTransitionKind::Shrink, 20, 18);
        let mut source = FrameBuffer::new(RenderConfig::new(160, 144), Rgba::BLACK);
        // Paint every tile a distinct shade: tile (x,y) → gray value x+y*20.
        for ty in 0..18usize {
            for tx in 0..20usize {
                let v = (tx + ty * 20) as u8;
                for dy in 0..8usize {
                    for dx in 0..8usize {
                        let off = ((ty * 8 + dy) * 160 + (tx * 8 + dx)) * 4;
                        source.data[off] = v;
                        source.data[off + 1] = v;
                        source.data[off + 2] = v;
                        source.data[off + 3] = 255;
                    }
                }
            }
        }
        state.tick(); // one shrink step
        let mut dest = FrameBuffer::new(RenderConfig::new(160, 144), Rgba::BLACK);
        state.render(&source, &mut dest);
        // Tile (5,1) now shows source tile (4,0) → value 4.
        let off = ((1 * 8 + 3) * 160 + (5 * 8 + 3)) * 4;
        assert_eq!(dest.data[off], 4);
        // Tile (0,0) is black.
        assert_eq!(dest.data[0], 0);
        // Tile (5,10) shows source tile (4,11) → value 4 + 11*20.
        let off2 = ((10 * 8 + 3) * 160 + (5 * 8 + 3)) * 4;
        assert_eq!(dest.data[off2], (4 + 11 * 20) as u8);
    }
}
