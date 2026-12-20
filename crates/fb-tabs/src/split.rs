//! Split view's layout, as plain values: a tree whose leaves are tabs and whose branches are rows or columns with
//! sizes, the pane boxes it gives in a page area, and the changes it takes (a pane beside another or on an edge of
//! the whole layout, replace, remove, resize). No engine and no Slint. Which tabs are in a split, and their order in
//! the sidebar, is [`crate::model::TabModel`]'s.
//!
//! A tree is kept in one form ([`Node::filter_map`] and every change make it so): a branch has at least two parts,
//! no part is a branch of the same axis as its parent, and the sizes of a branch's parts add up to [`WHOLE`]. Sizes
//! are whole numbers so that a tree compares and saves exactly.
//!
//! The boxes are in whatever unit the caller's area is in; [`Limits::at`] scales the logical sizes to it.

/// The most panes one split shows.
pub const MAX_PANES: usize = 4;
/// The smallest pane a change may make, in logical px.
pub const MIN_PANE_W: i32 = 200;
pub const MIN_PANE_H: i32 = 150;
/// The gap between panes, in logical px.
pub const GAP: i32 = 8;
/// What the sizes of a branch's parts add up to.
pub const WHOLE: u32 = 1_000_000;

/// How a branch lays its parts out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Side by side.
    Row,
    /// One above the other.
    Column,
}

/// The side of a pane, or of the whole layout, a new pane takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub fn axis(self) -> Axis {
        match self {
            Side::Left | Side::Right => Axis::Row,
            Side::Top | Side::Bottom => Axis::Column,
        }
    }

    /// The new pane comes before what it joins (Left and Top).
    pub fn before(self) -> bool {
        matches!(self, Side::Left | Side::Top)
    }
}

/// Where a pane is put.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Half of the target pane, on this side of it.
    Beside(Side),
    /// The full height or width of the whole layout, on this edge.
    Edge(Side),
}

/// Why a pane cannot be added. `Full` and `TooSmall` are where the caller offers to replace instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A tab that is not in the list, or a target that is not in the tree.
    Unknown,
    /// A pane beside itself: nothing changes.
    Same,
    /// A pinned tab stays in the pinned block: it is in no split.
    Pinned,
    /// [`MAX_PANES`] panes already.
    Full,
    /// A pane would be under the smallest size.
    TooSmall,
}

/// A box in the page area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The gap and the smallest pane, in the area's unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub gap: i32,
    pub min_w: i32,
    pub min_h: i32,
}

impl Default for Limits {
    fn default() -> Self {
        Self::at(1.0)
    }
}

impl Limits {
    /// The logical sizes at a window scale (1.0 is 96 dpi).
    pub fn at(scale: f64) -> Self {
        let px = |v: i32| (f64::from(v) * scale).round() as i32;
        Self {
            gap: px(GAP),
            min_w: px(MIN_PANE_W),
            min_h: px(MIN_PANE_H),
        }
    }
}

/// One part of a branch: its share of the branch's length (of [`WHOLE`]) and what is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part<T> {
    pub size: u32,
    pub node: Node<T>,
}

/// A split's layout. `T` names a tab: its id in the model, its place in the list in the saved session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node<T> {
    Pane(T),
    Branch { axis: Axis, parts: Vec<Part<T>> },
}

/// One gap between two parts of a branch, to resize it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    /// The branch: the part to take at each level, from the root.
    pub path: Vec<usize>,
    /// The gap is after this part of the branch.
    pub index: usize,
    /// The branch's axis: a `Row` gap is dragged left and right.
    pub axis: Axis,
    pub rect: Rect,
}

impl<T: Clone + PartialEq> Node<T> {
    /// The tabs, left to right and top to bottom as the tree holds them.
    pub fn leaves(&self) -> Vec<&T> {
        match self {
            Node::Pane(t) => vec![t],
            Node::Branch { parts, .. } => parts.iter().flat_map(|p| p.node.leaves()).collect(),
        }
    }

