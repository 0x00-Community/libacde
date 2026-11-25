use std::f64::consts::TAU;

use kurbo::{BezPath, PathEl, Point, Shape, Vec2};

use super::Canvas;
use crate::gpu::Scene;

impl Canvas {
    pub(super) fn svg_path(d: &str) -> BezPath {
        if let Ok(path) = BezPath::from_svg(d) {
            return path;
        }
        let cuts: Vec<usize> = d.char_indices().filter(|&(i, c)| i > 0 && c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E')).map(|(i, _)| i).collect();
        let (mut lo, mut hi, mut best) = (0, cuts.len(), BezPath::new());
        while lo < hi {
            let mid = (lo + hi) / 2;
            match BezPath::from_svg(&d[..cuts[mid]]) {
                Ok(path) => (best, lo) = (path, mid + 1),
                Err(_) => hi = mid,
            }
        }
        best
    }

    pub(super) fn ensure_start(&mut self, p: Point) {
        if self.path.elements().is_empty() {
            self.path.move_to(p);
        }
    }

    pub(super) fn close_path(&mut self) {
        if !self.path.elements().is_empty() {
            self.path.close_path();
        }
    }

    pub(super) fn line_to(&mut self, p: Point) {
        match self.path.elements().is_empty() {
            true => self.path.move_to(p),
            false => self.path.line_to(p),
        }
    }

    pub(super) fn append(&mut self, els: impl Iterator<Item = PathEl>) {
        let t = self.state.transform;
        for el in els {
            match el {
                PathEl::MoveTo(p) => self.path.move_to(t * p),
                PathEl::LineTo(p) => self.path.line_to(t * p),
                PathEl::QuadTo(a, b) => self.path.quad_to(t * a, t * b),
                PathEl::CurveTo(a, b, c) => self.path.curve_to(t * a, t * b, t * c),
                PathEl::ClosePath => self.close_path(),
            }
        }
    }

    pub(super) fn ellipse(&mut self, center: Point, radii: (f64, f64), rotation: f64, a0: f64, a1: f64, ccw: bool) {
        if !(radii.0 >= 0.0 && radii.1 >= 0.0) || ![center.x, center.y, rotation, a0, a1].iter().all(|v| v.is_finite()) {
            return;
        }
        let sweep = match ccw {
            false if a1 - a0 >= TAU => TAU,
            false => (a1 - a0).rem_euclid(TAU),
            true if a0 - a1 >= TAU => -TAU,
            true => -(a0 - a1).rem_euclid(TAU),
        };
        let arc = kurbo::Arc::new(center, Vec2::new(radii.0, radii.1), a0, sweep, rotation);
        let start = self.state.transform
            * arc.path_elements(Scene::TOLERANCE).next().map_or(center, |el| match el {
                PathEl::MoveTo(p) => p,
                _ => center,
            });
        self.line_to(start);
        self.append(arc.append_iter(Scene::TOLERANCE));
    }

    pub(super) fn arc_to(&mut self, p1: Point, p2: Point, radius: f64) {
        let t = self.state.transform;
        match self.path.elements().last().copied() {
            Some(PathEl::MoveTo(last) | PathEl::LineTo(last) | PathEl::QuadTo(_, last) | PathEl::CurveTo(_, _, last)) => {
                self.arc_to_from(t.inverse() * last, p1, p2, radius)
            }
            Some(PathEl::ClosePath) | None => self.path.move_to(t * p1),
        }
    }

    fn arc_to_from(&mut self, p0: Point, p1: Point, p2: Point, radius: f64) {
        let t = self.state.transform;
        let (v1, v2) = (p0 - p1, p2 - p1);
        let (l1, l2) = (v1.hypot(), v2.hypot());
        let angle = (v1.dot(v2) / (l1 * l2)).clamp(-1.0, 1.0).acos();
        if radius <= 0.0 || l1 == 0.0 || l2 == 0.0 || angle.abs() < 1e-9 || (angle - std::f64::consts::PI).abs() < 1e-9 {
            self.line_to(t * p1);
            return;
        }
        let d = radius / (angle / 2.0).tan();
        let (u1, u2) = (v1 / l1, v2 / l2);
        let (t1, t2) = (p1 + u1 * d, p1 + u2 * d);
        let bisect = (u1 + u2).normalize();
        let center = p1 + bisect * (radius / (angle / 2.0).sin());
        let (a0, a1) = ((t1 - center).atan2(), (t2 - center).atan2());
        let ccw = v1.cross(v2) > 0.0;
        self.line_to(t * t1);
        self.ellipse(center, (radius, radius), 0.0, a0, a1, ccw);
    }
}
