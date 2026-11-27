use blitz_dom::acss::properties::keywords::AppRegion;
use blitz_dom::{BaseDocument, Node, NodeData, NodeId};
use kurbo::Affine;

use crate::render::Rect;

const DRAG_RECTS: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub offset_left: f64,
    pub offset_top: f64,
    pub offset_width: f64,
    pub offset_height: f64,
    pub client_left: f64,
    pub client_top: f64,
    pub client_width: f64,
    pub client_height: f64,
    pub scroll_left: f64,
    pub scroll_top: f64,
    pub scroll_width: f64,
    pub scroll_height: f64,
    pub offset_parent: Option<u32>,
}

pub(crate) struct Geometry<'a> {
    pub(crate) doc: &'a BaseDocument,
}

impl Geometry<'_> {
    fn css_transform(&self, n: &Node) -> Option<Affine> {
        if !matches!(n.data, NodeData::Element(_) | NodeData::AnonymousBlock(_)) {
            return None;
        }
        let scale = self.doc.viewport().scale_f64();
        n.transform().as_deref().copied().map(|t| {
            let [a, b, c, d, e, f] = t.as_coeffs();
            Affine::new([a, b, c, d, e / scale, f / scale])
        })
    }

    pub(crate) fn matrix(&self, node: NodeId) -> Affine {
        let mut m = Affine::IDENTITY;
        let mut current = self.doc.get_node(node);
        while let Some(n) = current {
            if let Some(t) = self.css_transform(n)
                && let Some(origin) = self.doc.get_client_bounding_rect(n.id)
            {
                m = Affine::translate((origin.x, origin.y)) * t * Affine::translate((-origin.x, -origin.y)) * m;
            }
            current = n.containing_block().and_then(|p| self.doc.get_node(p));
        }
        m
    }

    pub(crate) fn map(&self, node: NodeId, rect: Rect) -> Rect {
        let r = kurbo::Rect::new(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
        self.matrix(node).transform_rect_bbox(r).into()
    }

    pub(crate) fn unmap(&self, node: NodeId, x: f64, y: f64) -> Option<(f64, f64)> {
        let m = self.matrix(node);
        let det = m.determinant();
        if det.abs() < 1e-12 || !det.is_finite() {
            return None;
        }
        let p = m.inverse() * kurbo::Point::new(x, y);
        Some((p.x, p.y))
    }

    pub(crate) fn client_rect(&self, node: NodeId) -> Option<Rect> {
        self.doc.get_node(node).filter(|n| n.is_element() || n.is_anonymous())?;
        Some(self.map(node, self.doc.get_client_bounding_rect(node)?.into()))
    }

    pub(crate) fn frame_size(&self, node: NodeId) -> (u32, u32, f64) {
        let size = self.doc.get_node(node).map(|n| n.final_layout().content_box_size());
        let side = |length: f32| length.round().max(1.0) as u32;
        (size.map_or(1, |s| side(s.width)), size.map_or(1, |s| side(s.height)), self.doc.viewport().scale_f64())
    }

    pub(crate) fn frame_point(&self, node: NodeId, x: f64, y: f64) -> Option<(f64, f64)> {
        let (x, y) = self.unmap(node, x, y)?;
        let rect = self.doc.get_client_bounding_rect(node)?;
        let l = self.doc.get_node(node)?.final_layout();
        Some((x - rect.x - f64::from(l.border.left + l.padding.left), y - rect.y - f64::from(l.border.top + l.padding.top)))
    }

    pub(crate) fn hidden(&self, n: &Node) -> bool {
        let mut current = Some(n);
        while let Some(a) = current.filter(|a| a.is_element()) {
            if a.style().is_none_or(|s| s.is_display_none()) {
                return true;
            }
            current = a.parent.and_then(|p| self.doc.get_node(p));
        }
        false
    }

    pub(crate) fn offset_parent(&self, node: NodeId) -> Option<NodeId> {
        use blitz_dom::acss::properties::keywords::Position;
        let n = self.doc.get_node(node)?;
        let e = n.element_data()?;
        if !n.flags.is_in_document() || matches!(&*e.name.local, "html" | "body") {
            return None;
        }
        if self.hidden(n) {
            return None;
        }
        let position = n.style().map(|s| *s.groups.position());
        if position == Some(Position::Fixed) {
            return None;
        }
        let static_self = position == Some(Position::Static);
        let mut current = n.parent.and_then(|p| self.doc.get_node(p));
        while let Some(a) = current.filter(|a| a.is_element()) {
            let tag = a.element_data().map(|e| &*e.name.local);
            let positioned = a.style().is_some_and(|s| *s.groups.position() != Position::Static);
            if positioned || tag == Some("body") || (static_self && matches!(tag, Some("td" | "th" | "table"))) {
                return Some(a.id);
            }
            current = a.parent.and_then(|p| self.doc.get_node(p));
        }
        None
    }

    pub(crate) fn metrics(&self, node: NodeId) -> Option<Metrics> {
        let n = self.doc.get_node(node).filter(|n| n.is_element() || n.is_text_node())?;
        if n.is_element() && self.hidden(n) {
            return Some(Metrics::default());
        }
        let offset = self.doc.offset_rect(node)?;
        if !n.is_element() {
            return Some(Metrics { offset_left: offset.x, offset_top: offset.y, ..Default::default() });
        }
        let l = n.final_layout();
        let client_width = f64::from(l.size.width - l.border.left - l.border.right - l.scrollbar_size.width);
        let client_height = f64::from(l.size.height - l.border.top - l.border.bottom - l.scrollbar_size.height);
        let scroll = n.scroll_offset();
        Some(Metrics {
            offset_left: offset.x,
            offset_top: offset.y,
            offset_width: offset.width,
            offset_height: offset.height,
            client_left: l.border.left.into(),
            client_top: l.border.top.into(),
            client_width: client_width.max(0.0),
            client_height: client_height.max(0.0),
            scroll_left: scroll.x,
            scroll_top: scroll.y,
            scroll_width: client_width.max(0.0) + f64::from(l.scroll_width()),
            scroll_height: client_height.max(0.0) + f64::from(l.scroll_height()),
            offset_parent: None,
        })
    }

    pub(crate) fn drag_regions(&self) -> Vec<[f64; 4]> {
        let mut drag = Vec::new();
        let mut stack = vec![self.doc.root_node().id];
        while let Some(id) = stack.pop() {
            let Some(node) = self.doc.get_node(id) else { continue };
            if let Some(style) = node.style() {
                if style.is_display_none() {
                    continue;
                }
                let region = *style.groups.app_region();
                if region != AppRegion::None
                    && let Some(r) = self.client_rect(id)
                {
                    mark(&mut drag, kurbo::Rect::new(r.x, r.y, r.x + r.width, r.y + r.height), region == AppRegion::Drag);
                }
            }
            stack.extend(node.children.iter().rev().copied());
        }
        drag.into_iter().map(|r| [r.x0, r.y0, r.width(), r.height()]).collect()
    }
}

