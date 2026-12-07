//! Extended selection geometry, measurements, calibration, surface plots, gel analysis, and stack/colocalization statistics.

use crate::{
    line_pixels,
    measure::{selection_bounds, statistics_intensity},
    processing::{flood_fill_exterior, trace_outer_boundary, traced_perimeter},
    raster::checked_pixels,
    selection::polyline_pixels,
    Calibration, ImageError, IntensityMeasurement, MeasurementError, Plane, Point, Profile,
    RectRoi, Samples, Selection, Stack,
};
use std::{collections::VecDeque, f64::consts::PI};

// ============================================================================
// Selection Geometry
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WandMode {
    Legacy,
    FourConnected,
    EightConnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionCombineOp {
    Or,
    And,
    Xor,
}

/// Flood-fill a connected region within `tolerance` of the seed intensity and trace its contour.
pub fn wand_trace(plane: &Plane, seed: Point, tolerance: f64, mode: WandMode) -> Option<Selection> {
    let (w, h) = (plane.width(), plane.height());
    if w == 0 || h == 0 || seed[0] >= w || seed[1] >= h || !tolerance.is_finite() || tolerance < 0.0
    {
        return None;
    }
    let seed_val = plane.sample(seed[0], seed[1])?.intensity();
    if !seed_val.is_finite() {
        return None;
    }

    let wu = w as usize;
    let hu = h as usize;
    let mut visited = vec![false; wu * hu];
    let mut queue = VecDeque::new();
    let start_idx = seed[1] as usize * wu + seed[0] as usize;
    visited[start_idx] = true;
    queue.push_back(start_idx);

    let mut min_x = seed[0];
    let mut min_y = seed[1];
    let mut max_x = seed[0];
    let mut max_y = seed[1];
    let eight = matches!(mode, WandMode::EightConnected);

    while let Some(idx) = queue.pop_front() {
        let x = (idx % wu) as u32;
        let y = (idx / wu) as u32;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);

        let x_start = x.saturating_sub(1);
        let x_end = (x + 1).min(w - 1);
        let y_start = y.saturating_sub(1);
        let y_end = (y + 1).min(h - 1);
        for ny in y_start..=y_end {
            for nx in x_start..=x_end {
                if !eight && nx != x && ny != y {
                    continue;
                }
                let nidx = ny as usize * wu + nx as usize;
                if visited[nidx] {
                    continue;
                }
                let val = plane.sample(nx, ny)?.intensity();
                if val.is_finite() && (val - seed_val).abs() <= tolerance {
                    visited[nidx] = true;
                    queue.push_back(nidx);
                }
            }
        }
    }

    let bounds = RectRoi {
        x0: min_x,
        y0: min_y,
        x1: max_x + 1,
        y1: max_y + 1,
    };
    let bw = bounds.width() as usize;
    let bh = bounds.height() as usize;
    let gw = bw + 2;
    let gh = bh + 2;
    let mut local = vec![false; gw * gh];
    let mut mask = vec![false; bw * bh];

    for ly in 0..bh {
        for lx in 0..bw {
            let gx = bounds.x0 as usize + lx;
            let gy = bounds.y0 as usize + ly;
            if visited[gy * wu + gx] {
                local[(ly + 1) * gw + (lx + 1)] = true;
                mask[ly * bw + lx] = true;
            }
        }
    }

    let exterior = flood_fill_exterior(gw, gh, |idx| !local[idx]);
    let has_hole =
        (1..=bh).any(|ly| (1..=bw).any(|lx| !local[ly * gw + lx] && !exterior[ly * gw + lx]));
    let (_, vertices) = trace_outer_boundary(&local, gw, gh, bounds.x0, bounds.y0);

    if !has_hole && vertices.len() >= 3 && vertices.iter().all(|&[vx, vy]| vx < w && vy < h) {
        Some(Selection::Polygon(vertices))
    } else {
        Some(Selection::Mask { bounds, mask })
    }
}

/// Catmull-Rom spline subdivision for polygon, freehand, polyline, and freeline selections.
pub fn fit_spline(sel: &Selection) -> Option<Selection> {
    const STEPS: usize = 8;
    let eval = |p0: Point, p1: Point, p2: Point, p3: Point, t: f64| -> Point {
        let t2 = t * t;
        let t3 = t2 * t;
        let interp = |a: u32, b: u32, c: u32, d: u32| -> u32 {
            let (a, b, c, d) = (f64::from(a), f64::from(b), f64::from(c), f64::from(d));
            let val = 0.5
                * ((2.0 * b)
                    + (-a + c) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (-a + 3.0 * b - 3.0 * c + d) * t3);
            val.round().max(0.0) as u32
        };
        [
            interp(p0[0], p1[0], p2[0], p3[0]),
            interp(p0[1], p1[1], p2[1], p3[1]),
        ]
    };

    match sel {
        Selection::Polygon(points) | Selection::Freehand(points) => {
            let n = points.len();
            if n < 3 {
                return None;
            }
            let mut out = Vec::with_capacity(n * STEPS);
            for i in 0..n {
                let p0 = points[(i + n - 1) % n];
                let p1 = points[i];
                let p2 = points[(i + 1) % n];
                let p3 = points[(i + 2) % n];
                for s in 0..STEPS {
                    let pt = eval(p0, p1, p2, p3, s as f64 / STEPS as f64);
                    if out.last() != Some(&pt) {
                        out.push(pt);
                    }
                }
            }
            if out.len() >= 2 && out.first() == out.last() {
                out.pop();
            }
            if out.len() < 3 {
                return None;
            }
            Some(match sel {
                Selection::Polygon(_) => Selection::Polygon(out),
                _ => Selection::Freehand(out),
            })
        }
        Selection::Polyline(points) | Selection::Freeline(points) => {
            let n = points.len();
            if n < 2 {
                return None;
            }
            let extrapolate = |a: Point, b: Point| -> Point {
                [
                    (2_i64 * i64::from(a[0]) - i64::from(b[0])).max(0) as u32,
                    (2_i64 * i64::from(a[1]) - i64::from(b[1])).max(0) as u32,
                ]
            };
            let mut out = Vec::with_capacity((n - 1) * STEPS + 1);
            for i in 0..n - 1 {
                let p0 = if i == 0 {
                    extrapolate(points[0], points[1])
                } else {
                    points[i - 1]
                };
                let p1 = points[i];
                let p2 = points[i + 1];
                let p3 = if i + 2 < n {
                    points[i + 2]
                } else {
                    extrapolate(points[n - 1], points[n - 2])
                };
                for s in 0..STEPS {
                    let pt = eval(p0, p1, p2, p3, s as f64 / STEPS as f64);
                    if out.last() != Some(&pt) {
                        out.push(pt);
                    }
                }
            }
            let last = points[n - 1];
            if out.last() != Some(&last) {
                out.push(last);
            }
            if out.len() < 2 {
                return None;
            }
            Some(match sel {
                Selection::Polyline(_) => Selection::Polyline(out),
                _ => Selection::Freeline(out),
            })
        }
        _ => None,
    }
}

/// Fit an algebraic least-squares circle (`Selection::Ellipse`) to a selection's boundary/points.
pub fn fit_circle(sel: &Selection, w: u32, h: u32) -> Option<Selection> {
    if w == 0 || h == 0 {
        return None;
    }
    let pts = extract_fit_points(sel, w, h);
    if pts.len() < 3 {
        return None;
    }
    let n = pts.len() as f64;
    let (sum_x, sum_y) = pts
        .iter()
        .fold((0.0, 0.0), |(sx, sy), &[x, y]| (sx + x, sy + y));
    let (mx, my) = (sum_x / n, sum_y / n);
    let (mut suu, mut suv, mut svv, mut suuu, mut suvv, mut suuv, mut svvv) =
        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for &[x, y] in &pts {
        let u = x - mx;
        let v = y - my;
        let u2 = u * u;
        let v2 = v * v;
        suu += u2;
        suv += u * v;
        svv += v2;
        suuu += u2 * u;
        suvv += u * v2;
        suuv += u2 * v;
        svvv += v2 * v;
    }
    let det = suu * svv - suv * suv;
    if det.abs() <= 1e-10 {
        return None;
    }
    let rhs1 = 0.5 * (suuu + suvv);
    let rhs2 = 0.5 * (suuv + svvv);
    let uc = (rhs1 * svv - rhs2 * suv) / det;
    let vc = (suu * rhs2 - suv * rhs1) / det;
    let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
    if !r.is_finite() || r <= 0.0 {
        return None;
    }
    let cx = mx + uc;
    let cy = my + vc;
    rect_from_center_extents(cx, cy, r, r, w, h).map(Selection::Ellipse)
}

/// Fit an ellipse ROI (`Selection::Ellipse`) from the second-order moments of the selection.
pub fn fit_ellipse_roi(sel: &Selection, w: u32, h: u32) -> Option<Selection> {
    if w == 0 || h == 0 {
        return None;
    }
    let bounds = clamp_bounds(sel.bounds()?, w, h)?;
    let mut coords = Vec::new();
    for y in bounds.y0..bounds.y1 {
        for x in bounds.x0..bounds.x1 {
            if sel.contains(x, y) {
                coords.push([f64::from(x) + 0.5, f64::from(y) + 0.5]);
            }
        }
    }
    if coords.is_empty() {
        coords = extract_fit_points(sel, w, h);
    }
    if coords.is_empty() {
        return None;
    }
    if coords.len() == 1 {
        let [cx, cy] = coords[0];
        return rect_from_center_extents(cx, cy, 0.5, 0.5, w, h).map(Selection::Ellipse);
    }

    let (cx, cy, major, minor, angle_deg) = fit_ellipse_moments(&coords, 1.0, 1.0);
    let a = major * 0.5;
    let b = minor * 0.5;
    let rad = angle_deg.to_radians();
    let hx = (a * rad.cos()).hypot(b * rad.sin()).max(0.5);
    let hy = (a * rad.sin()).hypot(b * rad.cos()).max(0.5);
    rect_from_center_extents(cx, cy, hx, hy, w, h).map(Selection::Ellipse)
}

/// Compute the 2D convex hull (`Selection::Polygon`) using Andrew's monotone chain.
pub fn convex_hull(sel: &Selection) -> Option<Selection> {
    let points: Vec<Point> = match sel {
        Selection::Polygon(pts)
        | Selection::Freehand(pts)
        | Selection::Polyline(pts)
        | Selection::Freeline(pts)
        | Selection::MultiPoint(pts) => pts.clone(),
        Selection::Angle(pts) => pts.to_vec(),
        Selection::Rectangle(roi) => {
            if roi.is_empty() {
                return None;
            }
            let x1 = roi.x1 - 1;
            let y1 = roi.y1 - 1;
            if x1 == roi.x0 || y1 == roi.y0 {
                return None;
            }
            return Some(Selection::Polygon(vec![
                [roi.x0, roi.y0],
                [x1, roi.y0],
                [x1, y1],
                [roi.x0, y1],
            ]));
        }
        Selection::Ellipse(roi) | Selection::Mask { bounds: roi, .. } => {
            if roi.is_empty() {
                return None;
            }
            let mut row_extremes = Vec::new();
            for y in roi.y0..roi.y1 {
                let mut first = None;
                let mut last = None;
                for x in roi.x0..roi.x1 {
                    if sel.contains(x, y) {
                        if first.is_none() {
                            first = Some(x);
                        }
                        last = Some(x);
                    }
                }
                if let (Some(lx), Some(rx)) = (first, last) {
                    row_extremes.push([lx, y]);
                    if rx != lx {
                        row_extremes.push([rx, y]);
                    }
                }
            }
            row_extremes
        }
        Selection::Line(_) | Selection::Point(_) => return None,
    };

    let hull = andrew_monotone_chain(&points);
    (hull.len() >= 3).then_some(Selection::Polygon(hull))
}

