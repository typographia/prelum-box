//! The box model.
//!
//! Test names follow the obligations in spec/box.allium.

use prelum_box::{
    clamp, is_explicit_kern, is_kern_tag, is_normal_kern, is_running, kern_tag_at, setting,
    vert_break, visit_positions, Dimensions, Glue, GlueSetting, Glyph, HList, Node, Order,
    Overfull, Ratio, Rule, Running, Sign, Target, VList, KERN_TAG_ACCENT, KERN_TAG_EXPLICIT,
    KERN_TAG_LEFT_MARGIN, MAX_DIMEN,
};

/// A glyph whose metrics are given directly: packing never looks at a font.
fn glyph(width: i32, height: i32, depth: i32) -> Node {
    Node::glyph(0, b'x' as u32, Dimensions::new(width, height, depth))
}

/// A box node with the given dimensions.
fn boxed(width: i32, height: i32, depth: i32) -> Node {
    Node::HList(HList::packed(
        vec![glyph(width, height, depth)],
        Target::Natural,
    ))
}

// ----------------------------------------------------------------
// A horizontal box
// ----------------------------------------------------------------

#[test]
fn rule_success_an_hlist_is_as_wide_as_its_contents() {
    let list = vec![glyph(10, 7, 2), Node::kern(5), glyph(10, 6, 3)];
    let h = HList::packed(list, Target::Natural);
    assert_eq!(h.dims, Dimensions::new(25, 7, 3));
    assert_eq!(h.setting, GlueSetting::NORMAL);
    assert_eq!(h.shift, 0);
}

#[test]
fn rule_failure_an_hlist_is_as_wide_as_its_contents_1() {
    // A penalty has no dimensions and a kern adds only its width; glue adds
    // its width but never its height.
    let list = vec![
        glyph(10, 7, 0),
        Node::penalty(100),
        Node::glue(Glue::new(5, 0, 0)),
        glyph(0, 0, 4),
    ];
    let h = HList::packed(list, Target::Natural);
    assert_eq!(h.dims, Dimensions::new(15, 7, 4));
}

// ----------------------------------------------------------------
// Stretching and shrinking
// ----------------------------------------------------------------

#[test]
fn rule_success_an_hlist_stretches_to_its_target() {
    let stretch = Glue::new(0, 10, 0);
    let list = vec![glyph(20, 0, 0), Node::glue(stretch)];
    let h = HList::packed(list, Target::To(50));
    assert_eq!(h.dims.width, 50);
    assert_eq!(h.setting.sign, Sign::Stretching);
    assert_eq!(h.setting.order, Order::Normal);
    assert_eq!(h.setting.ratio, Ratio::new(30, 10));
    assert_eq!(h.setting.width(stretch), 30);
}

#[test]
fn rule_failure_an_hlist_stretches_to_its_target_1() {
    // Nothing to stretch: the box is still the target wide, but the setting
    // stays normal, because a normal setting is the only one that moves
    // nothing (tex.web:13068).
    let h = HList::packed(vec![glyph(20, 0, 0)], Target::To(50));
    assert_eq!(h.dims.width, 50);
    assert_eq!(h.setting, GlueSetting::NORMAL);
}

#[test]
fn rule_success_the_glue_is_rounded_as_a_running_total() {
    // Three glues of one unit stretch in a box one unit too wide: the ratio
    // is a third, and rounding each glue by itself would round all three to
    // nothing.  TeX rounds the total it has passed, so the second glue gets
    // the unit and the third goes back to nothing (tex.web:12439).
    let g = Glue::new(0, 1, 0);
    let h = HList::packed(
        vec![Node::glue(g), Node::glue(g), Node::glue(g)],
        Target::To(1),
    );
    assert_eq!(h.setting.ratio, Ratio::new(1, 3));
    assert_eq!(h.setting.width(g), 0, "on its own the glue rounds away");
    let mut running = Running::default();
    assert_eq!(h.setting.advance(g, &mut running), 0);
    assert_eq!(h.setting.advance(g, &mut running), 1);
    assert_eq!(h.setting.advance(g, &mut running), 0);
}

