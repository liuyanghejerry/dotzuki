//! Window-space UI independent of the pixel world. The display list is also
//! the hit tree: hosts must paint its clipped bounds, in order, and return
//! window coordinates. Text uses logical font sizes, never world zoom.
use crate::layout_engine::types::{DataContext, LocalizedValue, Visibility};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotzuki_engine::{
    interaction::{Kind, Target},
    viewport::{contains, intersect, overlaps, Rect, Viewport},
};
use serde::{Deserialize, Serialize};

#[cfg(not(target_os = "none"))]
pub mod typography;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(untagged)]
pub enum Length {
    Units(f32),
    Relative(String),
    #[default]
    Auto,
}
impl Length {
    fn resolve(&self, total: f32, scale: f32) -> Option<f32> {
        let n = match self {
            Self::Units(u) => u * scale,
            Self::Relative(s) => s.strip_suffix('%')?.parse::<f32>().ok()? * total / 100.,
            Self::Auto => return None,
        };
        n.is_finite().then_some(n.clamp(0., 65536.))
    }
}
#[derive(Clone, Debug, Deserialize, Default)]
#[serde(untagged)]
enum Edges {
    Uniform(f32),
    Axes([f32; 2]),
    Three([f32; 3]),
    Sides([f32; 4]),
    #[default]
    Zero,
}
impl Edges {
    fn inset(&self, [x, y, w, h]: Rect, s: f32) -> Rect {
        let [t, r, b, l] = match self {
            Self::Uniform(v) => [*v; 4],
            Self::Axes([y, x]) => [*y, *x, *y, *x],
            Self::Three([t, x, b]) => [*t, *x, *b, *x],
            Self::Sides(e) => *e,
            Self::Zero => [0.; 4],
        }
        .map(|n| n.clamp(0., 65536.) * s);
        [x + l, y + t, (w - r - l).max(0.), (h - b - t).max(0.)]
    }
}

