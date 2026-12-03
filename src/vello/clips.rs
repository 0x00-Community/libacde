use kurbo::{Affine, PathEl, Point, Rect, Shape};

use crate::gpu::{RenderCommand, Scene};

const TILE: u32 = 16;
const STACK_SPLIT: u16 = 4;
const SPILL_TILES: u64 = (1 << 20) / 256;
pub(crate) const SPILL_ROOM: u64 = SPILL_TILES - SPILL_TILES / 8;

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

pub(crate) struct Spill {
    cols: u32,
    rows: u32,
    depth: Vec<u16>,
    most: Vec<u16>,
    open: Vec<Vec<u32>>,
}

impl Spill {
    pub(crate) fn new((width, height): (u32, u32)) -> Self {
        let (cols, rows) = (width.div_ceil(TILE), height.div_ceil(TILE));
        let tiles = cols as usize * rows as usize;
        Self { cols, rows, depth: vec![0; tiles], most: vec![0; tiles], open: Vec::new() }
    }

    pub(crate) fn deep(scene: &Scene, place: Affine, view: Rect, cell: bool) -> bool {
        let mut clips = Clips::new(view);
        let (mut depth, mut deepest) = (usize::from(cell), usize::from(cell));
        for command in &scene.commands {
            let pushed = match command {
                RenderCommand::PushLayer(c) => clips.push(&c.clip, place * c.transform, true),
                RenderCommand::PushClipLayer(c) => clips.push(&c.clip, place * c.transform, false),
                RenderCommand::PopLayer => {
                    depth -= usize::from(clips.pop() && depth > 0);
                    continue;
                }
                _ => continue,
            };
            depth += usize::from(pushed);
            deepest = deepest.max(depth);
        }
        deepest > usize::from(STACK_SPLIT)
    }

    pub(crate) fn add(&mut self, scene: &Scene, place: Affine, view: Rect, cell: Option<Rect>) {
        let mut clips = Clips::new(view);
        let base = self.open.len();
        if let Some(cell) = cell {
            let tiles = self.outline(&cell, Affine::IDENTITY, cell.intersect(view));
            self.enter(tiles);
        }
        for command in &scene.commands {
            let parent = clips.bounds();
            match command {
                RenderCommand::PushLayer(c) => {
                    let transform = place * c.transform;
                    let tiles = match clips.push(&c.clip, transform, true) {
                        true => self.area(clips.bounds()),
                        false => Vec::new(),
                    };
                    self.enter(tiles);
                }
                RenderCommand::PushClipLayer(c) => {
                    let transform = place * c.transform;
                    let tiles = match clips.push(&c.clip, transform, false) {
                        true => self.outline(&c.clip, transform, transform.transform_rect_bbox(c.clip.bounding_box()).intersect(parent)),
                        false => Vec::new(),
                    };
                    self.enter(tiles);
                }
                RenderCommand::PopLayer => {
                    clips.pop();
                    if self.open.len() > base + usize::from(cell.is_some()) {
                        self.leave();
                    }
                }
                _ => {}
            }
        }
        while self.open.len() > base {
            self.leave();
        }
    }

    pub(crate) fn total(&self) -> u64 {
        self.most.iter().map(|&m| u64::from(m.saturating_sub(STACK_SPLIT))).sum()
    }

    pub(crate) fn parts(&self, (width, height): (u32, u32), room: u64) -> Vec<[u32; 4]> {
        let over = |c: u32, r: u32| u64::from(self.most[(r * self.cols + c) as usize].saturating_sub(STACK_SPLIT));
        let row = |r: u32| (0..self.cols).map(|c| over(c, r)).sum::<u64>();
        let pixels = |[c0, r0, c1, r1]: [u32; 4]| {
            let (x, y) = (c0 * TILE, r0 * TILE);
            [x, y, (c1 * TILE).min(width) - x, (r1 * TILE).min(height) - y]
        };
        let mut parts = Vec::new();
        let (mut start, mut sum) = (0, 0);
        for r in 0..self.rows {
            let here = row(r);
            if here > room {
                if start < r {
                    parts.push(pixels([0, start, self.cols, r]));
                }
                let (mut from, mut run) = (0, 0);
                for c in 0..self.cols {
                    if run + over(c, r) > room && from < c {
                        parts.push(pixels([from, r, c, r + 1]));
                        (from, run) = (c, 0);
                    }
                    run += over(c, r);
                }
                parts.push(pixels([from, r, self.cols, r + 1]));
                (start, sum) = (r + 1, 0);
                continue;
            }
            if sum + here > room {
                parts.push(pixels([0, start, self.cols, r]));
                (start, sum) = (r, 0);
            }
            sum += here;
        }
        if start < self.rows {
            parts.push(pixels([0, start, self.cols, self.rows]));
        }
        parts
    }

