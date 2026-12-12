//! Platform-independent window geometry, supplied by a host in logical units.
//! A host chooses safe panes. Input and painting share the same transform.

pub type Rect = [f32; 4];

/// Half-open rectangles in logical units for paint, hit testing and diagnostics.
pub fn contains([x, y, w, h]: Rect, px: f32, py: f32) -> bool {
    x <= px && px < x + w && y <= py && py < y + h
}
pub fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    [
        x,
        y,
        ((a[0] + a[2]).min(b[0] + b[2]) - x).max(0.),
        ((a[1] + a[3]).min(b[1] + b[3]) - y).max(0.),
    ]
}

pub fn overlaps(a: Rect, b: Rect) -> bool {
    let r = intersect(a, b);
    r[2] > 0. && r[3] > 0.
}

/// Fit a pixel surface without changing its aspect ratio.
pub fn fit([x, y, w, h]: Rect, width: f32, height: f32) -> Rect {
    if width <= 0. || height <= 0. {
        return [0.; 4];
    }
    let s = (w / width).min(h / height);
    [
        x + (w - width * s) * 0.5,
        y + (h - height * s) * 0.5,
        width * s,
        height * s,
    ]
}

pub fn to_surface(bounds: Rect, x: f32, y: f32, width: f32, height: f32) -> Option<(f32, f32)> {
    contains(bounds, x, y).then(|| {
        (
            (x - bounds[0]) * width / bounds[2],
            (y - bounds[1]) * height / bounds[3],
        )
    })
}

/// The window includes insets so overlay and platform input origins agree.
/// Provide custom safe regions or use the shared adaptive calculation.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub scene: Rect,
    pub controls: Rect,
    #[serde(default)]
    pub details: Rect,
    #[serde(default)]
    pub tabletop: bool,
    #[serde(default = "unit")]
    pub ui_scale: f32,
    #[serde(default = "unit")]
    pub density: f32,
}
fn unit() -> f32 {
    1.
}

impl Viewport {
    pub fn single(width: f32, height: f32) -> Self {
        let scene = [0., 0., width, height];
        Self {
            width,
            height,
            scene,
            controls: scene,
            details: [0.; 4],
            tabletop: false,
            ui_scale: 1.,
            density: 1.,
        }
    }
    pub fn valid(self) -> bool {
        (1.0..=16384.).contains(&self.width)
            && (1.0..=16384.).contains(&self.height)
            && (0.25..=8.).contains(&self.density)
            && (0.5..=4.).contains(&self.ui_scale)
            && self.scene[2] > 0.
            && self.scene[3] > 0.
            && [self.scene, self.controls, self.details].iter().all(|r| {
                r.iter().all(|p| p.is_finite() && *p >= 0.)
                    && r[0] + r[2] <= self.width + 0.01
                    && r[1] + r[3] <= self.height + 0.01
            })
    }
    pub fn region(&self, name: &str) -> Option<Rect> {
        let r = match name {
            "scene" => self.scene,
            "controls" => self.controls,
            "details" => self.details,
            _ => return None,
        };
        (r[2] > 0. && r[3] > 0.).then_some(r)
    }
    pub fn interactive(&self, x: f32, y: f32) -> bool {
        if self.tabletop && contains(self.scene, x, y) {
            return false;
        }
        contains(self.controls, x, y) || contains(self.scene, x, y) || contains(self.details, x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_hits_only_visible_surface_in_safe_pane() {
        let v = Viewport {
            scene: [24., 30., 790., 270.],
            controls: [24., 320., 790., 350.],
            tabletop: true,
            ..Viewport::single(840., 700.)
        };
        assert!(v.valid());
        assert!(v.tabletop);
        assert!(!v.interactive(400., 100.) && !v.interactive(400., 308.));
        assert!(v.interactive(400., 400.));
        let scene = fit(v.scene, 320., 240.);
        assert_eq!(
            to_surface(scene, scene[0], scene[1], 320., 240.),
            Some((0., 0.))
        );
        assert_eq!(to_surface(scene, 30., 100., 320., 240.), None);
    }
}
