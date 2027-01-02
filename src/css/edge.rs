//! `border-image`: a picture cut into nine, for the corners, the sides and the middle of a box.
use super::parse::{tokenize, Tok};
use super::style::{cx_for, BorderStyle, Style};
use super::values::{color, image, length, Image, Len, Rgba};
use crate::gfx::Rect;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fill {
    Stretch,
    Repeat,
    Round,
    Space,
}
#[derive(Clone, PartialEq, Debug)]
enum Wide {
    /// As many times the border, and for cuts as many pixels of the picture.
    Times(f32),
    Len(Len),
    Auto,
}

pub struct EdgeImage {
    pub image: Image,
    cut: [Wide; 4],
    wide: [Wide; 4],
    out: [Wide; 4],
    how: (Fill, Fill),
    middle: bool,
}

/// The line between two columns: how it looks, its width and its colour.
pub fn between_columns(s: &Style) -> Option<(BorderStyle, f32, Rgba)> {
    let cx = cx_for(s, 16., 0., 0., false);
    let first = |p: &str| tokenize(s.kept(p)?).into_iter().find(|t| *t != Tok::Ws);
    let st = first("column-rule-style").and_then(|t| BorderStyle::parse(&t)).filter(|st| !matches!(st, BorderStyle::None | BorderStyle::Hidden))?;
    let w = match first("column-rule-width") {
        Some(Tok::Ident(i)) => match &*i.to_ascii_lowercase() { "thin" => 1., "thick" => 5., _ => 3. },
        Some(t) => length(&t, &cx)?.px(0.),
        None => 3.,
    };
    Some((st, w, first("column-rule-color").and_then(|t| color(&t, &cx)).unwrap_or(s.color)))
}

impl EdgeImage {
    /// That of a style, unless it has none.
    pub fn of(s: &Style) -> Option<EdgeImage> {
        let src = s.kept("border-image-source")?;
        let cx = cx_for(s, 16., 0., 0., false);
        let image = tokenize(src).iter().find(|t| **t != Tok::Ws).and_then(|t| image(t, &cx))?;
        let words = |p: &str, or: &str| tokenize(s.kept(p).map_or(or, |v| &**v)).into_iter().filter(|t| *t != Tok::Ws).collect::<Vec<_>>();
        let sides = |v: &[Tok]| {
            let v: Vec<Wide> = v.iter().filter_map(|t| match t {
                Tok::Num(n) => Some(Wide::Times(n.max(0.) as f32)),
                Tok::Ident(i) if i.eq_ignore_ascii_case("auto") => Some(Wide::Auto),
                t => length(t, &cx).map(Wide::Len),
            }).collect();
            let at = |i: usize| v.get(i).cloned();
            let top = at(0).unwrap_or(Wide::Times(1.));
            let right = at(1).unwrap_or(top.clone());
            [top.clone(), right.clone(), at(2).unwrap_or(top), at(3).unwrap_or(right)]
        };
        let cut = words("border-image-slice", "100%");
        let how: Vec<Fill> = words("border-image-repeat", "stretch").iter().filter_map(|t| match t {
            Tok::Ident(i) if i.eq_ignore_ascii_case("repeat") => Some(Fill::Repeat),
            Tok::Ident(i) if i.eq_ignore_ascii_case("round") => Some(Fill::Round),
            Tok::Ident(i) if i.eq_ignore_ascii_case("space") => Some(Fill::Space),
            Tok::Ident(_) => Some(Fill::Stretch),
            _ => None,
        }).collect();
        let across = how.first().copied().unwrap_or(Fill::Stretch);
        Some(EdgeImage {
            image,
            middle: cut.iter().any(|t| matches!(t, Tok::Ident(_))),
            cut: sides(&cut.into_iter().filter(|t| !matches!(t, Tok::Ident(_))).collect::<Vec<_>>()),
            wide: sides(&words("border-image-width", "1")),
            out: sides(&words("border-image-outset", "0")),
            how: (across, how.get(1).copied().unwrap_or(across)),
        })
    }

    /// Where the picture goes around the box `r` with the borders `bw`.
    pub fn area(&self, r: &Rect, bw: [f32; 4]) -> Rect {
        let out: [f32; 4] = std::array::from_fn(|i| match &self.out[i] {
            Wide::Times(n) => -n * bw[i],
            Wide::Len(l) => -l.px(0.),
            Wide::Auto => 0.,
        });
        r.inset(out)
    }

