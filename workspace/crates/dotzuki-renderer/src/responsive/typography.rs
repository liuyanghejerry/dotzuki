//! Optional CPU compositor for a transparent UI texture. The world surface
//! keeps its own resolution. Hosts can also paint the display list natively.
use super::{DisplayList, Widget};
use crate::{embedded_font, FrameBuffer, RenderConfig, Rgba};
use ab_glyph::{point, Font, FontArc, ScaleFont};
use alloc::string::String;
use alloc::vec::Vec;
use dotzuki_engine::viewport::{Rect, Viewport};

#[derive(Default)]
pub struct Fonts(Vec<(String, FontArc)>);

impl Fonts {
    /// Register project fonts in fallback order. "pixel" always uses the
    /// embedded bitmap. Missing glyphs in all outline faces also fall back.
    pub fn register(&mut self, name: String, data: Vec<u8>) -> bool {
        let Ok(font) = FontArc::try_from_vec(data) else {
            return false;
        };
        self.0.push((name, font));
        true
    }
    fn face(&self, name: &str, ch: char) -> Option<&FontArc> {
        if name == "pixel" {
            return None;
        }
        self.0
            .iter()
            .filter(|(n, _)| n == name)
            .chain(self.0.iter().filter(|(n, _)| n != name))
            .find(|(_, f)| f.glyph_id(ch).0 != 0)
            .map(|(_, f)| f)
    }
    fn advance(&self, w: &Widget, ch: char) -> f32 {
        if let Some(face) = self.face(&w.font, ch) {
            face.as_scaled(w.size).h_advance(face.glyph_id(ch))
        } else {
            embedded_font::char_advance(ch) as f32 * w.size / 10.
        }
    }
    /// Reflow in logical units so changing device density never changes the
    /// number of lines. Explicit newlines are retained. Split overlong words
    /// and scripts without spaces at glyph boundaries.
    pub fn lines(&self, w: &Widget) -> Vec<(String, f32)> {
        let mut lines = Vec::new();
        let limit = w.content[2];
        for para in w.text.split('\n') {
            let mut line = String::new();
            let mut width = 0.;
            for word in para.split_inclusive(char::is_whitespace) {
                let len = word.chars().map(|ch| self.advance(w, ch)).sum::<f32>();
                if width > 0. && width + len > limit && len <= limit {
                    lines.push((core::mem::take(&mut line), width));
                    width = 0.;
                }
                for ch in word.chars() {
                    let dx = self.advance(w, ch);
                    if width > 0. && width + dx > limit {
                        lines.push((core::mem::take(&mut line), width));
                        width = 0.;
                    }
                    line.push(ch);
                    width += dx;
                }
            }
            lines.push((line, width));
        }
        lines
    }
    /// Allocate the UI plane only when requested. Bound allocations even for
    /// bad host metrics. The caller can cache it by display list revision.
    pub fn render(&self, list: &DisplayList, v: Viewport) -> Option<FrameBuffer> {
        if !v.valid() {
            return None;
        }
        let d = v.density;
        let width = (v.width * d).ceil() as u32;
        let height = (v.height * d).ceil() as u32;
        if u64::from(width) * u64::from(height) > 16_777_216 {
            return None;
        }
        let mut fb = FrameBuffer::new(RenderConfig::new(width, height), Rgba::TRANSPARENT);
        for w in &list.widgets {
            if let Some(fill) = color(&w.background) {
                let [x, y, r, b] = edges(w.bounds, d);
                fb.fill_rect(x, y, r - x, b - y, fill);
            }
            if w.text.is_empty() || w.content[2] <= 0. || w.content[3] <= 0. {
                continue;
            }
            let [left, top, right, bottom] = edges(w.content, d);
            let ink = color(&w.color).unwrap_or(Rgba::INK_BLACK);
            let mut y = w.content[1] * d;
            let size = w.size * d;
            for (line, width) in self.lines(w) {
                if y >= bottom as f32 {
                    break;
                }
                let mut x = (w.content[0]
                    + (w.content[2] - width).max(0.)
                        * match w.align.as_str() {
                            "center" => 0.5,
                            "right" => 1.,
                            _ => 0.,
                        })
                    * d;
                for ch in line.chars() {
                    if x >= right as f32 {
                        break;
                    }
                    let mut paint = |px: i32, py: i32, coverage: f32| {
                        let (px, py) = (px as u32, py as u32);
                        if px < left || px >= right || py < top || py >= bottom {
                            return;
                        }
                        let Some(dst) = fb.get_pixel(px, py) else {
                            return;
                        };
                        let over = coverage * ink.a as f32 / 255.;
                        let under = dst.a as f32 / 255. * (1. - over);
                        let a = over + under;
                        if a <= 0. {
                            return;
                        }
                        let mix =
                            |s: u8, t: u8| ((s as f32 * over + t as f32 * under) / a).round() as u8;
                        fb.set_pixel(
                            px,
                            py,
                            Rgba::new(
                                mix(ink.r, dst.r),
                                mix(ink.g, dst.g),
                                mix(ink.b, dst.b),
                                (a * 255.).round() as u8,
                            ),
                        );
                    };
                    if let Some(face) = self.face(&w.font, ch) {
                        let glyph = face.glyph_id(ch).with_scale_and_position(
                            size,
                            point(x, y + face.as_scaled(size).ascent()),
                        );
                        if let Some(g) = face.outline_glyph(glyph) {
                            let p = g.px_bounds().min;
                            g.draw(|u, v, a| {
                                paint(p.x as i32 + u as i32, p.y as i32 + v as i32, a)
                            });
                        }
                    } else {
                        // Map bitmap edges instead of rounding the scale per
                        // character, which would drift away from layout widths.
                        embedded_font::visit_pixels(ch, |u, v| {
                            let edge = |p: f32, i: u32| (p + i as f32 * size / 10.).round() as i32;
                            for py in edge(y, v)..edge(y, v + 1) {
                                for px in edge(x, u)..edge(x, u + 1) {
                                    paint(px, py, 1.);
                                }
                            }
                        });
                    }
                    x += self.advance(w, ch) * d;
                }
                y += (w.size + w.spacing) * d;
            }
        }
        Some(fb)
    }
}

fn edges([x, y, w, h]: Rect, d: f32) -> [u32; 4] {
    [x, y, x + w, y + h].map(|n| (n * d).round() as u32)
}

fn color(s: &str) -> Option<Rgba> {
    let hex = s.strip_prefix('#')?;
    let n = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(Rgba::rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)),
        8 => Some(Rgba::new(
            (n >> 24) as u8,
            (n >> 16) as u8,
            (n >> 8) as u8,
            n as u8,
        )),
        _ => None,
    }
}
