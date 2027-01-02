//! Box generation and layout.
//!
//! Boxes stay between passes: `patch` makes those again whose elements changed, and
//! the results kept in each box tell which of the others have to be laid out again.
//! Coordinates are relative to each box's coordinate parent (`cp`): its containing
//! block for out-of-flow boxes, its layout parent otherwise.
use crate::css::cascade::Stylist;
use crate::css::select::Pseudo;
use crate::css::style::*;
use crate::css::values::*;
use crate::dom::*;
use crate::gfx::font::{Fonts, Glyph};
use crate::gfx::Rect;
use crate::page::images::Held;
use crate::util::{HashMap, HashSet};
use std::cell::Cell;
use std::rc::Rc;

mod anchor;
mod bidi;
mod block;
mod columns;
mod flex;
mod grid;
mod inline;
mod patch;
mod pos;
mod query;
mod table;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub use patch::layout;
pub use block::legend;
pub use columns::Cut;
pub use grid::Grid;
pub use pos::{ops_matrix, own_matrix};
pub use table::captions;

pub type BoxId = u32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rep {
    Img,
    Svg,
    Canvas,
    Video,
    Frame,
    /// Checkbox, radio, range, color, progress, meter: drawn natively.
    Control,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Block,
    Inline,
    Text(Rc<str>),
    Br,
    Rep(Rep),
    Flex,
    Grid,
    Table,
    RowGroup,
    Row,
    Cell { cols: u32, rows: u32 },
    Caption,
    Col { span: u32 },
}

/// A set of adjoining margins.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Mg {
    pos: f32,
    neg: f32,
}
impl Mg {
    fn of(v: f32) -> Mg {
        Mg { pos: v.max(0.), neg: v.min(0.) }
    }
    fn add(&mut self, o: Mg) {
        self.pos = self.pos.max(o.pos);
        self.neg = self.neg.min(o.neg);
    }
    fn sum(&self) -> f32 {
        self.pos + self.neg
    }
}

/// What the layout of a box depends on besides its contents.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    /// Border-box width and definite height.
    w: f32,
    h: Option<f32>,
    /// Percentage base for the box's own height.
    cb_h: Option<f32>,
    /// Stands for the used padding and border.
    edge: f32,
    /// Whether it was an independent formatting context.
    indep: bool,
    /// How wide what goes across the columns around it is.
    over: Option<f32>,
    /// What is cut of its first line and of its last one.
    cut: (Option<u8>, Option<u8>),
}
/// What the layout of a box tells its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Size {
    h: f32,
    base: Option<f32>,
    last_base: Option<f32>,
    trail: Mg,
}
impl Size {
    fn same(&self, h: f32, base: Option<f32>, last_base: Option<f32>) -> bool {
        (self.h, self.base, self.last_base) == (h, base, last_base)
    }
}
/// How many sizes a box remembers.
const MAX_SIZES: usize = 8;