/// Gesture bindings produce symbolic names. Hosts never evaluate code from
/// the layout. The runner maps standard names and exposes the others to games.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Actions {
    #[serde(rename = "onClick")]
    pub tap: String,
    pub on_hold: String,
    pub on_swipe: String,
    pub on_drag: String,
    pub on_pinch: String,
}
impl Actions {
    pub fn binding(&self, kind: Kind) -> &str {
        match kind {
            Kind::Tap => &self.tap,
            Kind::LongPress => &self.on_hold,
            Kind::Swipe => &self.on_swipe,
            Kind::Drag | Kind::DragStart | Kind::DragEnd => &self.on_drag,
            Kind::Pinch | Kind::PinchStart | Kind::PinchEnd => &self.on_pinch,
            Kind::Cancel => "",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Node {
    pub id: String,
    pub region: String,
    #[serde(rename = "type")]
    kind: String,
    layout: String,
    direction: String,
    anchor: String,
    x: f32,
    y: f32,
    width: Length,
    height: Length,
    min_width: f32,
    max_width: f32,
    min_touch: f32,
    #[serde(rename = "flexGrow", alias = "flex_grow")]
    grow: f32,
    columns: f32,
    gap: f32,
    padding: Edges,
    margin: Edges,
    value: LocalizedValue,
    font: String,
    font_size: f32,
    line_spacing: f32,
    color: String,
    background: String,
    align: String,
    visible: Visibility,
    when: String,
    interactive: bool,
    modal: bool,
    #[serde(flatten)]
    actions: Actions,
    children: Vec<Node>,
}

#[derive(Default, Debug, Deserialize)]
pub struct Document {
    #[serde(default)]
    #[serde(rename = "responsive")]
    pub roots: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Widget {
    pub id: String,
    pub bounds: Rect,
    pub content: Rect,
    pub text: String,
    pub font: String,
    pub size: f32,
    pub spacing: f32,
    pub align: String,
    pub color: String,
    pub background: String,
    pub interactive: bool,
    pub modal: bool,
    pub actions: Actions,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    pub kind: &'static str,
    pub id: String,
    pub other: Option<String>,
}

#[derive(Default, Debug, PartialEq, Serialize)]
pub struct DisplayList {
    pub widgets: Vec<Widget>,
    pub issues: Vec<Issue>,
}

impl DisplayList {
    /// Start a new window layer, or append another screen in mounting order.
    pub fn append(&mut self, doc: &Document, v: Viewport, ctx: &DataContext) {
        if !v.valid() {
            return;
        }
        for root in &doc.roots {
            let Some(r) = v.region(&root.region) else {
                continue;
            };
            if root.show(v, ctx, r) {
                self.place(root, root.anchored(r, v.ui_scale), r, v, ctx);
            }
        }
    }
    pub fn hit(&self, v: Viewport, x: f32, y: f32) -> Target {
        if !v.interactive(x, y) {
            return Target::Blocked;
        }
        for (i, w) in self.widgets.iter().enumerate().rev() {
            if w.interactive && contains(w.bounds, x, y) {
                return Target::Ui(i as u64);
            }
            if w.modal {
                return Target::Blocked;
            }
        }
        Target::World
    }
    fn issue(&mut self, kind: &'static str, id: &str, other: Option<String>) {
        if self.issues.len() < 512 {
            self.issues.push(Issue {
                kind,
                id: id.into(),
                other,
            });
        }
    }
    fn place(&mut self, n: &Node, slot: Rect, clip: Rect, v: Viewport, ctx: &DataContext) {
        let s = v.ui_scale;
        let mut r = n.margin.inset(slot, s);
        let id = if n.id.is_empty() {
            format!("{}-{}", n.kind, self.widgets.len() + 1)
        } else {
            n.id.clone()
        };
        let mut interactive = n.clickable();
        let min = n.minimum(s);
        if interactive {
            r[2] = r[2].max(min);
            r[3] = r[3].max(min);
        }
        let bounds = intersect(r, clip);
        if r[2] > bounds[2] + 0.01 || r[3] > bounds[3] + 0.01 {
            self.issue("overflow", &id, None);
        }
        if bounds[2] <= 0. || bounds[3] <= 0. {
            return;
        }
        if interactive && (bounds[2] + 0.01 < min || bounds[3] + 0.01 < min) {
            self.issue("small_target", &id, None);
        }
        // A modal attached to a read-only pane must not disable the only
        // controls that remain reachable after the device folds.
        let read_only = v.tabletop && overlaps(bounds, v.scene);
        if (interactive || n.modal) && read_only {
            self.issue("read_only", &id, None);
            interactive = false;
        }
        if interactive {
            for other in self
                .widgets
                .iter()
                .filter(|w| w.interactive && overlaps(w.bounds, bounds))
            {
                if self.issues.len() >= 512 {
                    break;
                }
                self.issues.push(Issue {
                    kind: "overlap",
                    id: id.clone(),
                    other: Some(other.id.clone()),
                });
            }
        }
        let content = n.padding.inset(bounds, s);
        let text = ctx.resolve(n.value.get(ctx.lang()));
        let size = if n.font_size > 0. { n.font_size } else { 18. } * s;
        self.widgets.push(Widget {
            id,
            bounds,
            content,
            text,
            font: n.font.clone(),
            size: size.clamp(4., 512.),
            spacing: n.line_spacing.clamp(0., 512.) * s,
            align: n.align.clone(),
            color: n.color.clone(),
            background: n.background.clone(),
            interactive,
            modal: n.modal && !read_only,
            actions: n.actions.clone(),
        });
        let children: Vec<_> = n
            .children
            .iter()
            .filter(|c| c.show(v, ctx, content))
            .collect();
        if children.is_empty() {
            return;
        }
        let gap = n.gap.clamp(0., 65536.) * s;
        let [x, y, w, h] = content;
        match n.layout.as_str() {
            "grid" => {
                let cols = (n.columns as usize).clamp(1, 128);
                let rows = children.len().div_ceil(cols);
                let cw = ((w + gap) / cols as f32 - gap).max(0.);
                let ch = ((h + gap) / rows as f32 - gap).max(0.);
                for (i, child) in children.into_iter().enumerate() {
                    let cell = [
                        x + (i % cols) as f32 * (cw + gap),
                        y + (i / cols) as f32 * (ch + gap),
                        cw,
                        ch,
                    ];
                    self.place(child, child.anchored(cell, s), content, v, ctx);
                }
            }
            "flex" | "row" | "column" => {
                let axis = usize::from(
                    n.layout == "column" || n.layout == "flex" && n.direction == "column",
                );
                let available = content[axis + 2];
                let mut free = available - gap * (children.len() - 1) as f32;
                let mut weight = 0.;
                let mut spans = Vec::new();
                for child in &children {
                    let fixed = if axis == 0 {
                        &child.width
                    } else {
                        &child.height
                    };
                    let size = fixed.resolve(available, s);
                    let grow = if size.is_none() && child.grow == 0. {
                        1.
                    } else {
                        child.grow.clamp(0., 65536.)
                    };
                    let base = size.unwrap_or(0.).max(child.minimum(s));
                    free -= base;
                    weight += grow;
                    spans.push((base, grow));
                }
                let mut cursor = content[axis];
                for (child, (base, grow)) in children.into_iter().zip(spans) {
                    let mut cell = content;
                    cell[axis] = cursor;
                    cell[axis + 2] = base
                        + if weight > 0. {
                            free.max(0.) * grow / weight
                        } else {
                            0.
                        };
                    let mut rect = child.anchored(cell, s);
                    rect[axis] = cell[axis];
                    rect[axis + 2] = cell[axis + 2];
                    self.place(child, rect, content, v, ctx);
                    cursor += cell[axis + 2] + gap;
                }
            }
            _ => {
                for child in children {
                    self.place(child, child.anchored(content, s), content, v, ctx);
                }
            }
        }
    }
}

impl Node {
    fn clickable(&self) -> bool {
        self.interactive || self.actions != Actions::default()
    }
    fn minimum(&self, s: f32) -> f32 {
        if self.clickable() {
            (self.min_touch.clamp(0., 65536.) * s).max(44.)
        } else {
            0.
        }
    }
    fn show(&self, v: Viewport, ctx: &DataContext, region: Rect) -> bool {
        self.visible.eval(ctx)
            && region[2] >= self.min_width
            && (self.max_width <= 0. || region[2] <= self.max_width)
            && match self.when.as_str() {
                "portrait" => v.height >= v.width,
                "landscape" => v.width > v.height,
                "tabletop" => v.tabletop,
                "wide" => region[2] > region[3],
                "compact" => region[2] <= region[3],
                _ => true,
            }
    }
    fn anchored(&self, [x, y, w, h]: Rect, s: f32) -> Rect {
        let cw = self.width.resolve(w, s).unwrap_or(w).max(self.minimum(s));
        let ch = self.height.resolve(h, s).unwrap_or(h).max(self.minimum(s));
        let ax = if self.anchor.contains("right") {
            1.
        } else if matches!(self.anchor.as_str(), "top" | "bottom" | "center") {
            0.5
        } else {
            0.
        };
        let ay = if self.anchor.contains("bottom") {
            1.
        } else if matches!(self.anchor.as_str(), "left" | "right" | "center") {
            0.5
        } else {
            0.
        };
        [
            x + (w - cw) * ax + self.x * s,
            y + (h - ch) * ay + self.y * s,
            cw,
            ch,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn layout(v: Viewport, nodes: serde_json::Value) -> DisplayList {
        let doc = serde_json::from_value(json!({"responsive":nodes})).unwrap();
        let mut list = DisplayList::default();
        list.append(&doc, v, &DataContext::new());
        list
    }
    #[test]
    fn grid_flex_anchor_and_clip_share_hit_positions() {
        let v = Viewport {
            scene: [10., 0., 330., 600.],
            controls: [360., 0., 350., 600.],
            ..Viewport::single(710., 600.)
        };
        let list = layout(
            v,
            json!([
                {"region":"controls","layout":"grid","columns":2,"padding":10,"gap":10,"height":80,"children":[
                    {"id":"a","onClick":"a"},{"id":"b","onClick":"b"}]},
                {"region":"scene","height":60,"anchor":"bottom","layout":"flex","children":[
                    {"width":30},{"flexGrow":2},{"flexGrow":1}]}
            ]),
        );
        assert_eq!(list.widgets[1].bounds, [370., 10., 160., 60.]);
        assert_eq!(list.widgets[5].bounds, [40., 540., 200., 60.]);
        assert_eq!(list.hit(v, 369., 30.), Target::World);
        assert_eq!(list.hit(v, 370., 30.), Target::Ui(1));
        assert_eq!(list.hit(v, 350., 30.), Target::Blocked);
        assert!(list.issues.is_empty());
    }
    #[test]
    fn diagnostics_and_read_only_tabletop() {
        let v = Viewport {
            scene: [0., 0., 400., 364.],
            controls: [0., 420., 400., 380.],
            tabletop: true,
            ..Viewport::single(400., 800.)
        };
        let list = layout(
            v,
            json!([
                {"region":"scene","onClick":"a","modal":true},
                {"region":"controls","id":"one","width":10,"height":20,"onClick":"b"},
                {"region":"controls","id":"two","width":440,"onClick":"c"}
            ]),
        );
        assert!(!list.widgets[0].modal);
        assert_eq!(list.widgets[1].bounds, [0., 420., 44., 44.]);
        assert_eq!(list.hit(v, 10., 30.), Target::Blocked);
        assert_eq!(list.hit(v, 20., 420.), Target::Ui(2));
        for kind in ["overflow", "overlap", "read_only"] {
            assert!(list.issues.iter().any(|i| i.kind == kind), "{kind}");
        }
    }
    #[test]
    fn density_changes_pixels_without_changing_layout() {
        let mut v = Viewport::single(220., 200.);
        let nodes = json!([{"region":"scene","width":60,"height":90,"font":"pixel",
            "font_size":20,"value":"你好世界","background":"#123456"}]);
        let l = layout(v, nodes.clone());
        let fonts = typography::Fonts::default();
        assert_eq!(fonts.lines(&l.widgets[0]).len(), 2);
        v.density = 2.;
        assert_eq!(l, layout(v, nodes.clone()));
        let fb = fonts.render(&l, v).unwrap();
        assert_eq!((fb.width(), fb.height()), (440, 400));
        assert_eq!(fb.get_pixel(120, 1), Some(crate::Rgba::TRANSPARENT));
        assert!(fb.data.as_chunks::<4>().0.contains(&[32, 32, 32, 255]));
        v.ui_scale = 1.5;
        assert_eq!(layout(v, nodes).widgets[0].size, 30.);
    }
}
