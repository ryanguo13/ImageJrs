use crate::RectRoi;

pub type Point = [u32; 2];

#[derive(Clone, Debug, PartialEq)]
pub enum Selection {
    Rectangle(RectRoi),
    Ellipse(RectRoi),
    Polygon(Vec<Point>),
    Freehand(Vec<Point>),
    Line([Point; 2]),
    Polyline(Vec<Point>),
    Freeline(Vec<Point>),
    Point(Point),
    Angle([Point; 3]),
    MultiPoint(Vec<Point>),
    Mask { bounds: RectRoi, mask: Vec<bool> },
}

impl Selection {
    /// Compute the interior angle in `[0.0, 180.0]` degrees at vertex `points[1]`.
    pub fn angle_degrees(points: [Point; 3]) -> f64 {
        let ax = f64::from(points[0][0]) - f64::from(points[1][0]);
        let ay = f64::from(points[0][1]) - f64::from(points[1][1]);
        let bx = f64::from(points[2][0]) - f64::from(points[1][0]);
        let by = f64::from(points[2][1]) - f64::from(points[1][1]);
        if (ax == 0.0 && ay == 0.0) || (bx == 0.0 && by == 0.0) {
            return 0.0;
        }
        let cross = (ax * by - ay * bx).abs();
        let dot = ax * bx + ay * by;
        cross.atan2(dot).to_degrees().clamp(0.0, 180.0)
    }

    pub fn bounds(&self) -> Option<RectRoi> {
        match self {
            Self::Rectangle(bounds) | Self::Ellipse(bounds) => Some(*bounds),
            Self::Polygon(points)
            | Self::Freehand(points)
            | Self::Polyline(points)
            | Self::Freeline(points)
            | Self::MultiPoint(points) => point_bounds(points),
            Self::Line(points) => point_bounds(points),
            Self::Angle(points) => point_bounds(points),
            Self::Point(point) => point_bounds(std::slice::from_ref(point)),
            Self::Mask { bounds, mask } => {
                let expected = (bounds.width() as usize).checked_mul(bounds.height() as usize);
                (!bounds.is_empty() && expected == Some(mask.len())).then_some(*bounds)
            }
        }
    }

    pub fn contains(&self, x: u32, y: u32) -> bool {
        match self {
            Self::Rectangle(roi) => (roi.x0..roi.x1).contains(&x) && (roi.y0..roi.y1).contains(&y),
            Self::Ellipse(roi) => {
                if roi.is_empty() {
                    return false;
                }
                let dx = f64::from(x) + 0.5 - (f64::from(roi.x0) + f64::from(roi.x1)) * 0.5;
                let dy = f64::from(y) + 0.5 - (f64::from(roi.y0) + f64::from(roi.y1)) * 0.5;
                let a = (f64::from(roi.x1) - f64::from(roi.x0)) * 0.5;
                let b = (f64::from(roi.y1) - f64::from(roi.y0)) * 0.5;
                (dx / a).powi(2) + (dy / b).powi(2) <= 1.0
            }
            Self::Polygon(points) | Self::Freehand(points) => within_polygon(points, x, y),
            Self::Line([a, b]) => line_pixels(*a, *b).any(|point| point == [x, y]),
            Self::Polyline(points) | Self::Freeline(points) => {
                polyline_pixels(points).any(|point| point == [x, y])
            }
            Self::Point(point) => *point == [x, y],
            Self::Angle(points) => {
                line_pixels(points[1], points[0]).any(|point| point == [x, y])
                    || line_pixels(points[1], points[2]).any(|point| point == [x, y])
            }
            Self::MultiPoint(points) => points.contains(&[x, y]),
            Self::Mask { bounds, mask } => {
                if !(bounds.x0..bounds.x1).contains(&x) || !(bounds.y0..bounds.y1).contains(&y) {
                    return false;
                }
                let width = bounds.width() as usize;
                let Some(expected) = width.checked_mul(bounds.height() as usize) else {
                    return false;
                };
                if mask.len() != expected {
                    return false;
                }
                let idx = (y - bounds.y0) as usize * width + (x - bounds.x0) as usize;
                mask.get(idx).copied().unwrap_or(false)
            }
        }
    }