pub struct LBox {
    pub node: NodeId,
    pub pseudo: Option<Pseudo>,
    pub style: Rc<Style>,
    pub kind: Kind,
    pub parent: BoxId,
    pub cp: BoxId,
    pub kids: Vec<BoxId>,
    /// Border box.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Position from the flow, before `top` and the like; the static position of boxes outside it.
    fx: f32,
    fy: f32,
    /// Used border, padding and margin: top, right, bottom, left.
    pub bw: [f32; 4],
    pub pad: [f32; 4],
    pub m: [f32; 4],
    pub inl: Option<Box<Inl>>,
    /// Scrollable overflow size measured from the padding edge.
    pub sw: f32,
    pub sh: f32,
    /// First and last baseline from the border-box top.
    pub base: Option<f32>,
    pub last_base: Option<f32>,
    /// Ink bounds of the subtree, relative to the border box.
    pub ink: Rect,
    /// What the subtree adds to the scrollable area of the box around it.
    over: Rect,
    pub marker: Option<Rc<str>>,
    /// Shrink-to-fit even as a block (form controls, tables).
    shrink: bool,
    /// Content is centred vertically (buttons and inputs).
    vcenter: bool,
    /// `<fieldset>`, whose `<legend>` sits on the border, and that one.
    fieldset: bool,
    is_legend: bool,
    /// An inline element with blocks inside, see `adopt`.
    split: bool,
    trail: Mg,
    /// Min- and max-content widths without padding and border, and the height inside that
    /// they are for (see `Lx::ph`), or -1.
    intr: Option<(f32, f32, f32)>,
    /// Arguments and result of the pass that placed the current contents.
    cache: Option<(Key, Size)>,
    /// Results for callers that only need the size, the pass that last asked for them, and the one that made them.
    sizes: Vec<(Key, Size, u32, u32)>,
    /// The last pass in which the parent asked for a size.
    asked: u32,
    /// How far a table moved the contents of this cell down after laying it out.
    shift: f32,
    /// The last pass that put the box somewhere in the tree; 0 marks a free slot.
    seen: u32,
    /// The height does not depend on the contents, so parts of it mean something inside.
    sure: bool,
    /// Something inside depends on whether the height is definite.
    pct: bool,
    /// Its content widths were asked for with a given height.
    tall: bool,
    /// Positioned boxes, stacking contexts or size containers are inside, or it is one.
    special: bool,
    /// Out of the flow: `position` is `absolute` or `fixed`.
    abs: bool,
    /// `cache` is the same below floats: nothing inside asked for them above the top of the box.
    calm: bool,
    /// Listed in `Lx::grown`.
    grown: bool,
    /// Made in the pass `seen`.
    fresh: bool,
}
impl LBox {
    /// The first or the last baseline, for boxes that are aligned by it. That is the lower edge if there is none, and
    /// never outside of a box that scrolls.
    fn base_of(&self, last: bool) -> f32 {
        let v = if last { self.last_base } else { self.base }.unwrap_or(self.h);
        if self.style.scrolls() { v.clamp(0., self.h.max(0.)) } else { v }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Text { b: BoxId, s: u32, e: u32 },
    Open(BoxId),
    Close(BoxId),
    Atom(BoxId),
    Float(BoxId),
    Abs(BoxId),
    Br(BoxId),
}

/// Inline formatting context.
#[derive(Default)]
pub struct Inl {
    pub text: String,
    pub items: Vec<Item>,
    /// The levels of the text, if any of it runs from right to left.
    order: Option<Box<bidi::Order>>,
    toks: Option<Vec<inline::Tok>>,
    pub lines: Vec<Line>,
    /// Bounds of the lines and of what is drawn for them, once asked for.
    rects: Cell<Option<(Rect, Rect)>>,
}

#[derive(Debug)]
pub struct Line {
    pub y: f32,
    pub h: f32,
    pub x: f32,
    pub w: f32,
    pub base: f32,
    /// The `<br>` that ended it, or 0.
    pub br: BoxId,
    pub frags: Vec<Frag>,
}

/// Positioned relative to the border box of the inline container.
#[derive(Debug)]
pub struct Frag {
    pub b: BoxId,
    /// Outermost inline ancestor that paints as its own layer, or 0.
    pub layer: BoxId,
    pub k: FragKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
#[derive(Debug)]
pub enum FragKind {
    /// Glyph clusters index the container's text; `base` is the baseline. The glyphs are in the order they are seen,
    /// so with `rtl` their clusters count down.
    Text { s: u32, e: u32, g: Vec<Glyph>, base: f32, rtl: bool },
    Box { first: bool, last: bool },
    Atom,
}

/// What layout needs to know about external content.
pub trait Res {
    /// Natural size of an `<img>`, `<video>` or `<canvas>`; `None` while unknown.
    fn natural(&self, node: NodeId) -> Option<(f32, f32)>;
    fn image(&self, url: &str) -> Option<(f32, f32)>;
    /// The image failed to load, so its alternative text is shown.
    fn broken(&self, _node: NodeId) -> bool {
        false
    }
    /// What an `<object>` or `<embed>` shows, if anything.
    fn held(&self, _node: NodeId) -> Option<Held> {
        None
    }
    /// The ad blocker kept away what this shows, so it leaves no hole.
    fn gone(&self, _node: NodeId) -> bool {
        false
    }
    /// The picture has a shape but no size, and takes the room there is.
    fn fills(&self, _node: NodeId) -> bool {
        false
    }
}

#[derive(Default)]
pub struct Layout {
    pub b: Vec<LBox>,
    /// Principal box per node (0 = none).
    pub of: Vec<BoxId>,
    pub root: BoxId,
    pub vw: f32,
    pub vh: f32,
    /// Stacking contexts: (z, box) for layers they own, in paint order.
    pub stacks: HashMap<BoxId, Vec<(i32, BoxId)>>,
    /// Those with positioned boxes inside that belong to a box further out, and may be anywhere.
    pub wide: HashSet<BoxId>,
    pub fixed: Vec<BoxId>,
    pub has_sticky: bool,
    /// Overflow of the viewport, taken from the root or body element.
    pub view_overflow: (Overflow, Overflow),
    /// The page starts on the right, as its body says or else the root element.
    view_rtl: bool,
    /// Size containers.
    pub conts: Vec<BoxId>,
    /// Generated content shows an image, whose size matters.
    pub gen_images: bool,
    /// The columns and rows of grids.
    pub grids: HashMap<BoxId, Rc<Grid>>,
    /// What columns do to boxes.
    pub cuts: HashMap<BoxId, Rc<Cut>>,
    /// Generated content shows counters, which run through the whole document.
    counts: bool,
    /// Positioned boxes in tree order.
    pos: Vec<BoxId>,
    free: Vec<BoxId>,
    pass: u32,
    /// The root and body elements that the boxes were made for.
    ends: (NodeId, NodeId),
    /// Whether somebody wants to know how much room the page needs, and that: its least width, and its height in the
    /// width that it has.
    pub fit: bool,
    pub needs: (f32, f32),
    /// How boxes came to their places that go by another one or have several to choose from, and the order of that.
    held: HashMap<(NodeId, Option<Pseudo>), anchor::Held>,
    turn: Vec<(NodeId, Option<Pseudo>)>,
    /// Their anchors, and the boxes between these and what both are in.
    ways: HashSet<BoxId>,
    /// Some of them may have to go elsewhere, and some are not shown.
    pub again: bool,
    hidden: HashSet<BoxId>,
    /// While all boxes at a point are looked for: those found so far.
    every: std::cell::RefCell<Option<Vec<BoxId>>>,
}

pub struct Lx<'a> {
    pub d: &'a Dom,
    pub st: &'a Stylist,
    pub fonts: &'a mut Fonts,
    pub res: &'a dyn Res,
    pub b: Vec<LBox>,
    of: Vec<BoxId>,
    free: Vec<BoxId>,
    /// The numbers of each counter, inner ones last, with the element whose children see them.
    counters: HashMap<Atom, Vec<(NodeId, i32)>>,
    counts: bool,
    gen_images: bool,
    grids: HashMap<BoxId, Rc<Grid>>,
    cuts: HashMap<BoxId, Rc<Cut>>,
    /// Inside of columns: the width of them all, for what goes across.
    over: Option<f32>,
    vw: f32,
    vh: f32,
    view_overflow: (Overflow, Overflow),
    view_rtl: bool,
    pass: u32,
    root: BoxId,
    /// Nodes whose boxes were made in this pass, and those that need it although unmarked.
    built: Vec<NodeId>,
    force: HashSet<NodeId>,
    /// Boxes dropped in this pass. Their slots are used again from the next one on.
    gone: Vec<BoxId>,
    /// Boxes to lay out again because something in them came to depend on their height.
    flips: Vec<BoxId>,
    /// Boxes whose bounds may have changed.
    grown: Vec<BoxId>,
    /// While content widths are measured: the definite height inside of the current box. Pictures
    /// with a height in percent get their width from it.
    ph: Option<f32>,
    held: HashMap<(NodeId, Option<Pseudo>), anchor::Held>,
    turn: Vec<(NodeId, Option<Pseudo>)>,
    ways: HashSet<BoxId>,
    marks: Option<anchor::Marks>,
    /// How many boxes were laid out, and how many of them for nothing, as floats further down were in the way.
    work: u32,
    waste: u32,
}

impl<'a> Lx<'a> {
    fn mk(&mut self, node: NodeId, style: Rc<Style>, kind: Kind, parent: BoxId) -> BoxId {
        let real = !matches!(kind, Kind::Text(_) | Kind::Br);
        let abs = real && matches!(style.position, Position::Absolute | Position::Fixed);
        let special = real && (style.position != Position::Static || style.z.is_some() || style.stacking() || style.container);
        let b = LBox {
            node,
            pseudo: None,
            style,
            kind,
            parent,
            cp: parent,
            kids: vec![],
            x: 0.,
            y: 0.,
            w: 0.,
            h: 0.,
            fx: 0.,
            fy: 0.,
            bw: [0.; 4],
            pad: [0.; 4],
            m: [0.; 4],
            inl: None,
            sw: 0.,
            sh: 0.,
            base: None,
            last_base: None,
            ink: Rect::default(),
            over: Rect::default(),
            marker: None,
            shrink: false,
            vcenter: false,
            fieldset: false,
            is_legend: false,
            split: false,
            trail: Mg::default(),
            intr: None,
            cache: None,
            sizes: vec![],
            asked: 0,
            shift: 0.,
            seen: self.pass,
            sure: false, pct: false,
            tall: false,
            special,
            abs,
            calm: false,
            grown: false,
            fresh: true,
        };
        let id = match self.free.pop() {
            Some(i) => {
                self.b[i as usize] = b;
                i
            }
            None => {
                crate::util::room(&mut self.b);
                self.b.push(b);
                (self.b.len() - 1) as BoxId
            }
        };
        self.note(id);
        id
    }
    /// Moves `b` to another parent.
    fn attach(&mut self, b: BoxId, parent: BoxId) {
        let x = &mut self.b[b as usize];
        x.parent = parent;
        if !x.abs {
            x.cp = parent;
        }
        self.note(b);
    }
    /// Lets the ancestors of `b` know what is inside them.
    fn note(&mut self, b: BoxId) {
        if self.b[b as usize].special {
            let mut p = self.b[b as usize].parent;
            while p != 0 && !std::mem::replace(&mut self.b[p as usize].special, true) {
                p = self.b[p as usize].parent;
            }
        }
        let x = &self.b[b as usize];
        let s = &x.style;
        let tall = |l: &Len| l.has_pct();
        if x.pct || tall(&s.height) || tall(&s.min_h) || tall(&s.max_h) || tall(&s.basis) || tall(&s.row_gap) || s.position != Position::Static && (tall(&s.inset[0]) || tall(&s.inset[2])) {
            let (mut p, mut first) = (b, true);
            while p != 0 {
                let x = &mut self.b[p as usize];
                if std::mem::replace(&mut x.pct, true) && !first {
                    break;
                }
                if x.cache.take().is_some() {
                    // Its size was asked for as if a definite height made no difference.
                    self.flips.push(x.parent);
                }
                (p, first) = (x.parent, false);
            }
        }
    }
    fn style(&self, n: NodeId) -> Option<&Rc<Style>> {
        self.st.styles.get(n as usize)?.as_ref()
    }
    fn anon(&mut self, parent: BoxId, kind: Kind) -> BoxId {
        let s = Style::anon(&self.b[parent as usize].style);
        self.mk(0, Rc::new(s), kind, parent)
    }