    fn enter(&mut self, mut tiles: Vec<u32>) {
        tiles.sort_unstable();
        tiles.dedup();
        for &t in &tiles {
            let t = t as usize;
            self.depth[t] += 1;
            self.most[t] = self.most[t].max(self.depth[t]);
        }
        self.open.push(tiles);
    }

    fn leave(&mut self) {
        for t in self.open.pop().unwrap_or_default() {
            self.depth[t as usize] -= 1;
        }
    }

    fn span(&self, from: f64, to: f64, limit: u32) -> (u32, u32) {
        let first = (from / f64::from(TILE)).floor().clamp(0.0, f64::from(limit)) as u32;
        let end = (to / f64::from(TILE)).ceil().clamp(0.0, f64::from(limit)) as u32;
        (first, end)
    }

    fn range(&self, area: Rect) -> Option<[u32; 4]> {
        if area.width() <= 0.0 || area.height() <= 0.0 {
            return None;
        }
        let (c0, c1) = self.span(area.x0, area.x1, self.cols);
        let (r0, r1) = self.span(area.y0, area.y1, self.rows);
        (c0 < c1 && r0 < r1).then_some([c0, r0, c1, r1])
    }

    fn tiles(&self, [c0, r0, c1, r1]: [u32; 4], out: &mut Vec<u32>) {
        for r in r0..r1 {
            out.extend((c0..c1).map(|c| r * self.cols + c));
        }
    }

    fn area(&self, area: Rect) -> Vec<u32> {
        let mut out = Vec::new();
        if let Some(range) = self.range(area) {
            self.tiles(range, &mut out);
        }
        out
    }

    fn outline(&self, clip: &impl Shape, transform: Affine, within: Rect) -> Vec<u32> {
        let Some([c0, r0, c1, r1]) = self.range(within) else { return Vec::new() };
        let mut out = Vec::new();
        let mut add = |me: &Self, area: Rect| {
            let Some([a0, b0, a1, b1]) = me.range(area.inflate(1.0, 1.0)) else { return };
            let range = [a0.max(c0), b0.max(r0), a1.min(c1), b1.min(r1)];
            if range[0] < range[2] && range[1] < range[3] {
                me.tiles(range, &mut out);
            }
        };
        if let Some(rect) = axis_rect(clip, transform) {
            for edge in [
                Rect::new(rect.x0, rect.y0, rect.x0, rect.y1),
                Rect::new(rect.x1, rect.y0, rect.x1, rect.y1),
                Rect::new(rect.x0, rect.y0, rect.x1, rect.y0),
                Rect::new(rect.x0, rect.y1, rect.x1, rect.y1),
            ] {
                add(self, edge);
            }
            return out;
        }
        let mut last = Point::ZERO;
        let mut start = Point::ZERO;
        for element in clip.path_elements(0.1) {
            let points: Vec<Point> = match element {
                PathEl::MoveTo(p) => {
                    (last, start) = (transform * p, transform * p);
                    continue;
                }
                PathEl::LineTo(p) => vec![transform * p],
                PathEl::QuadTo(a, p) => vec![transform * a, transform * p],
                PathEl::CurveTo(a, b, p) => vec![transform * a, transform * b, transform * p],
                PathEl::ClosePath => vec![start],
            };
            let hull = points.iter().fold(Rect::from_points(last, last), |r, p| r.union_pt(*p));
            add(self, hull);
            last = *points.last().unwrap_or(&last);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::PaintScene as _;
    use kurbo::{BezPath, RoundedRect};
    use peniko::{Color, Fill};

    const SCREEN: (u32, u32) = (2722, 1670);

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

    fn screen() -> Rect {
        Rect::new(0.0, 0.0, f64::from(SCREEN.0), f64::from(SCREEN.1))
    }

    fn nested(clips: impl IntoIterator<Item = Rect>) -> Scene {
        let mut scene = Scene::new();
        let mut depth = 0;
        for clip in clips {
            scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &clip);
            depth += 1;
        }
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::BLACK, None, &screen());
        for _ in 0..depth {
            scene.pop_layer();
        }
        scene
    }

