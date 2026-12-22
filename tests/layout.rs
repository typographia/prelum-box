use prelum_box::Node;

#[test]
fn node_layout_stays_compact() {
    // PERF-08 layout guard.  Boxing large payloads may lower this; growth
    // makes every node list in the paragraph builder and writers larger.
    let size = core::mem::size_of::<Node>();
    assert!(size <= 128, "Node grew to {size} bytes");
}