    pub fn translate(&mut self, dx: i64, dy: i64, width: u32, height: u32) {
        let Some(bounds) = self.bounds() else { return };
        if bounds.x1 > width || bounds.y1 > height {
            return;
        }
        let dx = dx.clamp(-i64::from(bounds.x0), i64::from(width - bounds.x1));
        let dy = dy.clamp(-i64::from(bounds.y0), i64::from(height - bounds.y1));
        let move_point = |point: &mut Point| {
            point[0] = (i64::from(point[0]) + dx) as u32;
            point[1] = (i64::from(point[1]) + dy) as u32;
        };
        match self {
            Self::Rectangle(roi) | Self::Ellipse(roi) | Self::Mask { bounds: roi, .. } => {
                let mut top_left = [roi.x0, roi.y0];
                let mut bottom_right = [roi.x1, roi.y1];
                move_point(&mut top_left);
                move_point(&mut bottom_right);
                [roi.x0, roi.y0] = top_left;
                [roi.x1, roi.y1] = bottom_right;
            }
            Self::Polygon(points)
            | Self::Freehand(points)
            | Self::Polyline(points)
            | Self::Freeline(points)
            | Self::MultiPoint(points) => points.iter_mut().for_each(move_point),
            Self::Line(points) => points.iter_mut().for_each(move_point),
            Self::Angle(points) => points.iter_mut().for_each(move_point),
            Self::Point(point) => move_point(point),
        }
    }
}

pub fn point_bounds(points: &[Point]) -> Option<RectRoi> {
    let &[x, y] = points.first()?;
    let mut bounds = RectRoi {
        x0: x,
        y0: y,
        x1: x.checked_add(1)?,
        y1: y.checked_add(1)?,
    };
    for &[x, y] in &points[1..] {
        bounds.x0 = bounds.x0.min(x);
        bounds.y0 = bounds.y0.min(y);
        bounds.x1 = bounds.x1.max(x.checked_add(1)?);
        bounds.y1 = bounds.y1.max(y.checked_add(1)?);
    }
    Some(bounds)
}

pub fn line_pixels(a: Point, b: Point) -> impl Iterator<Item = Point> {
    let dx = f64::from(b[0]) - f64::from(a[0]);
    let dy = f64::from(b[1]) - f64::from(a[1]);
    let steps = dx.abs().max(dy.abs()) as u32;
    (0..=steps).map(move |step| {
        let progress = f64::from(step) / f64::from(steps.max(1));
        [
            (f64::from(a[0]) + dx * progress).round() as u32,
            (f64::from(a[1]) + dy * progress).round() as u32,
        ]
    })
}

/// Chain pixel coordinates along consecutive open-polyline segments without repeating shared vertices.
pub fn polyline_pixels(points: &[Point]) -> impl Iterator<Item = Point> + '_ {
    points.windows(2).enumerate().flat_map(|(index, segment)| {
        line_pixels(segment[0], segment[1]).skip(usize::from(index > 0))
    })
}