    fn is_abs(&self, b: BoxId) -> bool {
        self.b[b as usize].abs
    }
    fn is_float(&self, b: BoxId) -> bool {
        self.b[b as usize].style.float != Float::None && !matches!(self.b[b as usize].kind, Kind::Text(_) | Kind::Br)
    }
    fn is_inline(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        match x.kind {
            Kind::Inline | Kind::Text(_) | Kind::Br => true,
            _ => matches!(x.style.display, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable | Display::Ruby),
        }
    }

    /// Counts for a child of `p`.
    fn counter_step(&mut self, st: &Style, p: NodeId) {
        for (n, v) in st.counter_reset.iter() {
            let c = self.counters.entry(*n).or_default();
            if c.last().is_some_and(|c| c.0 == p) {
                c.pop();
            }
            c.push((p, *v));
        }
        for (n, v) in st.counter_inc.iter() {
            let c = self.counters.entry(*n).or_default();
            match c.last_mut() {
                Some(c) => c.1 += v,
                None => c.push((p, *v)),
            }
        }
    }

    fn build(&mut self, n: NodeId, parent: BoxId, out: &mut Vec<BoxId>) {
        if self.claim(n, parent) {
            return out.push(self.of[n as usize]);
        }
        self.built.push(n);
        match &self.d.n(n).data {
            Data::Text(t) => {
                if !t.is_empty() {
                    let st = self.b[parent as usize].style.clone();
                    let t = transform(t, &st);
                    let b = self.mk(n, st, Kind::Text(t), parent);
                    self.of[n as usize] = b;
                    out.push(b);
                }
                return;
            }
            Data::Element(_) => {}
            _ => return,
        }
        let Some(st) = self.style(n).cloned() else { return };
        if st.display == Display::None {
            return;
        }
        // The viewport takes over the overflow of the root element, or else of the body.
        let is_root = parent == 0 && n == self.d.html();
        let st = if is_root || (n == self.d.body() && self.view_overflow == (Overflow::Visible, Overflow::Visible)) {
            self.view_overflow = (st.overflow_x, st.overflow_y);
            if st.clips() { Rc::new(Style { overflow_x: Overflow::Visible, overflow_y: Overflow::Visible, ..(*st).clone() }) } else { st }
        } else {
            st
        };
        self.counter_step(&st, self.d.flat_parent(n));
        let tag = self.d.tag(n);
        let html = self.d.el(n).unwrap().ns == Ns::Html;
        if matches!(tag, "img" | "iframe" | "object" | "embed") && self.res.gone(n) {
            return;
        }
        if st.display == Display::Contents {
            // The box vanishes but its inherited style must reach text children.
            let ghost = self.mk(n, st.clone(), Kind::Inline, parent);
            let at = out.len();
            self.kids_into(n, ghost, &st, out);
            for &k in &out[at..] {
                self.attach(k, parent);
            }
            self.drop_box(ghost);
            return;
        }
        if html && tag == "br" {
            let b = self.mk(n, st, Kind::Br, parent);
            self.of[n as usize] = b;
            return out.push(b);
        }
        let shown = st.picture().is_some();
        self.gen_images |= shown;
        let rep = match tag {
            _ if shown => Some(Rep::Img),
            "svg" if !html => Some(Rep::Svg),
            "img" => Some(Rep::Img),
            "canvas" => Some(Rep::Canvas),
            "video" => Some(Rep::Video),
            "audio" if html => Some(Rep::Video),
            "iframe" => Some(Rep::Frame),
            "embed" | "object" if html => match self.res.held(n) {
                Some(Held::Page) => Some(Rep::Frame),
                Some(Held::Picture) if !self.res.broken(n) => Some(Rep::Img),
                // What is written in an `<object>` shows in its place. An `<embed>` has nothing.
                _ if tag == "embed" => return,
                _ => None,
            },
            "input" if self.d.attr(n, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("image")) => (self.res.natural(n).is_some() || !self.res.broken(n) && self.d.attr(n, "src").is_some_and(|s| !s.trim().is_empty())).then_some(Rep::Img),
            "progress" | "meter" => Some(Rep::Control),
            "input" => matches!(self.d.attr(n, "type").unwrap_or("").to_ascii_lowercase().as_str(), "checkbox" | "radio" | "range" | "color").then_some(Rep::Control),
            _ => None,
        };
        // Broken images with alt text render as inline text, like other browsers.
        let no = |a: &str| self.d.attr(n, a).is_none_or(|a| a.is_empty());
        let rep = rep.filter(|r| *r != Rep::Img || tag != "img" || shown || self.res.natural(n).is_some() || no("alt") || !(self.res.broken(n) || no("src") && no("srcset")));
        let kind = if let Some(r) = rep {
            Kind::Rep(r)
        } else {
            let span = |a: &str| self.d.attr(n, a).and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).clamp(1, 1000);
            match st.display {
                // The text in a field stands where it stands, whatever the field is.
                Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid if html && matches!(tag, "input" | "textarea" | "select") => Kind::Block,
                Display::Inline | Display::Ruby => Kind::Inline,
                Display::Flex | Display::InlineFlex => Kind::Flex,
                Display::WebkitBox if st.line_clamp == 0 => Kind::Flex,
                Display::Grid | Display::InlineGrid => Kind::Grid,
                Display::Table | Display::InlineTable => Kind::Table,
                Display::RowGroup => Kind::RowGroup,
                Display::Row => Kind::Row,
                Display::Cell => Kind::Cell { cols: span("colspan"), rows: span("rowspan") },
                Display::Caption => Kind::Caption,
                Display::Col => Kind::Col { span: span("span") },
                _ => Kind::Block,
            }
        };
        let b = self.mk(n, st.clone(), kind.clone(), parent);
        self.of[n as usize] = b;
        out.push(b);
        if let Some(r) = rep {
            if r == Rep::Svg {
                self.b[b as usize].kids = self.foreign(n, b);
            }
            return;
        }
        if html && tag == "wbr" {
            let t = self.mk(0, st, Kind::Text("\u{200b}".into()), b);
            return self.adopt(b, vec![t]);
        }
        let control = html && matches!(tag, "input" | "textarea" | "select" | "button");
        let list = html && tag == "select" && crate::page::forms::list_rows(self.d, n).is_some();
        if control {
            self.b[b as usize].shrink = true;
            self.b[b as usize].vcenter = tag != "textarea" && !list;
        }
        self.b[b as usize].fieldset = html && tag == "fieldset";
        self.b[b as usize].is_legend = html && tag == "legend";
        if matches!(tag, "input" | "textarea" | "select") && html && !list {
            return self.control(n, b, tag, &st);
        }
        if html && tag == "option" {
            let mut kids = vec![];
            self.pseudo(n, b, Pseudo::Before, &mut kids);
            let t = self.mk(0, Rc::new(Style { ws_pre: true, ..Style::anon(&st) }), Kind::Text(same_length(&crate::page::forms::option_text(self.d, n).into(), &st)), b);
            kids.push(t);
            return self.adopt(b, kids);
        }
        if self.hides(b) {
            return;
        }
        if st.display == Display::ListItem && !st.list_inside {
            let m = self.marker_text(n, &st);
            self.b[b as usize].marker = m;
        }
        let mut kids = vec![];
        self.kids_into(n, b, &st, &mut kids);
        self.adopt(b, kids);
    }

