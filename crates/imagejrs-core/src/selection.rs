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
}

impl Selection {
    pub fn bounds(&self) -> Option<RectRoi> {
        match self {
            Self::Rectangle(bounds) | Self::Ellipse(bounds) => Some(*bounds),
            Self::Polygon(points)
            | Self::Freehand(points)
            | Self::Polyline(points)
            | Self::Freeline(points) => point_bounds(points),
            Self::Line(points) => point_bounds(points),
            Self::Point(point) => point_bounds(std::slice::from_ref(point)),
        }
    }

    pub fn contains(&self, x: u32, y: u32) -> bool {
        match self {
            Self::Rectangle(roi) => (roi.x0..roi.x1).contains(&x) && (roi.y0..roi.y1).contains(&y),
            Self::Ellipse(roi) => {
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
            Self::Rectangle(roi) | Self::Ellipse(roi) => {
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
            | Self::Freeline(points) => points.iter_mut().for_each(move_point),
            Self::Line(points) => points.iter_mut().for_each(move_point),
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
}