/// Dilate (`pixels > 0`) or erode (`pixels < 0`) a selection using exact Euclidean distance.
pub fn enlarge_selection(sel: &Selection, pixels: i32, w: u32, h: u32) -> Option<Selection> {
    if w == 0 || h == 0 {
        return None;
    }
    let raw_bounds = sel.bounds()?;
    if matches!(sel, Selection::Rectangle(_) | Selection::Ellipse(_)) {
        if raw_bounds.is_empty() {
            return None;
        }
        let delta = i64::from(pixels);
        let x0 = (i64::from(raw_bounds.x0) - delta).clamp(0, i64::from(w)) as u32;
        let y0 = (i64::from(raw_bounds.y0) - delta).clamp(0, i64::from(h)) as u32;
        let x1 = (i64::from(raw_bounds.x1) + delta).clamp(0, i64::from(w)) as u32;
        let y1 = (i64::from(raw_bounds.y1) + delta).clamp(0, i64::from(h)) as u32;
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let rect = RectRoi { x0, y0, x1, y1 };
        return Some(match sel {
            Selection::Rectangle(_) => Selection::Rectangle(rect),
            _ => Selection::Ellipse(rect),
        });
    }

    if pixels == 0 {
        return mask_from_predicate(w, h, 0, 0, w, h, |x, y| sel.contains(x, y));
    }

    let pad = pixels.unsigned_abs();
    let clamped = clamp_bounds(raw_bounds, w, h)?;
    let wx0 = clamped.x0.saturating_sub(pad);
    let wy0 = clamped.y0.saturating_sub(pad);
    let wx1 = (clamped.x1.saturating_add(pad)).min(w);
    let wy1 = (clamped.y1.saturating_add(pad)).min(h);
    let ww = (wx1 - wx0) as usize;
    let wh = (wy1 - wy0) as usize;
    if ww == 0 || wh == 0 {
        return None;
    }

    if pixels > 0 {
        let inside: Vec<bool> = (wy0..wy1)
            .flat_map(|y| (wx0..wx1).map(move |x| sel.contains(x, y)))
            .collect();
        let dist_sq = edt_2d(ww, wh, |idx| inside[idx]);
        let r_sq = f64::from(pad) * f64::from(pad) + 1e-9;
        mask_from_predicate(w, h, wx0, wy0, wx1, wy1, |x, y| {
            let idx = (y - wy0) as usize * ww + (x - wx0) as usize;
            dist_sq[idx] <= r_sq
        })
    } else {
        // Pad by 1 outside pixel on all 4 sides of clamped bounds so ROI borders act as exterior distance-0 seeds.
        let ew = clamped.width() as usize + 2;
        let eh = clamped.height() as usize + 2;
        let outside: Vec<bool> = (0..eh)
            .flat_map(|ey| {
                (0..ew).map(move |ex| {
                    if ex == 0 || ey == 0 || ex + 1 == ew || ey + 1 == eh {
                        true
                    } else {
                        !sel.contains(clamped.x0 + ex as u32 - 1, clamped.y0 + ey as u32 - 1)
                    }
                })
            })
            .collect();
        let dist_sq = edt_2d(ew, eh, |idx| outside[idx]);
        let r_sq = f64::from(pad) * f64::from(pad) + 1e-9;
        mask_from_predicate(
            w,
            h,
            clamped.x0,
            clamped.y0,
            clamped.x1,
            clamped.y1,
            |x, y| {
                let ex = (x - clamped.x0) as usize + 1;
                let ey = (y - clamped.y0) as usize + 1;
                let idx = ey * ew + ex;
                !outside[idx] && dist_sq[idx] > r_sq
            },
        )
    }
}

/// Create an annular band `Selection::Mask` around `sel` of outward width `thickness` pixels.
pub fn make_band(sel: &Selection, thickness: u32, w: u32, h: u32) -> Option<Selection> {
    if w == 0 || h == 0 || thickness == 0 {
        return None;
    }
    let outer = enlarge_selection(sel, i32::try_from(thickness).ok()?, w, h)?;
    let bounds = clamp_bounds(outer.bounds()?, w, h)?;
    mask_from_predicate(w, h, bounds.x0, bounds.y0, bounds.x1, bounds.y1, |x, y| {
        outer.contains(x, y) && !sel.contains(x, y)
    })
}

/// Invert a selection within an image of size `w x h`.
pub fn make_inverse(sel: &Selection, w: u32, h: u32) -> Option<Selection> {
    if w == 0 || h == 0 {
        return None;
    }
    mask_from_predicate(w, h, 0, 0, w, h, |x, y| !sel.contains(x, y))
}

/// Rotate a selection around its bounding-box center by `angle_deg` degrees clockwise.
pub fn rotate_selection(sel: &Selection, angle_deg: f64, w: u32, h: u32) -> Option<Selection> {
    if w == 0 || h == 0 || !angle_deg.is_finite() {
        return None;
    }
    let bounds = sel.bounds()?;
    let cx = (f64::from(bounds.x0) + f64::from(bounds.x1)) * 0.5;
    let cy = (f64::from(bounds.y0) + f64::from(bounds.y1)) * 0.5;
    let rad = angle_deg.to_radians();
    let (sin_a, cos_a) = rad.sin_cos();

    let rot_pt = |[px, py]: Point| -> Point {
        let dx = f64::from(px) - cx;
        let dy = f64::from(py) - cy;
        let rx = (cx + dx * cos_a - dy * sin_a)
            .round()
            .clamp(0.0, f64::from(w - 1)) as u32;
        let ry = (cy + dx * sin_a + dy * cos_a)
            .round()
            .clamp(0.0, f64::from(h - 1)) as u32;
        [rx, ry]
    };

    match sel {
        Selection::Point(p) => Some(Selection::Point(rot_pt(*p))),
        Selection::Line([a, b]) => Some(Selection::Line([rot_pt(*a), rot_pt(*b)])),
        Selection::Angle([a, b, c]) => Some(Selection::Angle([rot_pt(*a), rot_pt(*b), rot_pt(*c)])),
        Selection::Polygon(pts) => Some(Selection::Polygon(
            pts.iter().copied().map(rot_pt).collect(),
        )),
        Selection::Freehand(pts) => Some(Selection::Freehand(
            pts.iter().copied().map(rot_pt).collect(),
        )),
        Selection::Polyline(pts) => Some(Selection::Polyline(
            pts.iter().copied().map(rot_pt).collect(),
        )),
        Selection::Freeline(pts) => Some(Selection::Freeline(
            pts.iter().copied().map(rot_pt).collect(),
        )),
        Selection::MultiPoint(pts) => Some(Selection::MultiPoint(
            pts.iter().copied().map(rot_pt).collect(),
        )),
        Selection::Rectangle(_) | Selection::Ellipse(_) | Selection::Mask { .. } => {
            mask_from_predicate(w, h, 0, 0, w, h, |x, y| {
                let dx = f64::from(x) + 0.5 - cx;
                let dy = f64::from(y) + 0.5 - cy;
                let sx = cx + dx * cos_a + dy * sin_a;
                let sy = cy - dx * sin_a + dy * cos_a;
                if sx < 0.0 || sy < 0.0 || sx >= f64::from(w) || sy >= f64::from(h) {
                    return false;
                }
                sel.contains(sx.floor() as u32, sy.floor() as u32)
            })
        }
    }
}

/// Scale a selection by `(sx, sy)` around either its center (`centered == true`) or the origin.
pub fn scale_selection(
    sel: &Selection,
    sx: f64,
    sy: f64,
    centered: bool,
    w: u32,
    h: u32,
) -> Option<Selection> {
    if w == 0 || h == 0 || !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
        return None;
    }
    let bounds = sel.bounds()?;
    let (ax, ay) = if centered {
        (
            (f64::from(bounds.x0) + f64::from(bounds.x1)) * 0.5,
            (f64::from(bounds.y0) + f64::from(bounds.y1)) * 0.5,
        )
    } else {
        (0.0, 0.0)
    };
    let scale_pt = |[px, py]: Point| -> Point {
        let nx = (ax + (f64::from(px) - ax) * sx)
            .round()
            .clamp(0.0, f64::from(w - 1)) as u32;
        let ny = (ay + (f64::from(py) - ay) * sy)
            .round()
            .clamp(0.0, f64::from(h - 1)) as u32;
        [nx, ny]
    };
    let scale_rect = |r: RectRoi| -> Option<RectRoi> {
        let x0 = (ax + (f64::from(r.x0) - ax) * sx)
            .round()
            .clamp(0.0, f64::from(w)) as u32;
        let y0 = (ay + (f64::from(r.y0) - ay) * sy)
            .round()
            .clamp(0.0, f64::from(h)) as u32;
        let x1 = (ax + (f64::from(r.x1) - ax) * sx)
            .round()
            .clamp(0.0, f64::from(w)) as u32;
        let y1 = (ay + (f64::from(r.y1) - ay) * sy)
            .round()
            .clamp(0.0, f64::from(h)) as u32;
        (x0 < x1 && y0 < y1).then_some(RectRoi { x0, y0, x1, y1 })
    };

    match sel {
        Selection::Rectangle(r) => scale_rect(*r).map(Selection::Rectangle),
        Selection::Ellipse(r) => scale_rect(*r).map(Selection::Ellipse),
        Selection::Point(p) => Some(Selection::Point(scale_pt(*p))),
        Selection::Line([a, b]) => Some(Selection::Line([scale_pt(*a), scale_pt(*b)])),
        Selection::Angle([a, b, c]) => {
            Some(Selection::Angle([scale_pt(*a), scale_pt(*b), scale_pt(*c)]))
        }
        Selection::Polygon(pts) => Some(Selection::Polygon(
            pts.iter().copied().map(scale_pt).collect(),
        )),
        Selection::Freehand(pts) => Some(Selection::Freehand(
            pts.iter().copied().map(scale_pt).collect(),
        )),
        Selection::Polyline(pts) => Some(Selection::Polyline(
            pts.iter().copied().map(scale_pt).collect(),
        )),
        Selection::Freeline(pts) => Some(Selection::Freeline(
            pts.iter().copied().map(scale_pt).collect(),
        )),
        Selection::MultiPoint(pts) => Some(Selection::MultiPoint(
            pts.iter().copied().map(scale_pt).collect(),
        )),
        Selection::Mask { bounds, .. } => {
            let scaled = scale_rect(*bounds)?;
            mask_from_predicate(w, h, scaled.x0, scaled.y0, scaled.x1, scaled.y1, |x, y| {
                let src_x = ax + (f64::from(x) + 0.5 - ax) / sx;
                let src_y = ay + (f64::from(y) + 0.5 - ay) / sy;
                if src_x < 0.0 || src_y < 0.0 || src_x >= f64::from(w) || src_y >= f64::from(h) {
                    return false;
                }
                sel.contains(src_x.floor() as u32, src_y.floor() as u32)
            })
        }
    }
}

/// Rasterize a selection into an 8-bit binary (`0` / `255`) mask plane.
pub fn create_mask_from_selection(sel: &Selection, w: u32, h: u32) -> Result<Plane, ImageError> {
    let count = checked_pixels(w, h)?;
    let mut pixels = vec![0u8; count];
    if let Some(bounds) = sel.bounds().and_then(|b| clamp_bounds(b, w, h)) {
        for y in bounds.y0..bounds.y1 {
            let row_offset = y as usize * w as usize;
            for x in bounds.x0..bounds.x1 {
                if sel.contains(x, y) {
                    pixels[row_offset + x as usize] = 255;
                }
            }
        }
    }
    Plane::from_samples(w, h, Samples::Gray8(pixels))
}

/// Create a `Selection::Mask` from pixels whose intensity falls within `[threshold_low, threshold_high]`.
pub fn create_selection_from_mask(
    plane: &Plane,
    threshold_low: f64,
    threshold_high: f64,
) -> Option<Selection> {
    let (w, h) = (plane.width(), plane.height());
    if w == 0
        || h == 0
        || !threshold_low.is_finite()
        || !threshold_high.is_finite()
        || threshold_low > threshold_high
    {
        return None;
    }
    mask_from_predicate(w, h, 0, 0, w, h, |x, y| {
        plane.sample(x, y).is_some_and(|p| {
            let v = statistics_intensity(p);
            v.is_finite() && (threshold_low..=threshold_high).contains(&v)
        })
    })
}

/// Combine two selections via boolean set operation (`Or`, `And`, `Xor`).
pub fn combine_selections(
    a: &Selection,
    b: &Selection,
    op: SelectionCombineOp,
    w: u32,
    h: u32,
) -> Option<Selection> {
    if w == 0 || h == 0 {
        return None;
    }
    let ba = a.bounds().and_then(|r| clamp_bounds(r, w, h));
    let bb = b.bounds().and_then(|r| clamp_bounds(r, w, h));
    let search = match op {
        SelectionCombineOp::And => {
            let (ra, rb) = (ba?, bb?);
            let x0 = ra.x0.max(rb.x0);
            let y0 = ra.y0.max(rb.y0);
            let x1 = ra.x1.min(rb.x1);
            let y1 = ra.y1.min(rb.y1);
            (x0 < x1 && y0 < y1).then_some(RectRoi { x0, y0, x1, y1 })?
        }
        SelectionCombineOp::Or | SelectionCombineOp::Xor => match (ba, bb) {
            (Some(ra), Some(rb)) => RectRoi {
                x0: ra.x0.min(rb.x0),
                y0: ra.y0.min(rb.y0),
                x1: ra.x1.max(rb.x1),
                y1: ra.y1.max(rb.y1),
            },
            (Some(r), None) | (None, Some(r)) => r,
            (None, None) => return None,
        },
    };
    mask_from_predicate(
        w,
        h,
        search.x0,
        search.y0,
        search.x1,
        search.y1,
        |x, y| match op {
            SelectionCombineOp::Or => a.contains(x, y) || b.contains(x, y),
            SelectionCombineOp::And => a.contains(x, y) && b.contains(x, y),
            SelectionCombineOp::Xor => a.contains(x, y) ^ b.contains(x, y),
        },
    )
}