    /// Whether `content-visibility: hidden` keeps everything in a box out. Only for boxes that can hold it together.
    fn hides(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        x.style.skip == Skip::Hidden && !matches!(x.kind, Kind::Inline | Kind::Table | Kind::RowGroup | Kind::Row)
    }

    /// HTML inside of a drawing: each `<foreignObject>` is a positioned box in the box of the `<svg>`.
    fn foreign(&mut self, svg: NodeId, b: BoxId) -> Vec<BoxId> {
        let (mut out, mut todo) = (vec![], vec![svg]);
        while let Some(n) = todo.pop() {
            if self.d.tag(n) != "foreignObject" {
                let at = todo.len();
                todo.extend(self.d.children(n).filter(|&k| self.d.el(k).is_some_and(|e| e.ns == Ns::Svg && !matches!(e.tag.as_str(), "defs" | "symbol" | "mask" | "clipPath" | "pattern" | "marker" | "filter"))));
                todo[at..].reverse();
                continue;
            }
            let hidden = |n: NodeId| self.style(n).is_some_and(|s| s.display == Display::None);
            if std::iter::successors(Some(n), |&n| Some(self.d.n(n).parent)).take_while(|&n| n != svg && n != 0).any(hidden) {
                continue;
            }
            if !self.claim(n, b) {
                self.built.push(n);
                let Some(st) = self.style(n).map(|s| Self::foreign_style(s)) else { continue };
                let k = self.mk(n, st.clone(), Kind::Block, b);
                self.of[n as usize] = k;
                let mut kids = vec![];
                self.kids_into(n, k, &st, &mut kids);
                self.adopt(k, kids);
            }
            out.push(self.of[n as usize]);
        }
        out
    }
    fn foreign_style(s: &Style) -> Rc<Style> {
        let mut s = Style { position: Position::Absolute, display: Display::Block, float: Float::None, z: Some(0), ..s.clone() };
        s.clip_path = ClipPath::None;
        // Nothing inside is placed by what is around the drawing.
        s.will |= will::HOLD_BOX;
        Rc::new(s)
    }

    /// What number the list item that holds `n` has.
    fn item_index(&self, n: NodeId) -> i32 {
        let is = |c: NodeId| self.d.tag(c) == "li";
        let n = std::iter::successors(Some(n), |&n| Some(self.d.n(n).parent)).take_while(|&n| n != 0).find(|&n| is(n)).unwrap_or(n);
        let p = self.d.n(n).parent;
        let item = |c: NodeId| c == n || is(c);
        let down = self.d.is_html(p, "ol") && self.d.attr(p, "reversed").is_some();
        let first = if down { self.d.children(p).filter(|&c| item(c)).count() as i32 } else { 1 };
        let mut i: i32 = self.d.attr(p, "start").and_then(|v| v.parse().ok()).unwrap_or(first);
        for c in self.d.children(p).filter(|&c| item(c)) {
            i = self.d.attr(c, "value").and_then(|v| v.parse().ok()).unwrap_or(i);
            if c == n {
                break;
            }
            i = i.saturating_add(if down { -1 } else { 1 });
        }
        i
    }
    fn counter_text(&mut self, n: NodeId, a: &Atom, sep: &Option<Rc<str>>, style: ListStyle) -> Rc<str> {
        self.counts = true;
        let all: Vec<String> = match self.counters.get(a).filter(|c| !c.is_empty()) {
            Some(c) => c.iter().map(|c| numeral(style, c.1)).collect(),
            None => vec![numeral(style, if a.as_str() == "list-item" { self.item_index(n) } else { 0 })],
        };
        match sep {
            Some(s) => all.join(s).into(),
            None => all.last().unwrap().as_str().into(),
        }
    }