#[test]
fn rule_failure_the_glue_is_rounded_as_a_running_total_1() {
    // A box that fits its contents is not adjusted at all, so the running
    // total never moves and each glue keeps its natural width.
    let g = Glue::new(5, 1, 0);
    let h = HList::packed(vec![Node::glue(g)], Target::Natural);
    assert_eq!(h.setting, GlueSetting::NORMAL);
    let mut running = Running::default();
    assert_eq!(h.setting.advance(g, &mut running), 5);
}

#[test]
fn rule_success_a_negative_stretch_stretches_the_other_way() {
    // plus -1bp: the total stretch is negative, so the ratio is negative and
    // the glue narrows to reach the target (tex.web:13048).
    let g = Glue::new(0, -65_781, 0);
    let h = HList::packed(vec![Node::glue(g)], Target::To(131_072));
    assert_eq!(h.setting.sign, Sign::Stretching);
    assert_eq!(h.setting.ratio, Ratio::new(-131_072, 65_781));
    assert_eq!(h.setting.width(g), 131_072);
}

#[test]
fn rule_failure_a_negative_stretch_stretches_the_other_way_1() {
    // A positive stretch gives a positive ratio.
    let g = Glue::new(0, 65_781, 0);
    let h = HList::packed(vec![Node::glue(g)], Target::To(131_072));
    assert_eq!(h.setting.ratio, Ratio::new(131_072, 65_781));
    assert_eq!(h.setting.width(g), 131_072);
}

#[test]
fn rule_success_an_hlist_shrinks_to_its_target() {
    let shrink = Glue::new(0, 0, 10);
    let list = vec![glyph(20, 0, 0), Node::glue(shrink)];
    let h = HList::packed(list, Target::To(15));
    assert_eq!(h.dims.width, 15);
    assert_eq!(h.setting.sign, Sign::Shrinking);
    // The ratio is a magnitude; the sign says which way the glue moves.
    assert_eq!(h.setting.ratio, Ratio::new(5, 10));
    assert_eq!(h.setting.width(shrink), -5);
}

#[test]
fn rule_failure_an_hlist_shrinks_to_its_target_1() {
    let h = HList::packed(vec![glyph(20, 0, 0)], Target::To(10));
    assert_eq!(h.dims.width, 10);
    assert_eq!(h.setting, GlueSetting::NORMAL);
}

#[test]
fn rule_success_an_overfull_hlist_uses_the_maximum_shrink() {
    // Ten points of shrink for fifteen points of excess: the glue gives all
    // it has and the box stays five points too wide.
    let shrink = Glue::new(0, 0, 10);
    let list = vec![glyph(20, 0, 0), Node::glue(shrink)];
    let h = HList::packed(list, Target::To(5));
    assert_eq!(h.setting.sign, Sign::Shrinking);
    assert_eq!(h.setting.order, Order::Normal);
    assert_eq!(h.setting.ratio, Ratio::ONE);
    assert_eq!(h.setting.width(shrink), -10);
}

#[test]
fn rule_failure_an_overfull_hlist_uses_the_maximum_shrink_1() {
    // A fil shrink has no limit, so it is not capped.
    let shrink = Glue::new(0, 0, 10).with_shrink_order(Order::Fil);
    let list = vec![glyph(20, 0, 0), Node::glue(shrink)];
    let h = HList::packed(list, Target::To(5));
    assert_eq!(h.setting.order, Order::Fil);
    assert_eq!(h.setting.ratio, Ratio::new(15, 10));
    assert_eq!(h.setting.width(shrink), -15);
}

#[cfg(feature = "tex-whatsits")]
fn a_mark() -> Node {
    Node::mark(Vec::new())
}

#[cfg(not(feature = "tex-whatsits"))]
fn a_mark() -> Node {
    Node::mark()
}