// ============================================================================
// Extended Measurements
// ============================================================================

#[derive(Clone, Debug, PartialEq)]
pub struct ExtendedMeasurement {
    pub count: u64,
    pub area: f64,
    pub mean: f64,
    pub std_dev: f64,
    pub mode: f64,
    pub min: f64,
    pub max: f64,
    pub centroid: [f64; 2],
    pub center_of_mass: [f64; 2],
    pub perimeter: f64,
    pub bounding_rect: [f64; 4],
    pub major: f64,
    pub minor: f64,
    pub ellipse_angle: f64,
    pub circularity: f64,
    pub aspect_ratio: f64,
    pub roundness: f64,
    pub solidity: f64,
    pub feret: f64,
    pub feret_x: f64,
    pub feret_y: f64,
    pub feret_angle: f64,
    pub min_feret: f64,
    pub int_den: f64,
    pub raw_int_den: f64,
    pub median: f64,
    pub skewness: f64,
    pub kurtosis: f64,
    pub area_fraction: f64,
    pub angle_deg: Option<f64>,
}

/// Compute comprehensive ImageJ-compatible intensity and morphometric statistics.
pub fn measure_extended(
    plane: &Plane,
    sel: Option<&Selection>,
    cal: Option<&Calibration>,
    threshold: Option<(f64, f64)>,
) -> Result<ExtendedMeasurement, MeasurementError> {
    let roi = selection_bounds(plane, sel)?;
    if let Some((lo, hi)) = threshold {
        if !lo.is_finite() || !hi.is_finite() || lo > hi {
            return Err(MeasurementError::InvalidParameter {
                roi,
                width: plane.width(),
                height: plane.height(),
            });
        }
    }
    let (px_w, px_h) = cal.map_or((1.0, 1.0), Calibration::pixel_size);
    let pixel_area = px_w * px_h;

    let coords = collect_selection_coords(sel, roi);
    let mut values = Vec::new();
    let mut kept_coords = Vec::new();
    let mut total_roi_finite = 0u64;
    let mut nonzero_count = 0u64;

    for [x, y] in coords {
        let sample = plane
            .sample(x, y)
            .ok_or(MeasurementError::InvalidParameter {
                roi,
                width: plane.width(),
                height: plane.height(),
            })?;
        let val = statistics_intensity(sample);
        if !val.is_finite() {
            continue;
        }
        total_roi_finite += 1;
        if val != 0.0 {
            nonzero_count += 1;
        }
        if let Some((lo, hi)) = threshold {
            if !(lo..=hi).contains(&val) {
                continue;
            }
        }
        values.push(val);
        kept_coords.push([x, y]);
    }

    let count = values.len() as u64;
    if count == 0 {
        return Err(MeasurementError::NoFiniteSamples);
    }

    let mut sum = 0.0;
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    let mut sum_vx = 0.0;
    let mut sum_vy = 0.0;

    for (&val, &[x, y]) in values.iter().zip(&kept_coords) {
        sum += val;
        min = min.min(val);
        max = max.max(val);
        let cx = (f64::from(x) + 0.5) * px_w;
        let cy = (f64::from(y) + 0.5) * px_h;
        sum_x += cx;
        sum_y += cy;
        sum_vx += cx * val;
        sum_vy += cy * val;
    }

    let n_f = count as f64;
    let mean = sum / n_f;
    let centroid = [sum_x / n_f, sum_y / n_f];
    let center_of_mass = if sum != 0.0 && sum.is_finite() {
        [sum_vx / sum, sum_vy / sum]
    } else {
        centroid
    };

    let mut m2 = 0.0;
    let mut m3 = 0.0;
    let mut m4 = 0.0;
    for &val in &values {
        let d = val - mean;
        let d2 = d * d;
        m2 += d2;
        m3 += d2 * d;
        m4 += d2 * d2;
    }
    let std_dev = if count > 1 {
        (m2 / (count - 1) as f64).sqrt()
    } else {
        0.0
    };
    let pop_var = m2 / n_f;
    let (skewness, kurtosis) = if pop_var > 0.0 {
        let pop_m3 = m3 / n_f;
        let pop_m4 = m4 / n_f;
        (
            pop_m3 / pop_var.powf(1.5),
            pop_m4 / (pop_var * pop_var) - 3.0,
        )
    } else {
        (0.0, 0.0)
    };

    let mut sorted = values;
    sorted.sort_by(f64::total_cmp);
    let median = if sorted.len() % 2 == 1 {
        sorted[sorted.len() / 2]
    } else {
        let mid = sorted.len() / 2;
        0.5 * (sorted[mid - 1] + sorted[mid])
    };
    let mode = compute_mode(
        &sorted,
        min,
        max,
        matches!(plane.samples(), Samples::Gray32(_)),
    );

    let area = n_f * pixel_area;
    let raw_int_den = sum;
    let int_den = mean * area;
    let area_fraction = if threshold.is_some() {
        100.0 * n_f / total_roi_finite as f64
    } else {
        100.0 * nonzero_count as f64 / total_roi_finite as f64
    };

    let bounding_rect = [
        f64::from(roi.x0) * px_w,
        f64::from(roi.y0) * px_h,
        f64::from(roi.width()) * px_w,
        f64::from(roi.height()) * px_h,
    ];

    let cal_centers: Vec<[f64; 2]> = kept_coords
        .iter()
        .map(|&[x, y]| [(f64::from(x) + 0.5) * px_w, (f64::from(y) + 0.5) * px_h])
        .collect();
    let (_, _, major, minor, ellipse_angle) = fit_ellipse_moments(&cal_centers, px_w, px_h);
    let aspect_ratio = if minor > 0.0 { major / minor } else { 0.0 };
    let roundness = if major > 0.0 {
        (4.0 * area / (PI * major * major)).min(1.0)
    } else {
        0.0
    };

    let is_open_or_point = matches!(
        sel,
        Some(
            Selection::Line(_)
                | Selection::Polyline(_)
                | Selection::Freeline(_)
                | Selection::Point(_)
                | Selection::MultiPoint(_)
                | Selection::Angle(_)
        )
    );

    let perimeter = if threshold.is_none() {
        selection_perimeter(sel, roi, px_w, px_h)
    } else {
        traced_mask_perimeter(&kept_coords, roi, px_w, px_h)
    };
    let circularity = if perimeter > 0.0 && !is_open_or_point {
        (4.0 * PI * area / (perimeter * perimeter)).min(1.0)
    } else {
        0.0
    };

    let hull = pixel_corner_convex_hull(&kept_coords, px_w, px_h);
    let convex_area = polygon_area_f64(&hull);
    let solidity = if convex_area > 0.0 {
        (area / convex_area).min(1.0)
    } else {
        0.0
    };
    let (feret, feret_x, feret_y, feret_angle, min_feret) = feret_metrics(&hull);
    let angle_deg = match sel {
        Some(Selection::Angle(pts)) => Some(Selection::angle_degrees(*pts)),
        _ => None,
    };

    Ok(ExtendedMeasurement {
        count,
        area,
        mean,
        std_dev,
        mode,
        min,
        max,
        centroid,
        center_of_mass,
        perimeter,
        bounding_rect,
        major,
        minor,
        ellipse_angle,
        circularity,
        aspect_ratio,
        roundness,
        solidity,
        feret,
        feret_x,
        feret_y,
        feret_angle,
        min_feret,
        int_den,
        raw_int_den,
        median,
        skewness,
        kurtosis,
        area_fraction,
        angle_deg,
    })
}