    /// The text before a list item, or one of the signs in `sign`.
    fn marker_text(&mut self, n: NodeId, st: &Style) -> Option<Rc<str>> {
        if let Some(c) = self.st.pseudos.get(&(n, Pseudo::Marker)).and_then(|p| p.content.clone()) {
            let mut t = String::new();
            for c in c.iter() {
                match c {
                    Content::Str(s) => t += s,
                    Content::Attr(a) => t += self.d.attr(n, a.as_str()).unwrap_or(""),
                    Content::Counter(a, sep, style) => t += &self.counter_text(n, a, sep, *style),
                    Content::Img(_) | Content::Quote(..) => {}
                }
            }
            return (!t.is_empty()).then(|| t.into());
        }
        if let Some(m) = &st.ink.mark {
            return (!m.is_empty()).then(|| m.clone());
        }
        Some(match st.list_style {
            ListStyle::None => return None,
            ListStyle::Disc => "\u{1}".into(),
            ListStyle::Circle => "\u{2}".into(),
            ListStyle::Square => "\u{3}".into(),
            ListStyle::Shut => "\u{4}".into(),
            ListStyle::Open => "\u{5}".into(),
            s => (numeral(s, self.item_index(n)) + ". ").into(),
        })
    }

    fn kids_into(&mut self, n: NodeId, b: BoxId, st: &Rc<Style>, kids: &mut Vec<BoxId>) {
        if st.display == Display::ListItem && st.list_inside {
            if let Some(t) = self.marker_text(n, st) {
                let own = self.st.pseudos.get(&(n, Pseudo::Marker)).cloned();
                let s = own.as_ref().unwrap_or(st);
                let k = if sign(&t) {
                    let set = self.fonts.set(&s.font_family, s.font_weight, s.italic, &s.ink.forms, s.letter_spacing != 0.);
                    let (w, _) = sign_size(&t, self.fonts.metrics(&set, s.font_size).asc, s.font_size);
                    let (before, after) = if t.as_ref() >= "\u{4}" { (0., 0.4) } else { (-1., 1.) };
                    let mut s = Style { display: Display::InlineBlock, width: Len::Px(w), height: Len::Px(0.), ..Style::anon(s) };
                    (s.margin[3], s.margin[1]) = (Len::Px(before), Len::Px(after * s.font_size));
                    let k = self.mk(0, Rc::new(s), Kind::Block, b);
                    self.b[k as usize].marker = Some(t);
                    k
                } else {
                    let s = own.map_or(st.clone(), |s| Rc::new(Style { display: Display::Inline, ..Style::anon(&s) }));
                    let line = self.mk(n, Rc::new(Style { display: Display::Inline, ..Style::anon(&s) }), Kind::Inline, b);
                    self.b[line as usize].pseudo = Some(Pseudo::Marker);
                    let t = self.mk(0, self.b[line as usize].style.clone(), Kind::Text(t), line);
                    self.adopt(line, vec![t]);
                    line
                };
                kids.push(k);
            }
        }
        self.pseudo(n, b, Pseudo::Before, kids);
        // The style sheet hides the elements in a closed one, this the text between them.
        let shut = self.d.is_html(n, "details") && self.d.attr(n, "open").is_none();
        if let Some(t) = self.d.attr(n, "alt").filter(|_| self.d.tag(n) == "img" && st.display != Display::Contents) {
            kids.push(self.mk(0, st.clone(), Kind::Text(t.into()), b));
        }
        for c in self.d.flat_children(n) {
            if !shut || !matches!(self.d.n(c).data, Data::Text(_)) {
                self.build(c, b, kids);
            }
        }
        self.pseudo(n, b, Pseudo::After, kids);
        for c in self.counters.values_mut() {
            while c.last().is_some_and(|c| c.0 == n) {
                c.pop();
            }
        }
    }

    fn pseudo(&mut self, n: NodeId, parent: BoxId, p: Pseudo, out: &mut Vec<BoxId>) {
        let Some(st) = self.st.pseudos.get(&(n, p)).cloned() else { return };
        if st.display == Display::None {
            return;
        }
        self.counter_step(&st, n);
        let kind = match st.display {
            Display::Inline => Kind::Inline,
            Display::Flex | Display::InlineFlex => Kind::Flex,
            Display::Grid | Display::InlineGrid => Kind::Grid,
            _ => Kind::Block,
        };
        let b = self.mk(n, st.clone(), kind, parent);
        self.b[b as usize].pseudo = Some(p);
        // `display: table` is known from clearfixes: margins do not go through it.
        self.b[b as usize].shrink = matches!(st.display, Display::Table | Display::InlineTable);
        let (mut kids, mut quotes) = (vec![], None);
        for c in st.content.iter().flat_map(|c| c.iter()) {
            let t: Rc<str> = match c {
                Content::Str(s) => s.clone(),
                Content::Attr(a) => self.d.attr(n, a.as_str()).unwrap_or("").into(),
                Content::Counter(a, sep, style) => self.counter_text(n, a, sep, *style),
                Content::Quote(open, sign) => {
                    let at = *quotes.get_or_insert_with(|| self.quoted(n, p));
                    let at = if *open { at } else { at - 1 };
                    quotes = Some(at + *open as i32);
                    if *sign && at >= 0 { self.quote(n, &st, at as usize, *open) } else { "".into() }
                }
                Content::Img(Image::Url(u)) => {
                    self.gen_images = true;
                    let mut s = Style::anon(&st);
                    s.bg_image = vec![Some(Image::Url(u.clone()))].into();
                    s.display = Display::InlineBlock;
                    if let Some((w, h)) = self.res.image(u) {
                        (s.width, s.height) = (Len::Px(w), Len::Px(h));
                    }
                    let k = self.mk(0, Rc::new(s), Kind::Block, b);
                    kids.push(k);
                    continue;
                }
                Content::Img(_) => continue,
            };
            if !t.is_empty() {
                let k = self.mk(0, st.clone(), Kind::Text(transform(&t, &st)), b);
                kids.push(k);
            }
        }
        self.adopt(b, kids);
        out.push(b);
    }
    /// How many quotations are open where `p` of `n` begins.
    fn quoted(&self, n: NodeId, p: Pseudo) -> i32 {
        let mut open = 0;
        let mut n = if p == Pseudo::Before { self.d.flat_parent(n) } else { n };
        while n != 0 {
            open += self.st.pseudos.get(&(n, Pseudo::Before)).filter(|s| s.display != Display::None).map_or(0, |s| s.opens());
            n = self.d.flat_parent(n);
        }
        open
    }
    /// The sign at the beginning or the end of a quotation in others.
    fn quote(&self, n: NodeId, st: &Style, level: usize, open: bool) -> Rc<str> {
        if let Some(q) = &st.ink.quotes {
            let at = level.min((q.len() / 2).saturating_sub(1)) * 2 + !open as usize;
            return q.get(at).cloned().unwrap_or("".into());
        }
        let mut up = self.d.flat_parent(n);
        while up != 0 && self.d.attr(up, "lang").is_none() {
            up = self.d.flat_parent(up);
        }
        let lang = self.d.attr(up, "lang").unwrap_or("").to_ascii_lowercase();
        let of = |lang: &str| Some(match lang.split('-').next().unwrap_or("") {
            "zh" if lang.contains("hant") || lang.contains("tw") || lang.contains("hk") => "「」『』",
            "ja" => "「」『』",
            "sv" | "fi" => "””’’",
            "nb" | "nn" | "no" => "«»‘’",
            "de" | "cs" | "sk" | "sl" | "hr" | "is" => "„“‚‘",
            "bg" | "lt" | "ka" => "„“„“",
            "pl" | "ro" => "„”«»",
            "hu" => "„”»«",
            "et" => "„“«»",
            "sr" | "mk" => "„“‘’",
            "fr" | "hy" => "«»«»",
            "ru" | "uk" | "be" => "«»„“",
            "es" | "it" | "el" | "ca" | "gl" | "eu" | "sq" => "«»“”",
            "fa" => "«»‹›",
            "ar" | "ur" => "”“’‘",
            "he" => "””’’",
            _ => return None,
        });
        let c = of(&lang).unwrap_or("“”‘’").chars().nth(level.min(1) * 2 + !open as usize);
        c.map_or("".into(), |c| c.to_string().into())
    }

