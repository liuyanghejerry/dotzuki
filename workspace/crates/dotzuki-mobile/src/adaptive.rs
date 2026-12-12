//! Window layout shared by exported touch players. All distances are logical
//! window units (dp, vp, pt or CSS px). Never infer a hinge from a screen ratio.

/// A closed-open rectangle in window coordinates.
type Rect = [f32; 4];

/// Input: safe x/y/width/height, left-handed, HarmonyOS, virtual pad,
/// followed by zero, one or two active fold rectangles (x/y/width/height).
/// Output: scene, controls and optional separate description rectangles.
/// A vertical gap between scene and controls indicates a read-only upper
/// scene in tabletop posture. Hosts fit the framebuffer inside the scene
/// and invert that same fit for taps in other postures.
pub fn touch_layout(input: &[f32]) -> [f32; 12] {
    if !matches!(input.len(), 7 | 11 | 15) || !input.iter().all(|v| v.is_finite()) {
        return [0.; 12];
    }
    let mut safe = [input[0], input[1], input[2], input[3]];
    if safe[2] <= 0. || safe[3] <= 0. {
        return [0.; 12];
    }
    let left = input[4] != 0.;
    let harmony = input[5] != 0.;
    let pad = input[6] != 0.;
    let mut panes = vec![safe];
    let mut axis = None;
    for fold in input[7..].as_chunks::<4>().0 {
        if fold[2] < 0. || fold[3] < 0. || (fold[2] == 0. && fold[3] == 0.) {
            continue;
        }
        let i = usize::from(fold[2] > fold[3]); // 0 = left/right, 1 = top/bottom
        let j = 1 - i;
        if fold[j] >= safe[j] + safe[j + 2] || fold[j] + fold[j + 2] <= safe[j] {
            continue;
        }
        let mid = fold[i] + fold[i + 2] * 0.5;
        // A visible crease can be narrower than the area a thumb cannot reach.
        // Union with system bounds rather than adding margins a second time.
        let (before, after) = if harmony && i == 1 {
            (16., 40.)
        } else {
            (8., 8.)
        };
        let lo = fold[i].min(mid - before);
        let hi = (fold[i] + fold[i + 2]).max(mid + after);
        if hi <= safe[i] || lo >= safe[i] + safe[i + 2] {
            continue;
        }
        axis = Some(i);
        panes = panes
            .into_iter()
            .flat_map(|p| {
                let end = p[i] + p[i + 2];
                let mut first = p;
                let mut second = p;
                first[i + 2] = lo.min(end) - p[i];
                second[i] = p[i].max(hi);
                second[i + 2] = end - second[i];
                [first, second].into_iter().filter(move |r| r[i + 2] > 0.)
            })
            .collect();
    }
    if panes.is_empty() {
        return [0.; 12];
    }
    let largest = *panes
        .iter()
        .max_by(|a, b| (a[2] * a[3]).total_cmp(&(b[2] * b[3])))
        .unwrap();
    // A window can intersect only a sliver of a second display. Never put
    // controls in that sliver or recenter the fold within the safe rectangle.
    panes.retain(|p| p[2] >= 220. && p[3] >= 160.);
    if panes.len() >= 2 {
        let i = axis.unwrap();
        panes.sort_by(|a, b| a[i].total_cmp(&b[i]));
        if left && i == 0 {
            panes.reverse();
        }
        let controls = panes.pop().unwrap();
        let scene = panes.pop().unwrap();
        return pack(scene, controls, panes.pop().unwrap_or_default());
    }
    safe = panes.pop().unwrap_or(largest);
    let [x, y, w, h] = safe;
    let (scene, controls) = if pad && w > h {
        // Landscape play keeps the familiar thumb overlay. A fold always
        // takes precedence, including when a tablet rests on a table.
        (safe, safe)
    } else if w >= 500. && w > h * 1.17 {
        let width = (w * 0.355).clamp(280., 430.).min(w * 0.54);
        if left {
            ([x + width, y, w - width, h], [x, y, width, h])
        } else {
            ([x, y, w - width, h], [x + w - width, y, width, h])
        }
    } else {
        let min = if w >= 600. { 258. } else { 300. };
        let top = (w * 0.75 + (h - w * 0.75 - min).max(0.) * 0.32)
            .min(h * 0.60)
            .min((h - min).max(h * 0.25));
        ([x, y, w, top], [x, y + top, w, h - top])
    };
    pack(scene, controls, [0.; 4])
}

fn pack(scene: Rect, controls: Rect, details: Rect) -> [f32; 12] {
    let mut out = [0.; 12];
    out[..4].copy_from_slice(&scene);
    out[4..8].copy_from_slice(&controls);
    out[8..].copy_from_slice(&details);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asymmetric_hover_bands_are_relative_to_the_crease() {
        let mut input = [32., 22., 758., 667., 0., 1., 0., 0., 345.5, 798., 20.];
        let r = touch_layout(&input);
        assert_eq!(r[..8], [32., 22., 758., 317.5, 32., 395.5, 758., 293.5]);
        input[8] = 307.5;
        input[10] = 96.;
        let r = touch_layout(&input);
        assert_eq!((r[1] + r[3], r[5]), (307.5, 403.5));
        input[8] = 900.;
        assert_eq!(touch_layout(&input), touch_layout(&input[..7]));
    }
    #[test]
    fn folded_and_flat_windows_use_different_regions() {
        let mut input = [
            0., 34., 1107., 718., 0., 1., 0., 748., 0., 18., 776., 386., 0., 18., 776.,
        ];
        let r = touch_layout(&input);
        assert_eq!(
            r,
            [404., 34., 344., 718., 766., 34., 341., 718., 0., 34., 386., 718.]
        );
        input[4] = 1.;
        let left = touch_layout(&input);
        assert_eq!(left[..4], r[..4]);
        assert_eq!(left[4..8], r[8..]);
        let flat = touch_layout(&input[..7]);
        assert_eq!(flat[0], flat[6]);
        assert_eq!(flat[10], 0.);
    }
    #[test]
    fn usable_panes_stay_inside_the_window_and_clear_both_hinges() {
        for (w, h) in [(360., 740.), (780., 695.), (1120., 808.), (1366., 1024.)] {
            for x in [65., w / 3., w * 0.5] {
                for mirrored in [0., 1.] {
                    for pad in [0., 1.] {
                        let r = touch_layout(&[
                            22.,
                            16.,
                            w,
                            h,
                            mirrored,
                            0.,
                            pad,
                            x,
                            0.,
                            0.,
                            h,
                            w * 0.7,
                            0.,
                            28.,
                            h,
                        ]);
                        for &[left, top, width, height] in r.as_chunks::<4>().0 {
                            if width == 0. {
                                continue;
                            }
                            let right = left + width;
                            assert!(left >= 22. && top >= 16.);
                            assert!(right <= w + 22.01 && top + height <= h + 16.01);
                            assert!(right <= x - 7.99 || left >= x + 7.99);
                            assert!(right <= w * 0.7 + 0.01 || left >= w * 0.7 + 28.);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn split_view_clips_crease_and_rejects_invalid_bounds() {
        let r = touch_layout(&[30., 0., 415., 712., 0., 0., 1., 15., 0., 22., 712.]);
        assert!(r[0] >= 37. && r[4] >= 37.);
        assert_eq!(touch_layout(&[f32::NAN; 7]), [0.; 12]);
        assert_eq!(touch_layout(&[]), [0.; 12]);
    }
}