    pub fn contains(&self, tab: &T) -> bool {
        match self {
            Node::Pane(t) => t == tab,
            Node::Branch { parts, .. } => parts.iter().any(|p| p.node.contains(tab)),
        }
    }

    /// The same layout with each tab renamed by `f`; a tab it answers None for is taken out, its neighbours fill
    /// the space, and the tree is brought to its one form. None when no tab is left. A single tab left gives a
    /// lone [`Node::Pane`]: that is no split any more.
    pub fn filter_map<U: Clone + PartialEq>(
        &self,
        f: &mut impl FnMut(&T) -> Option<U>,
    ) -> Option<Node<U>> {
        match self {
            Node::Pane(t) => f(t).map(Node::Pane),
            Node::Branch { axis, parts } => {
                let mut kept: Vec<Part<U>> = Vec::new();
                for p in parts {
                    if let Some(node) = p.node.filter_map(f) {
                        kept.push(Part { size: p.size, node });
                    }
                }
                match kept.len() {
                    0 => None,
                    1 => kept.pop().map(|p| p.node),
                    _ => Some(
                        Node::Branch {
                            axis: *axis,
                            parts: kept,
                        }
                        .tidy(),
                    ),
                }
            }
        }
    }

    /// The layout without `tab` (see [`Node::filter_map`]).
    pub fn without(&self, tab: &T) -> Option<Node<T>> {
        self.filter_map(&mut |t| (t != tab).then(|| t.clone()))
    }

    /// Brings a branch whose parts are already in form to the one form itself.
    fn tidy(self) -> Self {
        let Node::Branch { axis, parts } = self else {
            return self;
        };
        let mut flat: Vec<Part<T>> = Vec::new();
        for p in parts {
            match p.node {
                Node::Branch {
                    axis: inner,
                    parts: sub,
                } if inner == axis => {
                    let sum: u64 = sub.iter().map(|s| u64::from(s.size)).sum::<u64>().max(1);
                    for s in sub {
                        let size = u64::from(p.size) * u64::from(s.size) / sum;
                        flat.push(Part {
                            size: size as u32,
                            node: s.node,
                        });
                    }
                }
                node => flat.push(Part { size: p.size, node }),
            }
        }
        if flat.len() == 1
            && let Some(p) = flat.pop()
        {
            return p.node;
        }
        scale_to_whole(&mut flat);
        Node::Branch { axis, parts: flat }
    }

    /// The pane box of each tab in `area`. The boxes and the gaps between them fill the area exactly.
    pub fn panes(&self, area: Rect, gap: i32) -> Vec<(T, Rect)> {
        let mut out = Vec::new();
        self.lay(area, gap, &mut Vec::new(), &mut out, &mut Vec::new());
        out
    }

    /// The gaps between the panes in `area`.
    pub fn gaps(&self, area: Rect, gap: i32) -> Vec<Gap> {
        let mut out = Vec::new();
        self.lay(area, gap, &mut Vec::new(), &mut Vec::new(), &mut out);
        out
    }

    fn lay(
        &self,
        area: Rect,
        gap: i32,
        path: &mut Vec<usize>,
        panes: &mut Vec<(T, Rect)>,
        gaps: &mut Vec<Gap>,
    ) {
        match self {
            Node::Pane(t) => panes.push((t.clone(), area)),
            Node::Branch { axis, parts } => {
                let (boxes, gap) = part_boxes(*axis, parts, area, gap);
                for (i, (p, b)) in parts.iter().zip(&boxes).enumerate() {
                    path.push(i);
                    p.node.lay(*b, gap, path, panes, gaps);
                    path.pop();
                    if i + 1 < parts.len() {
                        let rect = match axis {
                            Axis::Row => Rect {
                                x: b.x + b.w,
                                w: gap,
                                ..*b
                            },
                            Axis::Column => Rect {
                                y: b.y + b.h,
                                h: gap,
                                ..*b
                            },
                        };
                        gaps.push(Gap {
                            path: path.clone(),
                            index: i,
                            axis: *axis,
                            rect,
                        });
                    }
                }
            }
        }
    }

