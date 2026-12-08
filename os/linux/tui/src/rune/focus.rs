//! Keypad focus. Rune moves focus with Tab between groups and arrows inside
//! one; the phone has only the d-pad, so the arrows do both: inside the
//! innermost `focus_group` they follow its role's rule (Rune's tables in
//! `runtime/input/focus.rs`), and past a group's edge, or across a list,
//! they move to the nearest focusable outside it by geometry.
//!
//! | role | arrows inside | at the ends |
//! |---|---|---|
//! | `menu`, `listbox` | Up / Down in order | wrap |
//! | `list`, `tree` | Up / Down in order | stop, then leave the group |
//! | `tablist`, `radiogroup`, `menubar` | Left / Right in order | wrap |
//! | `toolbar` | Left / Right in order | stop, then leave |
//! | `grid` | four ways by geometry | stop, then leave |
//! | anything else | four ways by geometry | leave |

use super::layout::{Node, NONE, R};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    pub fn of(k: crate::input::Key) -> Option<Dir> {
        use crate::input::Key;
        match k {
            Key::Up => Some(Dir::Up),
            Key::Down => Some(Dir::Down),
            Key::Left => Some(Dir::Left),
            Key::Right => Some(Dir::Right),
            _ => None,
        }
    }
    fn forward(self) -> bool {
        matches!(self, Dir::Down | Dir::Right)
    }
    fn vertical(self) -> bool {
        matches!(self, Dir::Up | Dir::Down)
    }
}

/// The innermost focus group holding node `i` (not `i` itself).
pub fn group_of(nodes: &[Node], i: usize) -> Option<usize> {
    let mut p = nodes[i].parent;
    while p != NONE {
        if nodes[p as usize].d.focus_group {
            return Some(p as usize);
        }
        p = nodes[p as usize].parent;
    }
    None
}

/// Every focusable, in order.
pub fn focusables(nodes: &[Node]) -> impl Iterator<Item = usize> + '_ {
    (0..nodes.len()).filter(|&i| nodes[i].d.focusable)
}

/// The focusables whose innermost group is `g` (None = outside every group).
pub fn members(nodes: &[Node], g: Option<usize>) -> Vec<usize> {
    focusables(nodes).filter(|&i| group_of(nodes, i) == g).collect()
}

/// Where the arrow `d` moves the focus from node `cur`, if anywhere.
pub fn step(nodes: &[Node], cur: usize, d: Dir) -> Option<usize> {
    let g = group_of(nodes, cur);
    let role = g.map_or("", |g| nodes[g].d.role);
    let (vertical, horizontal) = (matches!(role, "menu" | "listbox" | "list" | "tree"), matches!(role, "tablist" | "radiogroup" | "menubar" | "toolbar"));
    let wraps = matches!(role, "menu" | "listbox" | "tablist" | "radiogroup" | "menubar");
    let inside = |j: usize| g.is_none_or(|g| j > g && j < nodes[g].end as usize);
    if (vertical && d.vertical()) || (horizontal && !d.vertical()) {
        let m = members(nodes, g);
        let pos = m.iter().position(|&j| j == cur)?;
        let next = if d.forward() { pos + 1 } else { pos.wrapping_sub(1) };
        if let Some(&j) = m.get(next) {
            return Some(j);
        }
        if wraps {
            return Some(if d.forward() { m[0] } else { m[m.len() - 1] });
        }
        return spatial(nodes, cur, d, |j| !inside(j));
    }
    if g.is_some() && !vertical && !horizontal {
        // a grid, or a group with no rule: by geometry inside, then out
        if let Some(j) = spatial(nodes, cur, d, inside) {
            return Some(j);
        }
    }
    spatial(nodes, cur, d, |j| !inside(j) || g.is_none())
}

/// The nearest focusable from `cur` in direction `d` among those `ok`
/// accepts: ahead of it along the axis, scored by the distance along the
/// axis plus twice the distance across it (so a neighbour in line wins over
/// a closer one off to the side).
pub fn spatial(nodes: &[Node], cur: usize, d: Dir, ok: impl Fn(usize) -> bool) -> Option<usize> {
    let a = nodes[cur].rect;
    let mut best: Option<(i64, usize)> = None;
    for j in focusables(nodes) {
        if j == cur || !ok(j) {
            continue;
        }
        let b = nodes[j].rect;
        let Some(score) = score(a, b, d) else { continue };
        if best.is_none_or(|(s, _)| score < s) {
            best = Some((score, j));
        }
    }
    best.map(|(_, j)| j)
}