    /// The button for choosing files, and what has been chosen.
    fn file(&mut self, n: NodeId, b: BoxId, st: &Rc<Style>) {
        let line = Style { display: Display::Flex, align_items: Align::Baseline, ws_pre: true, ..Style::anon(st) };
        let inner = self.mk(0, Rc::new(line), Kind::Flex, b);
        let mut kids = vec![];
        self.pseudo(n, inner, Pseudo::FileButton, &mut kids);
        if let Some(&k) = kids.first() {
            let s = self.b[k as usize].style.clone();
            let many = self.d.attr(n, "multiple").is_some() && self.d.attr(n, "webkitdirectory").is_none();
            let t = self.mk(0, Rc::new(Style { ws_pre: true, ..Style::anon(&s) }), Kind::Text(if many { "Choose Files" } else { "Choose File" }.into()), k);
            self.b[k as usize].style = Rc::new(Style { shrink: 0., ..(*s).clone() });
            self.adopt(k, vec![t]);
        }
        let val = crate::css::select::control_value(self.d, n);
        let s = Rc::new(Style { ws_pre: true, text_overflow: true, overflow_x: Overflow::Hidden, overflow_y: Overflow::Hidden, min_w: Len::Px(0.), grow: 1., ..Style::anon(st) });
        let name = self.mk(0, s.clone(), Kind::Block, inner);
        let t = self.mk(0, s, Kind::Text(if val.is_empty() { "No file chosen".into() } else { val.into() }), name);
        self.adopt(name, vec![t]);
        kids.push(name);
        self.adopt(inner, kids);
        self.b[b as usize].kids = vec![inner];
        let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
        let w = (34. * self.fonts.shape(&set, st.font_size, "0").first().map_or(8., |g| g.adv)).ceil();
        self.b[inner as usize].intr = Some((w, w, -1.));
    }

    /// Text-like form controls hold one generated text child.
    fn control(&mut self, n: NodeId, b: BoxId, tag: &str, st: &Rc<Style>) {
        let val = crate::css::select::control_value(self.d, n);
        let ty = self.d.attr(n, "type").unwrap_or("").to_ascii_lowercase();
        if tag == "input" && ty == "file" {
            return self.file(n, b, st);
        }
        let mut s = Style::anon(st);
        s.ws_pre = true;
        s.ws_lines = tag == "textarea";
        s.ws_wrap = tag == "textarea" && st.ws_wrap;
        s.overflow_wrap = OverflowWrap::BreakWord;
        let text = match tag {
            "select" => {
                let one = |o: NodeId| crate::page::forms::option_text(self.d, o);
                if self.d.attr(n, "multiple").is_some() {
                    let l = crate::page::forms::options(self.d, n);
                    l.into_iter().filter(|&o| crate::page::forms::option_on(self.d, o)).map(one).collect::<Vec<_>>().join(", ")
                } else {
                    one(crate::page::forms::selected_option(self.d, n))
                }
            }
            "input" => match ty.as_str() {
                "password" => "•".repeat(val.chars().count()),
                "submit" if self.d.attr(n, "value").is_none() => "Submit".into(),
                "reset" if self.d.attr(n, "value").is_none() => "Reset".into(),
                // Its picture did not come.
                "image" => self.d.attr(n, "alt").or(self.d.attr(n, "value")).unwrap_or("Submit").into(),
                _ => val.replace(['\n', '\r'], ""),
            },
            _ => val,
        };
        let mut text: Rc<str> = text.into();
        if tag == "select" && s.line_height == LineHeight::Normal {
            // Lists leave out what a font wants between lines.
            let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
            let m = self.fonts.metrics(&set, st.font_size);
            s.line_height = LineHeight::Px(m.asc + m.desc);
        }
        let button = matches!(ty.as_str(), "button" | "submit" | "reset" | "image") && tag == "input";
        if !button && tag != "select" {
            s.user_select = true;
            if text.is_empty() {
                if let Some(p) = self.d.attr(n, "placeholder") {
                    text = p.into();
                    if let Some(ps) = self.st.pseudos.get(&(n, Pseudo::Placeholder)) {
                        let (ws_pre, ws_lines, ws_wrap) = (s.ws_pre, s.ws_lines, s.ws_wrap);
                        s = Style { display: Display::Block, position: Position::Static, float: Float::None, ws_pre, ws_lines, ws_wrap, margin: s.margin.clone(), padding: s.padding.clone(), ..(**ps).clone() };
                    }
                }
            }
        }
        if tag == "select" && st.appearance {
            // The arrow has its place even if a page wants no padding.
            let (l, r) = if st.rtl { (16., 4.) } else { (4., 16.) };
            s.padding = [1., r, 1., l].map(Len::Px);
        }
        text = same_length(&text, &s);
        if text.ends_with('\n') || text.is_empty() {
            // Keeps a line box alive for the caret.
            text = format!("{text}\u{200b}").into();
        }
        let s = Rc::new(s);
        let inner = self.mk(0, s.clone(), Kind::Block, b);
        let t = self.mk(0, s, Kind::Text(text), inner);
        self.adopt(inner, vec![t]);
        self.b[b as usize].kids = vec![inner];
        // Default sizes in average character widths, as `size`/`cols` specify.
        if !button && !st.fits() {
            let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
            let x = self.fonts.shape(&set, st.font_size, "x").first().map_or(8., |g| g.adv);
            let em = x.max(x.round());
            let num = |a: &str| self.d.attr(n, a).and_then(|v| v.trim().parse::<u32>().ok()).filter(|v| *v > 0).unwrap_or(20) as f32;
            let w = match tag {
                // With room for a scrollbar, like in other browsers.
                "textarea" => (num("cols") * em).ceil() + if matches!(st.overflow_y, Overflow::Auto | Overflow::Scroll) && !st.scrollbar_none { 15. } else { 0. },
                "input" => {
                    let widest = self.fonts.metrics(&set, st.font_size).span.round();
                    ((num("size") * em).ceil() + (widest - em).max(0.)).ceil()
                }
                _ => {
                    let mut o = self.d.next_in(n, n);
                    let mut mx: f32 = 0.;
                    while o != 0 {
                        if self.d.tag(o) == "option" {
                            let t = crate::page::forms::option_text(self.d, o);
                            let t = same_length(&t.into(), st);
                            mx = mx.max(self.fonts.line(&set, st.font_size, &t, st.rtl).iter().map(|g| g.adv).sum());
                        }
                        o = self.d.next_in(o, n);
                    }
                    mx.ceil()
                }
            };
            self.b[inner as usize].intr = Some((w, w, -1.));
        }
    }