    fn insets(depth: usize) -> impl Iterator<Item = Rect> {
        (0..depth).map(|i| screen().inset(-(0.5 + i as f64)))
    }

    fn spill(scene: &Scene) -> Spill {
        let mut spill = Spill::new(SCREEN);
        spill.add(scene, Affine::IDENTITY, screen(), None);
        spill
    }

    #[test]
    fn four_layers_in_a_tile_never_spill() {
        let scene = nested(insets(4));
        assert!(!Spill::deep(&scene, Affine::IDENTITY, screen(), false));
        assert_eq!(spill(&scene).total(), 0);
        assert!(Spill::deep(&scene, Affine::IDENTITY, screen(), true), "the cell clip is a fifth layer");
    }

    #[test]
    fn the_estimate_covers_what_vello_spills() {
        let (fits, fails) = (spill(&nested(insets(13))).total(), spill(&nested(insets(14))).total());
        assert!(fits >= 4022, "13 nested insets spill 4022 tile-layers by vello's rules, estimated {fits}");
        assert!(fails > SPILL_TILES, "14 nested insets overflow vello's spill buffer, estimated {fails}");
    }

    #[test]
    fn the_same_clip_again_adds_no_layer() {
        let once = spill(&nested(insets(1).chain(std::iter::repeat_n(screen(), 4)))).total();
        let again = spill(&nested(std::iter::repeat_n(screen().inset(-0.5), 40))).total();
        assert_eq!((once, again), (0, 0));
    }

    #[test]
    fn a_layer_counts_in_every_tile_it_covers() {
        let mut scene = Scene::new();
        for _ in 0..5 {
            scene.push_layer(Fill::NonZero, peniko::Mix::Normal, 1.0, Affine::IDENTITY, &Rect::new(0.0, 0.0, 160.0, 160.0), None, None);
        }
        for _ in 0..5 {
            scene.pop_layer();
        }
        assert_eq!(spill(&scene).total(), 100, "10x10 tiles, one layer past the stack in each");
    }

    #[test]
    fn deep_clips_are_drawn_in_parts_that_each_fit_and_cover_the_target() {
        let spill = spill(&nested(insets(40)));
        assert!(spill.total() > SPILL_ROOM);
        let parts = spill.parts(SCREEN, SPILL_ROOM);
        assert!(parts.len() > 1);
        let mut covered = 0u64;
        for &[x, y, w, h] in &parts {
            assert!(x % TILE == 0 && y % TILE == 0, "parts start on the tile grid");
            let inside: u64 = (y / TILE..(y + h).div_ceil(TILE))
                .flat_map(|r| (x / TILE..(x + w).div_ceil(TILE)).map(move |c| (r, c)))
                .map(|(r, c)| u64::from(spill.most[(r * spill.cols + c) as usize].saturating_sub(STACK_SPLIT)))
                .sum();
            assert!(inside <= SPILL_ROOM, "part {x},{y} {w}x{h} spills {inside}");
            covered += u64::from(w) * u64::from(h);
        }
        assert_eq!(covered, u64::from(SCREEN.0) * u64::from(SCREEN.1), "the parts tile the target");
    }

    #[test]
    fn a_rounded_clip_counts_the_tiles_its_outline_crosses() {
        let mut scene = Scene::new();
        let rounded = RoundedRect::new(8.0, 8.0, 312.0, 312.0, 12.0);
        for _ in 0..5 {
            scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &rounded);
        }
        for _ in 0..5 {
            scene.pop_layer();
        }
        let total = spill(&scene).total();
        assert!((76..=100).contains(&total), "the 20x20 tiles' ring is 76, the outline needs no inner tiles: {total}");
    }
}