    /// The shortest length along `axis` this part can have, with its sizes as they are, and no pane under the
    /// smallest size.
    fn need(&self, axis: Axis, limits: Limits) -> i64 {
        match self {
            Node::Pane(_) => i64::from(match axis {
                Axis::Row => limits.min_w,
                Axis::Column => limits.min_h,
            }),
            Node::Branch { axis: own, parts } if *own == axis => {
                let sum: i64 = parts.iter().map(|p| i64::from(p.size)).sum();
                let room = parts
                    .iter()
                    .map(|p| {
                        let size = i64::from(p.size.max(1));
                        (p.node.need(axis, limits) * sum + size - 1) / size
                    })
                    .max()
                    .unwrap_or(0);
                room + i64::from(limits.gap) * (parts.len() as i64 - 1)
            }
            Node::Branch { parts, .. } => parts
                .iter()
                .map(|p| p.node.need(axis, limits))
                .max()
                .unwrap_or(0),
        }
    }

    /// Puts `new` on `side` of the pane `target`, which gives it half its room. False when `target` is not here.
    fn put_beside(&mut self, target: &T, new: &T, side: Side) -> bool {
        match self {
            Node::Pane(t) => {
                if t != target {
                    return false;
                }
                *self = pair(Node::Pane(t.clone()), Node::Pane(new.clone()), side);
                true
            }
            Node::Branch { axis, parts } => {
                if *axis == side.axis()
                    && let Some(i) = parts
                        .iter()
                        .position(|p| matches!(&p.node, Node::Pane(t) if t == target))
                {
                    let half = parts[i].size / 2;
                    parts[i].size -= half;
                    let at = if side.before() { i } else { i + 1 };
                    parts.insert(
                        at,
                        Part {
                            size: half.max(1),
                            node: Node::Pane(new.clone()),
                        },
                    );
                    return true;
                }
                parts
                    .iter_mut()
                    .any(|p| p.node.put_beside(target, new, side))
            }
        }
    }

    /// Puts `new` on an edge of the whole layout, over its full height or width. In a layout that already runs
    /// that way it gets an equal share, else half.
    fn put_edge(self, new: &T, side: Side) -> Self {
        match self {
            Node::Branch { axis, mut parts } if axis == side.axis() => {
                let n = parts.len() as u64;
                for p in &mut parts {
                    p.size = (u64::from(p.size) * n / (n + 1)) as u32;
                }
                let part = Part {
                    size: (u64::from(WHOLE) / (n + 1)) as u32,
                    node: Node::Pane(new.clone()),
                };
                let at = if side.before() { 0 } else { parts.len() };
                parts.insert(at, part);
                Node::Branch { axis, parts }.tidy()
            }
            old => pair(old, Node::Pane(new.clone()), side),
        }
    }

    /// Puts `new` where `old` is. False when `old` is not here.
    pub fn replace(&mut self, old: &T, new: &T) -> bool {
        match self {
            Node::Pane(t) => {
                let found = t == old;
                if found {
                    *t = new.clone();
                }
                found
            }
            Node::Branch { parts, .. } => parts.iter_mut().any(|p| p.node.replace(old, new)),
        }
    }

    /// The branch at `path` and its box in `area`.
    fn branch_at(
        &mut self,
        path: &[usize],
        area: Rect,
        gap: i32,
    ) -> Option<(&mut Self, Rect, i32)> {
        let Some((&first, rest)) = path.split_first() else {
            return matches!(self, Node::Branch { .. }).then_some((self, area, gap));
        };
        let Node::Branch { axis, parts } = self else {
            return None;
        };
        let (boxes, gap) = part_boxes(*axis, parts, area, gap);
        let area = *boxes.get(first)?;
        parts.get_mut(first)?.node.branch_at(rest, area, gap)
    }

