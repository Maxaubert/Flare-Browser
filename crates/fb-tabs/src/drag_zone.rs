//! Where a tab dragged over the page area would go: the pane and the side, an edge of the whole layout, or a
//! replace. Pure: a point, the page area and the shown layout in; the zone and its preview box out. The preview box
//! is always what the drop itself would give ([`Node::joined`] then [`Node::panes`]), never a second geometry.

use crate::split::{Limits, Node, Rect, Refusal, Side, Spot};

/// Another side of a pane must be this much closer (a share of the pane) before the shown side changes.
pub const HYSTERESIS: f64 = 0.08;
/// The outer share of the page area that splits the whole layout, and its least width in logical px.
pub const EDGE_SHARE: f64 = 0.08;
pub const EDGE_MIN: i32 = 24;

/// What a release would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Half of the target pane.
    Beside(Side),
    /// The full height or width of the layout.
    Edge(Side),
    /// The limits allow no new pane: the dragged tab takes the target's place.
    Replace,
    /// The pointer is over the dragged tab's own pane: the layout stays.
    Stay,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone<T> {
    /// The pane the drop acts on. It is the dragged tab itself for [`Kind::Stay`], and for a window with only one
    /// tab (the other pane is then a new tab).
    pub target: T,
    pub kind: Kind,
    /// The box the dragged tab would take.
    pub preview: Rect,
}

/// The areas a drag is judged in, in one unit.
#[derive(Clone, Copy, Debug)]
pub struct Areas {
    /// The whole page area.
    pub page: Rect,
    /// Where the panes of a split go (the page area less the ring's room).
    pub split: Rect,
    pub limits: Limits,
    /// The window's scale, for [`EDGE_MIN`].
    pub scale: f64,
}

fn contains(r: Rect, (x, y): (i32, i32)) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

/// The pointer's distance to the four edges of `r`, as shares of its width or height.
fn distances(r: Rect, (x, y): (i32, i32)) -> [(Side, f64); 4] {
    let fx = f64::from(x - r.x) / f64::from(r.w.max(1));
    let fy = f64::from(y - r.y) / f64::from(r.h.max(1));
    [
        (Side::Left, fx),
        (Side::Right, 1.0 - fx),
        (Side::Top, fy),
        (Side::Bottom, 1.0 - fy),
    ]
}

/// The nearest side (the four triangles), keeping `shown` until another is closer by [`HYSTERESIS`].
fn side_of(r: Rect, at: (i32, i32), shown: Option<Side>) -> Side {
    let all = distances(r, at);
    let mut best = all[0];
    for d in all {
        if d.1 < best.1 {
            best = d;
        }
    }
    match shown.and_then(|s| all.iter().find(|d| d.0 == s)) {
        Some(kept) if kept.1 - best.1 < HYSTERESIS => kept.0,
        _ => best.0,
    }
}

/// The edge of the whole page area the pointer is in the outer strip of.
fn edge_of(a: &Areas, at: (i32, i32)) -> Option<Side> {
    let min = f64::from(EDGE_MIN) * a.scale;
    let strip = |len: i32| (f64::from(len) * EDGE_SHARE).max(min);
    let (sx, sy) = (strip(a.page.w), strip(a.page.h));
    let px = [
        (Side::Left, f64::from(at.0 - a.page.x), sx),
        (Side::Right, f64::from(a.page.x + a.page.w - at.0), sx),
        (Side::Top, f64::from(at.1 - a.page.y), sy),
        (Side::Bottom, f64::from(a.page.y + a.page.h - at.1), sy),
    ];
    px.iter()
        .filter(|(_, d, strip)| d <= strip)
        .min_by(|a, b| (a.1 / a.2).total_cmp(&(b.1 / b.2)))
        .map(|(s, ..)| *s)
}

fn opposite(s: Side) -> Side {
    match s {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
        Side::Top => Side::Bottom,
        Side::Bottom => Side::Top,
    }
}