// ============================================================================
// Intensity Calibration
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalibrationFunction {
    None,
    StraightLine,
    Poly2,
    Poly3,
    Rodbard,
    Exponential,
    UncalibratedOd,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IntensityCalibration {
    pub function: CalibrationFunction,
    pub unit: String,
    pub coeffs: Vec<f64>,
    pub known_x: Vec<f64>,
    pub known_y: Vec<f64>,
}

impl IntensityCalibration {
    /// Fit calibration curve parameters from `(known_x, known_y)` pairs.
    pub fn fit(&mut self) -> Result<(), MeasurementError> {
        match self.function {
            CalibrationFunction::None | CalibrationFunction::UncalibratedOd => {
                self.coeffs.clear();
                return Ok(());
            }
            _ => {}
        }
        if self.known_x.len() != self.known_y.len() || self.known_x.is_empty() {
            return Err(MeasurementError::NoFiniteSamples);
        }
        if self
            .known_x
            .iter()
            .chain(&self.known_y)
            .any(|v| !v.is_finite())
        {
            return Err(MeasurementError::NoFiniteSamples);
        }

        match self.function {
            CalibrationFunction::StraightLine => {
                self.coeffs = fit_polynomial(&self.known_x, &self.known_y, 1)?;
            }
            CalibrationFunction::Poly2 => {
                self.coeffs = fit_polynomial(&self.known_x, &self.known_y, 2)?;
            }
            CalibrationFunction::Poly3 => {
                self.coeffs = fit_polynomial(&self.known_x, &self.known_y, 3)?;
            }
            CalibrationFunction::Exponential => {
                if self.known_y.iter().any(|&y| y <= 0.0) {
                    return Err(MeasurementError::NoFiniteSamples);
                }
                let log_y: Vec<f64> = self.known_y.iter().map(|&y| y.ln()).collect();
                let lin = fit_polynomial(&self.known_x, &log_y, 1)?;
                self.coeffs = vec![lin[0].exp(), lin[1]];
            }
            CalibrationFunction::Rodbard => {
                self.coeffs = fit_rodbard(&self.known_x, &self.known_y)?;
            }
            CalibrationFunction::None | CalibrationFunction::UncalibratedOd => unreachable!(),
        }
        Ok(())
    }

    /// Apply the fitted calibration curve to a raw intensity value.
    pub fn apply(&self, raw: f64) -> f64 {
        if !raw.is_finite() {
            return raw;
        }
        match self.function {
            CalibrationFunction::None => raw,
            CalibrationFunction::UncalibratedOd => {
                let denom = raw.max(0.5);
                (255.0 / denom).log10()
            }
            CalibrationFunction::StraightLine => {
                if self.coeffs.len() < 2 {
                    return raw;
                }
                self.coeffs[0] + self.coeffs[1] * raw
            }
            CalibrationFunction::Poly2 => {
                if self.coeffs.len() < 3 {
                    return raw;
                }
                self.coeffs[0] + raw * (self.coeffs[1] + raw * self.coeffs[2])
            }
            CalibrationFunction::Poly3 => {
                if self.coeffs.len() < 4 {
                    return raw;
                }
                self.coeffs[0]
                    + raw * (self.coeffs[1] + raw * (self.coeffs[2] + raw * self.coeffs[3]))
            }
            CalibrationFunction::Exponential => {
                if self.coeffs.len() < 2 {
                    return raw;
                }
                self.coeffs[0] * (self.coeffs[1] * raw).exp()
            }
            CalibrationFunction::Rodbard => {
                if self.coeffs.len() < 4 {
                    return raw;
                }
                eval_rodbard(&self.coeffs, raw)
            }
        }
    }
}

// ============================================================================
// Surface Plot
// ============================================================================

#[derive(Clone, Debug, PartialEq)]
pub struct SurfacePlotOptions {
    pub polygon_multiplier: f64,
    pub wireframe: bool,
    pub shade: bool,
    pub draw_axis: bool,
    pub invert_z: bool,
    pub black_bg: bool,
    pub smooth: bool,
}

impl Default for SurfacePlotOptions {
    fn default() -> Self {
        Self {
            polygon_multiplier: 1.0,
            wireframe: true,
            shade: true,
            draw_axis: true,
            invert_z: false,
            black_bg: false,
            smooth: true,
        }
    }
}

/// Render an isometric 3D shaded/wireframe surface plot (`Rgb8` plane).
pub fn render_surface_plot(
    plane: &Plane,
    sel: Option<&Selection>,
    opts: &SurfacePlotOptions,
) -> Result<Plane, ImageError> {
    checked_pixels(plane.width(), plane.height())?;
    if !opts.polygon_multiplier.is_finite() || opts.polygon_multiplier <= 0.0 {
        return Err(ImageError::Unsupported(
            "surface plot polygon multiplier must be positive and finite".into(),
        ));
    }
    let bounds = match sel {
        Some(s) => s
            .bounds()
            .and_then(|r| clamp_bounds(r, plane.width(), plane.height()))
            .ok_or_else(|| ImageError::Unsupported("empty selection for surface plot".into()))?,
        None => RectRoi {
            x0: 0,
            y0: 0,
            x1: plane.width(),
            y1: plane.height(),
        },
    };
    let rw = bounds.width();
    let rh = bounds.height();
    let base_res = rw.max(rh).min(96) as f64 * opts.polygon_multiplier.clamp(0.25, 3.0);
    let gx = (base_res.round() as usize).clamp(2, 160);
    let gy = ((base_res * f64::from(rh) / f64::from(rw.max(1))).round() as usize).clamp(2, 160);

    let mut raw_grid = vec![0.0_f64; gx * gy];
    let mut finite_grid = vec![false; gx * gy];
    let mut min_z = f64::INFINITY;
    let mut max_z = f64::NEG_INFINITY;

    for j in 0..gy {
        let sy = bounds.y0 + ((j as f64 / (gy - 1) as f64) * f64::from(rh - 1)).round() as u32;
        for i in 0..gx {
            let sx = bounds.x0 + ((i as f64 / (gx - 1) as f64) * f64::from(rw - 1)).round() as u32;
            let idx = j * gx + i;
            if let Some(p) = plane.sample(sx, sy) {
                let v = statistics_intensity(p);
                if v.is_finite() {
                    raw_grid[idx] = v;
                    finite_grid[idx] = true;
                    min_z = min_z.min(v);
                    max_z = max_z.max(v);
                }
            }
        }
    }

    let mut grid = vec![0.0_f64; gx * gy];
    let span = max_z - min_z;
    for idx in 0..gx * gy {
        let norm = if !finite_grid[idx] || min_z > max_z {
            0.0
        } else if span > 0.0 {
            (raw_grid[idx] - min_z) / span
        } else {
            0.5
        };
        grid[idx] = if opts.invert_z { 1.0 - norm } else { norm };
    }

    if opts.smooth && gx >= 3 && gy >= 3 {
        let src = grid.clone();
        for j in 0..gy {
            for i in 0..gx {
                let mut sum = 0.0;
                let mut cnt = 0;
                for ny in j.saturating_sub(1)..=(j + 1).min(gy - 1) {
                    for nx in i.saturating_sub(1)..=(i + 1).min(gx - 1) {
                        sum += src[ny * gx + nx];
                        cnt += 1;
                    }
                }
                grid[j * gx + i] = sum / f64::from(cnt);
            }
        }
    }

    let out_w = 512u32;
    let out_h = 512u32;
    let bg = if opts.black_bg {
        [0u8, 0, 0]
    } else {
        [255, 255, 255]
    };
    let wire_color = if opts.black_bg {
        [220u8, 220, 220]
    } else {
        [20, 20, 20]
    };
    let axis_color = if opts.black_bg {
        [180u8, 180, 180]
    } else {
        [60, 60, 60]
    };
    let mut canvas = RgbCanvas::new(out_w as usize, out_h as usize, bg);

    let project = |u: f64, v: f64, z: f64| -> [f64; 3] {
        let nu = u - 0.5;
        let nv = v - 0.5;
        let sx = 256.0 + 185.0 * (nu - nv) * 0.866;
        let sy = 310.0 + 185.0 * ((nu + nv) * 0.5 - 0.85 * z);
        let depth = nu + nv; // smaller = farther, larger = closer
        [sx, sy, depth]
    };

    if opts.draw_axis {
        let o = project(0.0, 0.0, 0.0);
        let x1 = project(1.0, 0.0, 0.0);
        let y1 = project(0.0, 1.0, 0.0);
        let z1 = project(0.0, 0.0, 1.0);
        canvas.draw_line_2d(o, x1, axis_color);
        canvas.draw_line_2d(o, y1, axis_color);
        canvas.draw_line_2d(o, z1, axis_color);
    }

    for j in 0..gy - 1 {
        let v0 = j as f64 / (gy - 1) as f64;
        let v1 = (j + 1) as f64 / (gy - 1) as f64;
        for i in 0..gx - 1 {
            let u0 = i as f64 / (gx - 1) as f64;
            let u1 = (i + 1) as f64 / (gx - 1) as f64;

            let z00 = grid[j * gx + i];
            let z10 = grid[j * gx + i + 1];
            let z01 = grid[(j + 1) * gx + i];
            let z11 = grid[(j + 1) * gx + i + 1];

            let p00 = project(u0, v0, z00);
            let p10 = project(u1, v0, z10);
            let p11 = project(u1, v1, z11);
            let p01 = project(u0, v1, z01);

            if opts.shade {
                let dz_u = ((z10 - z00) + (z11 - z01)) * 0.5 * (gx - 1) as f64;
                let dz_v = ((z01 - z00) + (z11 - z10)) * 0.5 * (gy - 1) as f64;
                let nx = -dz_u;
                let ny = -dz_v;
                let nz = 1.0;
                let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-9);
                let light = ((nx * 0.4 + ny * -0.4 + nz * 0.82) / len).clamp(0.15, 1.0);
                let z_avg = 0.25 * (z00 + z10 + z01 + z11);
                let shade = ((0.35 + 0.65 * z_avg) * light * 245.0)
                    .round()
                    .clamp(20.0, 250.0) as u8;
                let color = [shade, shade, shade];
                canvas.fill_triangle(p00, p10, p11, color);
                canvas.fill_triangle(p00, p11, p01, color);
            } else if opts.wireframe {
                // Hidden-line fill using background color so occluded lines disappear.
                canvas.fill_triangle(p00, p10, p11, bg);
                canvas.fill_triangle(p00, p11, p01, bg);
            }

            if opts.wireframe {
                canvas.draw_line_3d(p00, p10, wire_color);
                canvas.draw_line_3d(p00, p01, wire_color);
                if i + 2 == gx {
                    canvas.draw_line_3d(p10, p11, wire_color);
                }
                if j + 2 == gy {
                    canvas.draw_line_3d(p01, p11, wire_color);
                }
            }
        }
    }

    Plane::from_samples(out_w, out_h, Samples::Rgb8(canvas.rgb))
}

// ============================================================================
// Gel Analysis
// ============================================================================

/// Extract a vertical lane intensity profile by averaging each row inside `lane`.
pub fn gel_lane_profile(plane: &Plane, lane: RectRoi) -> Vec<f64> {
    let (w, h) = (plane.width(), plane.height());
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let Some(lane) = clamp_bounds(lane, w, h) else {
        return Vec::new();
    };
    let mut profile = Vec::with_capacity(lane.height() as usize);
    for y in lane.y0..lane.y1 {
        let mut sum = 0.0;
        let mut count = 0u64;
        for x in lane.x0..lane.x1 {
            if let Some(sample) = plane.sample(x, y) {
                let v = statistics_intensity(sample);
                if v.is_finite() {
                    sum += v;
                    count += 1;
                }
            }
        }
        profile.push(if count > 0 { sum / count as f64 } else { 0.0 });
    }
    profile
}

