//! Finds out what changed between two frames. A recording canvas notes every drawing operation
//! as a rectangle and a hash; comparing two such lists gives the pixels worth painting again.
use super::canvas::IRect;
use super::path::Poly;
use crate::css::style::FOp;
use crate::util::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    /// Where the operation would draw without a clip, and what is left of that.
    pub full: IRect,
    pub r: IRect,
    /// Describes it relative to `full`.
    pub h: u64,
    /// One colour, which looks the same wherever it is.
    pub flat: bool,
    /// What shows depends on how much of it is visible.
    pub exact: bool,
    /// Backdrop filters read this far around themselves; 0 for everything else.
    pub reach: i32,
    /// The filter wants all of its surroundings painted, to keep the result.
    pub whole: bool,
}

#[inline]
pub fn mix(h: u64, v: u64) -> u64 {
    let m = ((h ^ v) as u128 ^ 0x9e37_79b9_7f4a_7c15).wrapping_mul(0xd6e8_feb8_6659_fd93_u128 << 1 | 1);
    (m as u64 ^ (m >> 64) as u64).wrapping_add(h.rotate_left(23))
}
pub fn floats(h: u64, v: &[f32]) -> u64 {
    v.iter().fold(h, |h, f| mix(h, f.to_bits() as u64))
}
pub fn irect(h: u64, r: &IRect) -> u64 {
    mix(mix(h, (r.x0 as u32 as u64) << 32 | r.y0 as u32 as u64), (r.x1 as u32 as u64) << 32 | r.y1 as u32 as u64)
}
pub fn point(p: (i32, i32)) -> u64 {
    (p.0 as u32 as u64) << 32 | p.1 as u32 as u64
}
pub fn text(s: &str) -> u64 {
    s.as_bytes().chunks(8).fold(s.len() as u64, |h, c| {
        let mut w = [0; 8];
        w[..c.len()].copy_from_slice(c);
        mix(h, u64::from_le_bytes(w))
    })
}
/// Points count to a fraction of a pixel relative to `at`, so that rounding does not matter.
pub fn polys(h: u64, p: &[Poly], at: (i32, i32)) -> u64 {
    let q = |v: f32, o: i32| ((v - o as f32) * 64.).round() as i32;
    p.iter().fold(h, |h, (p, closed)| p.iter().fold(mix(h, *closed as u64 + 2), |h, (x, y)| mix(h, point((q(*x, at.0), q(*y, at.1))))))
}
pub fn filters(f: &[FOp]) -> u64 {
    f.iter().fold(4, |h, f| match f {
        FOp::Drop(s) => mix(floats(mix(h, 99), &[s.x, s.y, s.blur]), s.color.premul() as u64),
        f => format!("{f:?}").bytes().fold(h, |h, b| mix(h, b as u64)),
    })
}
/// How far from a pixel these filters read.
pub fn reach(f: &[FOp], k: f32) -> i32 {
    f.iter()
        .map(|f| match f {
            FOp::Blur(r) => r * k * 3.,
            FOp::Drop(s) => s.x.abs().max(s.y.abs()) * k + s.blur * k * 1.5,
            _ => 0.,
        })
        .sum::<f32>()
        .ceil() as i32
}

/// Where the result of these filters can show if they get something inside of `r`.
pub fn over(f: &[FOp], k: f32, r: IRect) -> IRect {
    f.iter().fold(r, |r, f| match f {
        FOp::Blur(s) => r.grow((s * k * 3.).ceil() as i32),
        FOp::Drop(s) => r.or(&r.shift((s.x * k) as i32, (s.y * k) as i32).grow((s.blur * k * 1.5).ceil() as i32 + 1)),
        _ => r,
    })
}

/// An operation, its place in the list, and where it shows.
type Shown<'a> = (usize, IRect, &'a Item);

/// Rectangles of the new frame that may differ from the old one.
pub fn compare(old: &[Item], new: &[Item]) -> Vec<IRect> {
    let same = |(a, b): &(&Item, &Item)| a == b;
    let head = old.iter().zip(new).take_while(same).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(same).count();
    let list = |v: &[Item]| -> Vec<IRect> { v[head..v.len() - tail].iter().map(|i| i.r).collect() };
    let (a, b) = (list(old), list(new));
    let o: Vec<Shown> = a.iter().enumerate().map(|(i, r)| (head + i, *r, &old[head + i])).collect();
    let n: Vec<Shown> = b.iter().enumerate().map(|(i, r)| (head + i, *r, &new[head + i])).collect();
    let mut out = vec![];
    differ(&o, &n, (0, 0), &mut out);
    spread(new, head, out)
}