    /// Which parts of a picture go where, if it is `size` large. `own`: it has a size of its own.
    pub fn pieces(&self, area: &Rect, bw: [f32; 4], size: (f32, f32), own: bool) -> Vec<(Rect, Rect)> {
        let (w, h) = size;
        if w <= 0. || h <= 0. || area.is_empty() {
            return vec![];
        }
        let long = |i: usize, a: (f32, f32)| if i % 2 == 0 { a.1 } else { a.0 };
        let cut: [f32; 4] = std::array::from_fn(|i| match &self.cut[i] {
            Wide::Times(n) => n.min(long(i, size)),
            Wide::Len(l) => l.px(long(i, size)).clamp(0., long(i, size)),
            Wide::Auto => 0.,
        });
        let all = (area.w, area.h);
        let mut wide: [f32; 4] = std::array::from_fn(|i| match &self.wide[i] {
            Wide::Times(n) => n * bw[i],
            Wide::Len(l) => l.px(long(i, all)).max(0.),
            Wide::Auto => if own { cut[i] } else { bw[i] },
        });
        // Sides that do not fit next to each other all shrink alike.
        let k = (area.w / (wide[1] + wide[3])).min(area.h / (wide[0] + wide[2]));
        if k < 1. {
            wide = wide.map(|v| v * k);
        }
        let [t, r, b, l] = cut;
        let [wt, wr, wb, wl] = wide;
        let (mw, mh) = (w - l - r, h - t - b);
        let (x0, x1, y0, y1) = (area.x + wl, area.right() - wr, area.y + wt, area.bottom() - wb);
        let mut v = vec![];
        let mut put = |from: Rect, to: Rect| {
            if from.w > 0. && from.h > 0. && to.w > 0. && to.h > 0. {
                v.push((from, to));
            }
        };
        put(Rect::new(0., 0., l, t), Rect::new(area.x, area.y, wl, wt));
        put(Rect::new(w - r, 0., r, t), Rect::new(x1, area.y, wr, wt));
        put(Rect::new(w - r, h - b, r, b), Rect::new(x1, y1, wr, wb));
        put(Rect::new(0., h - b, l, b), Rect::new(area.x, y1, wl, wb));
        let grown = |to: f32, from: f32| if from > 0. && to > 0. { Some(to / from) } else { None };
        let (up, down, left, right) = (grown(wt, t), grown(wb, b), grown(wl, l), grown(wr, r));
        for (from, to, k) in [(Rect::new(l, 0., mw, t), Rect::new(x0, area.y, x1 - x0, wt), up), (Rect::new(l, h - b, mw, b), Rect::new(x0, y1, x1 - x0, wb), down)] {
            for (a, n, p, q) in run(to.w, from.w * k.unwrap_or(1.), self.how.0) {
                put(Rect::new(from.x + p * from.w, from.y, q * from.w, from.h), Rect::new(to.x + a, to.y, n, to.h));
            }
        }
        for (from, to, k) in [(Rect::new(0., t, l, mh), Rect::new(area.x, y0, wl, y1 - y0), left), (Rect::new(w - r, t, r, mh), Rect::new(x1, y0, wr, y1 - y0), right)] {
            for (a, n, p, q) in run(to.h, from.h * k.unwrap_or(1.), self.how.1) {
                put(Rect::new(from.x, from.y + p * from.h, from.w, q * from.h), Rect::new(to.x, to.y + a, to.w, n));
            }
        }
        if self.middle {
            let mut down_by = run(y1 - y0, mh * left.or(right).unwrap_or(1.), self.how.1);
            let mut on_by = run(x1 - x0, mw * up.or(down).unwrap_or(1.), self.how.0);
            if on_by.len() * down_by.len() > 10_000 {
                (on_by, down_by) = (run(x1 - x0, mw, Fill::Stretch), run(y1 - y0, mh, Fill::Stretch));
            }
            for (x, n, p, q) in on_by {
                for (y, m, c, d) in &down_by {
                    put(Rect::new(l + p * mw, t + c * mh, q * mw, d * mh), Rect::new(x0 + x, y0 + y, n, *m));
                }
            }
        }
        v
    }
}

