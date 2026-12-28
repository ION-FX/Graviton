//! What the window shows. Interface and page are put together right in the window's own memory.
//! Pixels are only kept a second time while something has to be drawn again from them: those of
//! the page as long as the interface lies above it, and those of the interface that do.
use super::Window;
use crate::gfx::{row, Bitmap, IRect, Rect};
use crate::page::{above, shift, Frame};
use std::sync::Arc;

const BACKDROP: u32 = 0xff0b_0e14;
/// Between the page and what stands next to it.
const LINE: u32 = 0xff5c_6370;

#[derive(Default)]
enum Page {
    #[default]
    None,
    /// Its pixels are those of the window.
    There,
    Own(Arc<Bitmap>),
}

#[derive(Default)]
pub struct Screen {
    /// The window as it was drawn last, and where the page is in there.
    size: (i32, i32),
    hole: IRect,
    /// What the interface leaves open: that place, and the one of an extension's page at the side.
    open: IRect,
    page: Page,
    /// Shows in the place of the page.
    veil: Option<Arc<Bitmap>>,
    /// The size of the interface; 0 before it has been painted.
    pub ui: (i32, i32),
    /// Parts of it above the page with their corner radius, and how much it darkens the page.
    over: Vec<(Rect, f32)>,
    dim: f32,
    scale: f32,
    /// What it shows there. The rest is not kept up to date.
    top: Bitmap,
    /// The page of an extension above everything else, with its place and the radius of its corners. One at the
    /// side has the interface above it.
    pop: Option<((IRect, f32, bool), Arc<Bitmap>)>,
}

fn whole(size: (i32, i32)) -> IRect {
    IRect { x0: 0, y0: 0, x1: size.0, y1: size.1 }
}

impl Screen {
    /// Gets ready for a window of this size with the page in `hole`, which is a part of `open`. Returns whether
    /// something is different, so that all of it has to be shown again.
    pub fn at(&mut self, win: &mut dyn Window, size: (i32, i32), hole: IRect, open: IRect) -> bool {
        if (self.size, self.hole, self.open) == (size, hole, open) {
            return false;
        }
        self.lift(win);
        (self.hole, self.open) = (hole, open);
        if self.size != size {
            let old = std::mem::replace(&mut self.size, size);
            let mut b = Bitmap::default();
            if old.0 > 0 {
                b = Bitmap { w: old.0, h: old.1, px: win.buffer(old.0, old.1).to_vec().into(), solid: false };
            }
            // Until the interface has caught up with the new size.
            copy(win.buffer(size.0, size.1), size.0, &whole(size), &b, (0, 0));
        }
        true
    }

    /// Takes the page out of the window, so that something else can be drawn there.
    fn lift(&mut self, win: &mut dyn Window) {
        if let Page::There = self.page {
            self.page = self.picture(win).map_or(Page::None, Page::Own);
        }
    }
    /// The page as it is now, for somebody who wants a picture of it.
    pub fn picture(&self, win: &mut dyn Window) -> Option<Arc<Bitmap>> {
        match &self.page {
            Page::None => None,
            Page::Own(b) => Some(b.clone()),
            Page::There => {
                let (r, buf) = (self.hole, win.buffer(self.size.0, self.size.1));
                let mut px = Vec::with_capacity((r.w() * r.h()) as usize);
                (r.y0..r.y1).for_each(|y| px.extend_from_slice(&buf[(y * self.size.0 + r.x0) as usize..][..r.w() as usize]));
                Some(Arc::new(Bitmap { w: r.w(), h: r.h(), px: px.into(), solid: false }))
            }
        }
    }
    pub fn drop_page(&mut self) {
        self.page = Page::None;
    }
    pub fn drop_veil(&mut self) {
        self.veil = None;
    }
    /// Keeps showing the page as it is now, whatever comes next.
    pub fn draw_veil(&mut self, win: &mut dyn Window) -> bool {
        self.lift(win);
        self.veil = if let Page::Own(b) = &self.page { Some(b.clone()) } else { None };
        self.veil.is_some()
    }

    fn plain(&self) -> bool {
        self.over.is_empty() && self.dim <= 0. && self.veil.is_none() && self.pop.is_none() && self.open == self.hole && whole(self.size).and(&self.hole) == self.hole
    }