#[cfg(not(feature = "tex-whatsits"))]
#[test]
fn a_payload_free_whatsit_has_no_size() {
    let mark = Node::mark_class(2);
    let write = Node::write(1);
    assert_eq!(mark.dims(), Dimensions::new(0, 0, 0), "{mark:?}");
    assert_eq!(write.dims(), Dimensions::new(0, 0, 0), "{write:?}");
}

#[test]
fn rule_success_an_hlist_moves_its_insertions_marks_and_adjustments_out() {
    // hpack returns the insertion, mark and adjustment in list order and
    // leaves them out of the packed box; none of them has a width.
    let list = vec![
        glyph(5, 0, 0),
        Node::penalty(1),
        a_mark(),
        Node::Adjust(vec![Node::penalty(9)]),
        Node::penalty(2),
    ];
    let (h, hoisted) = HList::packed_detaching(list, Target::Natural, Overfull::default());
    assert_eq!(h.dims.width, 5, "the material adds no width");
    assert_eq!(
        h.list.len(),
        3,
        "the glyph and the two plain penalties stay"
    );
    assert!(
        matches!(&hoisted[0], Node::Mark(_)),
        "the mark comes first: {hoisted:?}"
    );
    assert!(
        matches!(&hoisted[1], Node::Penalty(9)),
        "the adjust's material follows it: {hoisted:?}"
    );
}

#[test]
fn rule_failure_an_hlist_moves_its_insertions_marks_and_adjustments_out_1() {
    // A list without that material is packed as it stands, and nothing is
    // moved out.
    let list = vec![glyph(5, 0, 0), Node::penalty(1)];
    let (h, hoisted) = HList::packed_detaching(list, Target::Natural, Overfull::default());
    assert!(hoisted.is_empty(), "{hoisted:?}");
    assert_eq!(h.list.len(), 2);
}

#[test]
fn rule_success_an_overfull_hlist_ends_with_the_overfull_rule() {
    // Five points of excess over the shrink, `\hfuzz` at zero and
    // `\overfullrule` at 5pt: TeX appends a rule of that width, and the box
    // keeps the width it was packed to.
    let shrink = Glue::new(0, 0, 10);
    let list = vec![glyph(20, 0, 0), Node::glue(shrink)];
    let overfull = Overfull { rule: 5, fuzz: 0 };
    let h = HList::packed_with(list, Target::To(5), overfull);
    assert_eq!(h.dims.width, 5, "the rule does not widen the box");
    let Some(Node::Rule(rule)) = h.list.last() else {
        panic!("the list ends with a rule: {:?}", h.list);
    };
    assert_eq!(rule.dims.width, 5);
    assert!(is_running(rule.dims.height), "the rule's height is running");
    assert!(is_running(rule.dims.depth), "the rule's depth is running");
}

#[test]
fn rule_failure_an_overfull_hlist_ends_with_the_overfull_rule_1() {
    // \overfullrule at zero marks nothing, however overfull the box is.
    let list = vec![glyph(20, 0, 0)];
    let h = HList::packed_with(list, Target::To(5), Overfull::default());
    assert!(
        matches!(h.list.last(), Some(Node::Glyph(_))),
        "{:?}",
        h.list
    );
}

#[test]
fn rule_success_a_box_inside_the_fuzz_is_not_marked() {
    // Two points too wide, with `\hfuzz` at 2pt: the excess is not more than
    // the fuzz, so no rule is added.
    let list = vec![glyph(12, 0, 0)];
    let overfull = Overfull { rule: 5, fuzz: 2 };
    let h = HList::packed_with(list, Target::To(10), overfull);
    assert!(
        matches!(h.list.last(), Some(Node::Glyph(_))),
        "{:?}",
        h.list
    );
}

#[test]
fn rule_failure_a_box_inside_the_fuzz_is_not_marked_1() {
    // One scaled point more than the fuzz and the rule appears.
    let list = vec![glyph(12, 0, 0)];
    let overfull = Overfull { rule: 5, fuzz: 1 };
    let h = HList::packed_with(list, Target::To(10), overfull);
    assert!(matches!(h.list.last(), Some(Node::Rule(_))), "{:?}", h.list);
}