/// The box of `tab` in `tree`.
fn box_of<T: Clone + PartialEq>(tree: &Node<T>, tab: &T, a: &Areas) -> Option<Rect> {
    tree.panes(a.split, a.limits.gap)
        .into_iter()
        .find(|(t, _)| t == tab)
        .map(|(_, r)| r)
}

/// The zone at `at` for the tab `dragged` over the layout `tree` (a lone [`Node::Pane`] is one tab over the whole
/// page area). `shown` is the zone on show: it keeps its side against flicker, and stays while the pointer is in a
/// gap. None outside the page area.
pub fn zone<T: Clone + PartialEq>(
    tree: &Node<T>,
    dragged: &T,
    at: (i32, i32),
    a: &Areas,
    shown: Option<&Zone<T>>,
) -> Option<Zone<T>> {
    if !contains(a.page, at) {
        return None;
    }
    let split = matches!(tree, Node::Branch { .. });
    if split
        && let Some(side) = edge_of(a, at)
        && let Some(target) = tree.leaves().into_iter().find(|t| *t != dragged).cloned()
        // Past a limit the edge rule is off, and the pane rule below offers a replace.
        && let Ok(next) = tree.joined(&target, dragged, Spot::Edge(side), a.split, a.limits)
        && let Some(preview) = box_of(&next, dragged, a)
    {
        return Some(Zone {
            target,
            kind: Kind::Edge(side),
            preview,
        });
    }
    let (target, pane) = match tree {
        Node::Pane(t) => (t.clone(), a.page),
        Node::Branch { .. } => {
            let hit = tree
                .panes(a.split, a.limits.gap)
                .into_iter()
                .find(|(_, r)| contains(*r, at));
            let Some(hit) = hit else {
                return shown.cloned();
            };
            hit
        }
    };
    if split && target == *dragged {
        return Some(Zone {
            target,
            kind: Kind::Stay,
            preview: pane,
        });
    }
    let kept = shown.and_then(|z| match z.kind {
        Kind::Beside(s) if z.target == target => Some(s),
        _ => None,
    });
    let side = side_of(pane, at, kept);
    let replace = Zone {
        target: target.clone(),
        kind: Kind::Replace,
        preview: pane,
    };
    let beside = |preview| {
        Some(Zone {
            target: target.clone(),
            kind: Kind::Beside(side),
            preview,
        })
    };
    if target == *dragged {
        // The only tab of the window: it takes the side, and a new tab the other one.
        return match alone_halves(a, side) {
            Some(preview) => beside(preview),
            None => Some(Zone {
                target: target.clone(),
                kind: Kind::Stay,
                preview: pane,
            }),
        };
    }
    match tree.joined(&target, dragged, Spot::Beside(side), a.split, a.limits) {
        Ok(next) => box_of(&next, dragged, a).and_then(beside),
        // A pane moved inside its own split: its old box closes first, so the box it takes is not the target's now.
        Err(Refusal::Full | Refusal::TooSmall) if tree.contains(dragged) => {
            let mut next = tree.without(dragged)?;
            next.replace(&target, dragged);
            let preview = match next {
                Node::Pane(_) => a.page,
                Node::Branch { .. } => box_of(&next, dragged, a)?,
            };
            Some(Zone { preview, ..replace })
        }
        Err(Refusal::Full | Refusal::TooSmall) => Some(replace),
        Err(_) => None,
    }
}

