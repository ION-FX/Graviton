//! Drop-down lists, drawn by the engine on top of the page's content: the options of a `<select>`, and
//! logins below a field. Scripts neither see them nor can click them.
use super::doc::Doc;
use super::forms;
use crate::css::select::is_disabled;
use crate::css::style::Style;
use crate::css::values::Rgba;
use crate::dom::*;
use crate::gfx::font::Fonts;
use crate::gfx::shape::places;
use crate::gfx::*;
use std::rc::Rc;
use std::time::Instant;

pub struct Item {
    pub node: NodeId,
    pub text: String,
    pub disabled: bool,
    head: bool,
    indent: bool,
    /// Chosen, in a list where several can be.
    pub on: bool,
}
pub struct Popup {
    pub node: NodeId,
    pub items: Vec<Item>,
    pub hover: Option<usize>,
    /// Keys of the logins it offers; none for a `<select>`.
    pub keys: Vec<String>,
    pub since: Instant,
    rect: Rect,
    row: f32,
    top: f32,
    style: Rc<Style>,
    bg: Rgba,
}

/// The next text that begins with `typed`. One letter again and again goes through all that begin with it.
pub fn ahead<S: AsRef<str>>(l: &[S], at: Option<usize>, typed: &str) -> Option<usize> {
    let first = typed.chars().next()?;
    let one = typed.chars().all(|c| c == first);
    let (want, from) = if one { (&typed[..first.len_utf8()], at.map_or(0, |i| i + 1)) } else { (typed, at.unwrap_or(0)) };
    (0..l.len()).map(|k| (from + k) % l.len()).find(|&i| l[i].as_ref().trim_start().to_lowercase().starts_with(want))
}

impl Popup {
    pub fn open(d: &Doc, n: NodeId) -> Option<Popup> {
        let mut items = vec![];
        let many = d.d.attr(n, "multiple").is_some();
        let mut o = d.d.next_in(n, n);
        while o != 0 {
            let group = d.d.is_html(d.d.n(o).parent, "optgroup");
            if d.d.is_html(o, "optgroup") {
                items.push(Item { node: 0, text: d.d.attr(o, "label").unwrap_or("").into(), disabled: true, head: true, indent: false, on: false });
            } else if d.d.is_html(o, "option") && d.d.attr(o, "hidden").is_none() {
                let text = d.d.attr(o, "label").map(str::to_string).unwrap_or_else(|| d.d.text_content(o));
                items.push(Item { node: o, text: text.split_whitespace().collect::<Vec<_>>().join(" "), disabled: is_disabled(&d.d, o), head: false, indent: group, on: many && forms::option_on(&d.d, o) });
            }
            o = d.d.next_in(o, n);
        }
        let cur = forms::selected_option(&d.d, n);
        let hover = items.iter().position(|i| i.node == cur && cur != 0);
        Popup::below(d, n, items, hover, 120.)
    }
    /// Logins to choose from, below their field. Lines without a key are only for reading.
    pub fn logins(d: &Doc, n: NodeId, head: String, rows: Vec<(String, String)>) -> Option<Popup> {
        let mut items = vec![Item { node: 0, text: head, disabled: true, head: true, indent: false, on: false }];
        let mut keys = vec![String::new()];
        for (text, key) in rows {
            items.push(Item { node: 0, text, disabled: key.is_empty(), head: false, indent: false, on: false });
            keys.push(key);
        }
        let mut p = Popup::below(d, n, items, None, 260.)?;
        p.keys = keys;
        Some(p)
    }
    fn below(d: &Doc, n: NodeId, items: Vec<Item>, hover: Option<usize>, wide: f32) -> Option<Popup> {
        let b = d.l.box_of(n);
        if b == 0 || items.is_empty() {
            return None;
        }
        let style = d.l.b[b as usize].style.clone();
        let r = d.l.bounding(&d.d, n);
        let row = (style.font_size * 1.9).max(22.).round();
        let want = items.len() as f32 * row + 8.;
        let (below, above) = (d.vh - r.bottom() - 6., r.y - 6.);
        let up = want > below && above > below;
        let h = want.min(if up { above } else { below }).max(row + 8.).min(420.);
        let w = r.w.max(wide).min(d.vw);
        let x = r.x.min(d.vw - w).max(0.);
        let rect = Rect::new(x, if up { r.y - h - 2. } else { r.bottom() + 2. }, w, h);
        // Follow the control's colours so dark pages get a dark list.
        let mut bg = style.bg_color;
        if bg.a < 0.99 {
            let light = style.color.r + style.color.g + style.color.b > 1.8;
            bg = if light { Rgba::u8(32, 33, 40, 1.) } else { Rgba::u8(255, 255, 255, 1.) };
        }
        let mut p = Popup { node: n, items, hover, keys: vec![], since: Instant::now(), rect, row, top: 0., style, bg };
        p.reveal();
        Some(p)
    }
    pub fn hit(&self, x: f32, y: f32) -> (bool, Option<usize>) {
        if !self.rect.contains(x, y) {
            return (false, None);
        }
        let i = ((y - self.rect.y - 4. + self.top) / self.row).floor();
        (true, (i >= 0. && (i as usize) < self.items.len() && !self.items[i as usize].disabled).then_some(i as usize))
    }
    pub fn scroll(&mut self, dy: f32) {
        let max = (self.items.len() as f32 * self.row + 8. - self.rect.h).max(0.);
        self.top = (self.top + dy).clamp(0., max);
    }
    fn reveal(&mut self) {
        if let Some(i) = self.hover {
            let y = i as f32 * self.row;
            let view = self.rect.h - 8.;
            self.top = self.top.clamp((y + self.row - view).max(0.), y.max(0.));
            self.scroll(0.);
        }
    }
    pub fn step(&mut self, by: i32) {
        let mut i = self.hover.map_or(if by > 0 { -1 } else { self.items.len() as i32 }, |i| i as i32);
        loop {
            i += by;
            if i < 0 || i >= self.items.len() as i32 {
                return;
            }
            if !self.items[i as usize].disabled {
                self.hover = Some(i as usize);
                return self.reveal();
            }
        }
    }
    /// Goes to the item that the typed letters lead to.
    pub fn find(&mut self, typed: &str) {
        let l: Vec<&str> = self.items.iter().map(|i| if i.disabled { "" } else { &*i.text }).collect();
        if let Some(i) = ahead(&l, self.hover, typed) {
            self.hover = Some(i);
            self.reveal();
        }
    }

