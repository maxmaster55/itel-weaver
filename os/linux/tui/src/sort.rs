//! Sorting for the resident core without a `slice::sort` per element type.
//!
//! Each `sort_by`/`sort_by_key` call site instantiates std's driftsort for
//! its element type and closure: 4-8 KB of code each, ~40 KB over the core's
//! lists (messages, contacts, SIM messages, T9 words). [`by`] sorts indices
//! with one shared instantiation and moves the elements once; [`small`] is
//! an insertion sort for lists of a few dozen entries.

use std::cmp::Ordering;

/// Sort `v` stably by `cmp` (like `slice::sort_by`).
pub fn by<T>(v: &mut Vec<T>, cmp: impl Fn(&T, &T) -> Ordering) {
    let order = order(v.len(), &|a, b| cmp(&v[a], &v[b]));
    let mut old: Vec<Option<T>> = std::mem::take(v).into_iter().map(Some).collect();
    v.extend(order.into_iter().map(|i| old[i].take().expect("a permutation")));
}

/// Sort `v` stably by a key (like `slice::sort_by_key`).
pub fn by_key<T, K: Ord>(v: &mut Vec<T>, key: impl Fn(&T) -> K) {
    by(v, |a, b| key(a).cmp(&key(b)))
}

/// The indices `0..n` in the order `cmp` gives them, stably: the one place
/// std's sort is instantiated for these lists.
#[inline(never)]
fn order(n: usize, cmp: &dyn Fn(usize, usize) -> Ordering) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| cmp(a, b));
    idx
}

/// Sort a short list (tens of entries) in place, stably: an insertion sort,
/// a few bytes of code per type.
pub fn small<T: PartialOrd>(v: &mut [T]) {
    for i in 1..v.len() {
        let mut j = i;
        while j > 0 && v[j - 1] > v[j] {
            v.swap(j - 1, j);
            j -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_stably_like_std() {
        let mut v: Vec<(u8, String)> = [(3, "a"), (1, "b"), (3, "c"), (0, "d"), (1, "e")].iter().map(|(k, s)| (*k, s.to_string())).collect();
        let mut want = v.clone();
        want.sort_by_key(|p| p.0);
        by_key(&mut v, |p| p.0);
        assert_eq!(v, want);
        by(&mut v, |a, b| b.1.cmp(&a.1));
        assert_eq!(v.iter().map(|p| p.1.as_str()).collect::<String>(), "edcba");
        let mut e: Vec<u8> = Vec::new();
        by_key(&mut e, |x| *x);
        let mut s = [3u8, 1, 2, 1];
        small(&mut s);
        assert_eq!(s, [1, 1, 2, 3]);
    }
}
