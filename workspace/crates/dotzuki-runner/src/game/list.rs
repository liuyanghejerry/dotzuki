//! Layout and cursor rendering shared by story, battle, shop and pause menus.
use super::{dialog_area_for, SCREEN_H, SCREEN_W};
use dotzuki_engine::render::{DirtyRegion, FrameBuffer, Rgba, TileRect, Ui};
use dotzuki_renderer::embedded_font;
use dotzuki_ui::{widgets::wrap_lines, FrameBufferPainter};
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub(crate) enum Placement {
    Corner,
    CornerWithPrompt,
    AboveDialogue,
}

const TILE: u32 = 8;
// Two tiles leave a real gutter between the pointer and the first glyph.
const LABEL_COLUMN: u32 = 2;
const ROW_STEP: u32 = 2;
pub(super) const fn box_height(lines: u32) -> u32 {
    lines * ROW_STEP + 1
}

pub(super) struct ListLayout<'a> {
    pub area: TileRect,
    lines: Cow<'a, [String]>,
    first: usize,
    visible: usize,
    selected: usize,
}

impl<'a> ListLayout<'a> {
    #[allow(dead_code)]
    pub fn new(items: &'a [String], cursor: usize, placement: Placement) -> Self {
        Self::new_for(items, cursor, placement, SCREEN_W as u32, SCREEN_H as u32)
    }

    pub fn new_for(
        items: &'a [String],
        cursor: usize,
        placement: Placement,
        screen_w: u32,
        screen_h: u32,
    ) -> Self {
        let dialog_area = dialog_area_for(screen_w, screen_h);
        let cols = (screen_w / TILE).max(16);
        let rows = (screen_h / TILE).max(12);
        let padding = 2 + LABEL_COLUMN;
        let widest = items
            .iter()
            .map(|s| embedded_font::measure_text(s))
            .max()
            .unwrap_or(0);
        let width = (widest.div_ceil(TILE) + padding).clamp(8, cols);
        let budget = (width - padding) * TILE;
        let mut lines = Cow::Borrowed(items);
        let cursor = cursor.min(items.len().saturating_sub(1));
        let mut selected = cursor;
        let mut selected_len = 1;
        if widest > budget || items.iter().any(|s| s.contains('\n')) {
            let mut wrapped = Vec::new();
            for (index, item) in items.iter().enumerate() {
                let start = wrapped.len();
                wrapped.extend(wrap_lines(item, budget as usize, usize::MAX));
                if index == cursor {
                    selected = start;
                    selected_len = wrapped.len() - start;
                }
            }
            lines = Cow::Owned(wrapped);
        }
        let available = match placement {
            Placement::Corner => rows.saturating_sub(1),
            Placement::CornerWithPrompt => dialog_area.ty.saturating_sub(1),
            Placement::AboveDialogue => dialog_area.ty,
        };
        let visible = lines
            .len()
            .min(((available.saturating_sub(1)) / ROW_STEP).max(1) as usize);
        let first = (selected + selected_len)
            .saturating_sub(visible)
            .min(selected);
        let height = box_height(visible as u32);
        let top = if matches!(placement, Placement::AboveDialogue) {
            dialog_area.ty.saturating_sub(height)
        } else {
            1
        };
        Self {
            area: TileRect::new(cols - width, top, width, height),
            lines,
            first,
            visible,
            selected,
        }
    }
}

/// Pixels underneath the cursor. Restoring them preserves labels in any font.
pub(crate) struct ListCursor {
    x: u32,
    top: u32,
    rows: usize,
    cursor_color: Rgba,
    under: [u8; 8 * 9 * 4],
    area: DirtyRegion,
}

impl ListCursor {
    fn paint(&mut self, fb: &mut FrameBuffer, row: usize) {
        self.area = DirtyRegion::empty();
        if row >= self.rows || row >= fb.height as usize / 8 {
            return;
        }
        let y = self.top + row as u32 * ROW_STEP * TILE;
        // The renderer's ▶ glyph occupies eight columns, offset one pixel down.
        self.area = DirtyRegion::new(self.x as i32, y as i32, 8, 9).clipped(fb.width, fb.height);
        fb.copy_region(self.area, &mut self.under);
        embedded_font::draw_char('▶', self.x, y, self.cursor_color, fb);
    }