/// The half of the split area on `side`, when both halves are large enough.
fn alone_halves(a: &Areas, side: Side) -> Option<Rect> {
    let next = Node::Pane(0u8)
        .joined(&0, &1, Spot::Beside(opposite(side)), a.split, a.limits)
        .ok()?;
    next.panes(a.split, a.limits.gap)
        .into_iter()
        .find(|(t, _)| *t == 0)
        .map(|(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: Rect = Rect {
        x: 200,
        y: 40,
        w: 1206,
        h: 806,
    };
    const SPLIT: Rect = Rect {
        x: 203,
        y: 43,
        w: 1200,
        h: 800,
    };

    fn areas() -> Areas {
        Areas {
            page: PAGE,
            split: SPLIT,
            limits: Limits::default(),
            scale: 1.0,
        }
    }

    /// The point at shares of a box.
    fn at(r: Rect, fx: f64, fy: f64) -> (i32, i32) {
        (
            r.x + (f64::from(r.w) * fx) as i32,
            r.y + (f64::from(r.h) * fy) as i32,
        )
    }

    fn join(n: &Node<u8>, target: u8, added: u8, side: Side) -> Node<u8> {
        n.joined(
            &target,
            &added,
            Spot::Beside(side),
            SPLIT,
            Limits::default(),
        )
        .unwrap()
    }

    fn two() -> Node<u8> {
        join(&Node::Pane(1), 1, 2, Side::Right)
    }

    #[test]
    fn four_triangles_of_one_pane() {
        let tree = Node::Pane(1u8);
        for (fx, fy, side) in [
            (0.1, 0.5, Side::Left),
            (0.9, 0.5, Side::Right),
            (0.5, 0.1, Side::Top),
            (0.5, 0.9, Side::Bottom),
            (0.45, 0.5, Side::Left),
            (0.01, 0.99, Side::Left),
            (0.3, 0.2, Side::Top),
        ] {
            let z = zone(&tree, &9, at(PAGE, fx, fy), &areas(), None).unwrap();
            assert_eq!((z.target, z.kind), (1, Kind::Beside(side)), "{fx} {fy}");
            let next = join(&tree, 1, 9, side);
            assert_eq!(Some(z.preview), box_of(&next, &9, &areas()), "{fx} {fy}");
        }
        assert_eq!(zone(&tree, &9, (199, 300), &areas(), None), None);
        assert_eq!(zone(&tree, &9, (300, 39), &areas(), None), None);
        assert_eq!(zone(&tree, &9, (1406, 300), &areas(), None), None);
    }

    #[test]
    fn a_side_stays_until_another_is_closer_by_the_margin() {
        let tree = Node::Pane(1u8);
        let a = areas();
        let left = zone(&tree, &9, at(PAGE, 0.3, 0.5), &a, None).unwrap();
        assert_eq!(left.kind, Kind::Beside(Side::Left));
        // Top is closer by 0.05: left stays.
        let near = zone(&tree, &9, at(PAGE, 0.3, 0.25), &a, Some(&left)).unwrap();
        assert_eq!(near.kind, Kind::Beside(Side::Left));
        let fresh = zone(&tree, &9, at(PAGE, 0.3, 0.25), &a, None).unwrap();
        assert_eq!(fresh.kind, Kind::Beside(Side::Top));
        // Closer by 0.1: the side changes.
        let far = zone(&tree, &9, at(PAGE, 0.3, 0.2), &a, Some(&left)).unwrap();
        assert_eq!(far.kind, Kind::Beside(Side::Top));
    }

    #[test]
    fn the_outer_strip_of_a_split_takes_the_whole_edge() {
        let tree = two();
        let a = areas();
        for (fx, fy, side) in [
            (0.02, 0.5, Side::Left),
            (0.98, 0.5, Side::Right),
            (0.25, 0.03, Side::Top),
            (0.75, 0.97, Side::Bottom),
        ] {
            let z = zone(&tree, &9, at(PAGE, fx, fy), &a, None).unwrap();
            assert_eq!(z.kind, Kind::Edge(side), "{fx} {fy}");
            let next = tree
                .joined(&z.target, &9, Spot::Edge(side), SPLIT, Limits::default())
                .unwrap();
            assert_eq!(Some(z.preview), box_of(&next, &9, &a));
        }
        // Inside the strip's inner side the pane rule applies.
        let z = zone(&tree, &9, at(PAGE, 0.12, 0.5), &a, None).unwrap();
        assert_eq!((z.target, z.kind), (1, Kind::Beside(Side::Left)));
        // A lone pane has no edge rule.
        let z = zone(&Node::Pane(1u8), &9, at(PAGE, 0.02, 0.5), &a, None).unwrap();
        assert_eq!(z.kind, Kind::Beside(Side::Left));
    }

    #[test]
    fn nested_panes_and_the_gap() {
        let tree = join(&two(), 2, 3, Side::Bottom);
        let a = areas();
        let boxes = tree.panes(SPLIT, 8);
        let of = |t: u8| boxes.iter().find(|(i, _)| *i == t).unwrap().1;
        let z = zone(&tree, &9, at(of(3), 0.15, 0.5), &a, None).unwrap();
        assert_eq!((z.target, z.kind), (3, Kind::Beside(Side::Left)));
        // In the gap the last preview stays.
        let gap = (of(1).x + of(1).w + 4, of(1).y + 300);
        assert_eq!(zone(&tree, &9, gap, &a, Some(&z)), Some(z.clone()));
        assert_eq!(zone(&tree, &9, gap, &a, None), None);
    }

    #[test]
    fn past_a_limit_it_replaces_and_the_edge_rule_is_off() {
        let tree = join(&join(&two(), 2, 3, Side::Bottom), 1, 4, Side::Bottom);
        let a = areas();
        for (fx, fy) in [(0.01, 0.2), (0.3, 0.2), (0.99, 0.9)] {
            let z = zone(&tree, &9, at(PAGE, fx, fy), &a, None).unwrap();
            assert_eq!(z.kind, Kind::Replace, "{fx} {fy}");
            assert_eq!(Some(z.preview), box_of(&tree, &z.target, &a));
        }
        // A tab of the full split still moves within it.
        let z = zone(&tree, &4, at(PAGE, 0.99, 0.2), &a, None).unwrap();
        assert!(matches!(z.kind, Kind::Edge(Side::Right)), "{z:?}");
        // Too small: the same.
        let small = Areas {
            page: Rect { w: 306, ..PAGE },
            split: Rect { w: 300, ..SPLIT },
            ..a
        };
        let z = zone(&Node::Pane(1u8), &9, at(small.page, 0.1, 0.5), &small, None).unwrap();
        assert_eq!((z.kind, z.preview), (Kind::Replace, small.page));
    }

    #[test]
    fn the_dragged_tab_over_its_own_pane_stays() {
        let tree = two();
        let a = areas();
        let own = box_of(&tree, &2, &a).unwrap();
        let z = zone(&tree, &2, at(own, 0.5, 0.4), &a, None).unwrap();
        assert_eq!((z.kind, z.preview), (Kind::Stay, own));
        // Over the other pane it moves.
        let other = box_of(&tree, &1, &a).unwrap();
        let z = zone(&tree, &2, at(other, 0.3, 0.5), &a, None).unwrap();
        assert_eq!((z.target, z.kind), (1, Kind::Beside(Side::Left)));
        assert_eq!(z.preview.x, SPLIT.x);
    }

    #[test]
    fn a_pane_moved_where_it_is_too_small_previews_the_box_it_will_have() {
        let a = areas();
        let short = Areas {
            page: Rect { h: 206, ..PAGE },
            split: Rect { h: 200, ..SPLIT },
            ..a
        };
        let tree = two();
        let other = box_of(&tree, &1, &short).unwrap();
        let z = zone(&tree, &2, at(other, 0.5, 0.05), &short, None).unwrap();
        // It takes the other's place and the split of two is gone: the whole page, not the other's half.
        assert_eq!((z.kind, z.preview), (Kind::Replace, short.page));
    }

    #[test]
    fn the_only_tab_takes_the_side_it_is_dropped_on() {
        let a = areas();
        let z = zone(&Node::Pane(1u8), &1, at(PAGE, 0.9, 0.5), &a, None).unwrap();
        assert_eq!((z.target, z.kind), (1, Kind::Beside(Side::Right)));
        assert_eq!(z.preview.x + z.preview.w, SPLIT.x + SPLIT.w);
        assert!(z.preview.w < SPLIT.w / 2 + 1);
    }
}