    /// Takes over a frame of the page and returns what changed in the window.
    pub fn page(&mut self, win: &mut dyn Window, f: Frame) -> Vec<IRect> {
        let (hole, plain) = (self.hole, self.plain() && f.size == (self.hole.w(), self.hole.h()));
        if plain && !matches!(self.page, Page::Own(_)) && (f.full || matches!(self.page, Page::There)) {
            self.page = Page::There;
        }
        let v = match &mut self.page {
            Page::There if plain => f.draw(win.buffer(self.size.0, self.size.1), self.size.0, (hole.x0, hole.y0)),
            Page::Own(b) => f.apply(b).unwrap_or_default(),
            _ if f.full => {
                let mut b = Arc::default();
                let v = f.apply(&mut b).unwrap_or_default();
                self.page = Page::Own(b);
                v
            }
            _ => vec![],
        };
        v.iter().map(|r| r.shift(hole.x0, hole.y0).and(&hole)).collect()
    }

    /// Shows the page of an extension at this place inside what is open, or takes it away. `true`: it is at the side.
    /// Returns what changed.
    pub fn pop(&mut self, win: &mut dyn Window, at: Option<(IRect, f32, bool)>) -> Vec<IRect> {
        let old = self.pop.take();
        if at.is_none() && old.is_none() {
            return vec![];
        }
        self.lift(win);
        let was = old.as_ref().map(|o| o.0.0);
        self.pop = at.map(|a| (a, old.map_or_else(Arc::default, |o| o.1)));
        was.into_iter().chain(at.map(|a| a.0)).collect()
    }
    /// Takes over a frame of it.
    pub fn popped(&mut self, f: Frame) -> Vec<IRect> {
        let Some(((r, ..), b)) = &mut self.pop else { return vec![] };
        f.apply(b).unwrap_or_default().iter().map(|p| p.shift(r.x0, r.y0).and(r)).collect()
    }

    /// Takes over a frame of the interface, which knows where the page is by now.
    pub fn ui(&mut self, win: &mut dyn Window, mut f: Frame, scale: f32) -> Vec<IRect> {
        self.ui = f.size;
        self.scale = scale;
        let mut out = vec![];
        let (mut over, dim) = (std::mem::take(&mut f.over), f.dim);
        over.retain(|o| !above(&o.0, scale).and(&self.open).is_empty());
        if (&over, dim) != (&self.over, self.dim) {
            self.lift(win);
            out.extend(self.over.iter().chain(&over).filter(|o| !self.over.contains(o) || !over.contains(o)).map(|o| above(&o.0, scale)));
            if dim != self.dim {
                out.push(self.open);
            }
            (self.over, self.dim) = (over, dim);
        }
        if self.over.is_empty() {
            self.top = Bitmap::default();
        } else if (self.top.w, self.top.h) != f.size {
            self.top = Bitmap::new(f.size.0, f.size.1);
        }
        let all = whole(self.size);
        let around = all.minus(&self.open);
        let (w, buf) = (self.size.0, win.buffer(self.size.0, self.size.1));
        if let Some((r, d)) = f.moved {
            if !self.top.is_empty() {
                shift(&mut self.top.px, self.top.w, &r, d);
            }
            if all.and(&r) == r && r.and(&self.open).is_empty() {
                shift(buf, w, &r, d);
            } else if !self.top.is_empty() {
                // It lies above the page as a whole.
                around.iter().map(|a| a.and(&r)).filter(|a| !a.is_empty()).for_each(|a| copy(buf, w, &a, &self.top, (0, 0)));
            }
            out.push(r);
        }
        for p in &f.parts {
            let r = p.area();
            for a in around.iter().map(|a| a.and(&r)).filter(|a| !a.is_empty()) {
                copy(buf, w, &a, &p.bm, (p.x, p.y));
            }
            if !self.top.is_empty() {
                let r = r.and(&whole(f.size));
                copy(&mut self.top.px, self.top.w, &r, &p.bm, (p.x, p.y));
            }
            out.push(r);
        }
        if f.full {
            // Where the window has become larger in the meantime.
            let (x, y) = (f.size.0.min(all.x1), f.size.1.min(all.y1));
            for a in around {
                for y in a.y0..a.y1.min(y) {
                    let row = &mut buf[(y * w) as usize..][..w as usize];
                    if x > 0 && a.x1 > x {
                        let last = row[x as usize - 1];
                        row[a.x0.max(x) as usize..a.x1 as usize].fill(last);
                    }
                }
                let low = IRect { y0: a.y0.max(y), ..a };
                (low.y0..low.y1).for_each(|y| buf[(y * w + low.x0) as usize..(y * w + low.x1) as usize].fill(BACKDROP));
            }
            out.push(all);
        }
        out
    }