fn mark(drag: &mut Vec<kurbo::Rect>, rect: kurbo::Rect, on: bool) {
    if !solid(rect) {
        return;
    }
    if on {
        if drag.len() < DRAG_RECTS {
            drag.push(rect);
        }
    } else {
        *drag = drag.iter().flat_map(|&r| minus(r, rect)).take(DRAG_RECTS).collect();
    }
}

fn minus(r: kurbo::Rect, hole: kurbo::Rect) -> Vec<kurbo::Rect> {
    let cut = r.intersect(hole);
    if !solid(cut) {
        return vec![r];
    }
    let pieces = [
        kurbo::Rect::new(r.x0, r.y0, r.x1, cut.y0),
        kurbo::Rect::new(r.x0, cut.y1, r.x1, r.y1),
        kurbo::Rect::new(r.x0, cut.y0, cut.x0, cut.y1),
        kurbo::Rect::new(cut.x1, cut.y0, r.x1, cut.y1),
    ];
    pieces.into_iter().filter(|p| solid(*p)).collect()
}

fn solid(r: kurbo::Rect) -> bool {
    r.width() > 0.0 && r.height() > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_drag_cuts_a_hole_and_a_later_drag_fills_it_again() {
        let hole = kurbo::Rect::new(40.0, 5.0, 60.0, 25.0);
        let mut drag = Vec::new();
        mark(&mut drag, kurbo::Rect::new(0.0, 0.0, 100.0, 30.0), true);
        mark(&mut drag, hole, false);
        assert_eq!(drag.iter().map(|r| r.area()).sum::<f64>(), 100.0 * 30.0 - 20.0 * 20.0);
        assert!(drag.iter().all(|r| !solid(r.intersect(hole))));
        mark(&mut drag, kurbo::Rect::new(45.0, 10.0, 55.0, 20.0), true);
        assert_eq!(drag.len(), 5);
    }
}