    pub fn paint(&self, c: &mut Canvas, fonts: &mut Fonts, scale: f32) {
        c.m = Mat::scale(scale, scale);
        let r = [(6., 6.); 4];
        c.shadow(&self.rect.shift(0., 3.), r, 14., Rgba::u8(0, 0, 0, 0.35), None);
        c.fill_rrect(&self.rect.inflate(1.), [(7., 7.); 4], &Paint::color(Rgba::u8(128, 128, 128, 0.45)));
        let (bg, ink) = if c.dark { (tone::ground(self.bg), tone::ink(self.style.color)) } else { (self.bg, self.style.color) };
        c.fill_rrect(&self.rect, r, &Paint::color(bg));
        c.save();
        c.clip_rect(&self.rect.inset([4., 4., 4., 4.]));
        let set = fonts.set(&self.style.font_family, self.style.font_weight, false, &Default::default(), false);
        let bold = fonts.set(&self.style.font_family, 700, false, &Default::default(), false);
        let size = self.style.font_size;
        let m = fonts.metrics(&set, size);
        for (i, it) in self.items.iter().enumerate() {
            let y = self.rect.y + 4. + i as f32 * self.row - self.top;
            if y + self.row < self.rect.y || y > self.rect.bottom() {
                continue;
            }
            if it.on {
                c.fill_rrect(&Rect::new(self.rect.x + 4., y, self.rect.w - 8., self.row), [(4., 4.); 4], &Paint::color(Rgba::u8(90, 120, 230, 0.35)));
            }
            if self.hover == Some(i) {
                c.fill_rrect(&Rect::new(self.rect.x + 4., y, self.rect.w - 8., self.row), [(4., 4.); 4], &Paint::color(Rgba::u8(90, 120, 230, 0.35)));
            }
            let paint = Paint::color(if it.disabled && !it.head { ink.mul_alpha(0.45) } else { ink });
            let rtl = self.style.rtl;
            let g = fonts.line(if it.head { &bold } else { &set }, size, &it.text, rtl);
            let (w, side) = (g.iter().map(|g| g.adv).sum::<f32>(), if it.indent { 24. } else { 12. });
            let x = if rtl { self.rect.right() - side - w } else { self.rect.x + side };
            let base = y + (self.row + m.asc - m.desc) / 2.;
            let mut p = Path::new();
            places(&g, |_| 0., |q, dx, dy| {
                if let Some(f) = fonts.insts.get(q.face as usize) {
                    p.extend(&f.outline(q.id, size).transform(&Mat::translate(x + dx, base + dy)));
                }
            });
            c.fill_path(&p, false, &paint);
        }
        c.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::ahead;
    #[test]
    fn typed_letters() {
        let l = ["Senegal", "Spain", "Sweden", "", "Egypt"];
        assert_eq!((ahead(&l, Some(0), "s"), ahead(&l, Some(1), "ss"), ahead(&l, Some(2), "sss")), (Some(1), Some(2), Some(0)));
        assert_eq!((ahead(&l, Some(1), "sw"), ahead(&l, Some(2), "swe"), ahead(&l, None, "x")), (Some(2), Some(2), None));
    }
}