    /// Draws the page, and what lies above it, in these parts of the window.
    pub fn compose(&mut self, win: &mut dyn Window, dirty: &[IRect]) {
        if let Page::There = self.page {
            return;
        }
        let (hole, none, k) = (self.hole, Arc::default(), self.scale);
        let page = self.veil.as_ref().unwrap_or(if let Page::Own(b) = &self.page { b } else { &none });
        let (w, buf, ui) = (self.size.0, win.buffer(self.size.0, self.size.1), &self.top);
        for i in dirty.iter().map(|r| r.and(&self.open).and(&whole(self.size))).filter(|i| !i.is_empty()) {
            let row = |y: i32, x0: i32, x1: i32| (y * w + x0) as usize..(y * w + x1) as usize;
            let there = i.and(&hole);
            if !there.is_empty() {
                copy(buf, w, &there, page, (hole.x0, hole.y0));
            }
            for r in i.minus(&hole).iter().filter(|r| !r.is_empty()) {
                (r.y0..r.y1).for_each(|y| buf[row(y, r.x0, r.x1)].fill(LINE));
            }
            if self.dim > 0. {
                let k = (256. * (1. - self.dim)) as u32;
                for y in i.y0..i.y1 {
                    for p in &mut buf[row(y, i.x0, i.x1)] {
                        *p = 0xff00_0000 | ((*p & 0xff00ff) * k >> 8 & 0xff00ff) | ((*p & 0xff00) * k >> 8 & 0xff00);
                    }
                }
            }
            let over = self.over.iter().map(|(r, rad)| ((r.x * k, r.y * k, r.right() * k, r.bottom() * k), rad * k, above(r, k).and(&whole((ui.w, ui.h))), ui, (0, 0)));
            let pop = |low: bool| self.pop.iter().filter(move |p| p.0.2 == low).map(|((r, rad, _), b)| ((r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32), *rad, r.and(&IRect { x0: r.x0, y0: r.y0, x1: r.x0 + b.w, y1: r.y0 + b.h }), &**b, (r.x0, r.y0)));
            for ((rx, ry, rr, rb), rad, all, ui, at) in pop(true).chain(over).chain(pop(false)) {
                let rad = rad.min((rr - rx) / 2.).min((rb - ry) / 2.).max(0.);
                let o = i.and(&all);
                if o.is_empty() {
                    continue;
                }
                let from = |x: i32, y: i32| ((y - at.1) * ui.w + x - at.0) as usize;
                for y in o.y0..o.y1 {
                    // Between the corners and away from the edges all of it shows.
                    let cy = y as f32 + 0.5;
                    let mid = cy - ry >= rad + 1. && rb - cy >= rad + 1.;
                    let (a, b) = if mid { (row::ceil(rx + 0.5), row::floor(rr - 0.5)) } else { (row::ceil(rx + rad + 0.5), row::floor(rr - rad - 0.5)) };
                    let solid = if cy - ry >= 0.5 && rb - cy >= 0.5 && a < b { (a.clamp(o.x0, o.x1), b.clamp(o.x0, o.x1)) } else { (o.x0, o.x0) };
                    if solid.0 < solid.1 {
                        buf[row(y, solid.0, solid.1)].copy_from_slice(&ui.px[from(solid.0, y)..from(solid.1, y)]);
                    }
                    for x in (o.x0..solid.0).chain(solid.1..o.x1) {
                        // Distance to the rounded rectangle decides how much of the overlay shows.
                        let cx = x as f32 + 0.5;
                        let (dx, dy) = ((rx + rad - cx).max(cx - rr + rad), (ry + rad - cy).max(cy - rb + rad));
                        let d = if dx > 0. && dy > 0. { (dx * dx + dy * dy).sqrt() } else { dx.max(dy) } - rad;
                        let a = ((0.5 - d).clamp(0., 1.) * 256.) as u32;
                        let s = ui.px[from(x, y)];
                        let p = &mut buf[(y * w + x) as usize];
                        let mix = |m: u32| ((s & m) * a + (*p & m) * (256 - a)) >> 8 & m;
                        *p = if a == 256 { s } else { 0xff00_0000 | mix(0xff00ff) | mix(0xff00) };
                    }
                }
            }
        }
        // From here on the window has all there is to know about it.
        if self.plain() && matches!(&self.page, Page::Own(b) if (b.w, b.h) == (hole.w(), hole.h())) {
            self.page = Page::There;
        }
    }
}

