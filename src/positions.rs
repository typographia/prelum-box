//! Where the nodes of a page sit.
//!
//! `\pdfsavepos` is answered while the page is still a box: in pdfTeX the
//! position is read in `out_what` while the page is written
//! (pdftex.web:36161), the walk that knows where the cursor is.  This is
//! that walk without the DVI bookkeeping, so the engine can ask where a
//! node is before it ships.
//!
//! The coordinates are the page's own: `h` grows to the right from its left
//! edge, `v` down from its top edge, in scaled points.  A baseline is at the
//! `v` of the box's height, which is the convention pdfTeX's `cur_v` uses.

use crate::{GlueSetting, Node, Running, Scaled};

/// Visit every node of `page` with where it sits.
///
/// The walk matches the DVI writer's, including the running total the glue
/// of a list is rounded with (tex.web:12439).
pub fn visit_positions(page: &Node, visit: &mut impl FnMut(&Node, Scaled, Scaled)) {
    visit_positions_with_context(page, &mut |node, x, y, _| visit(node, x, y));
}

/// Like [`visit_positions`], also telling the visitor whether the node sits
/// inside a replicated leader box.  `out_what` ignores `\write`, `\openout`
/// and `\closeout` there (tex.web:24914), because the number of leader
/// copies is not guaranteed across implementations.
pub fn visit_positions_with_context(
    page: &Node,
    visit: &mut impl FnMut(&Node, Scaled, Scaled, bool),
) {
    match page {
        Node::VList(b) => vlist(&b.list, 0, 0, b.setting, false, visit),
        Node::HList(b) => hlist(&b.list, 0, b.dims.height, b.setting, false, visit),
        node => visit(node, 0, 0, false),
    }
}

/// A horizontal list: the cursor moves right, the baseline stays put.
fn hlist(
    list: &[Node],
    x: Scaled,
    baseline: Scaled,
    setting: GlueSetting,
    in_leaders: bool,
    visit: &mut impl FnMut(&Node, Scaled, Scaled, bool),
) {
    let mut x = x;
    let mut running = Running::default();
    for node in list {
        visit(node, x, baseline, in_leaders);
        match node {
            Node::Glyph(g) => x = x.saturating_add(g.dims.width),
            Node::Ligature(l) => x = x.saturating_add(l.dims.width),
            Node::Word(w) => x = x.saturating_add(w.dims.width),
            Node::HList(b) => {
                // A positive shift moves the box down (tex.web:21035).
                let at = baseline.saturating_add(b.shift);
                hlist(&b.list, x, at, b.setting, in_leaders, visit);
                x = x.saturating_add(b.dims.width);
            }
            Node::VList(b) => {
                let top = baseline
                    .saturating_add(b.shift)
                    .saturating_sub(b.dims.height);
                vlist(&b.list, x, top, b.setting, in_leaders, visit);
                x = x.saturating_add(b.dims.width);
            }
            Node::Rule(r) => x = x.saturating_add(r.dims.width),
            Node::Glue(g) => x = x.saturating_add(setting.advance(*g, &mut running)),
            Node::Leaders(l) => {
                let room = setting.advance(l.glue, &mut running);
                // The copies repeat, so the first one is the position the
                // walk can give; a save inside a leader has no single home.
                hlist(std::slice::from_ref(&l.leader), x, baseline, setting, true, visit);
                x = x.saturating_add(room);
            }
            Node::Kern(w) => x = x.saturating_add(*w),
            // A formula's boundary takes `\mathsurround`'s room
            // (tex.web:12401) and has no ink of its own to visit.
            Node::Math(m) => x = x.saturating_add(m.width),
            Node::Discretionary(d) => {
                hlist(&d.replace, x, baseline, setting, in_leaders, visit);
                x = x.saturating_add(crate::HList::natural(&d.replace).width);
            }
            Node::Penalty(_)
            | Node::Ins(_)
            | Node::Mark(_)
            | Node::Special(_)
            | Node::Write(_)
            | Node::Adjust(_)
            | Node::SavePos
            // A host's tag is a marker: visited above, it moves nothing.
            | Node::Tag(_)
            // A direction directive is not material either: the writers order
            // the runs around it, and it has no ink and no room.
            | Node::Dir(_) => {}
        }
    }
}

/// A vertical list: the cursor moves down from the top.
fn vlist(
    list: &[Node],
    x: Scaled,
    top: Scaled,
    setting: GlueSetting,
    in_leaders: bool,
    visit: &mut impl FnMut(&Node, Scaled, Scaled, bool),
) {
    let mut y = top;
    let mut running = Running::default();
    for node in list {
        visit(node, x, y, in_leaders);
        match node {
            Node::HList(b) => {
                let left = x.saturating_add(b.shift);
                hlist(
                    &b.list,
                    left,
                    y.saturating_add(b.dims.height),
                    b.setting,
                    in_leaders,
                    visit,
                );
                y = y.saturating_add(b.dims.height).saturating_add(b.dims.depth);
            }
            Node::VList(b) => {
                let left = x.saturating_add(b.shift);
                vlist(&b.list, left, y, b.setting, in_leaders, visit);
                y = y.saturating_add(b.dims.height).saturating_add(b.dims.depth);
            }
            Node::Rule(r) => {
                y = y.saturating_add(r.dims.height).saturating_add(r.dims.depth);
            }
            Node::Glue(g) => y = y.saturating_add(setting.advance(*g, &mut running)),
            Node::Leaders(l) => {
                let room = setting.advance(l.glue, &mut running);
                vlist(std::slice::from_ref(&l.leader), x, y, setting, true, visit);
                y = y.saturating_add(room);
            }
            Node::Kern(w) => y = y.saturating_add(*w),
            Node::Glyph(_)
            | Node::Ligature(_)
            | Node::Word(_)
            | Node::Penalty(_)
            | Node::Discretionary(_)
            | Node::Ins(_)
            | Node::Mark(_)
            | Node::Special(_)
            | Node::Write(_)
            | Node::Adjust(_)
            | Node::SavePos
            // A math boundary takes `\mathsurround`'s width and nothing
            // else, which the vertical walks do not need.
            | Node::Math(_)
            | Node::Tag(_)
            | Node::Dir(_) => {}
        }
    }
}
