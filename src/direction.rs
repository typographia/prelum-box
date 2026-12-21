//! Where the nodes of a horizontal list sit when TeX--XeT says which way a
//! run reads.
//!
//! A direction directive travels in the box list as a marker
//! ([`crate::Node::Dir`]) and takes no room.  The list builder never reorders
//! it; the writers ask this module where each node goes.  The model is e-TeX's
//! (`etex.ch:3986-4079`): a `\beginL`/`\beginR` opens a run, the matching
//! `\endL`/`\endR` closes it, and a run whose direction is not the enclosing
//! one is laid from its right edge, so its first node sits rightmost.
//!
//! A list with no marker entered left-to-right is not touched at all: [`place`]
//! returns `None` and the writer runs its ordinary forward walk.  That is what
//! makes "a document that says nothing ships the same bytes" a structural
//! fact rather than a test.

use crate::{resolve_rule, Dimensions, Dir, GlueSetting, HList, Node, Running, Scaled};

/// The unmatched-directive count e-TeX reports at the end of a list
/// (`etex.ch:3968-3984`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct LrProblems {
    /// `\beginL`/`\beginR` runs that are still open when the list ends.
    pub missing: u32,
    /// `\endL`/`\endR` markers that close nothing.
    pub extra: u32,
}

impl LrProblems {
    /// Whether there is anything to report.
    #[must_use]
    pub const fn any(self) -> bool {
        self.missing > 0 || self.extra > 0
    }

    /// Add another list's count to this one.
    pub fn add(&mut self, other: LrProblems) {
        self.missing = self.missing.saturating_add(other.missing);
        self.extra = self.extra.saturating_add(other.extra);
    }

    /// The line e-TeX prints (`etex.ch:3979-3984`), without the newline.
    #[must_use]
    pub fn report(self) -> Option<String> {
        if self.any() {
            Some(format!(
                "\\endL or \\endR problem ({} missing, {} extra)",
                self.missing, self.extra
            ))
        } else {
            None
        }
    }
}

/// Where each node of a list sits, and the direction context it inherits.
#[derive(Clone, Debug)]
pub struct Placement {
    /// The x coordinate of each node's left edge, indexed like the list.
    pub xs: Vec<Scaled>,
    /// The effective width of each node, with glue set and rounded in the
    /// list's forward order (the order the list was broken in).
    pub advances: Vec<Scaled>,
    /// Unmatched directives met while building the placement.
    pub problems: LrProblems,
}

/// The effective advance of one node, as the writer's forward walk computes it.
///
/// `running` is the glue rounding total, updated only by glue and leaders.
pub fn advance(
    node: &Node,
    setting: GlueSetting,
    running: &mut Running,
    inside: Dimensions,
) -> Scaled {
    match node {
        Node::Glyph(g) => g.dims.width,
        Node::Ligature(l) => l.dims.width,
        Node::Word(w) => w.dims.width,
        Node::HList(b) => b.dims.width,
        Node::VList(b) => b.dims.width,
        Node::Rule(r) => resolve_rule(r.dims, inside).width,
        Node::Glue(g) => setting.advance(*g, running),
        Node::Leaders(l) => setting.advance(l.glue, running),
        Node::Kern(w) => *w,
        Node::Math(m) => m.width,
        Node::Discretionary(d) => HList::natural(&d.replace).width,
        Node::Dir(_)
        | Node::Penalty(_)
        | Node::Ins(_)
        | Node::Mark(_)
        | Node::Write(_)
        | Node::Adjust(_)
        | Node::SavePos
        | Node::Tag(_)
        | Node::Special(_) => 0,
    }
}

/// A node of the segment tree: either an index into the original list or a
/// run delimited by a matching begin/end pair.
enum Item {
    Node(usize),
    Run(Frame),
}

struct Frame {
    dir: Dir,
    items: Vec<Item>,
    width: Scaled,
}