    /// Drags the gap after part `index` of the branch at `path` by `delta` (right or down is more). The two parts
    /// beside it share their room anew; neither is made too small for its panes. True when something moved.
    pub fn resize(
        &mut self,
        path: &[usize],
        index: usize,
        delta: i32,
        area: Rect,
        limits: Limits,
    ) -> bool {
        let Some((node, area, gap)) = self.branch_at(path, area, limits.gap) else {
            return false;
        };
        let Node::Branch { axis, parts } = node else {
            return false;
        };
        if index.saturating_add(1) >= parts.len() {
            return false;
        }
        let (boxes, gap) = part_boxes(*axis, parts, area, gap);
        let len = |r: Rect| {
            i64::from(match axis {
                Axis::Row => r.w,
                Axis::Column => r.h,
            })
        };
        let (a, b) = (len(boxes[index]), len(boxes[index + 1]));
        let room = len(area) - i64::from(gap) * (parts.len() as i64 - 1);
        let inner = Limits { gap, ..limits };
        let low = parts[index].node.need(*axis, inner);
        let high = a + b - parts[index + 1].node.need(*axis, inner);
        if low > high || room <= 0 {
            return false;
        }
        let want = (a + i64::from(delta)).clamp(low, high);
        if want == a {
            return false;
        }
        // The new boundary after the part, counted from the branch's start, then as a size.
        let sum: i64 = parts.iter().map(|p| i64::from(p.size)).sum();
        let before: i64 = parts[..index].iter().map(|p| i64::from(p.size)).sum();
        let start: i64 = boxes[..index].iter().map(|r| len(*r)).sum();
        let both = i64::from(parts[index].size) + i64::from(parts[index + 1].size);
        let size = (((start + want) * sum + room / 2) / room - before).clamp(1, (both - 1).max(1));
        parts[index].size = size as u32;
        parts[index + 1].size = (both - size).max(1) as u32;
        true
    }

    /// The double click on a gap: all parts of the branch at `path` get the same size. Not done when a pane would
    /// be under the smallest size. True when something changed.
    pub fn equalize(&mut self, path: &[usize], area: Rect, limits: Limits) -> bool {
        let mut next = self.clone();
        let Some((Node::Branch { parts, .. }, _, _)) = next.branch_at(path, area, limits.gap)
        else {
            return false;
        };
        for p in parts.iter_mut() {
            p.size = 1;
        }
        scale_to_whole(parts);
        let fits = next
            .panes(area, limits.gap)
            .iter()
            .all(|(_, r)| r.w >= limits.min_w && r.h >= limits.min_h);
        if !fits || next == *self {
            return false;
        }
        *self = next;
        true
    }

    /// The layout after `added` is put at `spot` of the pane `target`; `self` may be a lone pane (no split yet).
    /// A tab that is in this layout already moves. No pane that the change makes or resizes may be under the
    /// smallest size.
    pub fn joined(
        &self,
        target: &T,
        added: &T,
        spot: Spot,
        area: Rect,
        limits: Limits,
    ) -> Result<Node<T>, Refusal> {
        if !self.contains(target) {
            return Err(Refusal::Unknown);
        }
        if target == added && (matches!(spot, Spot::Beside(_)) || self.leaves().len() < 2) {
            return Err(Refusal::Same);
        }
        let mut next = self.without(added).ok_or(Refusal::Same)?;
        if next.leaves().len() >= MAX_PANES {
            return Err(Refusal::Full);
        }
        match spot {
            Spot::Beside(side) => {
                next.put_beside(target, added, side);
                next = next.tidy();
            }
            Spot::Edge(side) => next = next.put_edge(added, side),
        }
        let old = self.panes(area, limits.gap);
        let small = next.panes(area, limits.gap).iter().any(|(t, r)| {
            (r.w < limits.min_w || r.h < limits.min_h) && !old.iter().any(|(o, b)| o == t && b == r)
        });
        if small {
            return Err(Refusal::TooSmall);
        }
        Ok(next)
    }
}