/// Render stacked 1D gel lane profile plots into an `Rgb8` plane.
pub fn render_gel_lanes_plot(lanes: &[Vec<f64>]) -> Result<Plane, ImageError> {
    if lanes.is_empty() || lanes.iter().all(Vec::is_empty) {
        return Err(ImageError::Unsupported("no gel lane data to plot".into()));
    }
    let (mut g_min, mut g_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for lane in lanes {
        for &v in lane {
            if v.is_finite() {
                g_min = g_min.min(v);
                g_max = g_max.max(v);
            }
        }
    }
    if g_min > g_max {
        return Err(ImageError::Unsupported(
            "gel lanes contain no finite values".into(),
        ));
    }

    let plot_w = 512usize;
    let strip_h = 100usize;
    let total_h = (lanes.len() * strip_h).min(32_768);
    checked_pixels(plot_w as u32, total_h as u32)?;

    let mut canvas = RgbCanvas::new(plot_w, total_h, [255, 255, 255]);
    let span = g_max - g_min;
    let margin_x = 12.0;
    let margin_y = 10.0;
    let draw_w = (plot_w as f64 - 2.0 * margin_x).max(1.0);
    let draw_h = (strip_h as f64 - 2.0 * margin_y).max(1.0);

    for (lane_idx, lane) in lanes.iter().enumerate() {
        let y_top = lane_idx * strip_h;
        let y_bot = y_top + strip_h - 1;
        canvas.draw_line_2d(
            [0.0, y_top as f64, 0.0],
            [(plot_w - 1) as f64, y_top as f64, 0.0],
            [180, 180, 180],
        );
        canvas.draw_line_2d(
            [0.0, y_bot as f64, 0.0],
            [(plot_w - 1) as f64, y_bot as f64, 0.0],
            [180, 180, 180],
        );
        if lane.is_empty() {
            continue;
        }
        let denom = (lane.len().saturating_sub(1)).max(1) as f64;
        let mut prev: Option<[f64; 3]> = None;
        for (i, &val) in lane.iter().enumerate() {
            if !val.is_finite() {
                prev = None;
                continue;
            }
            let norm = if span > 0.0 {
                (val - g_min) / span
            } else {
                0.5
            };
            let px = margin_x + draw_w * (i as f64 / denom);
            let py = y_top as f64 + margin_y + draw_h * (1.0 - norm);
            let cur = [px, py, 0.0];
            if let Some(p) = prev {
                canvas.draw_line_2d(p, cur, [24, 72, 136]);
            } else {
                canvas.draw_line_2d(cur, cur, [24, 72, 136]);
            }
            prev = Some(cur);
        }
    }

    Plane::from_samples(plot_w as u32, total_h as u32, Samples::Rgb8(canvas.rgb))
}

#[derive(Clone, Debug, PartialEq)]
pub struct GelPeak {
    pub lane: usize,
    pub area: f64,
    pub percent: f64,
}

/// Integrate peak areas above baseline for each gel lane and compute percentages across all peaks.
pub fn integrate_gel_peaks(lanes: &[Vec<f64>]) -> Vec<GelPeak> {
    let mut raw_peaks = Vec::new();
    for (lane_idx, vals) in lanes.iter().enumerate() {
        let clean: Vec<f64> = vals
            .iter()
            .map(|&v| if v.is_finite() { v } else { 0.0 })
            .collect();
        if clean.is_empty() {
            continue;
        }
        let min_v = clean.iter().copied().fold(f64::INFINITY, f64::min);
        let max_v = clean.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let range = max_v - min_v;
        if range <= 0.0 {
            continue;
        }
        let thresh = min_v + 0.05 * range;
        let n = clean.len();
        let mut i = 0;
        let mut last_end = 0usize;
        while i < n {
            if clean[i] <= thresh {
                i += 1;
                continue;
            }
            let mut end = i;
            while end + 1 < n && clean[end + 1] > thresh {
                end += 1;
            }
            // Expand left and right to local minima (or lane edges) without overlapping the prior peak.
            let mut left = i;
            while left > last_end && clean[left - 1] <= clean[left] {
                left -= 1;
            }
            let mut right = end;
            while right + 1 < n && clean[right + 1] <= clean[right] {
                right += 1;
            }
            let area: f64 = (left..=right).map(|k| (clean[k] - min_v).max(0.0)).sum();
            if area > 0.0 {
                raw_peaks.push((lane_idx, area));
            }
            last_end = right + 1;
            i = right + 1;
        }
    }

    let total_area: f64 = raw_peaks.iter().map(|(_, a)| *a).sum();
    raw_peaks
        .into_iter()
        .map(|(lane, area)| GelPeak {
            lane,
            area,
            percent: if total_area > 0.0 {
                100.0 * area / total_area
            } else {
                0.0
            },
        })
        .collect()
}

// ============================================================================
// Colocalization & Stack Stats
// ============================================================================

#[derive(Clone, Debug, PartialEq)]
pub struct ColocalizationMetrics {
    pub pearson_r: f64,
    pub manders_m1: f64,
    pub manders_m2: f64,
    pub overlap_r: f64,
    pub count: u64,
}

/// Compute Pearson's r, Manders' M1/M2, and overlap coefficient between two aligned planes.
pub fn colocalization_metrics(
    a: &Plane,
    b: &Plane,
    sel: Option<&Selection>,
) -> Result<ColocalizationMetrics, MeasurementError> {
    if (a.width(), a.height()) != (b.width(), b.height()) {
        return Err(MeasurementError::InvalidParameter {
            roi: RectRoi {
                x0: 0,
                y0: 0,
                x1: a.width(),
                y1: a.height(),
            },
            width: b.width(),
            height: b.height(),
        });
    }
    let roi = selection_bounds(a, sel)?;
    let coords = collect_selection_coords(sel, roi);
    let mut pairs = Vec::new();
    let mut sum_a = 0.0;
    let mut sum_b = 0.0;

    for [x, y] in coords {
        let va = statistics_intensity(a.sample(x, y).expect("validated bounds"));
        let vb = statistics_intensity(b.sample(x, y).expect("validated bounds"));
        if va.is_finite() && vb.is_finite() {
            sum_a += va;
            sum_b += vb;
            pairs.push((va, vb));
        }
    }
    let count = pairs.len() as u64;
    if count == 0 {
        return Err(MeasurementError::NoFiniteSamples);
    }

    let n = count as f64;
    let mean_a = sum_a / n;
    let mean_b = sum_b / n;
    let (mut cov, mut var_a, mut var_b) = (0.0, 0.0, 0.0);
    let (mut dot, mut sq_a, mut sq_b) = (0.0, 0.0, 0.0);
    let (mut coloc_a, mut coloc_b) = (0.0, 0.0);

    for (va, vb) in pairs {
        let da = va - mean_a;
        let db = vb - mean_b;
        cov += da * db;
        var_a += da * da;
        var_b += db * db;

        dot += va * vb;
        sq_a += va * va;
        sq_b += vb * vb;

        if vb > 0.0 {
            coloc_a += va;
        }
        if va > 0.0 {
            coloc_b += vb;
        }
    }

    let pearson_den = (var_a * var_b).sqrt();
    let pearson_r = if pearson_den > 0.0 {
        (cov / pearson_den).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let overlap_den = (sq_a * sq_b).sqrt();
    let overlap_r = if overlap_den > 0.0 {
        (dot / overlap_den).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let manders_m1 = if sum_a != 0.0 { coloc_a / sum_a } else { 0.0 };
    let manders_m2 = if sum_b != 0.0 { coloc_b / sum_b } else { 0.0 };

    Ok(ColocalizationMetrics {
        pearson_r,
        manders_m1,
        manders_m2,
        overlap_r,
        count,
    })
}

/// Compute the mean intensity profile along the Z axis for channel `c` and frame `t`.
pub fn z_axis_profile(
    stack: &Stack,
    sel: Option<&Selection>,
    c: usize,
    t: usize,
) -> Result<Profile, MeasurementError> {
    let Some(first) = stack.planes().first() else {
        return Err(MeasurementError::NoFiniteSamples);
    };
    if stack.axes.slices == 0 || c >= stack.axes.channels || t >= stack.axes.frames {
        return Err(MeasurementError::InvalidParameter {
            roi: RectRoi {
                x0: 0,
                y0: 0,
                x1: first.width(),
                y1: first.height(),
            },
            width: first.width(),
            height: first.height(),
        });
    }
    let mut values = Vec::with_capacity(stack.axes.slices);
    for z in 0..stack.axes.slices {
        let plane = stack
            .plane(c, z, t)
            .ok_or(MeasurementError::NoFiniteSamples)?;
        let roi = selection_bounds(plane, sel)?;
        let coords = collect_selection_coords(sel, roi);
        let mut sum = 0.0;
        let mut count = 0u64;
        for [x, y] in coords {
            let v = statistics_intensity(plane.sample(x, y).expect("validated bounds"));
            if v.is_finite() {
                sum += v;
                count += 1;
            }
        }
        if count == 0 {
            return Err(MeasurementError::NoFiniteSamples);
        }
        values.push(sum / count as f64);
    }
    let step = stack
        .spacing
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0);
    Ok(Profile { step, values })
}

/// Compute aggregate intensity statistics across every plane in `stack`.
pub fn stack_statistics(stack: &Stack) -> Result<IntensityMeasurement, MeasurementError> {
    let Some(first) = stack.planes().first() else {
        return Err(MeasurementError::NoFiniteSamples);
    };
    let roi = RectRoi {
        x0: 0,
        y0: 0,
        x1: first.width(),
        y1: first.height(),
    };
    if roi.is_empty() {
        return Err(MeasurementError::InvalidParameter {
            roi,
            width: first.width(),
            height: first.height(),
        });
    }
    let mut count = 0u64;
    let mut sum = 0.0;
    let mut squares = 0.0;
    let mut mean = 0.0;
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;

    for plane in stack.planes() {
        let n = plane.width() as usize * plane.height() as usize;
        for idx in 0..n {
            let val = statistics_intensity(plane.samples().at(idx));
            if val.is_finite() {
                count += 1;
                sum += val;
                min = min.min(val);
                max = max.max(val);
                let delta = val - mean;
                mean += delta / count as f64;
                squares += delta * (val - mean);
            }
        }
    }
    if count == 0 {
        return Err(MeasurementError::NoFiniteSamples);
    }
    Ok(IntensityMeasurement {
        roi,
        count,
        sum,
        mean: sum / count as f64,
        min,
        max,
        std_dev: if count > 1 {
            (squares / (count - 1) as f64).sqrt()
        } else {
            0.0
        },
    })
}

// ============================================================================
// Internal Helpers
// ============================================================================

fn clamp_bounds(roi: RectRoi, w: u32, h: u32) -> Option<RectRoi> {
    let x0 = roi.x0.min(w);
    let y0 = roi.y0.min(h);
    let x1 = roi.x1.min(w);
    let y1 = roi.y1.min(h);
    (x0 < x1 && y0 < y1).then_some(RectRoi { x0, y0, x1, y1 })
}

fn rect_from_center_extents(cx: f64, cy: f64, hx: f64, hy: f64, w: u32, h: u32) -> Option<RectRoi> {
    let x0 = (cx - hx).round().clamp(0.0, f64::from(w)) as u32;
    let y0 = (cy - hy).round().clamp(0.0, f64::from(h)) as u32;
    let x1 = (cx + hx).round().clamp(0.0, f64::from(w)) as u32;
    let y1 = (cy + hy).round().clamp(0.0, f64::from(h)) as u32;
    (x0 < x1 && y0 < y1).then_some(RectRoi { x0, y0, x1, y1 })
}

fn mask_from_predicate(
    w: u32,
    h: u32,
    sx0: u32,
    sy0: u32,
    sx1: u32,
    sy1: u32,
    mut pred: impl FnMut(u32, u32) -> bool,
) -> Option<Selection> {
    let sx0 = sx0.min(w);
    let sy0 = sy0.min(h);
    let sx1 = sx1.min(w);
    let sy1 = sy1.min(h);
    if sx0 >= sx1 || sy0 >= sy1 {
        return None;
    }
    let sw = (sx1 - sx0) as usize;
    let sh = (sy1 - sy0) as usize;
    let mut grid = vec![false; sw * sh];
    let mut min_x = sx1;
    let mut min_y = sy1;
    let mut max_x = sx0;
    let mut max_y = sy0;
    let mut any = false;

    for y in sy0..sy1 {
        let ly = (y - sy0) as usize;
        for x in sx0..sx1 {
            if pred(x, y) {
                grid[ly * sw + (x - sx0) as usize] = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x + 1);
                max_y = max_y.max(y + 1);
                any = true;
            }
        }
    }
    if !any {
        return None;
    }
    let bw = (max_x - min_x) as usize;
    let bh = (max_y - min_y) as usize;
    let mut mask = Vec::with_capacity(bw * bh);
    for y in min_y..max_y {
        let row = (y - sy0) as usize * sw;
        let x_start = (min_x - sx0) as usize;
        mask.extend_from_slice(&grid[row + x_start..row + x_start + bw]);
    }
    Some(Selection::Mask {
        bounds: RectRoi {
            x0: min_x,
            y0: min_y,
            x1: max_x,
            y1: max_y,
        },
        mask,
    })
}

fn extract_fit_points(sel: &Selection, w: u32, h: u32) -> Vec<[f64; 2]> {
    match sel {
        Selection::Polygon(pts)
        | Selection::Freehand(pts)
        | Selection::Polyline(pts)
        | Selection::Freeline(pts)
        | Selection::MultiPoint(pts) => pts
            .iter()
            .map(|&[x, y]| [f64::from(x), f64::from(y)])
            .collect(),
        Selection::Angle(pts) => pts
            .iter()
            .map(|&[x, y]| [f64::from(x), f64::from(y)])
            .collect(),
        Selection::Line([a, b]) => vec![
            [f64::from(a[0]), f64::from(a[1])],
            [f64::from(b[0]), f64::from(b[1])],
        ],
        Selection::Point(p) => vec![[f64::from(p[0]), f64::from(p[1])]],
        Selection::Rectangle(r) => {
            if r.is_empty() {
                Vec::new()
            } else {
                vec![
                    [f64::from(r.x0), f64::from(r.y0)],
                    [f64::from(r.x1), f64::from(r.y0)],
                    [f64::from(r.x1), f64::from(r.y1)],
                    [f64::from(r.x0), f64::from(r.y1)],
                ]
            }
        }
        Selection::Ellipse(r) => {
            if r.is_empty() {
                Vec::new()
            } else {
                let cx = (f64::from(r.x0) + f64::from(r.x1)) * 0.5;
                let cy = (f64::from(r.y0) + f64::from(r.y1)) * 0.5;
                let rx = f64::from(r.width()) * 0.5;
                let ry = f64::from(r.height()) * 0.5;
                (0..32)
                    .map(|i| {
                        let a = i as f64 * (2.0 * PI / 32.0);
                        [cx + rx * a.cos(), cy + ry * a.sin()]
                    })
                    .collect()
            }
        }
        Selection::Mask { bounds, .. } => {
            let Some(b) = clamp_bounds(*bounds, w, h) else {
                return Vec::new();
            };
            let mut pts = Vec::new();
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    if sel.contains(x, y) {
                        let is_boundary = x == b.x0
                            || y == b.y0
                            || x + 1 == b.x1
                            || y + 1 == b.y1
                            || !sel.contains(x - 1, y)
                            || !sel.contains(x + 1, y)
                            || !sel.contains(x, y - 1)
                            || !sel.contains(x, y + 1);
                        if is_boundary {
                            pts.push([f64::from(x) + 0.5, f64::from(y) + 0.5]);
                        }
                    }
                }
            }
            pts
        }
    }
}