#[test]
fn rule_success_an_overfull_vlist_uses_the_maximum_shrink() {
    let shrink = Glue::new(0, 0, 10);
    let list = vec![boxed(10, 10, 0), Node::glue(shrink), boxed(10, 10, 0)];
    let v = VList::packed(list, Target::To(5), MAX_DIMEN);
    assert_eq!(v.setting.sign, Sign::Shrinking);
    assert_eq!(v.setting.ratio, Ratio::ONE);
    assert_eq!(v.setting.width(shrink), -10);
}

#[test]
fn rule_failure_an_overfull_vlist_uses_the_maximum_shrink_1() {
    let shrink = Glue::new(0, 0, 10).with_shrink_order(Order::Fil);
    let list = vec![boxed(10, 10, 0), Node::glue(shrink), boxed(10, 10, 0)];
    let v = VList::packed(list, Target::To(5), MAX_DIMEN);
    assert_eq!(v.setting.order, Order::Fil);
    assert_eq!(v.setting.ratio, Ratio::new(15, 10));
    assert_eq!(v.setting.width(shrink), -15);
}

// ----------------------------------------------------------------
// The orders of infinity
// ----------------------------------------------------------------

#[test]
fn rule_success_the_highest_order_of_infinity_wins() {
    let normal = Glue::new(0, 10, 0);
    let fil = Glue::new(0, 20, 0).with_stretch_order(Order::Fil);
    let fill = Glue::new(0, 30, 0).with_stretch_order(Order::Fill);
    let list = vec![Node::glue(normal), Node::glue(fil), Node::glue(fill)];
    let h = HList::packed(list, Target::To(60));
    assert_eq!(h.setting.order, Order::Fill);
    assert_eq!(h.setting.ratio, Ratio::new(60, 30));
    // Only the fill glue moves: 30 + 30.
    assert_eq!(h.setting.width(fill), 60);
}

#[test]
fn rule_failure_the_highest_order_of_infinity_wins_1() {
    // With only normal stretch present, normal is the order.
    let h = HList::packed(vec![Node::glue(Glue::new(0, 10, 0))], Target::To(20));
    assert_eq!(h.setting.order, Order::Normal);
    assert_eq!(h.setting.ratio, Ratio::new(2, 1));
}

#[test]
fn rule_success_a_glue_of_another_order_is_not_adjusted() {
    let normal = Glue::new(10, 5, 0);
    let fil = Glue::new(10, 20, 0).with_stretch_order(Order::Fil);
    let list = vec![Node::glue(normal), Node::glue(fil)];
    let h = HList::packed(list, Target::To(30));
    assert_eq!(h.setting.order, Order::Fil);
    assert_eq!(h.setting.width(normal), 10);
    assert_eq!(h.setting.width(fil), 20);
}

#[test]
fn rule_failure_a_glue_of_another_order_is_not_adjusted_1() {
    // Shrinking also chooses the highest order present: fil wins over the
    // normal shrink, and the normal glue keeps its natural width.
    let normal = Glue::new(10, 0, 5);
    let fil = Glue::new(10, 0, 20).with_shrink_order(Order::Fil);
    let list = vec![Node::glue(normal), Node::glue(fil)];
    let h = HList::packed(list, Target::To(15));
    assert_eq!(h.setting.order, Order::Fil);
    assert_eq!(h.setting.ratio, Ratio::new(1, 4));
    assert_eq!(h.setting.width(normal), 10);
    assert_eq!(h.setting.width(fil), 5);
}

#[test]
fn a_setting_without_the_chosen_order_is_normal() {
    let s = setting(10, [0; 4], [0; 4]);
    assert_eq!(s, GlueSetting::NORMAL);
}

// ----------------------------------------------------------------
// A vertical box
// ----------------------------------------------------------------

