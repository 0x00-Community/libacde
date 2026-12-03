use kurbo::{Affine, PathEl, Point, Rect, Shape};

#[derive(Clone, Copy)]
struct Level {
    bounds: Rect,
    encoded: bool,
}

pub(crate) struct Clips {
    root: Rect,
    levels: Vec<Level>,
}

impl Clips {
    pub(crate) fn new(root: Rect) -> Self {
        Self { root, levels: Vec::new() }
    }

    pub(crate) fn root(&self) -> Rect {
        self.root
    }

    pub(crate) fn bounds(&self) -> Rect {
        self.levels.last().map_or(self.root, |l| l.bounds)
    }

    pub(crate) fn push(&mut self, clip: &impl Shape, transform: Affine, layer: bool) -> bool {
        let parent = self.bounds();
        if !layer && axis_rect(clip, transform).is_some_and(|rect| covers(rect, parent)) {
            self.levels.push(Level { bounds: parent, encoded: false });
            return false;
        }
        let bounds = transform.transform_rect_bbox(clip.bounding_box()).intersect(parent);
        self.levels.push(Level { bounds, encoded: true });
        true
    }

    pub(crate) fn pop(&mut self) -> bool {
        self.levels.pop().is_none_or(|l| l.encoded)
    }
}

fn covers(rect: Rect, parent: Rect) -> bool {
    parent.width() <= 0.0 || parent.height() <= 0.0 || (rect.x0 <= parent.x0 && rect.y0 <= parent.y0 && rect.x1 >= parent.x1 && rect.y1 >= parent.y1)
}

pub(crate) fn axis_rect(clip: &impl Shape, transform: Affine) -> Option<Rect> {
    let [_, b, c, ..] = transform.as_coeffs();
    if b != 0.0 || c != 0.0 {
        return None;
    }
    let rect = match clip.as_rect() {
        Some(rect) => rect,
        None => path_rect(clip.path_elements(0.1))?,
    };
    Some(transform.transform_rect_bbox(rect))
}

fn path_rect(elements: impl Iterator<Item = PathEl>) -> Option<Rect> {
    let mut points: Vec<Point> = Vec::with_capacity(5);
    let mut closed = false;
    for (i, element) in elements.enumerate() {
        match element {
            PathEl::MoveTo(p) if i == 0 => points.push(p),
            PathEl::LineTo(p) if !closed && !points.is_empty() => points.push(p),
            PathEl::ClosePath if !closed => closed = true,
            _ => return None,
        }
    }
    if points.len() == 5 && points[4] == points[0] {
        points.pop();
    }
    let [a, b, c, d] = points[..] else { return None };
    let around = |[p, q, r, s]: [Point; 4]| p.x == q.x && q.y == r.y && r.x == s.x && s.y == p.y;
    if !(around([a, b, c, d]) || around([b, c, d, a])) {
        return None;
    }
    let rect = Rect::from_points(a, c);
    (rect.width() > 0.0 && rect.height() > 0.0).then_some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{BezPath, RoundedRect};

    const VIEW: Rect = Rect::new(0.0, 0.0, 400.0, 300.0);

    fn path(points: &[(f64, f64)], close: bool) -> BezPath {
        let mut path = BezPath::new();
        path.move_to(points[0]);
        for &p in &points[1..] {
            path.line_to(p);
        }
        if close {
            path.close_path();
        }
        path
    }

    #[test]
    fn a_rectangle_is_known_as_a_path_or_a_rect() {
        let rect = Rect::new(10.0, 20.0, 110.0, 70.0);
        assert_eq!(axis_rect(&rect, Affine::IDENTITY), Some(rect));
        assert_eq!(axis_rect(&rect.to_path(0.1), Affine::IDENTITY), Some(rect));
        let reversed = path(&[(10.0, 20.0), (10.0, 70.0), (110.0, 70.0), (110.0, 20.0)], true);
        assert_eq!(axis_rect(&reversed, Affine::IDENTITY), Some(rect));
        let moved = Affine::translate((5.0, 5.0)) * Affine::scale(2.0);
        assert_eq!(axis_rect(&rect, moved), Some(Rect::new(25.0, 45.0, 225.0, 145.0)));
    }

    #[test]
    fn other_shapes_are_not_rectangles() {
        let rect = Rect::new(10.0, 20.0, 110.0, 70.0);
        assert_eq!(axis_rect(&rect, Affine::rotate(0.1)), None, "a rotated rectangle");
        assert_eq!(axis_rect(&RoundedRect::from_rect(rect, 4.0), Affine::IDENTITY), None, "rounded corners");
        assert_eq!(axis_rect(&path(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)], true), Affine::IDENTITY), None, "a triangle");
        assert_eq!(axis_rect(&path(&[(0.0, 0.0), (100.0, 10.0), (100.0, 50.0), (0.0, 50.0)], true), Affine::IDENTITY), None, "a slanted edge");
        assert_eq!(axis_rect(&path(&[(0.0, 0.0), (100.0, 0.0), (100.0, 0.0), (0.0, 0.0)], true), Affine::IDENTITY), None, "no area");
    }

    #[test]
    fn a_rectangle_around_everything_left_visible_is_not_encoded() {
        let mut clips = Clips::new(VIEW);
        assert!(!clips.push(&VIEW, Affine::IDENTITY, false), "the whole view");
        assert!(!clips.push(&VIEW.inflate(10.0, 10.0), Affine::IDENTITY, false), "more than the view");
        let inner = Rect::new(20.5, 30.5, 300.25, 200.75);
        assert!(clips.push(&inner, Affine::IDENTITY, false), "a smaller rectangle clips");
        assert!(!clips.push(&inner, Affine::IDENTITY, false), "the same rectangle again cannot clip more");
        assert!(!clips.push(&inner.to_path(0.1), Affine::IDENTITY, false), "nor can it as a path");
        assert!(clips.push(&RoundedRect::from_rect(inner, 8.0), Affine::IDENTITY, false), "rounded corners clip the corners");
        assert!(clips.pop(), "the rounded clip was encoded");
        assert!(!clips.pop() && !clips.pop(), "the skipped pushes are popped without encoding");
        assert!(clips.pop() && !clips.pop() && !clips.pop());
        assert!(clips.pop(), "a pop without a push still goes to vello");
    }

    #[test]
    fn a_layer_is_always_encoded() {
        let mut clips = Clips::new(VIEW);
        assert!(clips.push(&VIEW, Affine::IDENTITY, true), "a layer composites its content as a group");
        assert!(clips.pop());
    }

    #[test]
    fn the_visible_bounds_shrink_with_each_clip() {
        let mut clips = Clips::new(VIEW);
        clips.push(&Rect::new(-50.0, 10.0, 200.0, 500.0), Affine::IDENTITY, false);
        assert_eq!(clips.bounds(), Rect::new(0.0, 10.0, 200.0, 300.0));
        clips.push(&RoundedRect::new(50.0, 0.0, 250.0, 100.0, 5.0), Affine::IDENTITY, false);
        assert_eq!(clips.bounds(), Rect::new(50.0, 10.0, 200.0, 100.0));
        assert!(!clips.push(&Rect::new(50.0, 10.0, 200.0, 100.0), Affine::IDENTITY, false), "the bounds of a rounded clip are its box");
    }
}