/// Copies the part of `b`, which sits at `at` in the window, that lies inside `r`.
fn copy(buf: &mut [u32], w: i32, r: &IRect, b: &Bitmap, at: (i32, i32)) {
    for y in r.y0..r.y1 {
        let row = &mut buf[(y * w + r.x0) as usize..(y * w + r.x1) as usize];
        if y - at.1 >= b.h || b.w == 0 {
            row.fill(BACKDROP);
            continue;
        }
        let from = &b.px[((y - at.1) * b.w) as usize..][..b.w as usize];
        let have = (b.w - (r.x0 - at.0)).clamp(0, r.w()) as usize;
        if have > 0 {
            row[..have].copy_from_slice(&from[(r.x0 - at.0) as usize..][..have]);
        }
        // Where the page has not caught up with a new size yet.
        row[have..].fill(from[from.len() - 1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::style::Cursor;
    use crate::page::{device, Open, Part};

    struct Win(Bitmap);
    impl Window for Win {
        fn buffer(&mut self, w: i32, h: i32) -> &mut [u32] {
            if (self.0.w, self.0.h) != (w, h) {
                self.0 = Bitmap::new(w, h);
            }
            &mut self.0.px
        }
        fn present(&mut self, _: &[IRect]) {}
        fn title(&mut self, _: &str) {}
        fn cursor(&mut self, _: Cursor, _: Option<super::super::Edge>) {}
        fn minimize(&mut self) {}
        fn toggle_max(&mut self) {}
        fn fullscreen(&mut self, _: bool) {}
        fn raise(&mut self) {}
        fn grab(&mut self, _: super::super::Edge) {}
        fn copy(&mut self, _: &str) {}
        fn paste(&mut self) {}
    }

    /// Whatever comes in whatever order, the window shows the interface around the page and the
    /// overlays on top of it.
    #[test]
    fn pieces_make_a_whole() {
        let mut seed = 7u32;
        let mut rnd = |n: i32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as i32 % n
        };
        let (mut win, mut s) = (Win(Bitmap::default()), Screen::default());
        let mut size = (0, 0);
        let (mut ui, mut page) = (Bitmap::default(), Bitmap::default());
        let mut geo = (Some(Rect::new(5., 5., 20., 15.)), vec![], 0.);
        let mut pop: Option<(IRect, Bitmap)> = None;
        let (mut hole, mut open, mut side) = (IRect::default(), IRect::default(), 0);
        let (mut on, mut low) = (false, false);
        let mut ink = 1;
        let mut paint = |b: &mut Bitmap, r: &IRect| {
            ink += 1;
            let v = 0xff00_0000 | ink * 0x01_0305;
            (r.y0..r.y1).for_each(|y| b.px[(y * b.w + r.x0) as usize..(y * b.w + r.x1) as usize].fill(v));
        };
        let cut = |b: &Bitmap, r: &IRect| {
            let px = (r.y0..r.y1).flat_map(|y| &b.px[(y * b.w + r.x0) as usize..(y * b.w + r.x1) as usize]).copied().collect();
            Part { x: r.x0, y: r.y0, bm: Arc::new(Bitmap { w: r.w(), h: r.h(), px, solid: false }) }
        };
        let frame = |size, full, parts| Frame { size, full, moved: None, parts, hole: None, over: vec![], dim: 0., film: None };
        for step in 0..3000 {
            let mut dirty = vec![];
            let (old, beside) = (geo.clone(), side);
            let mut full = step == 0;
            match rnd(12) {
                0 => {
                    size = (40 + rnd(30), 30 + rnd(30));
                    full = true;
                }
                1 | 2 => geo.0 = Some(Rect::new(rnd(12) as f32, rnd(12) as f32, 10. + rnd(45) as f32, 8. + rnd(30) as f32)),
                3 | 4 => geo.1 = (0..rnd(3)).map(|_| (Rect::new(rnd(30) as f32 + 0.25, rnd(20) as f32, 6. + rnd(20) as f32, 6. + rnd(9) as f32), rnd(4) as f32)).collect(),
                5 => geo.2 = rnd(2) as f32 * 0.5,
                6 => {
                    on = false;
                    s.drop_page();
                    dirty.push(hole);
                }
                7 => side = rnd(2) * (2 + rnd(6)),
                _ => {}
            }
            if full {
                size = (size.0.max(40), size.1.max(30));
                ui = Bitmap::new(size.0, size.1);
            }
            let all = whole(size);
            let some = |r: &mut dyn FnMut(i32) -> i32, a: &IRect| {
                let (x, y) = (r(a.w()), r(a.h()));
                IRect { x0: x, y0: y, x1: x + 1 + r(a.w() - x), y1: y + 1 + r(a.h() - y) }
            };
            if full || old != geo || beside != side || rnd(2) == 0 {
                let r = if full { all } else { some(&mut rnd, &all) };
                paint(&mut ui, &r);
                let parts = Open::new(&old, &geo, size, 1., false).limit(vec![r]).iter().map(|r| cut(&ui, r)).collect();
                open = device(&geo.0.unwrap(), 1.);
                hole = IRect { x1: open.x1 - side, ..open };
                if s.at(&mut win, size, hole, open) {
                    dirty.push(all);
                }
                dirty.extend(s.ui(&mut win, Frame { over: geo.1.clone(), dim: geo.2, ..frame(size, full, parts) }, 1.));
            }
            if rnd(2) == 0 {
                let new = !on || (page.w, page.h) != (hole.w(), hole.h());
                if new {
                    page = Bitmap::new(hole.w(), hole.h());
                }
                let a = whole((page.w, page.h));
                let r = if new { a } else { some(&mut rnd, &a) };
                paint(&mut page, &r);
                on = true;
                dirty.extend(s.page(&mut win, frame((page.w, page.h), new, vec![cut(&page, &r)])));
            }
            match rnd(6) {
                0 => {
                    pop = None;
                    dirty.extend(s.pop(&mut win, None));
                }
                1 | 2 => {
                    // Next to the page if there is room, or above it.
                    let r = if side > 0 { IRect { x0: hole.x1 + 1, ..open } } else { some(&mut rnd, &whole((hole.w(), hole.h()))).shift(hole.x0, hole.y0) };
                    let mut b = Bitmap::new(r.w(), r.h());
                    paint(&mut b, &whole((r.w(), r.h())));
                    dirty.extend(s.pop(&mut win, Some((r, 0., side > 0))));
                    low = side > 0;
                    dirty.extend(s.popped(frame((b.w, b.h), true, vec![cut(&b, &whole((b.w, b.h)))])));
                    pop = Some((r, b));
                }
                _ => {}
            }
            s.compose(&mut win, &dirty);
            // The same the simple way.
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let mut want = ui.px[(y * size.0 + x) as usize];
                    if x >= open.x0 && y >= open.y0 && x < open.x1 && y < open.y1 {
                        let (i, j) = ((x - hole.x0), (y - hole.y0));
                        let under = if x >= hole.x1 { LINE } else if on && j < page.h { page.px[(j * page.w + i.min(page.w - 1)) as usize] } else { BACKDROP };
                        let under = if geo.2 > 0. { 0xff00_0000 | under >> 1 & 0x7f7f7f } else { under };
                        let ours = pop.as_ref().filter(|(r, _)| x >= r.x0 && y >= r.y0 && x < r.x1 && y < r.y1).map(|(r, b)| b.px[((y - r.y0) * b.w + x - r.x0) as usize]);
                        let under = ours.filter(|_| low).unwrap_or(under);
                        let d = |(r, rad): &(Rect, f32)| {
                            let rad = rad.min(r.w / 2.).min(r.h / 2.);
                            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                            let (dx, dy) = ((r.x + rad - cx).max(cx - r.right() + rad), (r.y + rad - cy).max(cy - r.bottom() + rad));
                            (if dx > 0. && dy > 0. { (dx * dx + dy * dy).sqrt() } else { dx.max(dy) }) - rad
                        };
                        let cover: Vec<u32> = geo.1.iter().map(|o| ((0.5 - d(o)).clamp(0., 1.) * 256.) as u32).collect();
                        want = cover.iter().fold(under, |p, a| {
                            let mix = |m: u32| ((want & m) * a + (p & m) * (256 - a)) >> 8 & m;
                            if *a == 256 { want } else { 0xff00_0000 | mix(0xff00ff) | mix(0xff00) }
                        });
                        want = ours.filter(|_| !low).unwrap_or(want);
                    }
                    assert_eq!(win.0.px[(y * size.0 + x) as usize], want, "step {step} at {x},{y} hole {hole:?} geo {geo:?} size {size:?}");
                }
            }
        }
    }
}