#[test]
fn rule_success_a_vlist_adds_height_and_depth() {
    let list = vec![boxed(30, 10, 2), boxed(20, 5, 3)];
    let v = VList::packed(list, Target::Natural, MAX_DIMEN);
    // (10 + 2) + (5 + 3) = 20, and the last depth is the box's depth.
    assert_eq!(v.dims, Dimensions::new(30, 17, 3));
    assert_eq!(v.setting, GlueSetting::NORMAL);
}

#[test]
fn rule_failure_a_vlist_adds_height_and_depth_1() {
    // An empty list is empty, and a glue between two boxes adds its width to
    // the height.
    assert_eq!(
        VList::packed(vec![], Target::Natural, MAX_DIMEN).dims,
        Dimensions::ZERO
    );
    let list = vec![
        boxed(30, 10, 2),
        Node::glue(Glue::new(6, 0, 0)),
        boxed(20, 5, 3),
    ];
    let v = VList::packed(list, Target::Natural, MAX_DIMEN);
    // 10 + 2 + 6 + 5 above the last baseline, 3 below it.
    assert_eq!(v.dims, Dimensions::new(30, 23, 3));
}

#[test]
fn rule_success_the_depth_is_capped_by_the_maximum() {
    let list = vec![boxed(10, 4, 10)];
    let v = VList::packed(list, Target::Natural, 4);
    // The excess depth moves into the height.
    assert_eq!(v.dims, Dimensions::new(10, 10, 4));
}

#[test]
fn rule_failure_the_depth_is_capped_by_the_maximum_1() {
    // A depth under the maximum is left alone.
    let list = vec![boxed(10, 4, 10)];
    let v = VList::packed(list, Target::Natural, 20);
    assert_eq!(v.dims, Dimensions::new(10, 4, 10));
}

#[test]
fn rule_success_a_spread_hlist_target_adds_to_the_natural_width() {
    let stretch = Glue::new(0, 10, 0);
    let list = vec![glyph(20, 0, 0), Node::glue(stretch)];
    let h = HList::packed(list, Target::Spread(5));
    assert_eq!(h.dims.width, 25);
    assert_eq!(h.setting.sign, Sign::Stretching);
    assert_eq!(h.setting.ratio, Ratio::new(5, 10));
}

#[test]
fn rule_failure_a_spread_hlist_target_adds_to_the_natural_width_1() {
    // A negative spread shrinks the box.
    let shrink = Glue::new(0, 0, 10);
    let list = vec![glyph(20, 0, 0), Node::glue(shrink)];
    let h = HList::packed(list, Target::Spread(-5));
    assert_eq!(h.dims.width, 15);
    assert_eq!(h.setting.sign, Sign::Shrinking);
    assert_eq!(h.setting.width(shrink), -5);
}

#[test]
fn rule_success_a_vlist_stretches_to_its_target() {
    let stretch = Glue::new(0, 4, 0);
    let list = vec![boxed(10, 10, 0), Node::glue(stretch), boxed(10, 10, 0)];
    let v = VList::packed(list, Target::To(30), MAX_DIMEN);
    assert_eq!(v.dims.height, 30);
    assert_eq!(v.setting.sign, Sign::Stretching);
    assert_eq!(v.setting.order, Order::Normal);
    assert_eq!(v.setting.ratio, Ratio::new(10, 4));
    assert_eq!(v.setting.width(stretch), 10);
}

#[test]
fn rule_failure_a_vlist_stretches_to_its_target_1() {
    // Vertical glue with no stretch leaves the setting normal.
    let list = vec![
        boxed(10, 10, 0),
        Node::glue(Glue::new(0, 0, 0)),
        boxed(10, 10, 0),
    ];
    let v = VList::packed(list, Target::To(30), MAX_DIMEN);
    assert_eq!(v.dims.height, 30);
    assert_eq!(v.setting, GlueSetting::NORMAL);
}