/// The same after the pixels in `s` were moved by `d`, as far as they stay inside.
pub fn compare_moved(old: &[Item], new: &[Item], s: &IRect, d: (i32, i32)) -> Vec<IRect> {
    let mut out: Vec<(usize, IRect)> = s.minus(&s.shift(d.0, d.1)).iter().map(|r| (0, *r)).collect();
    fn within<'a>(v: &'a [Item], s: &IRect, d: (i32, i32)) -> Vec<Shown<'a>> {
        v.iter().enumerate().map(|(i, x)| (i, x.r.and(s).shift(d.0, d.1).and(s), x)).filter(|x| !x.1.is_empty()).collect()
    }
    differ(&within(old, s, d), &within(new, s, (0, 0)), d, &mut out);
    // Around it everything is as usual.
    fn beyond<'a>(v: &'a [Item], s: &IRect) -> Vec<Shown<'a>> {
        v.iter().enumerate().filter(|(_, x)| x.r.and(s) != x.r).map(|(i, x)| (i, x.r, x)).collect()
    }
    let mut far = vec![];
    differ(&beyond(old, s), &beyond(new, s), (0, 0), &mut far);
    out.extend(far.iter().flat_map(|(i, r)| r.minus(s).map(|r| (*i, r))));
    out.retain(|r| !r.1.is_empty());
    spread(new, 0, out)
}

/// Finds operations that are in both lists in the same order, where those of the old one have
/// moved by `d`; they leave their pixels alone. All others are damage, with a place in the new
/// order.
fn differ(o: &[Shown], n: &[Shown], d: (i32, i32), out: &mut Vec<(usize, IRect)>) {
    let place = |r: &IRect, d: (i32, i32)| mix(point((r.x0 + d.0, r.y0 + d.1)), point((r.x1 + d.0, r.y1 + d.1)));
    // One colour is the same at another size, so that is worth a second look.
    let mut at: HashMap<u64, Vec<usize>> = HashMap::default();
    for (i, (_, r, x)) in o.iter().enumerate().rev() {
        if x.flat {
            at.entry(mix(x.h, place(r, (0, 0)))).or_default().push(i);
            at.entry(x.h).or_default().push(i);
        } else {
            at.entry(mix(x.h, place(&x.full, d))).or_default().push(i);
        }
    }
    let mut next = 0;
    let mut find = |k: u64, next: usize, near: usize| {
        let v = at.get_mut(&k)?;
        while v.last().is_some_and(|k| *k < next) {
            v.pop();
        }
        v.pop_if(|k| *k - next < near)
    };
    for (i, r, x) in n {
        let k = match x.flat {
            true => find(mix(x.h, place(r, (0, 0))), next, usize::MAX).or_else(|| find(x.h, next, 4)),
            false => find(mix(x.h, place(&x.full, (0, 0))), next, usize::MAX),
        };
        match k.filter(|k| o[*k].2.flat == x.flat && !(x.exact && o[*k].1 != *r) && !(d != (0, 0) && x.reach > 0)) {
            Some(k) => {
                out.extend(o[next..k].iter().map(|x| (*i, x.1)));
                let was = &o[k].1;
                if was != r {
                    out.extend(was.minus(r).iter().chain(&r.minus(was)).filter(|r| !r.is_empty()).map(|r| (*i, *r)));
                }
                next = k + 1;
            }
            None => out.push((*i, *r)),
        }
    }
    let end = n.last().map_or(0, |n| n.0 + 1);
    out.extend(o[next..].iter().map(|x| (end, x.1)));
}

/// A backdrop filter spreads what changed below it.
fn spread(new: &[Item], head: usize, mut out: Vec<(usize, IRect)>) -> Vec<IRect> {
    if out.is_empty() {
        return vec![];
    }
    for (i, b) in new.iter().enumerate().skip(head).filter(|(_, b)| b.reach > 0) {
        let hit = out.iter().filter(|d| d.0 <= i).map(|d| d.1.and(&b.r)).filter(|r| !r.is_empty()).fold(IRect::default(), |a, r| a.or(&r.grow(b.reach).and(&b.r)));
        if !hit.is_empty() {
            out.push((i, hit));
        }
    }
    merge(out.into_iter().map(|d| d.1))
}

/// Boils many rectangles down to a few that cover them.
fn merge(v: impl Iterator<Item = IRect>) -> Vec<IRect> {
    let area = |r: &IRect| r.w() as i64 * r.h() as i64;
    let mut out: Vec<IRect> = vec![];
    for r in v.filter(|r| !r.is_empty()) {
        let cost = |o: &IRect| area(&o.or(&r)) - area(o);
        let full = out.len() >= 6;
        match out.iter_mut().min_by_key(|o| cost(o)) {
            Some(o) if full || cost(o) - area(&r) < 20_000 => *o = o.or(&r),
            _ => out.push(r),
        }
    }
    // Merged rectangles may have grown into each other.
    let mut i = 0;
    while i < out.len() {
        match (i + 1..out.len()).find(|&j| area(&out[i].or(&out[j])) <= area(&out[i]) + area(&out[j]) + 4000) {
            Some(j) => {
                out[i] = out[i].or(&out[j]);
                out.swap_remove(j);
                i = 0;
            }
            None => i += 1,
        }
    }
    out
}