/// How often a part of the length `one` goes into `all`: where each begins, how long it is, and which share of it that is.
fn run(all: f32, one: f32, how: Fill) -> Vec<(f32, f32, f32, f32)> {
    let whole = vec![(0., all, 0., 1.)];
    if all <= 0. || one <= 0. {
        return vec![];
    }
    // Nobody sees more of them than this.
    if how == Fill::Stretch || all / one > 1000. {
        return whole;
    }
    match how {
        Fill::Round => {
            let n = (all / one).round().max(1.);
            (0..n as usize).map(|i| (i as f32 * all / n, all / n, 0., 1.)).collect()
        }
        Fill::Space => {
            let n = (all / one + 1e-3).floor();
            let gap = (all - n * one) / (n + 1.);
            (0..n as usize).map(|i| (gap + i as f32 * (one + gap), one, 0., 1.)).collect()
        }
        _ => {
            // One is in the middle, and those at the ends are cut off.
            let mut at = (all - one) / 2.;
            at -= (at / one).ceil().max(0.) * one;
            let mut v = vec![];
            while at < all - 1e-3 {
                let (a, b) = (at.max(0.), (at + one).min(all));
                if b - a > 1e-3 {
                    v.push((a, b - a, (a - at) / one, (b - a) / one));
                }
                at += one;
            }
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parts_of_sides() {
        assert_eq!(run(50., 20., Fill::Stretch), [(0., 50., 0., 1.)]);
        assert_eq!(run(50., 20., Fill::Round), [(0., 50. / 3., 0., 1.), (50. / 3., 50. / 3., 0., 1.), (100. / 3., 50. / 3., 0., 1.)]);
        assert_eq!(run(50., 20., Fill::Space).iter().map(|r| ((r.0 * 3.).round(), r.1, r.2, r.3)).collect::<Vec<_>>(), [(10., 20., 0., 1.), (80., 20., 0., 1.)]);
        assert_eq!(run(50., 20., Fill::Repeat), [(0., 15., 0.25, 0.75), (15., 20., 0., 1.), (35., 15., 0., 0.75)]);
        assert_eq!(run(10., 20., Fill::Repeat), [(0., 10., 0.25, 0.5)]);
        assert!(run(10., 20., Fill::Space).is_empty() && run(10., 0., Fill::Round).is_empty() && run(0., 5., Fill::Repeat).is_empty());
        assert_eq!(run(1e6, 0.01, Fill::Repeat).len(), 1);
    }
    #[test]
    fn nine_pieces() {
        let e = |cut: f32, wide: Wide, middle: bool| EdgeImage {
            image: Image::Url("a".into()), cut: [(); 4].map(|_| Wide::Times(cut)), wide: [(); 4].map(|_| wide.clone()), out: [(); 4].map(|_| Wide::Times(0.)), how: (Fill::Stretch, Fill::Stretch), middle,
        };
        let area = Rect::new(0., 0., 100., 60.);
        let v = e(30., Wide::Times(1.), true).pieces(&area, [20.; 4], (90., 90.), true);
        assert_eq!(v.len(), 9);
        assert!(v.contains(&(Rect::new(30., 0., 30., 30.), Rect::new(20., 0., 60., 20.))) && v.contains(&(Rect::new(30., 30., 30., 30.), Rect::new(20., 20., 60., 20.))));
        // Cuts that meet leave nothing for the sides.
        assert_eq!(e(90., Wide::Times(1.), true).pieces(&area, [20.; 4], (90., 90.), true).len(), 4);
        // Sides wider than the box shrink, and without a border there is nothing.
        assert_eq!(e(30., Wide::Len(Len::Px(60.)), false).pieces(&area, [0.; 4], (90., 90.), true)[0].1, Rect::new(0., 0., 30., 30.));
        assert!(e(30., Wide::Times(1.), true).pieces(&area, [0.; 4], (90., 90.), true).len() == 1);
        assert!(e(30., Wide::Times(1.), true).pieces(&area, [20.; 4], (0., 90.), true).is_empty());
        // So many that nobody can tell them apart are one.
        let all = |w: f32| EdgeImage { how: (Fill::Repeat, Fill::Repeat), ..e(1., Wide::Times(1.), true) }.pieces(&Rect::new(0., 0., w, w), [1.; 4], (3., 3.), true).len();
        assert_eq!((all(91.), all(901.)), (4 + 4 * 89 + 89 * 89, 4 + 4 * 899 + 1));
    }
}