#[test]
fn rule_success_a_vlist_shrinks_to_its_target() {
    let shrink = Glue::new(0, 0, 10);
    let list = vec![boxed(10, 10, 0), Node::glue(shrink), boxed(10, 10, 0)];
    let v = VList::packed(list, Target::To(15), MAX_DIMEN);
    assert_eq!(v.dims.height, 15);
    assert_eq!(v.setting.sign, Sign::Shrinking);
    assert_eq!(v.setting.ratio, Ratio::new(5, 10));
    assert_eq!(v.setting.width(shrink), -5);
}

#[test]
fn rule_failure_a_vlist_shrinks_to_its_target_1() {
    let list = vec![
        boxed(10, 10, 0),
        Node::glue(Glue::new(0, 0, 0)),
        boxed(10, 10, 0),
    ];
    let v = VList::packed(list, Target::To(10), MAX_DIMEN);
    assert_eq!(v.dims.height, 10);
    assert_eq!(v.setting, GlueSetting::NORMAL);
}

#[test]
fn rule_success_a_spread_vlist_target_adds_to_the_natural_height() {
    let stretch = Glue::new(0, 4, 0);
    let list = vec![boxed(10, 10, 0), Node::glue(stretch), boxed(10, 10, 0)];
    let v = VList::packed(list, Target::Spread(6), MAX_DIMEN);
    assert_eq!(v.dims.height, 26);
    assert_eq!(v.setting.ratio, Ratio::new(6, 4));
}

#[test]
fn rule_failure_a_spread_vlist_target_adds_to_the_natural_height_1() {
    let shrink = Glue::new(0, 0, 10);
    let list = vec![boxed(10, 10, 0), Node::glue(shrink), boxed(10, 10, 0)];
    let v = VList::packed(list, Target::Spread(-6), MAX_DIMEN);
    assert_eq!(v.dims.height, 14);
    assert_eq!(v.setting.sign, Sign::Shrinking);
    assert_eq!(v.setting.ratio, Ratio::new(6, 10));
}

// ----------------------------------------------------------------
// Nodes
// ----------------------------------------------------------------

#[test]
fn rule_success_a_rule_carries_three_dimensions() {
    let rule = Rule::new(7, 3, 1);
    let node = Node::Rule(rule);
    assert_eq!(node.dims(), Dimensions::new(7, 3, 1));
    assert_eq!(node.shift(), 0);
    let h = HList::packed(vec![glyph(1, 0, 0), node], Target::Natural);
    assert_eq!(h.dims, Dimensions::new(8, 3, 1));
}

#[test]
fn rule_failure_a_rule_carries_three_dimensions_1() {
    // A zero-width rule is invisible horizontally but still has ink.
    let list = vec![glyph(10, 1, 1), Node::rule(0, 20, 4)];
    let h = HList::packed(list, Target::Natural);
    assert_eq!(h.dims, Dimensions::new(10, 20, 4));
}

#[test]
fn rule_success_a_glyph_carries_its_resolved_metrics() {
    let dims = Dimensions::new(9, 6, 2);
    let node = Node::glyph(3, b'A' as u32, dims);
    assert_eq!(node.dims(), dims);
    match node {
        Node::Glyph(g) => {
            assert_eq!(g.font, 3);
            assert_eq!(g.ch, b'A' as u32);
            assert_eq!(g.dims, dims);
        }
        other => panic!("expected a glyph, got {other:?}"),
    }
    assert_eq!(HList::natural(&[node]), dims);
}

#[test]
fn rule_failure_a_glyph_carries_its_resolved_metrics_1() {
    // Packing uses the stored metrics, never the character code: two glyphs
    // with the same metrics but different codes make the same box, and both
    // nodes come back unchanged.
    let a = Glyph::new(0, b'a' as u32, Dimensions::new(5, 4, 1));
    let b = Glyph::new(0, b'b' as u32, Dimensions::new(5, 4, 1));
    let h = HList::packed(vec![Node::Glyph(a), Node::Glyph(b)], Target::Natural);
    assert_eq!(h.dims, Dimensions::new(10, 4, 1));
    assert_eq!(h.list[0], Node::Glyph(a));
    assert_eq!(h.list[1], Node::Glyph(b));
}