    pub(super) fn move_to(&mut self, fb: &mut FrameBuffer, row: usize) -> DirtyRegion {
        let old = self.area;
        if old.present {
            let stride = old.width as usize * 4;
            for y in 0..old.height as usize {
                fb.blit_row(
                    old.x as u32,
                    old.y as u32 + y as u32,
                    &self.under[y * stride..],
                    old.width,
                );
            }
        }
        self.paint(fb, row);
        old.union(&self.area)
    }
}

#[allow(dead_code)]
pub(crate) fn draw_list(
    fb: &mut FrameBuffer,
    items: &[String],
    cursor: usize,
    placement: Placement,
    retain: bool,
) -> Option<ListCursor> {
    draw_list_themed(
        fb,
        items,
        cursor,
        placement,
        retain,
        &super::system_ui::UiTheme::classic(),
    )
}

pub(crate) fn draw_list_themed(
    fb: &mut FrameBuffer,
    items: &[String],
    cursor: usize,
    placement: Placement,
    retain: bool,
    theme: &super::system_ui::UiTheme,
) -> Option<ListCursor> {
    if items.is_empty() {
        return None;
    }
    let layout = ListLayout::new_for(items, cursor, placement, fb.width, fb.height);
    // Scrolling or wrapping can move multiple labels when the selection changes.
    let capture =
        retain && layout.visible == items.len() && matches!(layout.lines, Cow::Borrowed(_));
    let mut painter = FrameBufferPainter::new(fb).with_box_bg(theme.box_bg);
    Ui::new(&mut painter).text_box(layout.area, theme.box_border, true, |frame| {
        for (row, label) in layout
            .lines
            .iter()
            .skip(layout.first)
            .take(layout.visible)
            .enumerate()
        {
            let y = row as u32 * ROW_STEP;
            frame.label(LABEL_COLUMN, y, label, theme.box_ink);
            if !capture && layout.first + row == layout.selected {
                frame.cursor_at(0, y, theme.box_cursor);
            }
        }
    });
    if !capture {
        return None;
    }
    let mut image = ListCursor {
        x: (layout.area.tx + 1) * TILE,
        top: (layout.area.ty + 1) * TILE,
        rows: items.len(),
        cursor_color: theme.box_cursor,
        under: [0; 8 * 9 * 4],
        area: DirtyRegion::empty(),
    };
    image.paint(fb, cursor);
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotzuki_engine::render_config::RenderConfig;

    #[test]
    fn chinese_choices_keep_the_cursor_and_both_labels_in_separate_pixels() {
        let options = vec!["拆开信封".to_owned(), "给明天回信".to_owned()];
        let placement = Placement::AboveDialogue;
        let area = ListLayout::new(&options, 0, placement).area;
        let mut frame = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
        let mut cursor = draw_list(&mut frame, &options, 0, placement, true).unwrap();
        let x = (area.tx + 1) * TILE;
        let y = (area.ty + 1) * TILE;
        let label_x = x + LABEL_COLUMN * TILE;
        let before = frame.data.clone();
        let has_ink = |x0: u32, x1: u32, y0: u32, y1: u32| {
            (y0..y1).any(|py| (x0..x1).any(|px| frame.get_pixel(px, py) == Some(Rgba::INK_BLACK)))
        };
        assert!(has_ink(x, x + 8, y, y + 10));
        assert!(!has_ink(x + 8, label_x, y, y + 26));
        assert!(has_ink(label_x, label_x + 50, y, y + 11));
        assert!(!has_ink(label_x, label_x + 50, y + 12, y + 16));
        assert!(has_ink(label_x, label_x + 50, y + 16, y + 28));
        cursor.move_to(&mut frame, 1);
        for row in y..y + 28 {
            let from = ((row * frame.width + label_x) * 4) as usize;
            let to = ((row * frame.width + 320) * 4) as usize;
            assert_eq!(frame.data[from..to], before[from..to]);
        }
    }

    #[test]
    fn wrapped_choices_keep_the_selected_option_inside_the_viewport() {
        let options = vec!["长".repeat(32); 18];
        let layout = ListLayout::new(&options, 17, Placement::AboveDialogue);
        assert!(layout.lines.len() > options.len());
        assert!((layout.first..layout.first + layout.visible).contains(&layout.selected));
        assert_eq!(
            layout.area.ty + layout.area.th,
            super::super::DIALOG_AREA.ty
        );
    }
}