fn score(a: R, b: R, d: Dir) -> Option<i64> {
    let (along, across) = match d {
        Dir::Down => (b.cy() - a.cy(), b.cx() - a.cx()),
        Dir::Up => (a.cy() - b.cy(), b.cx() - a.cx()),
        Dir::Right => (b.cx() - a.cx(), b.cy() - a.cy()),
        Dir::Left => (a.cx() - b.cx(), b.cy() - a.cy()),
    };
    (along > 0).then(|| along as i64 + 2 * (across as i64).abs())
}

#[cfg(test)]
mod tests {
    use super::super::el::*;
    use super::super::layout::{flatten, Layout};
    use super::*;

    fn tree(e: El) -> Vec<Node> {
        let mut n = Vec::new();
        flatten(col().size(240, 300).child(e), &mut n);
        Layout::default().run(&mut n, 240, 300);
        n
    }
    fn idx(n: &[Node], k: &str) -> usize {
        n.iter().position(|n| n.d.key == Some(Id::of(k))).unwrap()
    }
    fn key(n: &[Node], i: Option<usize>) -> Option<Id> {
        i.and_then(|i| n[i].d.key)
    }
    fn rows(role: &'static str) -> El {
        col().role(role).focus_group().children(["a", "b", "c"].map(|k| el().key(k).h(20).focusable()))
    }

    #[test]
    fn list_clamps_menu_and_listbox_wrap() {
        let n = tree(rows("list"));
        assert_eq!(step(&n, idx(&n, "c"), Dir::Down), None);
        assert_eq!(key(&n, step(&n, idx(&n, "a"), Dir::Down)), Some(Id::of("b")));
        assert_eq!(step(&n, idx(&n, "a"), Dir::Up), None);
        for role in ["menu", "listbox"] {
            let n = tree(rows(role));
            assert_eq!(key(&n, step(&n, idx(&n, "c"), Dir::Down)), Some(Id::of("a")), "{role}");
            assert_eq!(key(&n, step(&n, idx(&n, "a"), Dir::Up)), Some(Id::of("c")), "{role}");
        }
    }

    #[test]
    fn leaving_a_list_edge_goes_to_the_nearest_outside() {
        let n = tree(col().child(rows("list")).child(el().key("ok").h(20).w(60).focusable()));
        assert_eq!(key(&n, step(&n, idx(&n, "c"), Dir::Down)), Some(Id::of("ok")));
        assert_eq!(key(&n, step(&n, idx(&n, "ok"), Dir::Up)), Some(Id::of("c")));
        // across a vertical list: out of it, or nowhere
        assert_eq!(step(&n, idx(&n, "b"), Dir::Right), None);
    }

    #[test]
    fn tablist_moves_left_right_and_wraps() {
        let n = tree(row().role("tablist").focus_group().children(["x", "y", "z"].map(|k| el().key(k).size(30, 20).focusable())));
        assert_eq!(key(&n, step(&n, idx(&n, "x"), Dir::Right)), Some(Id::of("y")));
        assert_eq!(key(&n, step(&n, idx(&n, "x"), Dir::Left)), Some(Id::of("z")));
    }

    #[test]
    fn grid_moves_four_ways_and_stops_at_its_edges() {
        let cells = (0..6).map(|i| el().key(i as usize).h(30).focusable());
        let n = tree(grid(3).role("grid").focus_group().children(cells));
        let at = |i: usize| n.iter().position(|n| n.d.key == Some(Id::from(i))).unwrap();
        let go = |i: usize, d| step(&n, at(i), d).map(|j| n[j].d.key.unwrap());
        assert_eq!(go(0, Dir::Right), Some(Id::from(1usize)));
        assert_eq!(go(1, Dir::Down), Some(Id::from(4usize)));
        assert_eq!(go(4, Dir::Up), Some(Id::from(1usize)));
        assert_eq!(go(5, Dir::Left), Some(Id::from(4usize)));
        assert_eq!(go(2, Dir::Right), None);
        assert_eq!(go(3, Dir::Down), None);
    }

    #[test]
    fn without_groups_the_nearest_in_line_wins() {
        // b is closer but off to the side; c is straight below
        let n = tree(
            col().child(el().key("a").size(40, 20).focusable())
                .child(row().gap(100).child(el().size(40, 10)).child(el().key("b").size(40, 10).focusable()))
                .child(el().key("c").size(40, 20).mt(30).focusable()),
        );
        assert_eq!(key(&n, step(&n, idx(&n, "a"), Dir::Down)), Some(Id::of("c")));
    }
}