    /// Whether percentages of a height refer to the box around `b` instead: anonymous blocks and
    /// those that inline elements are split into do not count.
    fn seen_through(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        x.node == 0 || x.split
    }
    /// Whether heights in percent refer to the box around `b`: in quirks mode also where its own is up to its contents.
    fn passes(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        self.seen_through(b) || self.d.quirks && x.kind == Kind::Block && x.style.height.is_auto() && !self.is_abs(b)
    }

    /// Installs children, creating the anonymous boxes the parent's formatting context needs.
    fn adopt(&mut self, b: BoxId, kids: Vec<BoxId>) {
        let kids = self.fix_tables(b, kids);
        let kind = self.b[b as usize].kind.clone();
        match kind {
            Kind::Inline => {
                let block = kids.iter().any(|&k| !self.is_inline(k) && !self.is_float(k) && !self.is_abs(k));
                self.b[b as usize].kids = kids.clone();
                if block {
                    // An inline around a block behaves like a block here instead of being split.
                    let x = &mut self.b[b as usize];
                    (x.style, x.kind, x.split) = (split_style(&x.style), Kind::Block, true);
                    self.adopt(b, kids);
                }
            }
            Kind::Flex | Kind::Grid => {
                let mut out = vec![];
                let mut run = vec![];
                // The old `-webkit-box` leaves inline children inline: a run of them is one item.
                let old = self.b[b as usize].style.display == Display::WebkitBox;
                for k in kids {
                    if (matches!(self.b[k as usize].kind, Kind::Text(_) | Kind::Br | Kind::Inline) || old && self.is_inline(k)) && !self.is_abs(k) {
                        run.push(k);
                    } else {
                        self.flush(b, &mut run, &mut out);
                        out.push(k);
                    }
                }
                self.flush(b, &mut run, &mut out);
                self.b[b as usize].kids = out;
            }
            Kind::Table | Kind::RowGroup | Kind::Row => self.b[b as usize].kids = kids,
            _ => {
                let mixed = kids.iter().any(|&k| !self.is_inline(k) && !self.is_float(k) && !self.is_abs(k));
                if !mixed {
                    if kids.iter().any(|&k| self.is_inline(k) && !self.is_abs(k)) {
                        self.b[b as usize].kids = kids;
                        return self.inline_ctx(b);
                    }
                    self.b[b as usize].kids = kids;
                    return;
                }
                let mut out = vec![];
                let mut run = vec![];
                for k in kids {
                    if self.is_inline(k) || self.is_float(k) || self.is_abs(k) {
                        run.push(k);
                    } else {
                        self.flush(b, &mut run, &mut out);
                        out.push(k);
                    }
                }
                self.flush(b, &mut run, &mut out);
                self.b[b as usize].kids = out;
            }
        }
    }

    /// Wraps a run of inline boxes in an anonymous block; pure whitespace is dropped.
    /// Flex and grid containers drop it even where `white-space` preserves it.
    fn flush(&mut self, b: BoxId, run: &mut Vec<BoxId>, out: &mut Vec<BoxId>) {
        let run = std::mem::take(run);
        let flex = matches!(self.b[b as usize].kind, Kind::Flex | Kind::Grid);
        let solid = run.iter().any(|&k| {
            if self.is_float(k) || self.is_abs(k) {
                return false;
            }
            match &self.b[k as usize].kind {
                Kind::Text(t) => !flex && self.b[k as usize].style.ws_pre || t.contains(|c: char| !c.is_ascii_whitespace()),
                _ => true,
            }
        });
        if !solid {
            for k in run {
                if self.is_float(k) || self.is_abs(k) {
                    out.push(k);
                } else {
                    self.drop_box(k);
                }
            }
            return;
        }
        let a = self.anon(b, Kind::Block);
        for &k in &run {
            self.attach(k, a);
        }
        self.b[a as usize].kids = run;
        self.inline_ctx(a);
        out.push(a);
    }