#[test]
fn rule_success_a_shift_raises_the_ink_not_the_advance() {
    let mut inner = HList::packed(vec![glyph(10, 7, 2)], Target::Natural);
    inner.shift = 5;
    let list = vec![Node::HList(inner), glyph(10, 0, 0)];
    let h = HList::packed(list, Target::Natural);
    assert_eq!(h.dims, Dimensions::new(20, 2, 7));
}

#[test]
fn rule_failure_a_shift_raises_the_ink_not_the_advance_1() {
    // A negative shift lowers the ink: the height grows and the depth may
    // fall below zero, where it is clipped.
    let mut inner = HList::packed(vec![glyph(10, 7, 2)], Target::Natural);
    inner.shift = -3;
    let list = vec![Node::HList(inner)];
    let h = HList::packed(list, Target::Natural);
    assert_eq!(h.dims, Dimensions::new(10, 10, 0));
}

// ----------------------------------------------------------------
// The arithmetic
// ----------------------------------------------------------------

#[test]
fn a_ratio_rounds_to_the_nearest_point() {
    let third = Ratio::new(1, 3);
    assert_eq!(third.apply(100), 33);
    assert_eq!(third.apply(200), 67);
    assert_eq!(third.apply(-200), -67);
    assert_eq!(Ratio::ZERO.apply(MAX_DIMEN), 0);
}

#[test]
fn a_ratio_is_reduced() {
    let r = Ratio::new(6, 4);
    assert_eq!((r.num(), r.den()), (3, 2));
    assert_eq!(r, Ratio::new(3, 2));
}

#[test]
fn dimensions_clamp_at_the_maximum() {
    assert_eq!(clamp(i64::MAX), MAX_DIMEN);
    assert_eq!(clamp(i64::MIN), -MAX_DIMEN);
    let list = vec![Node::kern(MAX_DIMEN), Node::kern(MAX_DIMEN)];
    assert_eq!(HList::packed(list, Target::Natural).dims.width, MAX_DIMEN);
}

#[test]
fn an_empty_list_is_zero() {
    let h = HList::packed(vec![], Target::Natural);
    assert_eq!(h.dims, Dimensions::ZERO);
    assert_eq!(h.setting, GlueSetting::NORMAL);
    assert_eq!(Dimensions::new(3, 4, 5).total_height(), 9);
}

#[test]
fn a_vlist_width_includes_the_shift() {
    let mut inner = HList::packed(vec![glyph(10, 4, 0)], Target::Natural);
    inner.shift = 5;
    let v = VList::packed(vec![Node::HList(inner)], Target::Natural, MAX_DIMEN);
    assert_eq!(v.dims.width, 15);
}

// ----------------------------------------------------------------
// Host tags
// ----------------------------------------------------------------

#[test]
fn a_tag_is_zero_sized_and_stays_in_its_list() {
    let list = vec![glyph(5, 4, 1), Node::Tag(7), glyph(6, 4, 1)];
    let natural = HList::natural(&list);
    let (packed, hoisted) =
        HList::packed_detaching(list, Target::Natural, Overfull::default());
    assert_eq!(natural.width, 11);
    assert_eq!(packed.dims.width, 11);
    assert!(hoisted.is_empty(), "a tag is not hoisted");
    assert_eq!(packed.list.len(), 3, "the tag stays between the glyphs");
    assert!(matches!(&packed.list[1], Node::Tag(7)));
    assert_eq!(Node::Tag(7).dims(), Dimensions::new(0, 0, 0));
}