fn andrew_monotone_chain(pts: &[Point]) -> Vec<Point> {
    let mut sorted = pts.to_vec();
    sorted.sort_unstable_by(|a, b| a[0].cmp(&b[0]).then_with(|| a[1].cmp(&b[1])));
    sorted.dedup();
    if sorted.len() < 3 {
        return Vec::new();
    }
    let cross = |o: Point, a: Point, b: Point| -> i64 {
        (i64::from(a[0]) - i64::from(o[0])) * (i64::from(b[1]) - i64::from(o[1]))
            - (i64::from(a[1]) - i64::from(o[1])) * (i64::from(b[0]) - i64::from(o[0]))
    };
    let mut lower = Vec::with_capacity(sorted.len());
    for &p in &sorted {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper = Vec::with_capacity(sorted.len());
    for &p in sorted.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn andrew_monotone_chain_f64(pts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut sorted = pts.to_vec();
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    sorted.dedup_by(|a, b| (a[0] - b[0]).abs() <= 1e-12 && (a[1] - b[1]).abs() <= 1e-12);
    if sorted.len() < 3 {
        return sorted;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| -> f64 {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut lower = Vec::with_capacity(sorted.len());
    for &p in &sorted {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 1e-12
        {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper = Vec::with_capacity(sorted.len());
    for &p in sorted.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 1e-12
        {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Exact 2D squared Euclidean distance transform (Felzenszwalb & Huttenlocher).
fn edt_2d(w: usize, h: usize, is_seed: impl Fn(usize) -> bool) -> Vec<f64> {
    const INF: f64 = 1e12;
    let mut grid: Vec<f64> = (0..w * h)
        .map(|idx| if is_seed(idx) { 0.0 } else { INF })
        .collect();
    let mut col = vec![0.0_f64; h];
    for x in 0..w {
        for y in 0..h {
            col[y] = grid[y * w + x];
        }
        let transformed = dt_1d(&col);
        for y in 0..h {
            grid[y * w + x] = transformed[y];
        }
    }
    for y in 0..h {
        let row = &grid[y * w..(y + 1) * w];
        let transformed = dt_1d(row);
        grid[y * w..(y + 1) * w].copy_from_slice(&transformed);
    }
    grid
}

fn dt_1d(f: &[f64]) -> Vec<f64> {
    let n = f.len();
    if n == 0 {
        return Vec::new();
    }
    let mut v = vec![0usize; n];
    let mut z = vec![0.0_f64; n + 1];
    let mut k = 0usize;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        let fq = f[q];
        let q_f = q as f64;
        let mut s;
        loop {
            let r = v[k];
            let r_f = r as f64;
            s = ((fq + q_f * q_f) - (f[r] + r_f * r_f)) / (2.0 * (q_f - r_f));
            if s > z[k] || k == 0 {
                break;
            }
            k -= 1;
        }
        if s <= z[k] {
            v[0] = q;
            z[1] = f64::INFINITY;
        } else {
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f64::INFINITY;
        }
    }
    let mut out = vec![0.0_f64; n];
    let mut k = 0usize;
    for (q, dst) in out.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let dx = q as f64 - v[k] as f64;
        *dst = dx * dx + f[v[k]];
    }
    out
}

fn collect_selection_coords(sel: Option<&Selection>, roi: RectRoi) -> Vec<Point> {
    match sel {
        Some(Selection::Line([a, b])) => line_pixels(*a, *b).collect(),
        Some(Selection::Polyline(pts) | Selection::Freeline(pts)) => polyline_pixels(pts).collect(),
        Some(Selection::Angle([p0, p1, p2])) => line_pixels(*p1, *p0)
            .chain(line_pixels(*p1, *p2).skip(1))
            .collect(),
        Some(Selection::MultiPoint(pts)) => pts.clone(),
        _ => (roi.y0..roi.y1)
            .flat_map(|y| (roi.x0..roi.x1).map(move |x| [x, y]))
            .filter(|&[x, y]| sel.is_none_or(|s| s.contains(x, y)))
            .collect(),
    }
}

fn fit_ellipse_moments(pts: &[[f64; 2]], px_w: f64, px_h: f64) -> (f64, f64, f64, f64, f64) {
    let n = pts.len() as f64;
    let (sx, sy) = pts
        .iter()
        .fold((0.0, 0.0), |(ax, ay), &[x, y]| (ax + x, ay + y));
    let cx = sx / n;
    let cy = sy / n;

    let (mut u20, mut u02, mut u11) = (0.0, 0.0, 0.0);
    for &[x, y] in pts {
        let dx = x - cx;
        let dy = y - cy;
        u20 += dx * dx;
        u02 += dy * dy;
        u11 += dx * dy;
    }
    u20 = u20 / n + (px_w * px_w) / 12.0;
    u02 = u02 / n + (px_h * px_h) / 12.0;
    u11 /= n;

    let common = ((u20 - u02) * (u20 - u02) + 4.0 * u11 * u11).sqrt();
    let lambda1 = 0.5 * (u20 + u02 + common);
    let lambda2 = (0.5 * (u20 + u02 - common)).max(0.0);
    let a0 = 2.0 * lambda1.sqrt();
    let b0 = 2.0 * lambda2.sqrt();
    let area = n * px_w * px_h;
    let scale = if a0 * b0 > 0.0 {
        (area / (PI * a0 * b0)).sqrt()
    } else {
        1.0
    };
    let major = 2.0 * a0 * scale;
    let minor = 2.0 * b0 * scale;

    let mut angle = (0.5 * (-2.0 * u11).atan2(u20 - u02)).to_degrees();
    while angle < 0.0 {
        angle += 180.0;
    }
    while angle >= 180.0 {
        angle -= 180.0;
    }
    if (major - minor).abs() <= 1e-12 && u11.abs() <= 1e-12 {
        angle = 0.0;
    }
    (cx, cy, major, minor, angle)
}

fn compute_mode(sorted: &[f64], min: f64, max: f64, is_float: bool) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if min == max {
        return min;
    }
    if is_float {
        const BINS: usize = 256;
        let mut counts = [0u64; BINS];
        let span = max - min;
        for &v in sorted {
            let bin = (((v - min) / span) * (BINS - 1) as f64)
                .round()
                .clamp(0.0, (BINS - 1) as f64) as usize;
            counts[bin] += 1;
        }
        let best_bin = counts
            .iter()
            .enumerate()
            .max_by(|(i, c1), (j, c2)| c1.cmp(c2).then_with(|| j.cmp(i)))
            .map_or(0, |(i, _)| i);
        min + (best_bin as f64 + 0.5) * span / BINS as f64
    } else {
        let mut best_val = sorted[0];
        let mut best_cnt = 1u64;
        let mut cur_val = sorted[0];
        let mut cur_cnt = 1u64;
        for &v in &sorted[1..] {
            if v == cur_val {
                cur_cnt += 1;
            } else {
                if cur_cnt > best_cnt {
                    best_cnt = cur_cnt;
                    best_val = cur_val;
                }
                cur_val = v;
                cur_cnt = 1;
            }
        }
        if cur_cnt > best_cnt {
            best_val = cur_val;
        }
        best_val
    }
}

fn selection_perimeter(sel: Option<&Selection>, roi: RectRoi, px_w: f64, px_h: f64) -> f64 {
    let seg_len = |a: Point, b: Point| -> f64 {
        (f64::from(a[0].abs_diff(b[0])) * px_w).hypot(f64::from(a[1].abs_diff(b[1])) * px_h)
    };
    match sel {
        None | Some(Selection::Rectangle(_)) => {
            2.0 * (f64::from(roi.width()) * px_w + f64::from(roi.height()) * px_h)
        }
        Some(Selection::Ellipse(r)) => {
            let a = 0.5 * f64::from(r.width()) * px_w;
            let b = 0.5 * f64::from(r.height()) * px_h;
            if a + b == 0.0 {
                return 0.0;
            }
            let h = ((a - b) / (a + b)).powi(2);
            PI * (a + b) * (1.0 + 3.0 * h / (10.0 + (4.0 - 3.0 * h).sqrt()))
        }
        Some(Selection::Polygon(pts) | Selection::Freehand(pts)) if pts.len() >= 2 => pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .map(|(&a, &b)| seg_len(a, b))
            .sum(),
        Some(Selection::Line([a, b])) => seg_len(*a, *b),
        Some(Selection::Polyline(pts) | Selection::Freeline(pts)) if pts.len() >= 2 => {
            pts.windows(2).map(|w| seg_len(w[0], w[1])).sum()
        }
        Some(Selection::Angle(pts)) => seg_len(pts[0], pts[1]) + seg_len(pts[1], pts[2]),
        Some(Selection::Mask { bounds, .. }) => {
            let coords: Vec<Point> = (bounds.y0..bounds.y1)
                .flat_map(|y| (bounds.x0..bounds.x1).map(move |x| [x, y]))
                .filter(|&[x, y]| sel.is_some_and(|s| s.contains(x, y)))
                .collect();
            traced_mask_perimeter(&coords, *bounds, px_w, px_h)
        }
        _ => 0.0,
    }
}

fn traced_mask_perimeter(coords: &[Point], roi: RectRoi, px_w: f64, px_h: f64) -> f64 {
    if coords.is_empty() {
        return 0.0;
    }
    let bw = roi.width() as usize;
    let bh = roi.height() as usize;
    let gw = bw + 2;
    let gh = bh + 2;
    let mut grid = vec![false; gw * gh];
    for &[x, y] in coords {
        if (roi.x0..roi.x1).contains(&x) && (roi.y0..roi.y1).contains(&y) {
            let lx = (x - roi.x0) as usize + 1;
            let ly = (y - roi.y0) as usize + 1;
            grid[ly * gw + lx] = true;
        }
    }

    let mut visited = vec![false; gw * gh];
    let mut total = 0.0;
    let mut queue = VecDeque::new();

    for sy in 1..=bh {
        for sx in 1..=bw {
            let start = sy * gw + sx;
            if !grid[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            queue.push_back(start);
            let mut local = vec![false; gw * gh];
            while let Some(idx) = queue.pop_front() {
                local[idx] = true;
                let cx = idx % gw;
                let cy = idx / gw;
                for ny in cy.saturating_sub(1)..=(cy + 1).min(gh - 1) {
                    for nx in cx.saturating_sub(1)..=(cx + 1).min(gw - 1) {
                        let nidx = ny * gw + nx;
                        if grid[nidx] && !visited[nidx] {
                            visited[nidx] = true;
                            queue.push_back(nidx);
                        }
                    }
                }
            }
            let (dirs, _) = trace_outer_boundary(&local, gw, gh, roi.x0, roi.y0);
            total += traced_perimeter(&dirs, px_w, px_h);
        }
    }
    total
}

fn pixel_corner_convex_hull(coords: &[Point], px_w: f64, px_h: f64) -> Vec<[f64; 2]> {
    if coords.is_empty() {
        return Vec::new();
    }
    let mut min_y = u32::MAX;
    let mut max_y = 0u32;
    for &[_, y] in coords {
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let rows = (max_y - min_y + 1) as usize;
    let mut row_min_x = vec![u32::MAX; rows];
    let mut row_max_x = vec![0u32; rows];
    for &[x, y] in coords {
        let r = (y - min_y) as usize;
        row_min_x[r] = row_min_x[r].min(x);
        row_max_x[r] = row_max_x[r].max(x);
    }
    let mut corners = Vec::with_capacity(rows * 4);
    for r in 0..rows {
        if row_min_x[r] == u32::MAX {
            continue;
        }
        let y0 = f64::from(min_y + r as u32) * px_h;
        let y1 = f64::from(min_y + r as u32 + 1) * px_h;
        let x0 = f64::from(row_min_x[r]) * px_w;
        let x1 = f64::from(row_max_x[r] + 1) * px_w;
        corners.push([x0, y0]);
        corners.push([x1, y0]);
        corners.push([x1, y1]);
        corners.push([x0, y1]);
    }
    andrew_monotone_chain_f64(&corners)
}

fn polygon_area_f64(poly: &[[f64; 2]]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let sum: f64 = poly
        .iter()
        .zip(poly.iter().cycle().skip(1))
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum();
    0.5 * sum.abs()
}

fn feret_metrics(hull: &[[f64; 2]]) -> (f64, f64, f64, f64, f64) {
    let m = hull.len();
    if m == 0 {
        return (0.0, 0.0, 0.0, 0.0, 0.0);
    }
    if m == 1 {
        return (0.0, hull[0][0], hull[0][1], 0.0, 0.0);
    }
    let mut max_d2 = -1.0;
    let mut best_i = 0;
    let mut best_j = 0;
    for i in 0..m {
        for j in (i + 1)..m {
            let dx = hull[j][0] - hull[i][0];
            let dy = hull[j][1] - hull[i][1];
            let d2 = dx * dx + dy * dy;
            if d2 > max_d2 {
                max_d2 = d2;
                best_i = i;
                best_j = j;
            }
        }
    }
    let feret = max_d2.max(0.0).sqrt();
    let dx = hull[best_j][0] - hull[best_i][0];
    let dy = hull[best_j][1] - hull[best_i][1];
    let mut feret_angle = (-dy).atan2(dx).to_degrees();
    while feret_angle < 0.0 {
        feret_angle += 180.0;
    }
    while feret_angle >= 180.0 {
        feret_angle -= 180.0;
    }

    let mut min_feret = f64::INFINITY;
    for i in 0..m {
        let a = hull[i];
        let b = hull[(i + 1) % m];
        let ex = b[0] - a[0];
        let ey = b[1] - a[1];
        let len = ex.hypot(ey);
        if len <= 1e-12 {
            continue;
        }
        let nx = -ey / len;
        let ny = ex / len;
        let mut p_min = f64::INFINITY;
        let mut p_max = f64::NEG_INFINITY;
        for &v in hull {
            let proj = v[0] * nx + v[1] * ny;
            p_min = p_min.min(proj);
            p_max = p_max.max(proj);
        }
        min_feret = min_feret.min(p_max - p_min);
    }
    if !min_feret.is_finite() {
        min_feret = 0.0;
    }
    (
        feret,
        hull[best_i][0],
        hull[best_i][1],
        feret_angle,
        min_feret,
    )
}

fn gauss_jordan_solve(mut mat: Vec<Vec<f64>>, mut rhs: Vec<f64>) -> Option<Vec<f64>> {
    let n = rhs.len();
    if n == 0 || mat.len() != n || mat.iter().any(|row| row.len() != n) {
        return None;
    }
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_val = mat[col][col].abs();
        for (r, row) in mat.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > pivot_val {
                pivot_val = v;
                pivot_row = r;
            }
        }
        if !pivot_val.is_finite() || pivot_val <= 1e-14 {
            return None;
        }
        if pivot_row != col {
            mat.swap(col, pivot_row);
            rhs.swap(col, pivot_row);
        }
        let diag = mat[col][col];
        for entry in &mut mat[col][col..n] {
            *entry /= diag;
        }
        rhs[col] /= diag;
        for r in 0..n {
            if r == col {
                continue;
            }
            let factor = mat[r][col];
            if factor == 0.0 {
                continue;
            }
            for c in col..n {
                mat[r][c] -= factor * mat[col][c];
            }
            rhs[r] -= factor * rhs[col];
        }
    }
    rhs.iter().all(|v| v.is_finite()).then_some(rhs)
}

fn fit_polynomial(xs: &[f64], ys: &[f64], degree: usize) -> Result<Vec<f64>, MeasurementError> {
    let m = degree + 1;
    if xs.len() < m {
        return Err(MeasurementError::NoFiniteSamples);
    }
    let mut ata = vec![vec![0.0; m]; m];
    let mut atb = vec![0.0; m];
    for (&x, &y) in xs.iter().zip(ys) {
        let mut pows = vec![1.0; 2 * degree + 1];
        for p in 1..pows.len() {
            pows[p] = pows[p - 1] * x;
        }
        for r in 0..m {
            atb[r] += pows[r] * y;
            for c in 0..m {
                ata[r][c] += pows[r + c];
            }
        }
    }
    gauss_jordan_solve(ata, atb).ok_or(MeasurementError::NoFiniteSamples)
}

fn eval_rodbard(params: &[f64], x: f64) -> f64 {
    let [a, b, c, d] = [params[0], params[1], params[2], params[3]];
    if c <= 0.0 {
        return d;
    }
    if x <= 0.0 {
        return if b >= 0.0 { a } else { d };
    }
    let ratio = (x / c).powf(b);
    if !ratio.is_finite() {
        return d;
    }
    d + (a - d) / (1.0 + ratio)
}

fn fit_rodbard(xs: &[f64], ys: &[f64]) -> Result<Vec<f64>, MeasurementError> {
    if xs.len() < 4 || xs.iter().any(|&x| x < 0.0) {
        return Err(MeasurementError::NoFiniteSamples);
    }
    let mut pairs: Vec<(f64, f64)> = xs.iter().copied().zip(ys.iter().copied()).collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let min_x = pairs.first().map_or(0.0, |p| p.0);
    let max_x = pairs.last().map_or(1.0, |p| p.0);
    if max_x <= min_x {
        return Err(MeasurementError::NoFiniteSamples);
    }
    let y_start = pairs.first().map_or(0.0, |p| p.1);
    let y_end = pairs.last().map_or(1.0, |p| p.1);
    let c_init = (0.5 * (min_x + max_x)).max(1e-6);

    let sse = |p: &[f64; 4]| -> f64 {
        xs.iter()
            .zip(ys)
            .map(|(&x, &y)| {
                let err = eval_rodbard(p, x) - y;
                err * err
            })
            .sum()
    };

    let mut best_params = [y_start, 1.0, c_init, y_end];
    let mut best_err = sse(&best_params);

    // Try a few initial b signs/scales for robustness on rising and falling curves.
    for b0 in [1.0, 2.0, -1.0, 0.5] {
        let mut params = [y_start, b0, c_init, y_end];
        let mut cur_err = sse(&params);
        let mut lambda = 1e-3;

        for _ in 0..160 {
            let mut jtj = vec![vec![0.0; 4]; 4];
            let mut jtr = vec![0.0; 4];

            for (&x, &y) in xs.iter().zip(ys) {
                let f0 = eval_rodbard(&params, x);
                let res = y - f0;
                let mut jac = [0.0; 4];
                for k in 0..4 {
                    let h = 1e-6 * params[k].abs().max(1.0);
                    let mut bumped = params;
                    bumped[k] += h;
                    jac[k] = (eval_rodbard(&bumped, x) - f0) / h;
                }
                for r in 0..4 {
                    jtr[r] += jac[r] * res;
                    for c in 0..4 {
                        jtj[r][c] += jac[r] * jac[c];
                    }
                }
            }
            for (k, row) in jtj.iter_mut().enumerate() {
                row[k] += lambda * row[k].max(1.0);
            }

            let Some(step) = gauss_jordan_solve(jtj, jtr) else {
                lambda *= 10.0;
                if lambda > 1e12 {
                    break;
                }
                continue;
            };
            let mut cand = [
                params[0] + step[0],
                params[1] + step[1],
                (params[2] + step[2]).max(1e-9),
                params[3] + step[3],
            ];
            if cand.iter().any(|v| !v.is_finite()) {
                lambda *= 10.0;
                continue;
            }
            cand[1] = cand[1].clamp(-50.0, 50.0);
            let cand_err = sse(&cand);
            if cand_err.is_finite() && cand_err <= cur_err {
                let rel_improv = (cur_err - cand_err) / cur_err.max(1e-12);
                params = cand;
                cur_err = cand_err;
                lambda = (lambda * 0.3).max(1e-10);
                if rel_improv < 1e-12 {
                    break;
                }
            } else {
                lambda *= 10.0;
                if lambda > 1e12 {
                    break;
                }
            }
        }

        if cur_err.is_finite() && cur_err < best_err {
            best_err = cur_err;
            best_params = params;
        }
    }

    if !best_err.is_finite() {
        return Err(MeasurementError::NoFiniteSamples);
    }
    Ok(best_params.to_vec())
}

struct RgbCanvas {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
    depth: Vec<f64>,
}

impl RgbCanvas {
    fn new(width: usize, height: usize, bg: [u8; 3]) -> Self {
        let count = width * height;
        let mut rgb = Vec::with_capacity(count * 3);
        for _ in 0..count {
            rgb.extend_from_slice(&bg);
        }
        Self {
            width,
            height,
            rgb,
            depth: vec![f64::NEG_INFINITY; count],
        }
    }

    fn plot_2d(&mut self, x: i32, y: i32, color: [u8; 3]) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        let offset = (y as usize * self.width + x as usize) * 3;
        self.rgb[offset..offset + 3].copy_from_slice(&color);
    }

    fn plot_3d(&mut self, x: i32, y: i32, z: f64, color: [u8; 3]) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        let idx = y as usize * self.width + x as usize;
        if z >= self.depth[idx] - 1e-9 {
            self.depth[idx] = z;
            let offset = idx * 3;
            self.rgb[offset..offset + 3].copy_from_slice(&color);
        }
    }

    fn draw_line_2d(&mut self, a: [f64; 3], b: [f64; 3], color: [u8; 3]) {
        let steps = (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).ceil() as usize;
        for i in 0..=steps {
            let t = i as f64 / steps.max(1) as f64;
            let x = (a[0] + (b[0] - a[0]) * t).round() as i32;
            let y = (a[1] + (b[1] - a[1]) * t).round() as i32;
            self.plot_2d(x, y, color);
        }
    }

    fn draw_line_3d(&mut self, a: [f64; 3], b: [f64; 3], color: [u8; 3]) {
        let steps = (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).ceil() as usize;
        for i in 0..=steps {
            let t = i as f64 / steps.max(1) as f64;
            let x = (a[0] + (b[0] - a[0]) * t).round() as i32;
            let y = (a[1] + (b[1] - a[1]) * t).round() as i32;
            let z = a[2] + (b[2] - a[2]) * t + 1e-4;
            self.plot_3d(x, y, z, color);
        }
    }

    fn fill_triangle(&mut self, a: [f64; 3], b: [f64; 3], c: [f64; 3], color: [u8; 3]) {
        let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as i32;
        let max_x = a[0].max(b[0]).max(c[0]).ceil().min((self.width - 1) as f64) as i32;
        let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as i32;
        let max_y = a[1]
            .max(b[1])
            .max(c[1])
            .ceil()
            .min((self.height - 1) as f64) as i32;

        let edge = |p: [f64; 3], q: [f64; 3], rx: f64, ry: f64| -> f64 {
            (rx - p[0]) * (q[1] - p[1]) - (ry - p[1]) * (q[0] - p[0])
        };
        let area = edge(a, b, c[0], c[1]);
        if area.abs() <= 1e-9 {
            return;
        }
        let inv = 1.0 / area;

        for py in min_y..=max_y {
            let ry = py as f64 + 0.5;
            for px in min_x..=max_x {
                let rx = px as f64 + 0.5;
                let w0 = edge(b, c, rx, ry) * inv;
                let w1 = edge(c, a, rx, ry) * inv;
                let w2 = edge(a, b, rx, ry) * inv;
                if w0 >= -1e-6 && w1 >= -1e-6 && w2 >= -1e-6 {
                    let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                    self.plot_3d(px, py, z, color);
                }
            }
        }
    }
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{measure_selection, Axes, PixelType};

    #[test]
    fn wand_trace_handles_legacy_four_eight_and_holes() {
        // 8x8 plane with a solid 3x3 square at (1..4, 1..4) plus diagonal pixel (4, 4)
        let mut pixels = vec![10u8; 64];
        for y in 1..4 {
            for x in 1..4 {
                pixels[y * 8 + x] = 200;
            }
        }
        pixels[4 * 8 + 4] = 200;
        let plane = Plane::from_samples(8, 8, Samples::Gray8(pixels)).unwrap();

        let legacy = wand_trace(&plane, [2, 2], 10.0, WandMode::Legacy).unwrap();
        assert_eq!(measure_selection(&plane, &legacy).unwrap().count, 9);

        let four = wand_trace(&plane, [2, 2], 10.0, WandMode::FourConnected).unwrap();
        assert_eq!(measure_selection(&plane, &four).unwrap().count, 9);

        let eight = wand_trace(&plane, [2, 2], 10.0, WandMode::EightConnected).unwrap();
        assert_eq!(measure_selection(&plane, &eight).unwrap().count, 10);

        // Donut shape with hole falls back to Selection::Mask
        let mut ring = vec![0u8; 49];
        for y in 1..6 {
            for x in 1..6 {
                ring[y * 7 + x] = 255;
            }
        }
        ring[3 * 7 + 3] = 0;
        let ring_plane = Plane::from_samples(7, 7, Samples::Gray8(ring)).unwrap();
        let ring_sel = wand_trace(&ring_plane, [1, 1], 0.0, WandMode::FourConnected).unwrap();
        assert!(matches!(ring_sel, Selection::Mask { .. }));
        assert!(!ring_sel.contains(3, 3));
        assert_eq!(measure_selection(&ring_plane, &ring_sel).unwrap().count, 24);
    }

    #[test]
    fn spline_circle_ellipse_and_convex_hull_fit_geometry() {
        let poly = Selection::Polygon(vec![[10, 10], [30, 10], [20, 18], [30, 30], [10, 30]]);
        let spline = fit_spline(&poly).unwrap();
        assert!(matches!(spline, Selection::Polygon(ref p) if p.len() > 5));

        let polyline = Selection::Polyline(vec![[2, 2], [10, 6], [20, 2]]);
        let spline_line = fit_spline(&polyline).unwrap();
        assert!(matches!(spline_line, Selection::Polyline(ref p) if p.len() > 3));

        // Circle points around (25, 25) radius 10
        let circle_pts: Vec<Point> = (0..16)
            .map(|i| {
                let a = i as f64 * (2.0 * PI / 16.0);
                [
                    (25.0 + 10.0 * a.cos()).round() as u32,
                    (25.0 + 10.0 * a.sin()).round() as u32,
                ]
            })
            .collect();
        let fitted_circle = fit_circle(&Selection::Polygon(circle_pts.clone()), 60, 60).unwrap();
        let cb = fitted_circle.bounds().unwrap();
        assert!((cb.width() as i32 - 20).abs() <= 2);
        assert!((cb.height() as i32 - 20).abs() <= 2);

        let fitted_ellipse = fit_ellipse_roi(&Selection::Polygon(circle_pts), 60, 60).unwrap();
        assert!(matches!(fitted_ellipse, Selection::Ellipse(_)));

        let hull = convex_hull(&poly).unwrap();
        assert_eq!(
            hull,
            Selection::Polygon(vec![[10, 10], [30, 10], [30, 30], [10, 30]])
        );
    }

    #[test]
    fn enlarge_band_inverse_rotate_scale_mask_and_combine() {
        let rect = Selection::Rectangle(RectRoi {
            x0: 10,
            y0: 10,
            x1: 20,
            y1: 20,
        });
        let enlarged = enlarge_selection(&rect, 2, 40, 40).unwrap();
        assert_eq!(
            enlarged,
            Selection::Rectangle(RectRoi {
                x0: 8,
                y0: 8,
                x1: 22,
                y1: 22
            })
        );
        let shrunk = enlarge_selection(&rect, -2, 40, 40).unwrap();
        assert_eq!(
            shrunk,
            Selection::Rectangle(RectRoi {
                x0: 12,
                y0: 12,
                x1: 18,
                y1: 18
            })
        );

        let poly = Selection::Polygon(vec![[10, 10], [20, 10], [20, 20], [10, 20]]);
        let band = make_band(&poly, 2, 40, 40).unwrap();
        assert!(band.contains(9, 15));
        assert!(!band.contains(15, 15));

        let inv = make_inverse(&rect, 30, 30).unwrap();
        assert!(inv.contains(0, 0));
        assert!(!inv.contains(15, 15));

        let rot = rotate_selection(&rect, 45.0, 40, 40).unwrap();
        assert!(rot.contains(15, 15));

        let scaled = scale_selection(&rect, 2.0, 0.5, true, 40, 40).unwrap();
        assert_eq!(
            scaled,
            Selection::Rectangle(RectRoi {
                x0: 5,
                y0: 13,
                x1: 25,
                y1: 18
            })
        );

        let mask_plane = create_mask_from_selection(&rect, 30, 30).unwrap();
        let round_trip = create_selection_from_mask(&mask_plane, 128.0, 255.0).unwrap();
        assert_eq!(round_trip.bounds(), rect.bounds());

        let rect_b = Selection::Rectangle(RectRoi {
            x0: 15,
            y0: 10,
            x1: 25,
            y1: 20,
        });
        let and_sel = combine_selections(&rect, &rect_b, SelectionCombineOp::And, 40, 40).unwrap();
        assert_eq!(
            and_sel.bounds(),
            Some(RectRoi {
                x0: 15,
                y0: 10,
                x1: 20,
                y1: 20
            })
        );
        let xor_sel = combine_selections(&rect, &rect_b, SelectionCombineOp::Xor, 40, 40).unwrap();
        assert!(xor_sel.contains(12, 15));
        assert!(!xor_sel.contains(17, 15));
        assert!(xor_sel.contains(22, 15));
    }

    #[test]
    fn measure_extended_covers_all_fields_threshold_and_angle() {
        let mut pixels = vec![10.0_f32; 16];
        pixels[5] = 100.0;
        pixels[6] = 200.0;
        pixels[9] = f32::NAN;
        let plane = Plane::from_samples(4, 4, Samples::Gray32(pixels)).unwrap();
        let rect = Selection::Rectangle(RectRoi {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 4,
        });
        let ext = measure_extended(&plane, Some(&rect), None, Some((50.0, 250.0))).unwrap();
        assert_eq!(ext.count, 2);
        assert_eq!(ext.min, 100.0);
        assert_eq!(ext.max, 200.0);
        assert_eq!(ext.mean, 150.0);
        assert_eq!(ext.median, 150.0);
        assert!((ext.area_fraction - 100.0 * 2.0 / 15.0).abs() < 1e-9);
        assert_eq!(ext.angle_deg, None);

        // Angle measurement populates angle_deg
        let angle = Selection::Angle([[3, 1], [1, 1], [1, 3]]);
        let ext_ang = measure_extended(&plane, Some(&angle), None, None).unwrap();
        assert!((ext_ang.angle_deg.unwrap() - 90.0).abs() < 1e-12);
    }

    #[test]
    fn intensity_calibration_fits_and_applies_all_models() {
        let mut line = IntensityCalibration {
            function: CalibrationFunction::StraightLine,
            unit: "mg/mL".into(),
            coeffs: vec![],
            known_x: vec![0.0, 1.0, 2.0, 3.0],
            known_y: vec![5.0, 7.0, 9.0, 11.0],
        };
        line.fit().unwrap();
        assert!((line.apply(4.0) - 13.0).abs() < 1e-9);

        let mut poly2 = IntensityCalibration {
            function: CalibrationFunction::Poly2,
            unit: "u".into(),
            coeffs: vec![],
            known_x: vec![0.0, 1.0, 2.0, 3.0],
            known_y: vec![1.0, 4.0, 11.0, 22.0],
        };
        poly2.fit().unwrap();
        assert!((poly2.apply(4.0) - (1.0 + 4.0 + 2.0 * 16.0)).abs() < 1e-8);

        let mut poly3 = IntensityCalibration {
            function: CalibrationFunction::Poly3,
            unit: "u".into(),
            coeffs: vec![],
            known_x: vec![0.0, 1.0, 2.0, 3.0, 4.0],
            known_y: vec![2.0, 4.0, 12.0, 32.0, 70.0],
        };
        poly3.fit().unwrap();
        assert!((poly3.apply(2.0) - 12.0).abs() < 1e-8);

        let mut exp_cal = IntensityCalibration {
            function: CalibrationFunction::Exponential,
            unit: "u".into(),
            coeffs: vec![],
            known_x: vec![0.0, 1.0, 2.0, 3.0],
            known_y: vec![
                2.0,
                2.0 * 0.5_f64.exp(),
                2.0 * 1.0_f64.exp(),
                2.0 * 1.5_f64.exp(),
            ],
        };
        exp_cal.fit().unwrap();
        assert!((exp_cal.apply(2.0) - 2.0 * 1.0_f64.exp()).abs() < 1e-8);

        let true_p = [100.0, 1.5, 50.0, 10.0];
        let rx = vec![1.0, 10.0, 25.0, 50.0, 100.0, 250.0, 1000.0];
        let ry: Vec<f64> = rx.iter().map(|&x| eval_rodbard(&true_p, x)).collect();
        let mut rodbard = IntensityCalibration {
            function: CalibrationFunction::Rodbard,
            unit: "ng/mL".into(),
            coeffs: vec![],
            known_x: rx.clone(),
            known_y: ry.clone(),
        };
        rodbard.fit().unwrap();
        for (&x, &y) in rx.iter().zip(&ry) {
            assert!((rodbard.apply(x) - y).abs() < 1e-3);
        }

        let od = IntensityCalibration {
            function: CalibrationFunction::UncalibratedOd,
            unit: "OD".into(),
            coeffs: vec![],
            known_x: vec![],
            known_y: vec![],
        };
        assert!((od.apply(255.0) - 0.0).abs() < 1e-12);
        assert!((od.apply(25.5) - 1.0).abs() < 1e-12);
        assert!(od.apply(0.0).is_finite());
    }

    #[test]
    fn surface_plot_gel_analysis_colocalization_and_stack_stats() {
        let mut vals = Vec::with_capacity(64);
        for y in 0..8 {
            for x in 0..8 {
                vals.push((x * 20 + y * 10) as u8);
            }
        }
        let plane = Plane::from_samples(8, 8, Samples::Gray8(vals)).unwrap();
        let surf = render_surface_plot(&plane, None, &SurfacePlotOptions::default()).unwrap();
        assert_eq!(surf.pixel_type(), PixelType::Rgb8);
        assert_eq!((surf.width(), surf.height()), (512, 512));

        let custom_surf = render_surface_plot(
            &plane,
            None,
            &SurfacePlotOptions {
                polygon_multiplier: 0.5,
                wireframe: true,
                shade: false,
                draw_axis: false,
                invert_z: true,
                black_bg: true,
                smooth: false,
            },
        )
        .unwrap();
        assert_eq!(custom_surf.pixel_type(), PixelType::Rgb8);

        // Gel lane profile, plotting, and peak integration
        let lane0 = vec![0.0, 50.0, 100.0, 50.0, 0.0];
        let lane1 = vec![0.0, 25.0, 50.0, 25.0, 0.0];
        let extracted = gel_lane_profile(
            &plane,
            RectRoi {
                x0: 0,
                y0: 0,
                x1: 4,
                y1: 5,
            },
        );
        assert_eq!(extracted.len(), 5);
        let gel_img = render_gel_lanes_plot(&[lane0.clone(), lane1.clone()]).unwrap();
        assert_eq!(gel_img.pixel_type(), PixelType::Rgb8);
        let peaks = integrate_gel_peaks(&[lane0, lane1]);
        assert_eq!(peaks.len(), 2);
        assert!((peaks[0].percent - 200.0 / 3.0).abs() < 1e-9);
        assert!((peaks[1].percent - 100.0 / 3.0).abs() < 1e-9);

        // Colocalization
        let a = Plane::from_samples(2, 2, Samples::Gray8(vec![0, 10, 20, 30])).unwrap();
        let b = Plane::from_samples(2, 2, Samples::Gray8(vec![0, 20, 40, 60])).unwrap();
        let coloc = colocalization_metrics(&a, &b, None).unwrap();
        assert_eq!(coloc.count, 4);
        assert!((coloc.pearson_r - 1.0).abs() < 1e-12);
        assert!((coloc.manders_m1 - 1.0).abs() < 1e-12);
        assert!((coloc.manders_m2 - 1.0).abs() < 1e-12);
        assert!((coloc.overlap_r - 1.0).abs() < 1e-12);

        // Stack Z-profile and stack statistics
        let p0 = Plane::from_samples(2, 2, Samples::Gray8(vec![10, 10, 10, 10])).unwrap();
        let p1 = Plane::from_samples(2, 2, Samples::Gray8(vec![30, 30, 30, 30])).unwrap();
        let mut stack = Stack::from_planes(
            vec![p0.clone(), p1],
            Axes {
                channels: 1,
                slices: 2,
                frames: 1,
            },
        )
        .unwrap();
        stack.spacing = Some(2.5);
        let zp = z_axis_profile(&stack, None, 0, 0).unwrap();
        assert_eq!(zp.step, 2.5);
        assert_eq!(zp.values, vec![10.0, 30.0]);
        let st = stack_statistics(&stack).unwrap();
        assert_eq!(st.count, 8);
        assert_eq!(st.mean, 20.0);
        assert_eq!(st.min, 10.0);
        assert_eq!(st.max, 30.0);

        // Single-plane stack edge case
        let single_stack = Stack::from_plane(p0);
        assert_eq!(
            z_axis_profile(&single_stack, None, 0, 0).unwrap().values,
            vec![10.0]
        );
        assert_eq!(stack_statistics(&single_stack).unwrap().count, 4);
    }

    #[test]
    fn selection_variants_work_in_measure_profile_process_and_nan_guards() {
        use crate::{profile, Operation};

        let plane = Plane::from_samples(5, 5, Samples::Gray8((0u8..25).collect())).unwrap();

        let angle = Selection::Angle([[3, 1], [1, 1], [1, 3]]);
        let angle_m = measure_selection(&plane, &angle).unwrap();
        assert_eq!(angle_m.count, 5);
        let angle_prof = profile(&plane, &angle, None).unwrap().unwrap();
        assert!(!angle_prof.values.is_empty());
        // Degenerate zero-length angle returns None for profile cleanly
        let deg_angle = Selection::Angle([[2, 2], [2, 2], [2, 2]]);
        assert!(profile(&plane, &deg_angle, None).unwrap().is_none());

        let mp = Selection::MultiPoint(vec![[0, 0], [4, 4]]);
        let mp_m = measure_selection(&plane, &mp).unwrap();
        assert_eq!(mp_m.count, 2);
        assert_eq!(mp_m.sum, 24.0);
        assert!(profile(&plane, &mp, None).unwrap().is_none());

        let mask = Selection::Mask {
            bounds: RectRoi {
                x0: 1,
                y0: 1,
                x1: 3,
                y1: 3,
            },
            mask: vec![true, false, false, true],
        };
        let mask_m = measure_selection(&plane, &mask).unwrap();
        assert_eq!(mask_m.count, 2);
        assert_eq!(mask_m.sum, 6.0 + 12.0);
        let inverted = plane.process(Operation::Invert, Some(&mask)).unwrap();
        assert_eq!(inverted.sample(1, 1).unwrap().intensity(), 255.0 - 6.0);
        assert_eq!(inverted.sample(2, 1).unwrap().intensity(), 7.0);

        // Edge-touching wand_trace falls back safely to Mask with valid bounds
        let mut edge_pix = vec![0u8; 16];
        edge_pix[14] = 200;
        edge_pix[15] = 200;
        let edge_plane = Plane::from_samples(4, 4, Samples::Gray8(edge_pix)).unwrap();
        let edge_sel = wand_trace(&edge_plane, [3, 3], 0.0, WandMode::FourConnected).unwrap();
        assert_eq!(measure_selection(&edge_plane, &edge_sel).unwrap().count, 2);

        // NaN-only Gray32 guards and RGBA alpha preservation
        let nan_plane = Plane::from_samples(2, 2, Samples::Gray32(vec![f32::NAN; 4])).unwrap();
        assert_eq!(
            measure_extended(&nan_plane, None, None, None).unwrap_err(),
            MeasurementError::NoFiniteSamples
        );
        assert_eq!(
            colocalization_metrics(&nan_plane, &nan_plane, None).unwrap_err(),
            MeasurementError::NoFiniteSamples
        );
        let nan_stack = Stack::from_plane(nan_plane);
        assert_eq!(
            stack_statistics(&nan_stack).unwrap_err(),
            MeasurementError::NoFiniteSamples
        );
        assert!(matches!(
            z_axis_profile(&nan_stack, None, 0, 0),
            Err(MeasurementError::NoFiniteSamples)
        ));

        let rgba = Plane::from_samples(2, 1, Samples::Rgba8(vec![10, 20, 30, 77, 40, 50, 60, 128]))
            .unwrap();
        let proc_rgba = rgba
            .process(Operation::Invert, Some(&Selection::Point([0, 0])))
            .unwrap();
        assert_eq!(
            proc_rgba.samples(),
            &Samples::Rgba8(vec![245, 235, 225, 77, 40, 50, 60, 128])
        );
    }
}