/// Two halves: `old` and, on `side` of it, `new`.
fn pair<T: Clone + PartialEq>(old: Node<T>, new: Node<T>, side: Side) -> Node<T> {
    let (first, second) = if side.before() {
        (new, old)
    } else {
        (old, new)
    };
    Node::Branch {
        axis: side.axis(),
        parts: [first, second]
            .into_iter()
            .map(|node| Part {
                size: WHOLE / 2,
                node,
            })
            .collect(),
    }
}

/// Scales the sizes so they add up to [`WHOLE`], each at least 1. Sizes that already do are not touched.
fn scale_to_whole<T>(parts: &mut [Part<T>]) {
    let sum: u64 = parts.iter().map(|p| u64::from(p.size)).sum();
    if sum == u64::from(WHOLE) && parts.iter().all(|p| p.size > 0) {
        return;
    }
    let (mut run, mut given) = (0u64, 0u64);
    let count = parts.len() as u64;
    for (i, p) in parts.iter_mut().enumerate() {
        run += u64::from(p.size);
        // All zero: equal shares.
        let end = (run * u64::from(WHOLE))
            .checked_div(sum)
            .unwrap_or((i as u64 + 1) * u64::from(WHOLE) / count);
        p.size = (end - given) as u32;
        given = end;
    }
    while let Some(zero) = parts.iter().position(|p| p.size == 0) {
        let Some(big) = (0..parts.len()).max_by_key(|&i| parts[i].size) else {
            return;
        };
        if parts[big].size < 2 {
            return;
        }
        parts[big].size -= 1;
        parts[zero].size = 1;
    }
}

/// The boxes of a branch's parts in `area`, and the gap used (smaller than asked only when the area cannot hold
/// the gaps). Each boundary is rounded from the running size, so the boxes and gaps add up to the area.
fn part_boxes<T>(axis: Axis, parts: &[Part<T>], area: Rect, gap: i32) -> (Vec<Rect>, i32) {
    let len = match axis {
        Axis::Row => area.w,
        Axis::Column => area.h,
    }
    .max(0);
    let between = parts.len().saturating_sub(1) as i32;
    let gap = gap.clamp(0, len.checked_div(between).unwrap_or(0));
    let room = i64::from(len - gap * between);
    let sum: i64 = parts.iter().map(|p| i64::from(p.size)).sum::<i64>().max(1);
    let (mut run, mut from) = (0i64, 0i64);
    let boxes = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            run += i64::from(p.size);
            let to = (run * room + sum / 2) / sum;
            let start = from as i32 + gap * i as i32;
            let size = (to - from) as i32;
            from = to;
            match axis {
                Axis::Row => Rect {
                    x: area.x + start,
                    y: area.y,
                    w: size,
                    h: area.h.max(0),
                },
                Axis::Column => Rect {
                    x: area.x,
                    y: area.y + start,
                    w: area.w.max(0),
                    h: size,
                },
            }
        })
        .collect();
    (boxes, gap)
}