/// Where the nodes of `list` go, or `None` for an ordinary left-to-right walk.
///
/// `start` is the box's left edge; `inside` is the box's dimensions, which a
/// running rule width resolves against.  A list with no directive runs its
/// ordinary forward walk; a box inside a right-to-left run is a unit of its
/// own (a display formula is not mirrored, `etex.ch:3865-3867`), so only the
/// list that holds the directive markers reverses.
#[must_use]
pub fn place(
    list: &[Node],
    setting: GlueSetting,
    start: Scaled,
    inside: Dimensions,
) -> Option<Placement> {
    if !list.iter().any(|node| matches!(node, Node::Dir(_))) {
        return None;
    }

    let mut advances = Vec::with_capacity(list.len());
    let mut running = Running::default();
    for node in list {
        advances.push(advance(node, setting, &mut running, inside));
    }
    let mut xs: Vec<Scaled> = vec![0; list.len()];
    let mut problems = LrProblems::default();

    // The root frame carries the inherited direction.  `\beginM`/`\endM` are
    // the formula pair: they change no direction, so they are transparent
    // here; the markers themselves take no room and are skipped.
    let mut stack: Vec<Frame> = vec![Frame {
        dir: Dir::Left,
        items: Vec::new(),
        width: 0,
    }];
    for (index, node) in list.iter().enumerate() {
        let Node::Dir(kind) = node else {
            if let Some(frame) = stack.last_mut() {
                frame.items.push(Item::Node(index));
            }
            continue;
        };
        match kind {
            crate::DirKind::BeginL | crate::DirKind::BeginR => {
                let dir = kind.direction().unwrap_or(Dir::Left);
                stack.push(Frame {
                    dir,
                    items: Vec::new(),
                    width: 0,
                });
            }
            crate::DirKind::EndL | crate::DirKind::EndR => {
                let want = kind.direction().unwrap_or(Dir::Left);
                match stack.last() {
                    Some(top) if stack.len() > 1 && top.dir == want => {
                        let run = stack.pop();
                        if let (Some(run), Some(parent)) = (run, stack.last_mut()) {
                            parent.items.push(Item::Run(run));
                        }
                    }
                    _ => problems.extra = problems.extra.saturating_add(1),
                }
            }
            crate::DirKind::BeginM | crate::DirKind::EndM => {}
        }
    }
    while stack.len() > 1 {
        problems.missing = problems.missing.saturating_add(1);
        let run = stack.pop();
        if let (Some(run), Some(parent)) = (run, stack.last_mut()) {
            parent.items.push(Item::Run(run));
        }
    }
    let root = stack.pop().unwrap_or(Frame {
        dir: Dir::Left,
        items: Vec::new(),
        width: 0,
    });

    // Widths are summed depth first, then the tree is laid out: a forward
    // cursor for a left-to-right run, a backward one for right-to-left.
    let mut root = root;
    measure(&mut root, &advances);
    lay(&root, start, &mut xs, &advances);

    Some(Placement {
        xs,
        advances,
        problems,
    })
}

fn measure(frame: &mut Frame, advances: &[Scaled]) -> Scaled {
    let mut width: Scaled = 0;
    for item in &mut frame.items {
        let item_width = match item {
            Item::Node(index) => advances[*index],
            Item::Run(run) => measure(run, advances),
        };
        width = width.saturating_add(item_width);
    }
    frame.width = width;
    width
}

fn lay(frame: &Frame, start: Scaled, xs: &mut [Scaled], advances: &[Scaled]) {
    match frame.dir {
        Dir::Left => {
            let mut cursor = start;
            for item in &frame.items {
                match item {
                    Item::Node(index) => {
                        xs[*index] = cursor;
                        cursor = cursor.saturating_add(advances[*index]);
                    }
                    Item::Run(run) => {
                        lay(run, cursor, xs, advances);
                        cursor = cursor.saturating_add(run.width);
                    }
                }
            }
        }
        Dir::Right => {
            let mut cursor = start.saturating_add(frame.width);
            for item in &frame.items {
                match item {
                    Item::Node(index) => {
                        cursor = cursor.saturating_sub(advances[*index]);
                        xs[*index] = cursor;
                    }
                    Item::Run(run) => {
                        cursor = cursor.saturating_sub(run.width);
                        lay(run, cursor, xs, advances);
                    }
                }
            }
        }
    }
}