#[test]
fn visit_positions_sees_a_tag_where_it_sits() {
    let line = HList::packed(
        vec![glyph(4, 5, 0), Node::Tag(3), glyph(6, 5, 0)],
        Target::Natural,
    );
    let body = Node::VList(VList::packed(
        vec![Node::HList(line)],
        Target::Natural,
        MAX_DIMEN,
    ));
    let mut tags = Vec::new();
    visit_positions(&body, &mut |node, x, y| {
        if let Node::Tag(id) = node {
            tags.push((*id, x, y));
        }
    });
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].0, 3);
    assert_eq!(tags[0].1, 4, "after the first glyph");
    assert_eq!(tags[0].2, 5, "on the baseline");
}

#[test]
fn kern_subtype_tags_classify_kerns_and_ignore_unrelated_tags() {
    let normal = vec![Node::kern(1)];
    assert!(is_normal_kern(&normal, 0));
    assert!(!is_explicit_kern(&normal, 0));
    assert_eq!(kern_tag_at(&normal, 0), None);

    let explicit = vec![Node::Tag(KERN_TAG_EXPLICIT), Node::kern(1)];
    assert!(is_explicit_kern(&explicit, 1));
    assert!(!is_normal_kern(&explicit, 1));
    assert_eq!(kern_tag_at(&explicit, 1), Some(KERN_TAG_EXPLICIT));

    let accent = vec![Node::Tag(KERN_TAG_ACCENT), Node::kern(1)];
    assert!(!is_explicit_kern(&accent, 1));
    assert!(!is_normal_kern(&accent, 1));
    assert_eq!(kern_tag_at(&accent, 1), Some(KERN_TAG_ACCENT));

    // A generic tag is not a kern subtype tag, and a non-kern neighbour
    // cannot borrow the tag's spelling.
    let unrelated = vec![Node::Tag(7), Node::kern(1)];
    assert!(is_normal_kern(&unrelated, 1));
    assert_eq!(kern_tag_at(&unrelated, 1), None);
    let glyph = vec![Node::Tag(KERN_TAG_EXPLICIT), glyph(5, 0, 0)];
    assert_eq!(kern_tag_at(&glyph, 1), None);
    assert!(is_kern_tag(KERN_TAG_EXPLICIT));
    assert!(is_kern_tag(KERN_TAG_LEFT_MARGIN));
    assert!(!is_kern_tag(7));
}

#[test]
fn a_tag_never_forces_a_page_break() {
    // With no glue there is nothing to break at but the end, tag or no tag.
    let first = boxed(10, 10, 0);
    let second = boxed(10, 10, 0);
    let plain = vec![first.clone(), second.clone()];
    let tagged = vec![first, Node::Tag(5), second];
    let plain_split = vert_break(&plain, 5, MAX_DIMEN);
    let tagged_split = vert_break(&tagged, 5, MAX_DIMEN);
    assert_eq!(plain_split.at, plain.len());
    assert_eq!(tagged_split.at, tagged.len());
    assert_eq!(plain_split.height, tagged_split.height);

    // The same glue before the second box: both splits are the glue.
    let at = |list: &[Node]| vert_break(list, 12, MAX_DIMEN);
    let plain = vec![
        boxed(10, 10, 0),
        Node::glue(Glue::new(5, 0, 0)),
        boxed(10, 10, 0),
    ];
    let tagged = vec![
        boxed(10, 10, 0),
        Node::Tag(5),
        Node::glue(Glue::new(5, 0, 0)),
        boxed(10, 10, 0),
    ];
    let a = at(&plain);
    let b = at(&tagged);
    assert_eq!(a.at, 1, "the glue");
    assert_eq!(b.at, 2, "the same glue, one tag later");
    assert_eq!(a.height, b.height);
}

#[test]
fn rule_success_a_glue_ratio_is_clamped_to_a_billion_before_rounding() {
    use prelum_box::Ratio;
    assert_eq!(Ratio::ONE.apply(i32::MAX), 1_000_000_000);
    assert_eq!(Ratio::ONE.apply(i32::MIN), -1_000_000_000);
    assert_eq!(Ratio::new(-1, 1).apply(10), -10);
}