/// The one form, asserted by the tests after every change.
#[cfg(test)]
pub(crate) fn assert_in_form<T: Clone + PartialEq + std::fmt::Debug>(n: &Node<T>) {
    if let Node::Branch { axis, parts } = n {
        assert!(parts.len() >= 2, "a branch of one: {n:?}");
        let sum: u64 = parts.iter().map(|p| u64::from(p.size)).sum();
        assert_eq!(sum, u64::from(WHOLE), "sizes: {n:?}");
        for p in parts {
            assert!(p.size > 0, "an empty part: {n:?}");
            if let Node::Branch { axis: inner, .. } = &p.node {
                assert_ne!(inner, axis, "not flattened: {n:?}");
            }
            assert_in_form(&p.node);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type N = Node<u32>;

    const AREA: Rect = Rect {
        x: 10,
        y: 20,
        w: 1208,
        h: 808,
    };

    fn lim() -> Limits {
        Limits::default()
    }

    fn join(n: &N, target: u32, added: u32, spot: Spot) -> N {
        let next = n.joined(&target, &added, spot, AREA, lim()).unwrap();
        assert_in_form(&next);
        next
    }

    fn rects(n: &N) -> Vec<(u32, [i32; 4])> {
        n.panes(AREA, 8)
            .into_iter()
            .map(|(t, r)| (t, [r.x, r.y, r.w, r.h]))
            .collect()
    }

    fn two() -> N {
        join(&N::Pane(1), 1, 2, Spot::Beside(Side::Right))
    }

    #[test]
    fn each_side_of_a_pane_takes_half_of_it() {
        let at = |s| rects(&join(&N::Pane(1), 1, 2, Spot::Beside(s)));
        assert_eq!(
            at(Side::Right),
            [(1, [10, 20, 600, 808]), (2, [618, 20, 600, 808])]
        );
        assert_eq!(
            at(Side::Left),
            [(2, [10, 20, 600, 808]), (1, [618, 20, 600, 808])]
        );
        assert_eq!(
            at(Side::Bottom),
            [(1, [10, 20, 1208, 400]), (2, [10, 428, 1208, 400])]
        );
        assert_eq!(
            at(Side::Top),
            [(2, [10, 20, 1208, 400]), (1, [10, 428, 1208, 400])]
        );
    }

    #[test]
    fn a_pane_beside_another_halves_only_that_one_and_an_edge_takes_the_full_side() {
        // Along the row: pane 2 is halved, pane 1 keeps its size.
        let row = join(&two(), 2, 3, Spot::Beside(Side::Right));
        assert_eq!(
            rects(&row).iter().map(|p| p.1[2]).collect::<Vec<_>>(),
            [596, 298, 298]
        );
        // Across it: only pane 2's half is cut in two.
        let nested = join(&two(), 2, 3, Spot::Beside(Side::Bottom));
        assert_eq!(
            rects(&nested),
            [
                (1, [10, 20, 600, 808]),
                (2, [618, 20, 600, 400]),
                (3, [618, 428, 600, 400])
            ]
        );
        // The bottom edge: the new pane has the full width.
        let edge = join(&nested, 3, 4, Spot::Edge(Side::Bottom));
        assert_eq!(rects(&edge)[3], (4, [10, 428, 1208, 400]));
        // An edge along the root's own axis: an equal share.
        let third = join(&two(), 1, 3, Spot::Edge(Side::Left));
        assert_eq!(third.leaves(), [&3, &1, &2]);
        assert!(rects(&third).iter().all(|p| (397..=398).contains(&p.1[2])));
    }

    #[test]
    fn a_member_moves_and_over_itself_nothing_changes() {
        let t = two();
        let moved = join(&t, 1, 2, Spot::Beside(Side::Top));
        assert_eq!(moved.leaves(), [&2, &1]);
        let edge = join(&t, 1, 1, Spot::Edge(Side::Bottom));
        assert_eq!(rects(&edge)[1], (1, [10, 428, 1208, 400]));
        let refused = |n: &N, a, b, s| n.joined(&a, &b, s, AREA, lim()).unwrap_err();
        assert_eq!(refused(&t, 2, 2, Spot::Beside(Side::Left)), Refusal::Same);
        assert_eq!(
            refused(&N::Pane(1), 1, 1, Spot::Edge(Side::Left)),
            Refusal::Same
        );
        assert_eq!(refused(&t, 9, 3, Spot::Edge(Side::Left)), Refusal::Unknown);
    }

    #[test]
    fn four_panes_are_the_most_and_a_full_split_still_takes_a_move() {
        let mut t = two();
        t = join(&t, 1, 3, Spot::Beside(Side::Bottom));
        t = join(&t, 2, 4, Spot::Beside(Side::Bottom));
        for spot in [Spot::Beside(Side::Left), Spot::Edge(Side::Right)] {
            assert_eq!(
                t.joined(&1, &5, spot, AREA, lim()).unwrap_err(),
                Refusal::Full
            );
        }
        let moved = join(&t, 1, 4, Spot::Beside(Side::Right));
        assert_eq!(moved.leaves().len(), 4);
    }

    #[test]
    fn a_pane_under_the_smallest_size_is_refused() {
        let narrow = Rect {
            x: 0,
            y: 0,
            w: 407,
            h: 308,
        };
        let one = N::Pane(1);
        let right = |a| one.joined(&1, &2, Spot::Beside(Side::Right), a, lim());
        assert_eq!(right(narrow).unwrap_err(), Refusal::TooSmall);
        assert!(right(Rect { w: 408, ..narrow }).is_ok());
        let below = |a| one.joined(&1, &2, Spot::Beside(Side::Bottom), a, lim());
        assert!(below(narrow).is_ok());
        assert_eq!(
            below(Rect { h: 307, ..narrow }).unwrap_err(),
            Refusal::TooSmall
        );
        // At 150 % the limits grow with the window's pixels.
        let big = Limits::at(1.5);
        assert_eq!((big.gap, big.min_w, big.min_h), (12, 300, 225));
    }

    #[test]
    fn removing_a_pane_lets_its_neighbours_fill_the_space() {
        let mut t = two();
        t = join(&t, 2, 3, Spot::Beside(Side::Bottom));
        t = join(&t, 3, 4, Spot::Beside(Side::Right));
        // Row [1, Column [2, Row [3, 4]]] without 2: the inner row joins the outer one.
        let less = t.without(&2).unwrap();
        assert_in_form(&less);
        assert_eq!(less.leaves(), [&1, &3, &4]);
        assert_eq!(rects(&less)[0].1[3], 808);
        let less = less.without(&1).unwrap().without(&3).unwrap();
        assert_eq!(less, N::Pane(4));
        assert_eq!(less.without(&4), None);
    }

    #[test]
    fn replacing_keeps_the_layout() {
        let mut t = two();
        let before = rects(&t);
        assert!(t.replace(&2, &7));
        assert_eq!(rects(&t)[1], (7, before[1].1));
        assert!(!t.replace(&2, &8));
    }

    #[test]
    fn a_gap_is_dragged_and_stops_at_the_smallest_pane() {
        let mut t = two();
        let gaps = t.gaps(AREA, 8);
        assert_eq!(gaps.len(), 1);
        assert_eq!(
            gaps[0].rect,
            Rect {
                x: 610,
                y: 20,
                w: 8,
                h: 808
            }
        );
        assert!(t.resize(&[], 0, 100, AREA, lim()));
        assert_in_form(&t);
        assert_eq!(rects(&t)[0].1[2], 700);
        assert_eq!(rects(&t)[1].1[2], 500);
        assert!(t.resize(&[], 0, 9999, AREA, lim()));
        assert_eq!(rects(&t)[1].1[2], 200);
        assert!(!t.resize(&[], 0, 1, AREA, lim()));
        assert!(t.resize(&[], 0, -9999, AREA, lim()));
        assert_eq!(rects(&t)[0].1[2], 200);
        // No such gap or branch.
        assert!(!t.resize(&[], 1, 5, AREA, lim()));
        assert!(!t.resize(&[], usize::MAX, 5, AREA, lim()));
        assert!(!t.resize(&[0], 0, 5, AREA, lim()));
        assert!(!t.resize(&[7], 0, 5, AREA, lim()));
        // Equal sizes again, and then nothing to do.
        assert!(t.equalize(&[], AREA, lim()));
        assert_eq!(rects(&t), rects(&two()));
        assert!(!t.equalize(&[], AREA, lim()));
    }

    #[test]
    fn a_nested_part_is_not_squeezed_under_its_panes() {
        // Row [1, Column [2, Row [3, 4]]]: the right part needs two panes and a gap side by side.
        let mut t = two();
        t = join(&t, 2, 3, Spot::Beside(Side::Bottom));
        t = join(&t, 3, 4, Spot::Beside(Side::Right));
        assert!(t.resize(&[], 0, 9999, AREA, lim()));
        for (_, r) in t.panes(AREA, 8) {
            assert!(r.w >= 200 && r.h >= 150, "{r:?}");
        }
        assert_eq!(rects(&t)[1].1[2], 408);
        // The inner branches have their own gaps.
        let paths: Vec<Vec<usize>> = t.gaps(AREA, 8).into_iter().map(|g| g.path).collect();
        assert_eq!(paths, [vec![], vec![1], vec![1, 1]]);
        assert!(t.resize(&[1], 0, -9999, AREA, lim()));
        assert_eq!(rects(&t)[1].1[3], 150);
    }

    #[test]
    fn boxes_and_gaps_fill_the_area_and_a_tiny_area_is_no_trouble() {
        let mut t = two();
        t = join(&t, 1, 3, Spot::Edge(Side::Left));
        // Wider than the other tests' area: a quarter of a row there is under the smallest pane.
        let wide = Rect { w: 2000, ..AREA };
        t = t
            .joined(&2, &4, Spot::Beside(Side::Right), wide, lim())
            .unwrap();
        for w in [0, 1, 7, 23, 24, 101, 1000, 1001, 1002, 1003] {
            let area = Rect {
                x: 0,
                y: 0,
                w,
                h: 5,
            };
            let panes = t.panes(area, 8);
            let gaps = t.gaps(area, 8);
            let total: i32 = panes.iter().map(|p| p.1.w).sum::<i32>()
                + gaps.iter().map(|g| g.rect.w).sum::<i32>();
            assert_eq!(total, w);
            assert!(panes.iter().all(|p| p.1.w >= 0 && p.1.x + p.1.w <= w));
        }
        let none = Rect {
            x: 0,
            y: 0,
            w: -5,
            h: -5,
        };
        assert!(t.panes(none, 8).iter().all(|p| p.1.w == 0 && p.1.h == 0));
        assert!(!t.resize(&[], 0, 5, none, lim()));
    }

    #[test]
    fn many_changes_keep_the_form() {
        let mut seed = 7u64;
        let mut roll = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((seed >> 33) % n) as usize
        };
        let area = Rect {
            x: 0,
            y: 0,
            w: 3000,
            h: 2000,
        };
        let sides = [Side::Left, Side::Right, Side::Top, Side::Bottom];
        let mut t = N::Pane(0);
        for step in 1..3000u32 {
            let leaves: Vec<u32> = t.leaves().into_iter().copied().collect();
            let target = leaves[roll(leaves.len() as u64)];
            let side = sides[roll(4)];
            match roll(5) {
                0 | 1 => {
                    let added = if roll(2) == 0 {
                        step
                    } else {
                        leaves[roll(leaves.len() as u64)]
                    };
                    let spot = if roll(2) == 0 {
                        Spot::Beside(side)
                    } else {
                        Spot::Edge(side)
                    };
                    if let Ok(next) = t.joined(&target, &added, spot, area, lim()) {
                        t = next;
                    }
                }
                2 => t = t.without(&target).unwrap_or(N::Pane(step)),
                3 => {
                    let gaps = t.gaps(area, 8);
                    if !gaps.is_empty() {
                        let g = &gaps[roll(gaps.len() as u64)];
                        t.resize(&g.path, g.index, roll(800) as i32 - 400, area, lim());
                    }
                }
                _ => {
                    t.equalize(&[], area, lim());
                }
            }
            assert_in_form(&t);
            let panes = t.panes(area, 8);
            assert!(panes.len() <= MAX_PANES);
            let mut seen: Vec<u32> = panes.iter().map(|p| p.0).collect();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), panes.len(), "a tab twice: {t:?}");
        }
    }
}