fn within_polygon(points: &[Point], x: u32, y: u32) -> bool {
    let x = f64::from(x) + 0.5;
    let y = f64::from(y) + 0.5;
    let mut inside = false;
    if points.len() >= 3 {
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            let [ax, ay] = a.map(f64::from);
            let [bx, by] = b.map(f64::from);
            if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
                inside = !inside;
            }
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polyline_pixels_skips_shared_vertices_and_handles_short_inputs() {
        assert_eq!(
            polyline_pixels(&[]).collect::<Vec<_>>(),
            Vec::<Point>::new()
        );
        assert_eq!(
            polyline_pixels(&[[2, 3]]).collect::<Vec<_>>(),
            Vec::<Point>::new()
        );
        assert_eq!(
            polyline_pixels(&[[1, 1], [4, 1], [4, 5]]).collect::<Vec<_>>(),
            vec![
                [1, 1],
                [2, 1],
                [3, 1],
                [4, 1],
                [4, 2],
                [4, 3],
                [4, 4],
                [4, 5],
            ]
        );
        // Duplicate consecutive vertex after the first segment does not repeat [4, 1].
        assert_eq!(
            polyline_pixels(&[[1, 1], [4, 1], [4, 1], [4, 3]]).collect::<Vec<_>>(),
            vec![[1, 1], [2, 1], [3, 1], [4, 1], [4, 2], [4, 3]]
        );
    }

    #[test]
    fn angle_multipoint_and_mask_bounds_contains_translate_and_angle_degrees() {
        // Angle degrees: 90, 0, 180, 45, degenerate
        assert!((Selection::angle_degrees([[4, 1], [1, 1], [1, 4]]) - 90.0).abs() < 1e-12);
        assert!((Selection::angle_degrees([[5, 1], [1, 1], [3, 1]]) - 0.0).abs() < 1e-12);
        assert!((Selection::angle_degrees([[0, 1], [2, 1], [5, 1]]) - 180.0).abs() < 1e-12);
        assert!((Selection::angle_degrees([[4, 1], [1, 1], [4, 4]]) - 45.0).abs() < 1e-12);
        assert_eq!(Selection::angle_degrees([[1, 1], [1, 1], [4, 4]]), 0.0);
        assert_eq!(Selection::angle_degrees([[4, 1], [1, 1], [1, 1]]), 0.0);

        let mut angle = Selection::Angle([[4, 1], [1, 1], [1, 4]]);
        assert_eq!(
            angle.bounds(),
            Some(RectRoi {
                x0: 1,
                y0: 1,
                x1: 5,
                y1: 5
            })
        );
        assert!(angle.contains(1, 1));
        assert!(angle.contains(3, 1));
        assert!(angle.contains(1, 3));
        assert!(!angle.contains(3, 3));
        angle.translate(10, -5, 10, 10);
        assert_eq!(angle, Selection::Angle([[9, 0], [6, 0], [6, 3]]));

        // MultiPoint
        let empty_mp = Selection::MultiPoint(Vec::new());
        assert_eq!(empty_mp.bounds(), None);
        assert!(!empty_mp.contains(0, 0));

        let mut mp = Selection::MultiPoint(vec![[2, 3], [5, 1], [4, 4]]);
        assert_eq!(
            mp.bounds(),
            Some(RectRoi {
                x0: 2,
                y0: 1,
                x1: 6,
                y1: 5
            })
        );
        assert!(mp.contains(2, 3));
        assert!(mp.contains(5, 1));
        assert!(!mp.contains(3, 3));
        mp.translate(-5, 2, 10, 10);
        assert_eq!(mp, Selection::MultiPoint(vec![[0, 5], [3, 3], [2, 6]]));

        // Mask
        let empty_mask = Selection::Mask {
            bounds: RectRoi {
                x0: 2,
                y0: 2,
                x1: 2,
                y1: 4,
            },
            mask: Vec::new(),
        };
        assert_eq!(empty_mask.bounds(), None);
        assert!(!empty_mask.contains(2, 2));

        let mismatched_mask = Selection::Mask {
            bounds: RectRoi {
                x0: 0,
                y0: 0,
                x1: 2,
                y1: 2,
            },
            mask: vec![true; 3],
        };
        assert_eq!(mismatched_mask.bounds(), None);
        assert!(!mismatched_mask.contains(0, 0));

        let mut mask = Selection::Mask {
            bounds: RectRoi {
                x0: 1,
                y0: 2,
                x1: 3,
                y1: 4,
            },
            mask: vec![true, false, false, true],
        };
        assert_eq!(
            mask.bounds(),
            Some(RectRoi {
                x0: 1,
                y0: 2,
                x1: 3,
                y1: 4
            })
        );
        assert!(mask.contains(1, 2));
        assert!(!mask.contains(2, 2));
        assert!(!mask.contains(1, 3));
        assert!(mask.contains(2, 3));
        assert!(!mask.contains(0, 2));
        assert!(!mask.contains(3, 3));
        mask.translate(2, -1, 10, 10);
        assert_eq!(
            mask.bounds(),
            Some(RectRoi {
                x0: 3,
                y0: 1,
                x1: 5,
                y1: 3
            })
        );
        assert!(mask.contains(3, 1));
        assert!(mask.contains(4, 2));
        assert!(!mask.contains(1, 2));
    }
}