/// The area that has to be painted so that `d` comes out right below backdrop filters.
pub fn needed(d: &IRect, items: &[Item], view: &IRect) -> IRect {
    let mut p = *d;
    for b in items.iter().rev().filter(|b| b.reach > 0) {
        let i = b.r.and(&p);
        if !i.is_empty() {
            // Sixteen more for the grid that blurs work on.
            p = p.or(&if b.whole { b.r } else { i.grow(b.reach + 16).and(&b.r) });
        }
    }
    // Blurs work on a coarse grid; keep it in the same place for every frame.
    if p == *d { p } else { p.snap().and(view) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn it(x: i32, h: u64) -> Item {
        let r = IRect { x0: x, y0: 0, x1: x + 10, y1: 10 };
        Item { full: r, r, h, flat: false, exact: false, reach: 0, whole: false }
    }
    #[test]
    fn only_changes_are_damage() {
        let a: Vec<Item> = (0..50).map(|i| it(i * 1000, i as u64)).collect();
        assert!(compare(&a, &a).is_empty());
        let mut b = a.clone();
        b[7].h = 999;
        assert_eq!(compare(&a, &b), vec![a[7].r]);
        // Moved: the old and the new place.
        b = a.clone();
        b[7] = it(700_000, 999);
        assert_eq!(compare(&a, &b).len(), 2);
        // Removed, and drawn in another order.
        b = a.clone();
        b.remove(20);
        assert_eq!(compare(&a, &b), vec![a[20].r]);
        b = a.clone();
        b.swap(3, 4);
        assert!(!compare(&a, &b).is_empty());
    }
    #[test]
    fn backdrops_spread_damage() {
        let r = IRect { x0: 0, y0: 0, x1: 500, y1: 10 };
        let blur = Item { full: r, r, h: 5, flat: false, exact: true, reach: 30, whole: false };
        let (a, b) = (vec![it(100, 1), blur, it(200, 2)], vec![it(100, 7), blur, it(200, 2)]);
        assert_eq!(compare(&a, &b), vec![IRect { x0: 70, y0: 0, x1: 140, y1: 10 }]);
        // What lies above the filter does not go through it.
        let c = vec![it(100, 1), blur, it(200, 9)];
        assert_eq!(compare(&a, &c), vec![it(200, 0).r]);
        let v = IRect { x0: 0, y0: 0, x1: 1000, y1: 1000 };
        assert_eq!(needed(&it(200, 0).r, &a, &v), IRect { x0: 144, y0: 0, x1: 256, y1: 16 });
    }
    #[test]
    fn scrolled_content_stays() {
        let view = IRect { x0: 0, y0: 0, x1: 100, y1: 200 };
        let at = |y: i32, h: u64| {
            let full = IRect { x0: 0, y0: y, x1: 100, y1: y + 20 };
            Item { full, r: full.and(&view).or_empty(), ..it(0, h) }
        };
        let page = |s: i32| -> Vec<Item> {
            let back = Item { full: view, r: view, flat: true, ..it(0, 1) };
            [back].into_iter().chain((0..30).map(|i| at(i * 20 - s, 10 + i as u64))).filter(|i| !i.r.is_empty()).collect()
        };
        // Only what comes into view is painted.
        assert_eq!(compare_moved(&page(0), &page(30), &view, (0, -30)), vec![IRect { y0: 170, ..view }]);
        assert_eq!(compare_moved(&page(50), &page(40), &view, (0, 10)), vec![IRect { y1: 10, ..view }]);
        // A bar that stays has to be painted, as well as where its picture was moved to.
        let bar = |mut v: Vec<Item>| {
            v.push(at(100, 7));
            v
        };
        let d = compare_moved(&bar(page(0)), &bar(page(30)), &view, (0, -30));
        assert!(d.iter().any(|r| r.y0 <= 70 && r.y1 >= 120), "{d:?}");
        // A larger area of one colour only adds the difference.
        let wide = |w: i32| vec![Item { flat: true, r: IRect { x0: 0, y0: 0, x1: w, y1: 200 }, ..it(0, 3) }];
        assert_eq!(compare(&wide(500), &wide(700)), vec![IRect { x0: 500, y0: 0, x1: 700, y1: 200 }]);
    }
}