    /// Adds the anonymous table parts that stray cells and rows need.
    fn fix_tables(&mut self, b: BoxId, kids: Vec<BoxId>) -> Vec<BoxId> {
        #[derive(PartialEq, Clone, Copy)]
        enum L {
            Group,
            Row,
            Cell,
            Cap,
            No,
        }
        let lvl = |k: &Kind| match k {
            Kind::RowGroup => L::Group,
            Kind::Row => L::Row,
            Kind::Cell { .. } => L::Cell,
            Kind::Caption | Kind::Col { .. } => L::Cap,
            _ => L::No,
        };
        let me = self.b[b as usize].kind.clone();
        let ws = |s: &Self, k: BoxId| matches!(&s.b[k as usize].kind, Kind::Text(t) if t.trim().is_empty());
        // What a child must be to stay as it is, and the wrapper for everything else.
        let (ok, wrap): (fn(L) -> bool, Kind) = match me {
            Kind::Table => (|l| matches!(l, L::Group | L::Row | L::Cap), Kind::Row),
            Kind::RowGroup => (|l| l == L::Row, Kind::Row),
            Kind::Row => (|l| l == L::Cell, Kind::Cell { cols: 1, rows: 1 }),
            Kind::Col { .. } => (|_| true, Kind::Table),
            _ => (|l| matches!(l, L::No), Kind::Table),
        };
        if kids.iter().all(|&k| ok(lvl(&self.b[k as usize].kind))) {
            return kids;
        }
        let mut out = vec![];
        let mut run: Vec<BoxId> = vec![];
        let close = |s: &mut Self, run: &mut Vec<BoxId>, out: &mut Vec<BoxId>| {
            while run.last().is_some_and(|&k| ws(s, k)) {
                s.drop_box(run.pop().unwrap());
            }
            if run.is_empty() {
                return;
            }
            let a = s.anon(b, wrap.clone());
            let mut st = (*s.b[a as usize].style).clone();
            st.display = match wrap {
                Kind::Table => Display::Table,
                Kind::Row => Display::Row,
                _ => Display::Cell,
            };
            s.b[a as usize].style = Rc::new(st);
            for &k in run.iter() {
                s.attach(k, a);
            }
            let k = std::mem::take(run);
            s.adopt(a, k);
            out.push(a);
        };
        for k in kids {
            if ok(lvl(&self.b[k as usize].kind)) && !(ws(self, k) && !run.is_empty()) {
                close(self, &mut run, &mut out);
                out.push(k);
            } else if !(run.is_empty() && ws(self, k)) {
                run.push(k);
            } else {
                self.drop_box(k);
            }
        }
        close(self, &mut run, &mut out);
        out
    }
}

/// The style of an inline element that is laid out as a block, as there are blocks inside. It still has
/// no size of its own.
fn split_style(s: &Style) -> Rc<Style> {
    let no = Len::Auto;
    let mut s = Style { display: Display::Block, width: no.clone(), height: no.clone(), min_w: no.clone(), min_h: no.clone(), max_w: no.clone(), max_h: no, ..s.clone() };
    (s.aspect, s.aspect_auto, s.contain, s.skip, s.deep) = (None, false, 0, Skip::Visible, false);
    s.will &= !(will::BOX | will::HOLD_BOX);
    if s.has_transform() || s.perspective.is_some() {
        (s.transform, s.translate, s.rotate, s.scale, s.perspective) = (Rc::new([]), None, None, None, None);
    }
    Rc::new(s)
}

pub fn transform(t: &Rc<str>, st: &Style) -> Rc<str> {
    match st.text_transform {
        TextTransform::None => t.clone(),
        TextTransform::Upper => t.to_uppercase().into(),
        TextTransform::Lower => t.to_lowercase().into(),
        TextTransform::Cap => {
            let mut out = String::with_capacity(t.len());
            let mut start = true;
            for c in t.chars() {
                if start && c.is_alphanumeric() {
                    out.extend(c.to_uppercase());
                    start = false;
                } else {
                    out.push(c);
                    if c.is_whitespace() || c == '-' {
                        start = true;
                    }
                }
            }
            out.into()
        }
    }
}

/// The same for the text of a field, where the caret counts on each letter keeping its length.
fn same_length(t: &Rc<str>, st: &Style) -> Rc<str> {
    let new = transform(t, st);
    if Rc::ptr_eq(t, &new) || new.chars().map(char::len_utf8).eq(t.chars().map(char::len_utf8)) {
        return new;
    }
    // One by one, without those that would be more letters or longer ones.
    t.chars().map(|c| if st.text_transform == TextTransform::Lower { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }).collect::<String>().into()
}

/// A number as list markers and counters show it.
/// Whether this marker is drawn: a dot, a ring, a square, or the arrow of `<summary>`, shut or open.
pub fn sign(m: &str) -> bool {
    matches!(m, "\u{1}" | "\u{2}" | "\u{3}" | "\u{4}" | "\u{5}")
}
/// How wide a sign is with the room at its sides, and by itself.
pub fn sign_size(m: &str, asc: f32, fs: f32) -> (f32, f32) {
    if m >= "\u{4}" {
        return (fs * 0.66, fs * 0.66);
    }
    let w = (((asc * 2. / 3.).floor() + 1.) / 2.).floor();
    (w + 2., w)
}

fn numeral(s: ListStyle, n: i32) -> String {
    let alpha = |base: u8| {
        let (mut v, mut s) = (n, vec![]);
        while v > 0 {
            s.push(base + ((v - 1) % 26) as u8);
            v = (v - 1) / 26;
        }
        s.reverse();
        String::from_utf8(s).unwrap_or_default()
    };
    match s {
        ListStyle::None => String::new(),
        ListStyle::Disc => "•".into(),
        ListStyle::Circle => "◦".into(),
        ListStyle::Square => "▪".into(),
        ListStyle::Shut => "▸".into(),
        ListStyle::Open => "▾".into(),
        ListStyle::Zero => format!("{n:02}"),
        ListStyle::LowerAlpha if n > 0 => alpha(b'a'),
        ListStyle::UpperAlpha if n > 0 => alpha(b'A'),
        ListStyle::LowerRoman if n > 0 => roman(n).to_lowercase(),
        ListStyle::UpperRoman if n > 0 => roman(n),
        ListStyle::Greek if n > 0 => {
            let (all, mut v, mut s) = (['α', 'β', 'γ', 'δ', 'ε', 'ζ', 'η', 'θ', 'ι', 'κ', 'λ', 'μ', 'ν', 'ξ', 'ο', 'π', 'ρ', 'σ', 'τ', 'υ', 'φ', 'χ', 'ψ', 'ω'], n - 1, vec![]);
            while v >= 0 {
                s.push(all[(v % 24) as usize]);
                v = v / 24 - 1;
            }
            s.into_iter().rev().collect()
        }
        _ => n.to_string(),
    }
}

fn roman(mut n: i32) -> String {
    let mut s = String::new();
    for (v, r) in [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")] {
        while n >= v {
            s += r;
            n -= v;
        }
    }
    s
}
