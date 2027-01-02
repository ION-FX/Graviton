//! Computed styles: one struct, one `apply` per property, and copy/interpolate helpers.
use super::anchor;
use super::parse::{split_comma, tokenize, trim, Decl, Tok};
use super::props as P;
use super::values::*;
use crate::dom::{Atom, BUILD, BELOW, MOVE, PAINT, SIZE};
use crate::gfx::forms::{self, Forms};
use std::cell::RefCell;
use std::rc::Rc;

macro_rules! kw {
    ($(#[$m:meta])* $name:ident { $($v:ident = $($s:literal)|+),+ $(,)? }) => {
        $(#[$m])* #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($v),+ }
        impl $name {
            pub fn parse(t: &Tok) -> Option<Self> {
                let Tok::Ident(i) = t else { return None };
                match i.to_ascii_lowercase().as_str() { $($($s)|+ => Some(Self::$v),)+ _ => None }
            }
            #[allow(unreachable_patterns)]
            pub fn css(self) -> &'static str {
                match self { $(Self::$v => [$($s),+][0]),+ }
            }
            #[allow(dead_code)]
            pub fn words(self) -> &'static [&'static str] {
                match self { $(Self::$v => &[$($s),+]),+ }
            }
        }
    };
}

kw!(Display {
    None = "none", Contents = "contents", Block = "block", Inline = "inline", InlineBlock = "inline-block", FlowRoot = "flow-root", Flex = "flex" | "-webkit-flex", InlineFlex = "inline-flex" | "-webkit-inline-flex",
    Grid = "grid", InlineGrid = "inline-grid", ListItem = "list-item", Table = "table", InlineTable = "inline-table", Row = "table-row",
    RowGroup = "table-row-group" | "table-header-group" | "table-footer-group", Cell = "table-cell", Caption = "table-caption", Col = "table-column" | "table-column-group",
    WebkitBox = "-webkit-box" | "-webkit-inline-box", Ruby = "ruby" | "ruby-base" | "ruby-text",
});
kw!(Position { Static = "static", Relative = "relative", Absolute = "absolute", Fixed = "fixed", Sticky = "sticky" });
kw!(Float { None = "none", Left = "left", Right = "right", Start = "inline-start", End = "inline-end" });
kw!(Clear { None = "none", Left = "left", Right = "right", Both = "both", Start = "inline-start", End = "inline-end" });
kw!(Overflow { Visible = "visible", Hidden = "hidden", Clip = "clip", Scroll = "scroll", Auto = "auto" | "overlay" });
kw!(Align {
    Normal = "normal" | "auto", Stretch = "stretch", Start = "start", End = "end", FlexStart = "flex-start", FlexEnd = "flex-end",
    Center = "center", Baseline = "baseline", Between = "space-between", Around = "space-around", Evenly = "space-evenly",
    // Only grids tell these from the ones that `plain` gives for them.
    Left = "left", Right = "right", SelfStart = "self-start", SelfEnd = "self-end", Last = "last baseline", SafeEnd = "safe end", SafeCenter = "safe center",
    AnchorCenter = "anchor-center",
});
impl Align {
    /// The closest one of those that every kind of box knows.
    pub fn plain(self) -> Align {
        match self {
            Align::Left | Align::SelfStart => Align::Start,
            Align::Right | Align::SelfEnd | Align::SafeEnd => Align::End,
            Align::Last => Align::Baseline,
            Align::SafeCenter | Align::AnchorCenter => Align::Center,
            a => a,
        }
    }
}
kw!(FlexDir { Row = "row", RowRev = "row-reverse", Col = "column", ColRev = "column-reverse" });
kw!(Wrap { No = "nowrap", Yes = "wrap", Rev = "wrap-reverse" });
kw!(TextAlign { Start = "start" | "match-parent", End = "end", Left = "left" | "-webkit-left", Right = "right" | "-webkit-right", Center = "center" | "-webkit-center", Justify = "justify" });
kw!(TextTransform { None = "none", Upper = "uppercase", Lower = "lowercase", Cap = "capitalize" });
kw!(BorderStyle { None = "none", Hidden = "hidden", Solid = "solid", Dashed = "dashed", Dotted = "dotted", Double = "double", Groove = "groove", Ridge = "ridge", Inset = "inset", Outset = "outset" });
kw!(Fit { Fill = "fill", Contain = "contain", Cover = "cover", None = "none", ScaleDown = "scale-down" });
kw!(BgBox { Border = "border-box", Padding = "padding-box", Content = "content-box", Text = "text" });
kw!(Skip { Visible = "visible", Auto = "auto", Hidden = "hidden" });
kw!(Compose { Add = "add" | "source-over", Subtract = "subtract" | "source-out", Intersect = "intersect" | "source-in", Exclude = "exclude" | "xor" });
kw!(Repeat { Yes = "repeat", No = "no-repeat", Space = "space", Round = "round" });
kw!(Cursor {
    Auto = "auto", Default = "default", Pointer = "pointer", Text = "text" | "vertical-text", Move = "move" | "all-scroll", Grab = "grab" | "-webkit-grab", Grabbing = "grabbing" | "-webkit-grabbing", NotAllowed = "not-allowed" | "no-drop",
    ColResize = "col-resize" | "ew-resize" | "e-resize" | "w-resize", RowResize = "row-resize" | "ns-resize" | "n-resize" | "s-resize", Wait = "wait" | "progress", Crosshair = "crosshair" | "cell",
    Help = "help", None = "none", Other = "nwse-resize" | "nesw-resize" | "ne-resize" | "nw-resize" | "se-resize" | "sw-resize" | "copy" | "alias" | "context-menu" | "zoom-in" | "zoom-out",
});
kw!(ListStyle { None = "none", Disc = "disc", Circle = "circle", Square = "square", Decimal = "decimal", Zero = "decimal-leading-zero", Shut = "disclosure-closed", Open = "disclosure-open", LowerAlpha = "lower-alpha" | "lower-latin", UpperAlpha = "upper-alpha" | "upper-latin", LowerRoman = "lower-roman", UpperRoman = "upper-roman", Greek = "lower-greek" });
kw!(WordBreak { Normal = "normal" | "auto-phrase", BreakAll = "break-all", KeepAll = "keep-all", BreakWord = "break-word" });
// `unicode-bidi`: how a box takes part in the order of the text around it.
kw!(Bidi { Normal = "normal", Embed = "embed", Isolate = "isolate" | "-webkit-isolate", Override = "bidi-override", IsolateOverride = "isolate-override" | "-webkit-isolate-override", Plaintext = "plaintext" | "-webkit-plaintext" });
kw!(OverflowWrap { Normal = "normal", BreakWord = "break-word", Anywhere = "anywhere" });
kw!(VAlign { Baseline = "baseline", Top = "top", Middle = "middle", Bottom = "bottom", TextTop = "text-top", TextBottom = "text-bottom", Sub = "sub", Super = "super", Centre = "-webkit-baseline-middle" });
kw!(Blend { Normal = "normal" | "plus-lighter" | "plus-darker", Multiply = "multiply", Screen = "screen", Overlay = "overlay", Darken = "darken", Lighten = "lighten", Difference = "difference", Exclusion = "exclusion", SoftLight = "soft-light", HardLight = "hard-light", ColorDodge = "color-dodge", ColorBurn = "color-burn", Hue = "hue", Saturation = "saturation", Color = "color", Luminosity = "luminosity" });

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    Mul(f32),
    Px(f32),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Rgba,
    pub inset: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum TOp {
    Translate(Len, Len),
    Scale(f32, f32),
    Rotate(f32),
    /// Around the horizontal or (`true`) the vertical axis, without perspective.
    Turn(bool, f32),
    Skew(f32, f32),
    Matrix([f32; 6]),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FOp {
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Saturate(f32),
    Grayscale(f32),
    Sepia(f32),
    Invert(f32),
    Hue(f32),
    Opacity(f32),
    Drop(Shadow),
    /// The `<filter>` with the id that `Atom::text` tells.
    Svg(u32),
}
#[derive(Clone, Debug, PartialEq)]
pub enum BgSize {
    Cover,
    Contain,
    Len(Len, Len),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Track {
    Len(Len),
    Fr(f32),
    MinMax(Rc<Track>, Rc<Track>),
    Fit(Len),
    /// `repeat(auto-fill | auto-fit, …)`; `true` for auto-fit.
    Auto(bool, Rc<Tracks>),
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Tracks {
    pub list: Vec<Track>,
    /// Line names: (name, zero-based line index).
    pub names: Vec<(Atom, usize)>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    Auto,
    Num(i32),
    Span(u32),
    /// The edge of an area, or else the first line with that name.
    Name(Atom),
    /// The line with that name that has this number.
    Nth(Atom, i32),
    /// As far as that many lines with the name.
    SpanTo(Atom, u32),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Str(Rc<str>),
    Attr(Atom),
    Img(Image),
    /// The name, what goes between the numbers of `counters()`, and their style.
    Counter(Atom, Option<Rc<str>>, ListStyle),
    /// Whether a quotation begins or ends, and whether that has a sign.
    Quote(bool, bool),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SvgPaint {
    None,
    Color(Rgba),
    Current,
    Url(Atom),
}
#[derive(Clone, Debug, PartialEq)]
pub enum ClipPath {
    None,
    Inset([Len; 4], Len),
    Circle(Option<Len>, (Len, Len)),
    Ellipse(Len, Len, (Len, Len)),
    Polygon(Rc<[(Len, Len)]>),
    Path(Rc<str>),
    Url(Atom),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub prop: Atom,
    pub dur: f32,
    pub delay: f32,
    pub ease: Easing,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub name: Atom,
    pub dur: f32,
    pub delay: f32,
    pub ease: Easing,
    pub count: f32,
    pub reverse: bool,
    pub alternate: bool,
    pub fill_fwd: bool,
    pub fill_back: bool,
    pub paused: bool,
}

pub type Radius = (Len, Len);

/// A part of a style that many styles have in common. Changing it makes a copy if it has to.
#[derive(Debug)]
pub struct Part<T>(Rc<T>);
impl<T> Part<T> {
    fn is(&self, o: &Part<T>) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}
impl<T: PartialEq> Part<T> {
    /// Becomes one with an equal part that was made lately.
    fn settle(&mut self, last: &mut Vec<Part<T>>) {
        if Rc::strong_count(&self.0) > 1 {
            return;
        }
        if let Some(i) = last.iter().position(|p| p.0 == self.0) {
            last[..=i].rotate_right(1);
            *self = last[0].clone();
        } else {
            last.truncate(23);
            last.insert(0, self.clone());
        }
    }
}
impl<T> Clone for Part<T> {
    fn clone(&self) -> Self {
        Part(self.0.clone())
    }
}
impl<T: PartialEq> PartialEq for Part<T> {
    fn eq(&self, o: &Self) -> bool {
        self.is(o) || self.0 == o.0
    }
}
impl<T> std::ops::Deref for Part<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
impl<T: Clone> std::ops::DerefMut for Part<T> {
    fn deref_mut(&mut self) -> &mut T {
        Rc::make_mut(&mut self.0)
    }
}

/// Fields of `More` and `Rare` read and write like fields of this.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    // ---- inherited ----
    pub color: Rgba,
    /// `color-scheme`, as it applies here: system colours are dark.
    pub dark: bool,
    pub font_family: Rc<[Rc<str>]>,
    pub font_size: f32,
    /// The size comes from pixels or the like, and not from the settings.
    pub fs_abs: bool,
    pub font_weight: u16,
    pub italic: bool,
    pub line_height: LineHeight,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub text_align: TextAlign,
    /// It is the `text-align` of old attributes, which also moves the blocks inside.
    pub align_kids: bool,
    pub text_indent: Len,
    pub text_transform: TextTransform,
    /// white-space split into collapse / wrap behaviour.
    pub ws_pre: bool,
    pub ws_lines: bool,
    pub ws_wrap: bool,
    /// `text-wrap: balance`: lines of about equal length.
    pub balance: bool,
    pub word_break: WordBreak,
    pub overflow_wrap: OverflowWrap,
    pub visible: bool,
    pub cursor: Cursor,
    pub list_style: ListStyle,
    pub list_inside: bool,
    pub pointer_events: bool,
    pub user_select: bool,
    pub border_collapse: bool,
    pub caption_bottom: bool,
    pub rtl: bool,
    pub zoom: f32,
    // ---- box ----
    pub display: Display,
    /// Author-specified display before blockification (abs. static position needs it).
    pub was_inline: bool,
    /// Which of the words for `display` it was, where others tell them apart.
    pub display_as: u8,
    /// The display that children see around them: with `display: contents`, that of the parent.
    pub outer: Display,
    pub bidi: Bidi,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    pub inset: [Len; 4],
    pub width: Len,
    pub height: Len,
    pub min_w: Len,
    pub min_h: Len,
    pub max_w: Len,
    pub max_h: Len,
    pub margin: [Len; 4],
    pub padding: [Len; 4],
    pub border_w: [f32; 4],
    pub border_s: [BorderStyle; 4],
    pub border_box: bool,
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub z: Option<i32>,
    pub aspect: Option<f32>,
    /// The numbers of the ratio as they were written.
    pub aspect_by: Option<[f32; 2]>,
    /// The natural ratio of a picture goes before `aspect`.
    pub aspect_auto: bool,
    /// Has the parent's value of a property that is not inherited by itself.
    pub takes: bool,
    pub vertical_align: VAlign,
    pub valign_len: Option<Len>,
    pub flex_dir: FlexDir,
    pub flex_wrap: Wrap,
    pub grow: f32,
    pub shrink: f32,
    pub basis: Len,
    pub order: i32,
    pub align_items: Align,
    pub align_self: Align,
    pub align_content: Align,
    pub justify_content: Align,
    pub justify_items: Align,
    pub justify_self: Align,
    pub row_gap: Len,
    pub col_gap: Len,
    pub text_overflow: bool,
    pub line_clamp: u32,
    pub table_fixed: bool,
    pub container: bool,
    /// `container-type: size`: its height does not come from what is inside either.
    pub container_high: bool,
    /// The bits of `hold` that `contain` names, and what `content-visibility` says. Ask `held`.
    pub contain: u8,
    pub skip: Skip,
    /// In the top layer: above everything else, and nothing around it matters.
    pub top: bool,
    pub appearance: bool,
    pub object_fit: Fit,
    pub scrollbar_none: bool,
    // ---- paint ----
    pub opacity: f32,
    pub bg_color: Rgba,
    pub outline_w: f32,
    pub outline_s: BorderStyle,
    pub blend: Blend,
    pub isolate: bool,
    pub deco_line: u8,
    /// What the properties that `will-change` names would do, as bits of `will`.
    pub will: u8,
    /// `backface-visibility: hidden`, and `transform-style: preserve-3d`.
    pub back_hidden: bool,
    pub deep: bool,
    /// Inherited too, but hardly ever set.
    pub ink: Part<Ink>,
    /// Decoration, which most boxes have none of.
    pub more: Part<More>,
}
/// Inherited properties of drawings and other special text.
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    pub border_spacing: (f32, f32),
    pub text_shadow: Rc<[Shadow]>,
    /// How many spaces wide, or how many pixels if it is below zero.
    pub tab_size: f32,
    pub forms: Forms,
    pub fill: SvgPaint,
    pub stroke: SvgPaint,
    pub stroke_width: Len,
    pub stroke_cap: u8,
    pub stroke_join: u8,
    pub stroke_miter: f32,
    pub stroke_dash: Rc<[f32]>,
    pub stroke_offset: f32,
    pub fill_opacity: f32,
    pub stroke_opacity: f32,
    pub fill_evenodd: bool,
    pub clip_evenodd: bool,
    /// `dominant-baseline`: 0 none, 1 middle, 2 central, 3 hanging, 4 top, 5 bottom.
    pub baseline: u8,
    pub pixelated: bool,
    pub text_anchor: u8,
    pub text_fill: Option<Rgba>,
    /// `-webkit-text-stroke`, and whether it is below the text itself.
    pub text_line: f32,
    pub text_line_c: Option<Rgba>,
    pub line_first: bool,
    pub accent: Option<Rgba>,
    /// `list-style-type: "→ "`.
    pub mark: Option<Rc<str>>,
    /// The signs around what is quoted, two for each level, or those of the language.
    pub quotes: Option<Rc<[Rc<str>]>>,
    /// Texts of properties that are only kept, or that say more than the fields here.
    pub kept: super::kept::Kept,
}
#[derive(Clone, Debug, PartialEq)]
pub struct More {
    /// `None` follows `color`.
    pub border_c: [Option<Rgba>; 4],
    pub radius: [Radius; 4],
    pub object_pos: (Len, Len),
    pub bg_image: Rc<[Option<Image>]>,
    pub bg_pos: Rc<[(Len, Len)]>,
    pub bg_size: Rc<[BgSize]>,
    pub bg_repeat: Rc<[(Repeat, Repeat)]>,
    pub bg_clip: Rc<[BgBox]>,
    pub bg_origin: Rc<[BgBox]>,
    pub bg_fixed: bool,
    pub shadow: Rc<[Shadow]>,
    pub outline_c: Option<Rgba>,
    pub outline_off: f32,
    pub transform: Rc<[TOp]>,
    pub translate: Option<(Len, Len)>,
    /// The axis, `z`, `x` or `y`, and the angle.
    pub rotate: Option<(u8, f32)>,
    pub scale: Option<(f32, f32)>,
    /// See `pivot`.
    pub origin: (Len, Len),
    /// `transform-box: fill-box`.
    pub fill_box: bool,
    /// A stroke as wide as if nothing was scaled.
    pub thin: bool,
    pub deco_color: Option<Rgba>,
    pub deco_style: BorderStyle,
    pub deco_thick: Option<f32>,
    pub deco_offset: Option<f32>,
    pub transition: Rc<[Transition]>,
    pub animation: Rc<[Animation]>,
    pub rare: Part<Rare>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Rare {
    pub grid_cols: Rc<Tracks>,
    pub grid_rows: Rc<Tracks>,
    pub auto_cols: Rc<[Track]>,
    pub auto_rows: Rc<[Track]>,
    pub grid_areas: Rc<[Vec<Atom>]>,
    pub grid_flow_col: bool,
    pub grid_dense: bool,
    pub grid_col: [Line; 2],
    pub grid_row: [Line; 2],
    pub columns: (Option<u32>, Len),
    pub content: Option<Rc<[Content]>>,
    pub counter_reset: Rc<[(Atom, i32)]>,
    pub counter_inc: Rc<[(Atom, i32)]>,
    pub container_name: Option<Atom>,
    pub mask_image: Rc<[Option<Image>]>,
    pub mask_pos: Rc<[(Len, Len)]>,
    pub mask_size: Rc<[BgSize]>,
    pub mask_repeat: Rc<[(Repeat, Repeat)]>,
    pub mask_clip: Rc<[BgBox]>,
    pub mask_origin: Rc<[BgBox]>,
    pub mask_comp: Rc<[Compose]>,
    pub filter: Rc<[FOp]>,
    pub backdrop: Rc<[FOp]>,
    pub clip_path: ClipPath,
    /// `clip: rect()`: top, right, bottom and left from the corner of the border box. `None` is `auto`.
    pub clip: Option<[Option<f32>; 4]>,
    pub stop_color: Rgba,
    pub stop_opacity: f32,
    pub drag_region: Option<bool>,
    pub perspective: Option<f32>,
    /// `contain-intrinsic-width` and `-height`: `auto`, and the length.
    pub blank: [(bool, Option<f32>); 2],
    /// `will-change` in words.
    pub will_text: Option<Rc<str>>,
    /// What other boxes may be placed by.
    pub anchors: Option<Rc<[anchor::Name]>>,
    pub anchor_scope: anchor::Scope,
    pub anchor_to: anchor::To,
    pub area: Option<anchor::Area>,
    pub tries: Option<Rc<[anchor::Try]>>,
    /// The same with what the rules say.
    pub spots: Option<Rc<[anchor::Spot]>>,
    pub try_order: anchor::Order,
    /// `position-visibility` as bits of `anchor`.
    pub sight: u8,
    /// The same as in `Ink` for what is not inherited.
    pub own: super::kept::Kept,
}
impl std::ops::Deref for Style {
    type Target = More;
    fn deref(&self) -> &More {
        &self.more
    }
}
impl std::ops::DerefMut for Style {
    fn deref_mut(&mut self) -> &mut More {
        &mut self.more
    }
}
impl std::ops::Deref for More {
    type Target = Rare;
    fn deref(&self) -> &Rare {
        &self.rare
    }
}
impl std::ops::DerefMut for More {
    fn deref_mut(&mut self) -> &mut Rare {
        &mut self.rare
    }
}

pub const UNDERLINE: u8 = 1;
pub const OVERLINE: u8 = 2;
pub const LINE_THROUGH: u8 = 4;

impl Default for Overflow {
    fn default() -> Self {
        Overflow::Visible
    }
}
impl Default for Style {
    /// Copies a shared instance, so that its (empty) lists are not allocated again every time.
    fn default() -> Self {
        thread_local!(static BASE: Style = Style::initial());
        BASE.with(|s| s.clone())
    }
}
impl Style {
    fn initial() -> Self {
        let z = || Len::ZERO;
        let r = || (Len::ZERO, Len::ZERO);
        let half = || (Len::Pct(0.5), Len::Pct(0.5));
        Style {
            color: Rgba::BLACK,
            dark: false,
            font_family: Rc::new(["serif".into()]),
            font_size: 16.,
            fs_abs: false,
            font_weight: 400,
            italic: false,
            line_height: LineHeight::Normal,
            letter_spacing: 0.,
            word_spacing: 0.,
            text_align: TextAlign::Start,
            align_kids: false,
            text_indent: z(),
            text_transform: TextTransform::None,
            ws_pre: false,
            ws_lines: false,
            ws_wrap: true,
            balance: false,
            word_break: WordBreak::Normal,
            overflow_wrap: OverflowWrap::Normal,
            visible: true,
            cursor: Cursor::Auto,
            list_style: ListStyle::Disc,
            list_inside: false,
            pointer_events: true,
            user_select: true,
            border_collapse: false,
            caption_bottom: false,
            rtl: false,
            zoom: 1.,
            display: Display::Inline,
            was_inline: true,
            display_as: 0,
            outer: Display::Inline,
            bidi: Bidi::Normal,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            inset: [Len::Auto, Len::Auto, Len::Auto, Len::Auto],
            width: Len::Auto,
            height: Len::Auto,
            min_w: Len::Auto,
            min_h: Len::Auto,
            max_w: Len::Auto,
            max_h: Len::Auto,
            margin: [z(), z(), z(), z()],
            padding: [z(), z(), z(), z()],
            border_w: [3.; 4],
            border_s: [BorderStyle::None; 4],
            border_box: false,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            z: None,
            aspect: None,
            aspect_by: None,
            aspect_auto: false,
            takes: false,
            vertical_align: VAlign::Baseline,
            valign_len: None,
            flex_dir: FlexDir::Row,
            flex_wrap: Wrap::No,
            grow: 0.,
            shrink: 1.,
            basis: Len::Auto,
            order: 0,
            align_items: Align::Normal,
            align_self: Align::Normal,
            align_content: Align::Normal,
            justify_content: Align::Normal,
            justify_items: Align::Normal,
            justify_self: Align::Normal,
            row_gap: Len::Auto,
            col_gap: Len::Auto,
            text_overflow: false,
            line_clamp: 0,
            table_fixed: false,
            container: false,
            container_high: false,
            contain: 0,
            skip: Skip::Visible,
            top: false,
            appearance: false,
            object_fit: Fit::Fill,
            scrollbar_none: false,
            opacity: 1.,
            bg_color: Rgba::CLEAR,
            outline_w: 3.,
            outline_s: BorderStyle::None,
            blend: Blend::Normal,
            isolate: false,
            deco_line: 0,
            will: 0,
            back_hidden: false,
            deep: false,
            ink: Part(Rc::new(Ink {
                border_spacing: (0., 0.),
                text_shadow: Rc::new([]),
                tab_size: 8.,
                forms: Forms::default(),
                fill: SvgPaint::Color(Rgba::BLACK),
                stroke: SvgPaint::None,
                stroke_width: Len::Px(1.),
                stroke_cap: 0,
                stroke_join: 0,
                stroke_miter: 4.,
                stroke_dash: Rc::new([]),
                stroke_offset: 0.,
                fill_opacity: 1.,
                stroke_opacity: 1.,
                fill_evenodd: false,
                clip_evenodd: false,
                baseline: 0,
                pixelated: false,
                text_anchor: 0,
                text_fill: None,
                text_line: 0.,
                text_line_c: None,
                line_first: false,
                accent: None,
                mark: None,
                quotes: None,
                kept: None,
            })),
            more: Part(Rc::new(More {
                border_c: [None; 4],
                radius: [r(), r(), r(), r()],
                object_pos: half(),
                bg_image: Rc::new([]),
                bg_pos: Rc::new([(Len::Pct(0.), Len::Pct(0.))]),
                bg_size: Rc::new([BgSize::Len(Len::Auto, Len::Auto)]),
                bg_repeat: Rc::new([(Repeat::Yes, Repeat::Yes)]),
                bg_clip: Rc::new([BgBox::Border]),
                bg_origin: Rc::new([BgBox::Padding]),
                bg_fixed: false,
                shadow: Rc::new([]),
                outline_c: None,
                outline_off: 0.,
                transform: Rc::new([]),
                translate: None,
                rotate: None,
                scale: None,
                origin: (Len::Auto, Len::Auto),
                fill_box: false,
                thin: false,
                deco_color: None,
                deco_style: BorderStyle::Solid,
                deco_thick: None,
                deco_offset: None,
                transition: Rc::new([]),
                animation: Rc::new([]),
                rare: Part(Rc::new(Rare {
                    grid_cols: Default::default(),
                    grid_rows: Default::default(),
                    auto_cols: Rc::new([]),
                    auto_rows: Rc::new([]),
                    grid_areas: Rc::new([]),
                    grid_flow_col: false,
                    grid_dense: false,
                    grid_col: [Line::Auto; 2],
                    grid_row: [Line::Auto; 2],
                    columns: (None, Len::Auto),
                    content: None,
                    counter_reset: Rc::new([]),
                    counter_inc: Rc::new([]),
                    container_name: None,
                    anchors: None,
                    anchor_scope: Default::default(),
                    anchor_to: Default::default(),
                    area: None,
                    tries: None,
                    spots: None,
                    try_order: Default::default(),
                    sight: anchor::VISIBLE,
                    mask_image: Rc::new([]),
                    mask_pos: Rc::new([(Len::Pct(0.), Len::Pct(0.))]),
                    mask_size: Rc::new([BgSize::Len(Len::Auto, Len::Auto)]),
                    mask_repeat: Rc::new([(Repeat::Yes, Repeat::Yes)]),
                    mask_clip: Rc::new([BgBox::Border]),
                    mask_origin: Rc::new([BgBox::Border]),
                    mask_comp: Rc::new([Compose::Add]),
                    filter: Rc::new([]),
                    backdrop: Rc::new([]),
                    clip_path: ClipPath::None,
                    clip: None,
                    stop_color: Rgba::BLACK,
                    stop_opacity: 1.,
                    drag_region: None,
                    perspective: None,
                    blank: [(false, None); 2],
                    will_text: None,
                    own: None,
                })),
            })),
        }
    }
}

/// Maps property names onto struct fields once; drives inherit/initial/unset and transitions.
macro_rules! prop_table {
    ($($($n:literal)|+ => [$($($f:tt).+ $([$i:literal])?),+]),+ $(,)?) => {
        fn copy_prop(d: &mut Style, s: &Style, p: &str) -> bool {
            match p { $($($n)|+ => { $(d.$($f).+ $([$i])? = s.$($f).+ $([$i])?.clone();)+ true })+ _ => false }
        }
        fn same_prop(d: &Style, s: &Style, p: &str) -> bool {
            match p { $($($n)|+ => $(d.$($f).+ $([$i])? == s.$($f).+ $([$i])?)&&+,)+ _ => true }
        }
    };
}
prop_table!(
    "color" => [color], "font-family" => [font_family], "font-size" => [font_size, fs_abs], "font-weight" => [font_weight], "font-style" => [italic],
    "font" => [font_family, font_size, fs_abs, font_weight, italic, line_height, ink.forms],
    "font-variant" => [ink.forms.ligatures, ink.forms.caps, ink.forms.numeric, ink.forms.east_asian, ink.forms.place], "font-variant-ligatures" => [ink.forms.ligatures], "font-variant-caps" => [ink.forms.caps],
    "font-variant-numeric" => [ink.forms.numeric], "font-variant-east-asian" => [ink.forms.east_asian], "font-variant-position" => [ink.forms.place], "font-feature-settings" | "-webkit-font-feature-settings" => [ink.forms.feats],
    "font-variation-settings" => [ink.forms.axes], "font-stretch" => [ink.forms.wide], "font-kerning" => [ink.forms.no_kern], "font-optical-sizing" => [ink.forms.no_size], "-webkit-locale" => [ink.forms.arabic],
     "line-height" => [line_height], "letter-spacing" => [letter_spacing], "word-spacing" => [word_spacing],
    "text-align" => [text_align, align_kids], "text-indent" => [text_indent], "text-transform" => [text_transform], "white-space" => [ws_pre, ws_lines, ws_wrap],
    "white-space-collapse" => [ws_pre, ws_lines], "text-wrap" => [ws_wrap, balance], "text-wrap-mode" => [ws_wrap], "text-wrap-style" => [balance], "word-break" => [word_break], "overflow-wrap" | "word-wrap" => [overflow_wrap],
    "visibility" => [visible], "cursor" => [cursor], "list-style-type" => [list_style, ink.mark], "quotes" => [ink.quotes], "list-style-position" => [list_inside], "list-style" => [list_style, ink.mark, list_inside],
    "pointer-events" => [pointer_events], "user-select" | "-webkit-user-select" => [user_select], "border-collapse" => [border_collapse], "caption-side" => [caption_bottom], "border-spacing" => [ink.border_spacing],
    "direction" => [rtl], "unicode-bidi" => [bidi], "text-shadow" => [ink.text_shadow], "tab-size" => [ink.tab_size], "fill" => [ink.fill], "stroke" => [ink.stroke], "stroke-width" => [ink.stroke_width],
    "stroke-linecap" => [ink.stroke_cap], "stroke-linejoin" => [ink.stroke_join], "stroke-miterlimit" => [ink.stroke_miter], "stroke-dasharray" => [ink.stroke_dash], "stroke-dashoffset" => [ink.stroke_offset],
    "fill-opacity" => [ink.fill_opacity], "stroke-opacity" => [ink.stroke_opacity], "fill-rule" => [ink.fill_evenodd], "text-anchor" => [ink.text_anchor], "-webkit-text-fill-color" => [ink.text_fill], "-webkit-text-stroke" => [ink.text_line, ink.text_line_c],
    "-webkit-text-stroke-width" => [ink.text_line], "-webkit-text-stroke-color" => [ink.text_line_c], "paint-order" => [ink.line_first], "accent-color" => [ink.accent], "color-scheme" => [dark],
    "display" => [display, was_inline, display_as], "position" => [position], "float" => [float], "clear" => [clear], "inset" => [inset], "inset-inline" => [inset[1], inset[3]], "inset-block" => [inset[0], inset[2]], "top" | "inset-block-start" => [inset[0]], "right" | "inset-inline-end" => [inset[1]],
    "bottom" | "inset-block-end" => [inset[2]], "left" | "inset-inline-start" => [inset[3]], "width" | "inline-size" => [width], "height" | "block-size" => [height],
    "min-width" | "min-inline-size" => [min_w], "min-height" | "min-block-size" => [min_h], "max-width" | "max-inline-size" => [max_w], "max-height" | "max-block-size" => [max_h],
    "margin" => [margin], "margin-top" | "margin-block-start" => [margin[0]], "margin-right" | "margin-inline-end" => [margin[1]], "margin-bottom" | "margin-block-end" => [margin[2]], "margin-left" | "margin-inline-start" => [margin[3]],
    "margin-inline" => [margin[1], margin[3]], "margin-block" => [margin[0], margin[2]],
    "padding" => [padding], "padding-top" | "padding-block-start" => [padding[0]], "padding-right" | "padding-inline-end" => [padding[1]], "padding-bottom" | "padding-block-end" => [padding[2]], "padding-left" | "padding-inline-start" => [padding[3]],
    "padding-inline" => [padding[1], padding[3]], "padding-block" => [padding[0], padding[2]],
    "border" => [border_w, border_s, border_c], "border-width" => [border_w], "border-style" => [border_s], "border-color" => [border_c],
    "border-top" | "border-block-start" => [border_w[0], border_s[0], border_c[0]], "border-right" | "border-inline-end" => [border_w[1], border_s[1], border_c[1]], "border-bottom" | "border-block-end" => [border_w[2], border_s[2], border_c[2]], "border-left" | "border-inline-start" => [border_w[3], border_s[3], border_c[3]],
    "border-top-width" | "border-block-start-width" => [border_w[0]], "border-right-width" | "border-inline-end-width" => [border_w[1]], "border-bottom-width" | "border-block-end-width" => [border_w[2]], "border-left-width" | "border-inline-start-width" => [border_w[3]],
    "border-top-style" | "border-block-start-style" => [border_s[0]], "border-right-style" | "border-inline-end-style" => [border_s[1]], "border-bottom-style" | "border-block-end-style" => [border_s[2]], "border-left-style" | "border-inline-start-style" => [border_s[3]],
    "border-top-color" | "border-block-start-color" => [border_c[0]], "border-right-color" | "border-inline-end-color" => [border_c[1]], "border-bottom-color" | "border-block-end-color" => [border_c[2]], "border-left-color" | "border-inline-start-color" => [border_c[3]],
    "border-inline" => [border_w[1], border_s[1], border_c[1], border_w[3], border_s[3], border_c[3]], "border-block" => [border_w[0], border_s[0], border_c[0], border_w[2], border_s[2], border_c[2]],
    "border-inline-width" => [border_w[1], border_w[3]], "border-inline-style" => [border_s[1], border_s[3]], "border-inline-color" => [border_c[1], border_c[3]],
    "border-block-width" => [border_w[0], border_w[2]], "border-block-style" => [border_s[0], border_s[2]], "border-block-color" => [border_c[0], border_c[2]],
    "border-radius" => [radius], "border-top-left-radius" | "border-start-start-radius" => [radius[0]], "border-top-right-radius" | "border-start-end-radius" => [radius[1]],
    "border-bottom-right-radius" | "border-end-end-radius" => [radius[2]], "border-bottom-left-radius" | "border-end-start-radius" => [radius[3]],
    "box-sizing" => [border_box], "overflow" => [overflow_x, overflow_y], "overflow-x" => [overflow_x], "overflow-y" => [overflow_y], "z-index" => [z], "aspect-ratio" => [aspect, aspect_auto, aspect_by],
    "vertical-align" => [vertical_align, valign_len], "flex-direction" => [flex_dir], "flex-wrap" => [flex_wrap], "flex-flow" => [flex_dir, flex_wrap], "flex" => [grow, shrink, basis], "flex-grow" => [grow], "flex-shrink" => [shrink], "flex-basis" => [basis],
    "order" => [order], "align-items" => [align_items], "align-self" => [align_self], "align-content" => [align_content], "justify-content" => [justify_content], "justify-items" => [justify_items], "justify-self" => [justify_self],
    "place-items" => [align_items, justify_items], "place-content" => [align_content, justify_content], "place-self" => [align_self, justify_self],
    "gap" | "grid-gap" => [row_gap, col_gap], "row-gap" | "grid-row-gap" => [row_gap], "column-gap" | "grid-column-gap" => [col_gap], "grid-template-columns" => [grid_cols], "grid-template-rows" => [grid_rows], "grid-template-areas" => [grid_areas],
    "grid-auto-columns" => [auto_cols], "grid-auto-rows" => [auto_rows], "grid-auto-flow" => [grid_flow_col, grid_dense], "grid-column" => [grid_col], "grid-row" => [grid_row],
    "grid-area" => [grid_row, grid_col], "grid-column-start" => [grid_col[0]], "grid-column-end" => [grid_col[1]], "grid-row-start" => [grid_row[0]], "grid-row-end" => [grid_row[1]],
    "grid-template" => [grid_rows, grid_cols, grid_areas], "grid" => [grid_rows, grid_cols, grid_areas, auto_rows, auto_cols, grid_flow_col, grid_dense],
    "text-overflow" => [text_overflow], "-webkit-line-clamp" => [line_clamp], "content" => [content], "object-fit" => [object_fit], "object-position" => [object_pos],
    "opacity" => [opacity], "background-color" => [bg_color], "background-image" => [bg_image], "background-position" => [bg_pos], "background-size" => [bg_size], "background-repeat" => [bg_repeat],
    "background" => [bg_color, bg_image, bg_pos, bg_size, bg_repeat, bg_clip, bg_origin, bg_fixed], "background-clip" | "-webkit-background-clip" => [bg_clip], "background-origin" => [bg_origin], "background-attachment" => [bg_fixed],
    "mask" | "-webkit-mask" => [mask_image, mask_pos, mask_size, mask_repeat, mask_clip, mask_origin, mask_comp], "mask-image" | "-webkit-mask-image" => [mask_image], "mask-position" | "-webkit-mask-position" => [mask_pos],
    "mask-size" | "-webkit-mask-size" => [mask_size], "mask-repeat" | "-webkit-mask-repeat" => [mask_repeat],
    "box-shadow" | "-webkit-box-shadow" => [shadow], "outline" => [outline_w, outline_s, outline_c], "outline-color" => [outline_c], "outline-width" => [outline_w], "outline-style" => [outline_s], "outline-offset" => [outline_off],
    "transform" | "-webkit-transform" => [transform], "translate" => [translate], "rotate" => [rotate], "scale" => [scale], "transform-origin" | "-webkit-transform-origin" => [origin], "filter" | "-webkit-filter" => [filter], "backdrop-filter" => [backdrop],
    "clip-path" | "-webkit-clip-path" => [clip_path], "clip" => [clip], "mix-blend-mode" => [blend], "isolation" => [isolate], "text-decoration-line" => [deco_line], "text-decoration-color" => [deco_color], "text-decoration" => [deco_line, deco_color, deco_style, deco_thick],
    "text-decoration-style" => [deco_style], "text-decoration-thickness" => [deco_thick], "text-underline-offset" => [deco_offset], "table-layout" => [table_fixed],
    "transition" | "-webkit-transition" | "transition-duration" => [transition], "animation" | "-webkit-animation" | "animation-name" => [animation], "appearance" | "-webkit-appearance" => [appearance], "zoom" => [zoom], "columns" => [columns], "column-count" => [columns.0], "column-width" => [columns.1],
    "counter-reset" => [counter_reset], "counter-increment" => [counter_inc], "container-type" => [container, container_high], "container-name" => [container_name], "container" => [container, container_high, container_name],
    "contain" => [contain], "content-visibility" => [skip], "contain-intrinsic-size" => [blank], "contain-intrinsic-width" | "contain-intrinsic-inline-size" => [blank[0]], "contain-intrinsic-height" | "contain-intrinsic-block-size" => [blank[1]],
    "perspective" | "-webkit-perspective" => [perspective],
    "stop-color" => [stop_color], "stop-opacity" => [stop_opacity], "will-change" => [will, will_text],
    "clip-rule" => [ink.clip_evenodd], "dominant-baseline" | "alignment-baseline" => [ink.baseline], "image-rendering" => [ink.pixelated], "vector-effect" => [thin], "transform-box" => [fill_box],
    "anchor-name" => [anchors], "anchor-scope" => [anchor_scope], "position-anchor" => [anchor_to], "position-area" => [area], "position-try-fallbacks" => [tries], "position-try-order" => [try_order],
    "position-try" => [tries, try_order], "position-visibility" => [sight],
);

pub fn is_inherited(p: &str) -> bool {
    matches!(
        p,
        "color" | "font-family" | "font-size" | "font-weight" | "font-style" | "font" | "font-variant" | "font-variant-ligatures" | "font-variant-caps" | "font-variant-numeric" | "font-variant-east-asian" | "font-variant-position"
            | "font-feature-settings" | "-webkit-font-feature-settings" | "font-variation-settings" | "font-stretch" | "font-kerning" | "font-optical-sizing" | "-webkit-locale" | "line-height" | "letter-spacing" | "word-spacing" | "text-align" | "text-indent" | "text-transform" | "white-space" | "white-space-collapse"
            | "text-wrap" | "text-wrap-mode" | "text-wrap-style" | "word-break" | "overflow-wrap" | "word-wrap" | "visibility" | "cursor" | "list-style-type" | "list-style-position" | "list-style" | "pointer-events" | "border-collapse"
            | "border-spacing" | "direction" | "text-shadow" | "tab-size" | "quotes" | "fill" | "stroke" | "stroke-width" | "stroke-linecap" | "stroke-linejoin" | "stroke-miterlimit" | "stroke-dasharray" | "stroke-dashoffset"
            | "fill-opacity" | "stroke-opacity" | "fill-rule" | "text-anchor" | "-webkit-text-fill-color" | "-webkit-text-stroke" | "-webkit-text-stroke-width" | "-webkit-text-stroke-color" | "paint-order" | "accent-color" | "color-scheme" | "user-select" | "-webkit-user-select"
            | "clip-rule" | "dominant-baseline" | "image-rendering" | "caption-side"
    ) || super::kept::rule(p).is_some_and(|r| r.inherited)
}

/// Properties recognised but intentionally without effect.
pub fn is_ignored(p: &str) -> bool {
    matches!(
        p,
        "-webkit-font-smoothing" | "-moz-osx-font-smoothing" | "-webkit-tap-highlight-color" | "-webkit-text-size-adjust" | "text-size-adjust" | "-moz-appearance"
    )
}

/// `font-stretch`: how many tenths of a percent wider than normal.
pub fn stretch(t: &Tok) -> Option<i16> {
    const NAMES: [(&str, i16); 9] = [
        ("ultra-condensed", -500),
        ("extra-condensed", -375),
        ("condensed", -250),
        ("semi-condensed", -125),
        ("normal", 0),
        ("semi-expanded", 125),
        ("expanded", 250),
        ("extra-expanded", 500),
        ("ultra-expanded", 1000),
    ];
    match t {
        Tok::Pct(p) if *p >= 0. => Some((*p * 10. - 1000.).round().min(30_000.) as i16),
        t => NAMES.iter().find(|n| t.is_ident(n.0)).map(|n| n.1),
    }
}
/// The bit of a word in a list of those of `font-variant`.
fn one_of(t: &[&Tok], l: &forms::Words) -> Option<u16> {
    l.iter().position(|w| t[0].is_ident(w.0)).map(|i| 1 << i)
}
/// Some of the words of a list, where none rules out another.
fn set_of(t: &[&Tok], l: &forms::Words) -> Option<u16> {
    if let [t] = t {
        if t.is_ident("normal") {
            return Some(0);
        }
    }
    let (mut out, mut seen) = (0, 0u32);
    for t in t {
        let i = l.iter().position(|w| t.is_ident(w.0))?;
        if seen >> l[i].1 & 1 != 0 {
            return None;
        }
        seen |= 1 << l[i].1;
        out |= 1 << i;
    }
    (out != 0).then_some(out)
}
/// `"name" value, …` or `normal`.
#[allow(clippy::type_complexity)]
fn named(t: &[Tok], val: impl Fn(Option<&Tok>) -> Option<u32>) -> Option<Option<Rc<[(forms::Name, u32)]>>> {
    if let [t] = trim(t) {
        if t.is_ident("normal") {
            return Some(None);
        }
    }
    let one = |t: &[Tok]| {
        let w = words(t);
        let (Tok::Str(name), v, 1..=2) = (*w.first()?, w.get(1).copied(), w.len()) else { return None };
        let name: forms::Name = name.as_bytes().try_into().ok().filter(|n: &forms::Name| n.iter().all(|c| (0x20..0x7f).contains(c)))?;
        Some((name, val(v)?))
    };
    split_comma(t).into_iter().map(one).collect::<Option<Vec<_>>>().map(|l| Some(l.into()))
}

/// The parts of a value between spaces. Nearly always there are few.
struct Words<'a> {
    n: usize,
    few: [&'a Tok; 4],
    all: Vec<&'a Tok>,
}
impl<'a> std::ops::Deref for Words<'a> {
    type Target = [&'a Tok];
    fn deref(&self) -> &[&'a Tok] {
        if self.n <= 4 { &self.few[..self.n] } else { &self.all }
    }
}
/// What `contain` holds together.
pub mod hold {
    pub const SIZE: u8 = 1;
    pub const INLINE: u8 = 2;
    pub const LAYOUT: u8 = 4;
    pub const STYLE: u8 = 8;
    pub const PAINT: u8 = 16;
}
/// What is there already for a property that will change: a stacking context (of a box, not of
/// a part of a line), and the place that fixed and absolute boxes inside count from.
pub mod will {
    pub const STACK: u8 = 1;
    pub const BOX: u8 = 2;
    pub const HOLD: u8 = 4;
    pub const HOLD_BOX: u8 = 8;
    pub const HOLD_ABS: u8 = 16;

    pub fn of(name: &str) -> u8 {
        match name.to_ascii_lowercase().as_str() {
            "opacity" | "clip-path" | "-webkit-clip-path" | "mask" | "mask-image" | "-webkit-mask" | "-webkit-mask-image" | "mix-blend-mode" | "isolation" | "view-transition-name" => STACK,
            "position" => STACK | HOLD_ABS,
            "filter" | "-webkit-filter" | "backdrop-filter" | "-webkit-backdrop-filter" => STACK | HOLD,
            "transform" | "-webkit-transform" | "translate" | "rotate" | "scale" | "offset-path" | "perspective" | "-webkit-perspective" | "transform-style" | "-webkit-transform-style" | "contain" => BOX | HOLD_BOX,
            _ => 0,
        }
    }
}
fn containment(w: &[&Tok]) -> Option<u8> {
    use hold::*;
    match w {
        [t] if t.is_ident("none") => return Some(0),
        [t] if t.is_ident("strict") => return Some(SIZE | LAYOUT | STYLE | PAINT),
        [t] if t.is_ident("content") => return Some(LAYOUT | STYLE | PAINT),
        _ => {}
    }
    let mut m = 0;
    for t in w {
        let bit = [("size", SIZE), ("inline-size", INLINE), ("layout", LAYOUT), ("style", STYLE), ("paint", PAINT)].iter().find(|k| t.is_ident(k.0))?.1;
        // Nothing twice, and only one of the sizes.
        if m & if bit <= INLINE { SIZE | INLINE } else { bit } != 0 {
            return None;
        }
        m |= bit;
    }
    Some(m)
}
/// One `contain-intrinsic-*` size from `w[i]` on, and where the next one starts.
fn blank(w: &[&Tok], i: usize, cx: &Cx) -> Option<((bool, Option<f32>), usize)> {
    let auto = w.get(i)?.is_ident("auto");
    let i = i + auto as usize;
    let t = w.get(i)?;
    Some(((auto, if t.is_ident("none") { None } else { Some(length_px(t, cx).filter(|v| *v >= 0.)?) }), i + 1))
}

fn words(t: &[Tok]) -> Words<'_> {
    let mut w = Words { n: 0, few: [&Tok::Ws; 4], all: vec![] };
    for t in t.iter().filter(|t| !matches!(t, Tok::Ws)) {
        if let Some(o) = w.few.get_mut(w.n) {
            *o = t;
        } else {
            if w.n == 4 {
                w.all.extend(w.few);
            }
            w.all.push(t);
        }
        w.n += 1;
    }
    w
}

/// Properties whose value cannot have several parts, so that `color: red 1` is wrong.
fn one_word(p: u32) -> bool {
    matches!(
        p,
        P::color | P::background_color | P::position | P::float | P::clear | P::top | P::right | P::bottom | P::left | P::width | P::height | P::min_width | P::min_height | P::max_width | P::max_height | P::margin_top | P::margin_right
            | P::margin_bottom | P::margin_left | P::padding_top | P::padding_right | P::padding_bottom | P::padding_left | P::border_top_width | P::border_right_width | P::border_bottom_width | P::border_left_width
            | P::border_top_style | P::border_right_style | P::border_bottom_style | P::border_left_style | P::border_top_color | P::border_right_color | P::border_bottom_color | P::border_left_color | P::box_sizing | P::overflow_x
            | P::overflow_y | P::z_index | P::flex_direction | P::flex_wrap | P::flex_grow | P::flex_shrink | P::flex_basis | P::order | P::row_gap | P::column_gap | P::font_size | P::font_weight | P::line_height | P::letter_spacing
            | P::word_spacing | P::text_align | P::visibility | P::opacity | P::object_fit | P::pointer_events | P::vertical_align | P::block_size | P::inline_size | P::min_block_size | P::max_block_size | P::min_inline_size
            | P::max_inline_size | P::inset_block_start | P::inset_block_end | P::inset_inline_start | P::inset_inline_end | P::margin_block_start | P::margin_block_end | P::margin_inline_start | P::margin_inline_end
            | P::padding_block_start | P::padding_block_end | P::padding_inline_start | P::padding_inline_end | P::border_block_start_width | P::border_block_end_width | P::border_inline_start_width | P::border_inline_end_width
            | P::border_block_start_style | P::border_block_end_style | P::border_inline_start_style | P::border_inline_end_style | P::border_block_start_color | P::border_block_end_color | P::border_inline_start_color
            | P::border_inline_end_color | P::outline_width | P::outline_offset | P::outline_color | P::accent_color | P::stop_color | P::stop_opacity | P::fill_opacity | P::stroke_opacity | P::stroke_width | P::stroke_dashoffset
            | P::webkit_text_fill_color | P::webkit_text_stroke_width | P::webkit_text_stroke_color | P::perspective | P::content_visibility | P::overflow_block | P::overflow_inline | P::mix_blend_mode | P::overflow_wrap | P::clip | P::text_decoration_color | P::unicode_bidi | P::word_break
    )
}

/// Reads 1–4 values and expands them like `four`.
fn sides<T: Clone>(w: &[&Tok], f: impl Fn(&Tok) -> Option<T>) -> Option<[T; 4]> {
    let a = f(w.first()?)?;
    let b = w.get(1).map_or(Some(a.clone()), |t| f(t))?;
    let c = w.get(2).map_or(Some(a.clone()), |t| f(t))?;
    let d = w.get(3).map_or(Some(b.clone()), |t| f(t))?;
    (w.len() <= 4).then_some([a, b, c, d])
}
/// Expands 1–4 values to top/right/bottom/left.
fn four<T: Clone>(v: &[T]) -> Option<[T; 4]> {
    let g = |i: usize| v[i].clone();
    match v.len() {
        1 => Some([g(0), g(0), g(0), g(0)]),
        2 => Some([g(0), g(1), g(0), g(1)]),
        3 => Some([g(0), g(1), g(2), g(1)]),
        4 => Some([g(0), g(1), g(2), g(3)]),
        _ => None,
    }
}

fn border_width(t: &Tok, cx: &Cx) -> Option<f32> {
    match t {
        t if t.is_ident("thin") => Some(1.),
        t if t.is_ident("medium") => Some(3.),
        t if t.is_ident("thick") => Some(5.),
        // Hairlines never vanish.
        t if negative(t) => None,
        t => length_px(t, cx).map(|w| if w > 0. { w.floor().max(1.) } else { 0. }),
    }
}

fn shadows(t: &[Tok], cx: &Cx) -> Option<Rc<[Shadow]>> {
    let w = words(t);
    if matches!(w[..], [t] if t.is_ident("none")) {
        return Some(Rc::new([]));
    }
    split_comma(t).into_iter().map(|s| shadow(s, cx)).collect::<Option<Vec<_>>>().map(|v| v.into_iter().filter(|s| s.color.a > 0.).collect())
}
fn shadow(t: &[Tok], cx: &Cx) -> Option<Shadow> {
    let (mut l, mut c, mut inset) = (vec![], cx.color, false);
    for t in words(t).iter().copied() {
        if t.is_ident("inset") {
            inset = true;
        } else if let Some(p) = length_px(t, cx) {
            l.push(p);
        } else {
            c = color(t, cx)?;
        }
    }
    (2..=4).contains(&l.len()).then(|| Shadow { x: l[0], y: l[1], blur: l.get(2).copied().unwrap_or(0.), spread: l.get(3).copied().unwrap_or(0.), color: c, inset })
}

fn filters(t: &[Tok], cx: &Cx) -> Option<Rc<[FOp]>> {
    let w = words(t);
    if matches!(w[..], [t] if t.is_ident("none")) {
        return Some(Rc::new([]));
    }
    let mut out = vec![];
    for t in w.iter().copied() {
        if let Tok::Url(u) = t {
            out.extend(u.strip_prefix('#').map(|u| FOp::Svg(Atom::new(u).raw())));
            continue;
        }
        let Tok::Func(n, a) = t else { return None };
        let a = trim(a);
        let amt = |d: f32| if a.is_empty() { Some(d) } else { num_or_pct(&a[0], cx) };
        out.push(match &**n {
            "blur" => FOp::Blur(if a.is_empty() { 0. } else { length_px(&a[0], cx)? }),
            "brightness" => FOp::Brightness(amt(1.)?),
            "contrast" => FOp::Contrast(amt(1.)?),
            "saturate" => FOp::Saturate(amt(1.)?),
            "grayscale" => FOp::Grayscale(amt(1.)?.min(1.)),
            "sepia" => FOp::Sepia(amt(1.)?.min(1.)),
            "invert" => FOp::Invert(amt(1.)?.min(1.)),
            "opacity" => FOp::Opacity(amt(1.)?.min(1.)),
            "hue-rotate" => FOp::Hue(if a.is_empty() { 0. } else { angle(&a[0], cx)? }),
            "drop-shadow" => FOp::Drop(shadow(a, cx)?),
            _ => return None,
        });
    }
    Some(out.into())
}

fn transforms(t: &[Tok], cx: &Cx) -> Option<Rc<[TOp]>> {
    let w = words(t);
    if matches!(w[..], [t] if t.is_ident("none")) {
        return Some(Rc::new([]));
    }
    let mut out = vec![];
    for t in w.iter().copied() {
        let Tok::Func(n, a) = t else { return None };
        let v = split_comma(a);
        let l = |i: usize| v.get(i).map_or(Some(Len::ZERO), |t| length(t.first()?, cx).or_else(|| number(&t[0], cx).map(Len::Px)));
        let n1 = |i: usize, d: f32| v.get(i).map_or(Some(d), |t| num_or_pct(t.first()?, cx));
        let an = |i: usize| v.get(i).map_or(Some(0.), |t| angle(t.first()?, cx).or_else(|| number(&t[0], cx)));
        if &**n == "rotate" && v.len() == 3 {
            // SVG's rotate(angle cx cy)
            let (x, y) = (l(1)?.px(0.), l(2)?.px(0.));
            out.extend([TOp::Translate(Len::Px(x), Len::Px(y)), TOp::Rotate(an(0)?), TOp::Translate(Len::Px(-x), Len::Px(-y))]);
            continue;
        }
        out.push(match &**n {
            "translate" | "translate3d" => TOp::Translate(l(0)?, l(1)?),
            "translatex" => TOp::Translate(l(0)?, Len::ZERO),
            "translatey" => TOp::Translate(Len::ZERO, l(0)?),
            "scale" | "scale3d" => TOp::Scale(n1(0, 1.)?, n1(1, n1(0, 1.)?)?),
            "scalex" => TOp::Scale(n1(0, 1.)?, 1.),
            "scaley" => TOp::Scale(1., n1(0, 1.)?),
            "rotate" | "rotatez" => {
                TOp::Rotate(an(0)?)
            }
            // Flat projection of 3D rotations: foreshortening only.
            "rotatex" => TOp::Turn(false, an(0)?),
            "rotatey" => TOp::Turn(true, an(0)?),
            "rotate3d" => match (n1(0, 0.)?, n1(1, 0.)?, n1(2, 0.)?, an(3)?) {
                (0., 0., z, a) => TOp::Rotate(a * z.signum()),
                (x, y, _, a) => TOp::Turn(y.abs() > x.abs(), a),
            },
            "skew" => TOp::Skew(an(0)?, an(1)?),
            "skewx" => TOp::Skew(an(0)?, 0.),
            "skewy" => TOp::Skew(0., an(0)?),
            "matrix" => {
                let m: Vec<f32> = (0..6).map(|i| n1(i, 0.)).collect::<Option<_>>()?;
                TOp::Matrix([m[0], m[1], m[2], m[3], m[4], m[5]])
            }
            "matrix3d" => {
                let m: Vec<f32> = (0..16).map(|i| n1(i, 0.)).collect::<Option<_>>()?;
                TOp::Matrix([m[0], m[1], m[4], m[5], m[12], m[13]])
            }
            // No depth here, but even an identity transform makes a stacking context.
            "translatez" | "perspective" | "scalez" => TOp::Translate(Len::ZERO, Len::ZERO),
            _ => return None,
        });
    }
    Some(out.into())
}

/// SVG `transform` attributes separate arguments with spaces or commas.
pub fn svg_transform(s: &str, cx: &Cx) -> Rc<[TOp]> {
    let toks: Vec<Tok> = tokenize(s)
        .into_iter()
        .filter_map(|t| match t {
            Tok::Func(n, a) => {
                let mut v = vec![];
                for t in a.iter().filter(|t| !matches!(t, Tok::Ws | Tok::Comma)) {
                    if !v.is_empty() {
                        v.push(Tok::Comma);
                    }
                    v.push(t.clone());
                }
                Some(Tok::Func(n, v.into()))
            }
            Tok::Comma => None,
            t => Some(t),
        })
        .collect();
    transforms(&toks, cx).unwrap_or_else(|| Rc::new([]))
}

/// How many lines a grid has at most, from the first one on and before it. Other browsers have a limit too, and
/// `span 9999` is a way to say "all".
const MAX_LINES: i32 = 10000;

fn track(t: &Tok, cx: &Cx) -> Option<Track> {
    match t {
        Tok::Dim(n, u) if &**u == "fr" => Some(Track::Fr(*n)).filter(|_| *n >= 0.),
        Tok::Func(n, a) if &**n == "minmax" => {
            let p = split_comma(a);
            let [a, b] = p[..] else { return None };
            let side = |t: &[Tok]| match words(t)[..] {
                [t] if !matches!(t, Tok::Func(n, _) if matches!(&**n, "minmax" | "fit-content")) => track(t, cx),
                _ => None,
            };
            // Only the largest size can be a share of the room.
            Some(Track::MinMax(Rc::new(side(a).filter(|t| !matches!(t, Track::Fr(_)))?), Rc::new(side(b)?)))
        }
        Tok::Func(n, a) if &**n == "fit-content" => Some(Track::Fit(length(trim(a).first()?, cx)?)),
        t if ["none", "fit-content", "stretch"].iter().any(|k| t.is_ident(k)) || negative(t) => None,
        t => size(t, cx).map(Track::Len),
    }
}
/// Whether the size does not depend on what is in the track, which others need that fill the room.
fn fixed_track(t: &Track) -> bool {
    match t {
        Track::Len(l) => !matches!(l, Len::Auto | Len::MinContent | Len::MaxContent | Len::FitContent),
        Track::MinMax(a, b) => fixed_track(a) || fixed_track(b),
        _ => false,
    }
}
fn line_names(t: &[Tok]) -> Option<Vec<Atom>> {
    let l: Option<Vec<Atom>> = words(t).iter().map(|t| if let Tok::Ident(i) = t { Some(Atom::new(i)) } else { None }).collect();
    // These words have a meaning of their own.
    l.filter(|l| !l.iter().any(|a| ["auto", "span", "default", "inherit", "initial", "unset", "revert", "revert-layer"].iter().any(|k| a.as_str().eq_ignore_ascii_case(k))))
}

fn tracks(t: &[Tok], cx: &Cx) -> Option<Tracks> {
    let mut out = Tracks::default();
    // `subgrid` is not known, and pages can ask for that.
    if matches!(words(t)[..], [t] if t.is_ident("none")) {
        return Some(out);
    }
    fn go(t: &[Tok], cx: &Cx, out: &mut Tracks) -> Option<()> {
        let mut named = false;
        for t in t.iter().filter(|t| **t != Tok::Ws) {
            // All names of a line are in one pair of brackets.
            if std::mem::replace(&mut named, matches!(t, Tok::Square(_))) && named {
                return None;
            }
            match t {
                Tok::Square(n) => {
                    let at = out.list.len();
                    out.names.extend(line_names(n)?.into_iter().map(|n| (n, at)));
                }
                Tok::Func(n, a) if &**n == "repeat" => {
                    let i = a.iter().position(|t| *t == Tok::Comma)?;
                    let (c, body) = (words(&a[..i]), &a[i + 1..]);
                    let [c] = c[..] else { return None };
                    let mut inner = Tracks::default();
                    if body.iter().any(|t| matches!(t, Tok::Func(n, _) if &**n == "repeat")) {
                        return None;
                    }
                    go(body, cx, &mut inner)?;
                    if inner.list.is_empty() {
                        return None;
                    }
                    if c.is_ident("auto-fill") || c.is_ident("auto-fit") {
                        if out.list.iter().any(|t| matches!(t, Track::Auto(..))) {
                            return None;
                        }
                        out.list.push(Track::Auto(c.is_ident("auto-fit"), Rc::new(inner)));
                    } else {
                        let n = number(c, cx).filter(|n| *n >= 1.)?;
                        for _ in 0..(n as usize).min(MAX_LINES as usize) {
                            if out.list.len() >= MAX_LINES as usize {
                                break;
                            }
                            let at = out.list.len();
                            out.names.extend(inner.names.iter().map(|(n, i)| (*n, at + i)));
                            out.list.extend(inner.list.iter().cloned());
                        }
                    }
                }
                t => out.list.push(track(t, cx)?),
            }
        }
        Some(())
    }
    go(t, cx, &mut out)?;
    // As many as there is room for can only be told if all the others have a size.
    let auto = out.list.iter().any(|t| matches!(t, Track::Auto(..)));
    if out.list.is_empty() || auto && !out.list.iter().all(|t| if let Track::Auto(_, l) = t { l.list.iter().all(fixed_track) } else { fixed_track(t) }) {
        return None;
    }
    Some(out)
}

/// The rows of `grid-template-areas`. All are as wide, and an area has four corners.
fn areas<'a>(rows: impl Iterator<Item = &'a str>) -> Option<Vec<Vec<Atom>>> {
    let cells = |s: &str| {
        let mut l: Vec<Atom> = vec![];
        for w in s.split_whitespace() {
            let mut rest = w;
            while !rest.is_empty() {
                // Points are nobody's cell, also without spaces around them.
                let dots = rest.bytes().take_while(|b| *b == b'.').count();
                let n = if dots > 0 { dots } else { rest.find('.').unwrap_or(rest.len()) };
                if dots == 0 && !rest[..n].chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()) {
                    return None;
                }
                l.push(Atom::new(if dots > 0 { "." } else { &rest[..n] }));
                rest = &rest[n..];
            }
        }
        Some(l)
    };
    let l: Vec<Vec<Atom>> = rows.map(cells).collect::<Option<_>>()?;
    if l.iter().any(|r| r.is_empty() || r.len() != l[0].len()) {
        return None;
    }
    let mut seen: Vec<Atom> = vec![Atom::new(".")];
    for (y, row) in l.iter().enumerate() {
        for (x, a) in row.iter().enumerate() {
            if seen.contains(a) {
                continue;
            }
            seen.push(*a);
            let w = row[x..].iter().take_while(|b| *b == a).count();
            let h = l[y..].iter().take_while(|r| r[x] == *a).count();
            let inside = l[y..y + h].iter().all(|r| r[x..x + w].iter().all(|b| b == a));
            if !inside || l.iter().flatten().filter(|b| *b == a).count() != w * h {
                return None;
            }
        }
    }
    Some(l)
}

fn grid_line(t: &[Tok], cx: &Cx) -> Option<Line> {
    let w = words(t);
    let (mut span, mut num, mut name) = (false, None, None);
    for (i, t) in w.iter().enumerate() {
        match t {
            t if t.is_ident("auto") => return (w.len() == 1).then_some(Line::Auto),
            // It comes first or last.
            t if t.is_ident("span") && !span && (i == 0 || i + 1 == w.len()) => span = true,
            Tok::Ident(i) if name.is_none() && !t.is_ident("span") => name = Some(Atom::new(i)),
            Tok::Num(n) if n.fract() != 0. || *n == 0. => return None,
            // What is worked out is rounded.
            t if num.is_none() => num = Some(number(t, cx)?.round().clamp(-MAX_LINES as f32, MAX_LINES as f32) as i32).filter(|n| *n != 0),
            _ => return None,
        }
    }
    match (span, num, name) {
        (true, None, None) => None,
        (true, Some(n), _) if n < 1 => None,
        (true, n, None) => Some(Line::Span(n? as u32)),
        (true, n, Some(a)) => Some(Line::SpanTo(a, n.unwrap_or(1) as u32)),
        (false, Some(n), Some(a)) => Some(Line::Nth(a, n)),
        (false, Some(n), None) => Some(Line::Num(n)),
        (false, None, a) => a.map(Line::Name),
    }
}
fn grid_lines(t: &[Tok], cx: &Cx, most: usize) -> Option<Vec<Line>> {
    t.split(|t| *t == Tok::Delim('/')).map(|p| grid_line(p, cx)).collect::<Option<Vec<_>>>().filter(|l| l.len() <= most)
}
fn second_line(v: &[Line], i: usize, from: Line) -> Line {
    v.get(i).copied().unwrap_or(if let Line::Name(_) = from { from } else { Line::Auto })
}

/// The one word for what `display` says in several.
pub fn display_word(w: &[&Tok]) -> Option<&'static str> {
    let count = |l: &[&str]| w.iter().filter(|t| l.iter().any(|k| t.is_ident(k))).count();
    let has = |k: &str| count(&[k]) > 0;
    let (out, inn, item) = (count(&["block", "inline"]), count(&["flow", "flow-root", "flex", "grid", "table", "ruby"]), count(&["list-item"]));
    if out > 1 || inn > 1 || item > 1 || out + inn + item != w.len() || w.len() < 2 {
        return None;
    }
    let line = has("inline");
    Some(match ["flow-root", "flex", "grid", "table", "ruby"].iter().position(|k| has(k)) {
        Some(k) if item > 0 => return (k == 0).then_some("list-item"),
        _ if item > 0 => "list-item",
        None => if line { "inline" } else { "block" },
        Some(0) => if line { "inline-block" } else { "flow-root" },
        Some(1) => if line { "inline-flex" } else { "flex" },
        Some(2) => if line { "inline-grid" } else { "grid" },
        Some(3) => if line { "inline-table" } else { "table" },
        _ => if line { "ruby" } else { return None },
    })
}
/// Whether it tells of the left or of the right.
fn sideways(w: &[&Tok]) -> bool {
    w.iter().any(|t| t.is_ident("left") || t.is_ident("right"))
}
/// The first alignment of a list, and how many words it has.
fn align_first(w: &[&Tok]) -> Option<(Align, usize)> {
    if w.iter().any(|t| t.is_ident("anchor-center")) {
        return None;
    }
    let has = |i: usize, s: &str| w.get(i).is_some_and(|t| t.is_ident(s));
    if has(0, "first") || has(0, "last") {
        return has(1, "baseline").then(|| (if has(0, "last") { Align::Last } else { Align::Baseline }, 2));
    }
    if has(0, "safe") || has(0, "unsafe") {
        let a = Align::parse(w.get(1)?)?;
        return Some((
            match a {
                Align::Center if has(0, "safe") => Align::SafeCenter,
                Align::End | Align::FlexEnd | Align::SelfEnd | Align::Right if has(0, "safe") => Align::SafeEnd,
                a => a,
            },
            2,
        ));
    }
    Some((Align::parse(w.first()?)?, 1))
}
/// `across` says that it is for the way that lines run in, the only one where left and right mean something.
fn align_kw(t: &[Tok], across: bool) -> Option<Align> {
    let w = words(t);
    align_first(&w).filter(|a| a.1 == w.len() && (across || !sideways(&w))).map(|a| a.0)
}
/// The same for a box itself, which may also be in the middle of its anchor.
fn self_kw(t: &[Tok], across: bool) -> Option<Align> {
    align_kw(t, across).or_else(|| mid_first(&words(t)).filter(|a| a.1 == words(t).len()).map(|a| a.0))
}
/// The middle of the anchor at the start of a list, and how many words that are.
fn mid_first(w: &[&Tok]) -> Option<(Align, usize)> {
    let n = w.first().is_some_and(|t| t.is_ident("safe") || t.is_ident("unsafe")) as usize;
    w.get(n).is_some_and(|t| t.is_ident("anchor-center")).then_some((Align::AnchorCenter, n + 1))
}
/// `justify-items`, the only property that knows `legacy`, alone or beside one of three words.
fn align_legacy(t: &[Tok]) -> Option<Align> {
    match words(t)[..] {
        [t] if t.is_ident("legacy") => Some(Align::Normal),
        [a, b] if a.is_ident("legacy") || b.is_ident("legacy") => {
            let t = if a.is_ident("legacy") { b } else { a };
            Align::parse(t).filter(|a| matches!(a, Align::Left | Align::Right | Align::Center))
        }
        _ => align_kw(t, true),
    }
}

fn bg_repeat(t: &[Tok]) -> Option<(Repeat, Repeat)> {
    match words(t)[..] {
        [t] if t.is_ident("repeat-x") => Some((Repeat::Yes, Repeat::No)),
        [t] if t.is_ident("repeat-y") => Some((Repeat::No, Repeat::Yes)),
        [t] => Repeat::parse(t).map(|r| (r, r)),
        [a, b] => Some((Repeat::parse(a)?, Repeat::parse(b)?)),
        _ => None,
    }
}
fn bg_size(t: &[Tok], cx: &Cx) -> Option<BgSize> {
    match words(t)[..] {
        [t] if t.is_ident("cover") => Some(BgSize::Cover),
        [t] if t.is_ident("contain") => Some(BgSize::Contain),
        [t] => Some(BgSize::Len(size(t, cx)?, Len::Auto)),
        [a, b] => Some(BgSize::Len(size(a, cx)?, size(b, cx)?)),
        _ => None,
    }
}
fn opt_image(t: &[Tok], cx: &Cx) -> Option<Option<Image>> {
    match words(t)[..] {
        [t] if t.is_ident("none") => Some(None),
        [t] => image(t, cx).map(Some),
        _ => None,
    }
}
fn list<T>(t: &[Tok], f: impl Fn(&[Tok]) -> Option<T>) -> Option<Rc<[T]>> {
    split_comma(t).into_iter().map(f).collect::<Option<Vec<T>>>().map(Into::into)
}

struct BgParts {
    image: Vec<Option<Image>>,
    pos: Vec<(Len, Len)>,
    size: Vec<BgSize>,
    repeat: Vec<(Repeat, Repeat)>,
    clip: Vec<BgBox>,
    origin: Vec<BgBox>,
    color: Rgba,
    fixed: bool,
}
fn background(t: &[Tok], cx: &Cx, origin: BgBox) -> Option<BgParts> {
    let mut b = BgParts { image: vec![], pos: vec![], size: vec![], repeat: vec![], clip: vec![], origin: vec![], color: Rgba::CLEAR, fixed: false };
    for layer in split_comma(t) {
        let (mut im, mut rep, mut boxes) = (None, vec![], vec![]);
        let (mut pos, mut size, mut slash) = (vec![], vec![], false);
        for t in words(layer).iter().copied() {
            if *t == Tok::Delim('/') {
                slash = true;
            } else if t.is_ident("none") || t.is_ident("scroll") || t.is_ident("local") {
            } else if t.is_ident("fixed") {
                b.fixed = true;
            } else if let Some(i) = image(t, cx) {
                im = Some(i);
            } else if let Some(x) = BgBox::parse(t) {
                boxes.push(x);
            } else if let Some(c) = color(t, cx) {
                b.color = c;
            } else if Repeat::parse(t).is_some() || t.is_ident("repeat-x") || t.is_ident("repeat-y") {
                rep.push(t.clone());
            } else if slash && size.len() < 2 && (t.is_ident("cover") || t.is_ident("contain") || super::values::size(t, cx).is_some()) {
                size.push(t.clone());
            } else {
                pos.push(t.clone());
            }
        }
        b.image.push(im);
        b.pos.push(if pos.is_empty() { (Len::Pct(0.), Len::Pct(0.)) } else { position(&pos, cx)? });
        b.size.push(if size.is_empty() { BgSize::Len(Len::Auto, Len::Auto) } else { bg_size(&size, cx)? });
        b.repeat.push(if rep.is_empty() { (Repeat::Yes, Repeat::Yes) } else { bg_repeat(&rep)? });
        b.origin.push(boxes.first().copied().unwrap_or(origin));
        b.clip.push(boxes.last().copied().unwrap_or(BgBox::Border));
    }
    Some(b)
}

fn animations(t: &[Tok], cx: &Cx) -> Option<Rc<[Animation]>> {
    let mut out = vec![];
    for a in split_comma(t) {
        let mut an = Animation { name: Atom::new(""), dur: 0., delay: 0., ease: Easing::EASE, count: 1., reverse: false, alternate: false, fill_fwd: false, fill_back: false, paused: false };
        let mut times = 0;
        for t in words(a).iter().copied() {
            if let Some(s) = time(t, cx) {
                if times == 0 {
                    an.dur = s
                } else {
                    an.delay = s
                }
                times += 1;
            } else if let Some(e) = Easing::parse(t, cx) {
                an.ease = e;
            } else if let Some(n) = number(t, cx) {
                an.count = n;
            } else if let Tok::Ident(i) | Tok::Str(i) = t {
                match &**i {
                    "infinite" => an.count = f32::INFINITY,
                    "none" | "normal" | "running" => {}
                    k @ ("reverse" | "alternate" | "alternate-reverse") => (an.reverse, an.alternate) = dir(k),
                    k @ ("forwards" | "backwards" | "both") => (an.fill_fwd, an.fill_back) = (k != "backwards", k != "forwards"),
                    "paused" => an.paused = true,
                    n => an.name = Atom::new(n),
                }
            } else {
                return None;
            }
        }
        if !an.name.as_str().is_empty() {
            out.push(an);
        }
    }
    Some(out.into())
}
fn dir(k: &str) -> (bool, bool) {
    (k.ends_with("reverse"), k.starts_with("alternate"))
}

fn transitions(t: &[Tok], cx: &Cx) -> Option<Rc<[Transition]>> {
    let mut out = vec![];
    for a in split_comma(t) {
        let mut tr = Transition { prop: Atom::new("all"), dur: 0., delay: 0., ease: Easing::EASE };
        let mut times = 0;
        for t in words(a).iter().copied() {
            if let Some(s) = time(t, cx) {
                if times == 0 {
                    tr.dur = s
                } else {
                    tr.delay = s
                }
                times += 1;
            } else if let Some(e) = Easing::parse(t, cx) {
                tr.ease = e;
            } else if t.is_ident("allow-discrete") {
                // Of the properties that have nothing between two values.
            } else if let Tok::Ident(i) = t {
                tr.prop = Atom::new(&i.to_ascii_lowercase());
            } else {
                return None;
            }
        }
        out.push(tr);
    }
    Some(out.into())
}

/// Rebuilds a list so a longhand like `transition-duration` can cycle its values over it.
fn relist<T: Clone, V: Clone>(cur: &Rc<[T]>, vals: Vec<V>, blank: T, primary: bool, set: impl Fn(&mut T, V)) -> Rc<[T]> {
    let n = if primary { vals.len() } else { cur.len().max(if cur.is_empty() { vals.len() } else { 0 }) };
    (0..n)
        .map(|i| {
            let mut t = if cur.is_empty() { blank.clone() } else { cur[i % cur.len()].clone() };
            set(&mut t, vals[i % vals.len()].clone());
            t
        })
        .collect()
}

pub fn cx_for(s: &Style, root_font: f32, vw: f32, vh: f32, dark: bool) -> Cx {
    let lh = match s.line_height {
        LineHeight::Normal => Units::ABOUT.line(s.font_size),
        LineHeight::Mul(m) => s.font_size * m,
        LineHeight::Px(p) => p,
    };
    Cx { em: s.font_size, rem: root_font, lh, vw, vh, cqw: vw, zoom: s.zoom, font: Units::ABOUT, root: (Units::ABOUT, lh), color: s.color, dark, binds: vec![] }
}

/// Whether `@supports` should accept a declaration.
/// What pages in quirks mode mean with lengths that have no unit and with colours that have no `#`.
pub fn loose(d: &Decl) -> Option<Decl> {
    const LONG: &[&str] = &["border-spacing", "border-width", "bottom", "font-size", "height", "left", "letter-spacing", "max-height", "max-width", "min-height", "min-width", "right", "text-indent", "top", "vertical-align", "width", "word-spacing", "background-position"];
    let p = d.prop.as_str();
    let side = |of: &str| p.strip_prefix(of).is_some_and(|r| r.is_empty() || matches!(r, "-top" | "-right" | "-bottom" | "-left"));
    let edge = |what: &str| p.strip_prefix("border-").and_then(|r| r.strip_suffix(what)).is_some_and(|r| matches!(r, "" | "top" | "right" | "bottom" | "left" | "top-" | "right-" | "bottom-" | "left-"));
    let value: Vec<Tok> = if LONG.contains(&p) || side("margin") || side("padding") || edge("width") {
        d.value.iter().map(|t| if let Tok::Num(n) = t { Tok::Dim(*n as f32, "px".into()) } else { t.clone() }).collect()
    } else if matches!(p, "color" | "background-color") || edge("color") {
        d.value
            .iter()
            .map(|t| {
                let s = match t {
                    Tok::Ident(s) if matches!(s.len(), 3 | 6) => s.to_string(),
                    Tok::Num(n) if *n >= 0. && n.fract() == 0. => format!("{n:0>6}"),
                    Tok::Dim(n, u) if *n >= 0. && n.fract() == 0. => format!("{:0>6}", format!("{n}{u}")),
                    _ => return t.clone(),
                };
                if matches!(s.len(), 3 | 6) && s.bytes().all(|c| c.is_ascii_hexdigit()) { Tok::Hash(s.into()) } else { t.clone() }
            })
            .collect()
    } else {
        return None;
    };
    (value[..] != d.value[..]).then(|| Decl { value: value.into(), ..d.clone() })
}
pub fn supports_decl(d: &Decl) -> bool {
    let p = d.prop.as_str();
    if p.starts_with("--") || d.var {
        return true;
    }
    if is_ignored(p) {
        // Vendor probes used to detect old Safari/Firefox must stay false.
        return !p.starts_with('-');
    }
    let wide = |t: &Tok| ["initial", "inherit", "unset", "revert", "revert-layer"].iter().any(|k| t.is_ident(k));
    if super::kept::rule(p).is_some_and(|r| !matches!(&d.value[..], [t] if wide(t)) && !r.takes(&d.value)) {
        return false;
    }
    let mut s = Style::default();
    let base = Style::default();
    let cx = cx_for(&s, 16., 1280., 800., false);
    s.set(d.prop, &d.value, &base, &cx)
}

impl Style {
    /// Fresh style inheriting from `p`.
    pub fn inherit(p: &Style) -> Style {
        let d = Style::default();
        Style {
            color: p.color,
            dark: p.dark,
            font_family: p.font_family.clone(),
            font_size: p.font_size,
            fs_abs: p.fs_abs,
            font_weight: p.font_weight,
            italic: p.italic,
            line_height: p.line_height,
            letter_spacing: p.letter_spacing,
            word_spacing: p.word_spacing,
            text_align: p.text_align,
            align_kids: p.align_kids,
            text_indent: p.text_indent.clone(),
            text_transform: p.text_transform,
            ws_pre: p.ws_pre,
            ws_lines: p.ws_lines,
            ws_wrap: p.ws_wrap,
            balance: p.balance,
            word_break: p.word_break,
            overflow_wrap: p.overflow_wrap,
            visible: p.visible,
            cursor: p.cursor,
            list_style: p.list_style,
            list_inside: p.list_inside,
            pointer_events: p.pointer_events,
            user_select: p.user_select,
            border_collapse: p.border_collapse,
            caption_bottom: p.caption_bottom,
            rtl: p.rtl,
            zoom: p.zoom,
            ink: p.ink.clone(),
            ..d
        }
    }

    /// Applies one declaration. Returns false (leaving the style untouched) when invalid.
    pub fn set(&mut self, prop: Atom, t: &[Tok], parent: &Style, cx: &Cx) -> bool {
        let prop = if self.rtl { mirrored(prop) } else { prop };
        if let [t @ Tok::Ident(_)] = t {
            let from = if t.is_ident("inherit") {
                Some(true)
            } else if t.is_ident("initial") {
                Some(false)
            } else if t.is_ident("unset") || t.is_ident("revert") || t.is_ident("revert-layer") {
                Some(is_inherited(prop.as_str()))
            } else {
                None
            };
            if let Some(inh) = from {
                let p = prop.as_str();
                let takes = inh && !is_inherited(p);
                let init;
                let src = if inh {
                    parent
                } else {
                    init = Style::default();
                    &init
                };
                if p == "all" {
                    *self = if inh { src.clone() } else { Style::inherit(parent) };
                    self.takes = inh;
                    return true;
                }
                let known = copy_prop(self, src, p) | self.copy_kept(src, p);
                self.takes |= known && takes;
                return known || is_ignored(p) || p.starts_with("--");
            }
        }
        use super::kept::{self, Use};
        let Some(r) = kept::rule_of(prop) else { return self.apply(prop, t, parent, cx).is_some() };
        match r.of {
            Use::Keep => {
                let Some(v) = r.text(t, Some(cx)) else { return false };
                self.keep(r, Some(v));
                true
            }
            Use::Also => r.takes(t) && self.apply(prop, t, parent, cx).is_some() && self.also(prop.as_str(), t, cx),
            Use::Check => r.takes(t) && self.apply(prop, t, parent, cx).is_some(),
            Use::Text => self.apply(prop, t, parent, cx).is_some(),
            Use::Rare => {
                let odd = r.odd(t);
                let text = odd.then(|| r.text(t, Some(cx))).flatten();
                if odd && text.is_none() && !matches!(r.name, "filter" | "backdrop-filter") || self.apply(prop, t, parent, cx).is_none() && !(odd && r.name.ends_with("filter")) {
                    return false;
                }
                self.forget(&[r.name]);
                if text.is_some() {
                    self.keep(r, text);
                }
                true
            }
        }
    }
    /// Keeps the text of a property, or none if it says nothing new.
    fn keep(&mut self, r: &super::kept::Rule, v: Option<String>) {
        let v = v.filter(|v| v != r.initial).map(Rc::from);
        let l = if r.inherited { &self.ink.kept } else { &self.own };
        if super::kept::get(l, r.id) != v.as_ref() {
            super::kept::put(if r.inherited { &mut self.ink.kept } else { &mut self.own }, r.id, v);
        }
    }
    /// The text of a property that is known, if it says more than what is known.
    fn also(&mut self, p: &str, t: &[Tok], cx: &Cx) -> bool {
        let Some(r) = super::kept::rule(p) else { return false };
        self.keep(r, None);
        if let Some(v) = r.text(t, Some(cx)) {
            if v != super::computed::value(self, p, None) {
                self.keep(r, Some(v));
            }
        }
        true
    }
    /// Writes what `Place::put` has changed.
    pub fn say_place(&mut self) {
        let to = match self.anchor_to {
            anchor::To::Normal => "normal".into(),
            anchor::To::None => "none".into(),
            anchor::To::Auto => "auto".into(),
            anchor::To::Name(n) => super::parse::name_css(n.0.as_str()),
        };
        let area = self.area.map_or("none".into(), |a| a.to_css());
        for (p, v) in [("position-anchor", to), ("position-area", area)] {
            if let Some(r) = super::kept::rule(p) {
                self.keep(r, Some(v));
            }
        }
    }
    /// Forgets texts of longhands that a shorthand has set.
    fn forget(&mut self, l: &[&str]) {
        if self.ink.kept.is_none() && self.own.is_none() {
            return;
        }
        for r in l.iter().filter_map(|p| super::kept::rule(p)) {
            self.keep(r, None);
        }
    }
    fn copy_kept(&mut self, s: &Style, p: &str) -> bool {
        use super::kept;
        let one = [p];
        let l = match p {
            "list-style" => &["list-style-type", "list-style-image"],
            "text-decoration" => &["text-decoration-style", "text-decoration-thickness"],
            "container" => &["container-name", "container-type"],
            "white-space" => &["white-space-collapse", "text-wrap-style"][..],
            p if !kept::parts(p).is_empty() => kept::parts(p),
            _ => &one,
        };
        let mut some = false;
        for r in l.iter().filter_map(|p| kept::rule(p)).filter(|r| matches!(r.of, kept::Use::Keep | kept::Use::Also)) {
            some = true;
            let v = kept::get(if r.inherited { &s.ink.kept } else { &s.own }, r.id).cloned();
            if kept::get(if r.inherited { &self.ink.kept } else { &self.own }, r.id) != v.as_ref() {
                kept::put(if r.inherited { &mut self.ink.kept } else { &mut self.own }, r.id, v);
            }
        }
        some
    }
    /// The text of a property that is kept, as a page reads it.
    pub fn kept(&self, p: &str) -> Option<&Rc<str>> {
        if self.ink.kept.is_none() && self.own.is_none() {
            return None;
        }
        let r = super::kept::rule(p)?;
        super::kept::get(if r.inherited { &self.ink.kept } else { &self.own }, r.id)
    }

    /// The length that a property of these has, unless it is none.
    pub fn kept_len(&self, p: &str) -> Option<Len> {
        length(tokenize(self.kept(p)?).iter().find(|t| **t != Tok::Ws)?, &cx_for(self, 16., 0., 0., false))
    }
    /// The colour that a property of these has, unless it is none.
    pub fn kept_color(&self, p: &str) -> Option<Rgba> {
        color(tokenize(self.kept(p)?).iter().find(|t| **t != Tok::Ws)?, &cx_for(self, 16., 0., 0., false))
    }
    /// `field-sizing: content`.
    pub fn fits(&self) -> bool {
        self.own.is_some() && self.kept("field-sizing").is_some_and(|v| &**v == "content")
    }
    /// How the last line of a text, and each before a `<br>`, is aligned.
    pub fn last_align(&self) -> Option<TextAlign> {
        match &**self.kept("text-align-last")? {
            "auto" => None,
            v => TextAlign::parse(&Tok::Ident(v.into())),
        }
    }
    /// `text-box-trim` and `text-box-edge`: how far the first line and the last one are cut above and below. Each is the
    /// name of a height of letters.
    pub fn text_box(&self) -> Option<(Option<&str>, Option<&str>)> {
        let trim = self.own.as_ref().and_then(|_| self.kept("text-box-trim")).filter(|t| &***t != "none")?;
        let edge = self.kept("text-box-edge").map_or("auto", |e| &**e);
        let (over, under) = edge.split_once(' ').unwrap_or((edge, edge));
        Some(((&**trim != "trim-end").then_some(over), (&**trim != "trim-start").then_some(under)))
    }
    /// `column-span: all`.
    pub fn crosses(&self) -> bool {
        self.own.is_some() && self.kept("column-span").is_some_and(|v| &**v == "all")
    }

    fn apply(&mut self, prop: Atom, t: &[Tok], parent: &Style, cx: &Cx) -> Option<()> {
        let p = prop.raw();
        let w = words(t);
        let one = *w.first()?;
        let single = w.len() == 1;
        // Shorthand helpers.
        macro_rules! set {
            ($($f:tt).+ $([$i:literal])? , $e:expr) => {{ self.$($f).+ $([$i])? = $e?; }};
        }
        macro_rules! sides {
            ($f:ident, $parse:expr) => {{
                self.$f = sides(&w, |t| $parse(t))?;
            }};
        }
        macro_rules! pair {
            ($f:ident, $a:literal, $b:literal, $parse:expr) => {{
                let x = $parse(one)?;
                let y = match w.get(1) { Some(t) => $parse(*t)?, None => x.clone() };
                let (a, b) = if self.rtl && $a == 3 { ($b, $a) } else { ($a, $b) };
                self.$f[a] = x;
                self.$f[b] = y;
            }};
        }
        let sz = |t: &Tok| size(t, cx);
        let ln = |t: &Tok| length(t, cx);
        // `0%` is not `0`: without a definite size to refer to, it means the contents.
        let basis = |t: &Tok| if t.is_ident("content") { Some(Len::Auto) } else if *t == Tok::Pct(0.) { Some(Len::Pct(0.)) } else if negative(t) { None } else { sz(t) };
        // The same for what cannot be negative, and with the word for no limit.
        // Insets go by sides of anchors, and sizes and margins by their sizes.
        let at = |t: &Tok| anchor::with(2, || sz(t));
        let by = |t: &Tok| anchor::with(1, || sz(t));
        let psz = |t: &Tok| if negative(t) { None } else { by(t) };
        let pln = |t: &Tok| if negative(t) { None } else { ln(t) };
        let lim = |t: &Tok| if t.is_ident("none") { Some(Len::Auto) } else if t.is_ident("auto") { None } else { psz(t) };
        let col = |t: &Tok| color(t, cx).map(|c| if t.is_ident("currentcolor") { None } else { Some(c) });
        let bw = |t: &Tok| border_width(t, cx);
        let first_only = |ok: bool| if ok { Some(()) } else { None };
        if !single && one_word(p) {
            return None;
        }
        match p {
            P::color => set!(color, color(one, cx)),
            P::display => {
                let all = if single { None } else { Some(Tok::Ident(display_word(&w)?.into())) };
                let (w, one) = match &all { Some(t) => (vec![t], t), None => (w.to_vec(), one) };
                let k = if w.len() == 2 { w[1] } else { one };
                let mut d = Display::parse(k).or(if k.is_ident("flow") { Some(Display::Block) } else { None })?;
                if w.len() == 2 && one.is_ident("inline") {
                    d = match d {
                        Display::Flex => Display::InlineFlex,
                        Display::Grid => Display::InlineGrid,
                        _ => Display::InlineBlock,
                    };
                }
                self.display = d;
                self.display_as = if matches!(d, Display::RowGroup | Display::Col) { d.words().iter().position(|w| k.is_ident(w)).unwrap_or(0) as u8 } else { 0 };
                self.was_inline = matches!(d, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable);
            }
            P::position => set!(position, Position::parse(one)),
            P::float => set!(float, Float::parse(one)),
            P::clear => set!(clear, Clear::parse(one)),
            P::top | P::inset_block_start => set!(inset[0], at(one)),
            P::right | P::inset_inline_end => set!(inset[1], at(one)),
            P::bottom | P::inset_block_end => set!(inset[2], at(one)),
            P::left | P::inset_inline_start => set!(inset[3], at(one)),
            P::inset => sides!(inset, at),
            P::inset_inline => pair!(inset, 3, 1, at),
            P::inset_block => pair!(inset, 0, 2, at),
            P::width | P::inline_size => set!(width, psz(one)),
            P::height | P::block_size => set!(height, psz(one)),
            P::min_width | P::min_inline_size => set!(min_w, psz(one)),
            P::min_height | P::min_block_size => set!(min_h, psz(one)),
            P::max_width | P::max_inline_size => set!(max_w, lim(one)),
            P::max_height | P::max_block_size => set!(max_h, lim(one)),
            P::margin => sides!(margin, by),
            P::margin_top | P::margin_block_start => set!(margin[0], by(one)),
            P::margin_right | P::margin_inline_end => set!(margin[1], by(one)),
            P::margin_bottom | P::margin_block_end => set!(margin[2], by(one)),
            P::margin_left | P::margin_inline_start => set!(margin[3], by(one)),
            P::margin_inline => pair!(margin, 3, 1, by),
            P::margin_block => pair!(margin, 0, 2, by),
            P::padding => sides!(padding, pln),
            P::padding_top | P::padding_block_start => set!(padding[0], pln(one)),
            P::padding_right | P::padding_inline_end => set!(padding[1], pln(one)),
            P::padding_bottom | P::padding_block_end => set!(padding[2], pln(one)),
            P::padding_left | P::padding_inline_start => set!(padding[3], pln(one)),
            P::padding_inline => pair!(padding, 3, 1, pln),
            P::padding_block => pair!(padding, 0, 2, pln),
            P::border_width => sides!(border_w, bw),
            P::border_style => sides!(border_s, BorderStyle::parse),
            P::border_color => sides!(border_c, col),
            P::border_top_width | P::border_block_start_width => set!(border_w[0], bw(one)),
            P::border_right_width | P::border_inline_end_width => set!(border_w[1], bw(one)),
            P::border_bottom_width | P::border_block_end_width => set!(border_w[2], bw(one)),
            P::border_left_width | P::border_inline_start_width => set!(border_w[3], bw(one)),
            P::border_top_style | P::border_block_start_style => set!(border_s[0], BorderStyle::parse(one)),
            P::border_right_style | P::border_inline_end_style => set!(border_s[1], BorderStyle::parse(one)),
            P::border_bottom_style | P::border_block_end_style => set!(border_s[2], BorderStyle::parse(one)),
            P::border_left_style | P::border_inline_start_style => set!(border_s[3], BorderStyle::parse(one)),
            P::border_top_color | P::border_block_start_color => set!(border_c[0], col(one)),
            P::border_right_color | P::border_inline_end_color => set!(border_c[1], col(one)),
            P::border_bottom_color | P::border_block_end_color => set!(border_c[2], col(one)),
            P::border_left_color | P::border_inline_start_color => set!(border_c[3], col(one)),
            P::border_inline_width => pair!(border_w, 3, 1, bw),
            P::border_block_width => pair!(border_w, 0, 2, bw),
            P::border_inline_style => pair!(border_s, 3, 1, BorderStyle::parse),
            P::border_block_style => pair!(border_s, 0, 2, BorderStyle::parse),
            P::border_inline_color => pair!(border_c, 3, 1, col),
            P::border_block_color => pair!(border_c, 0, 2, col),
            P::border | P::border_top | P::border_right | P::border_bottom | P::border_left | P::border_inline | P::border_block | P::border_block_start | P::border_block_end | P::border_inline_start | P::border_inline_end => {
                let (mut wd, mut st, mut c) = (3., BorderStyle::None, None);
                for t in w.iter() {
                    if let Some(x) = bw(t) {
                        wd = x
                    } else if let Some(x) = BorderStyle::parse(t) {
                        st = x
                    } else {
                        c = col(t)?
                    }
                }
                let which: &[usize] = match p {
                    P::border => &[0, 1, 2, 3],
                    P::border_top | P::border_block_start => &[0],
                    P::border_right | P::border_inline_end => &[1],
                    P::border_bottom | P::border_block_end => &[2],
                    P::border_left | P::border_inline_start => &[3],
                    P::border_inline => &[1, 3],
                    _ => &[0, 2],
                };
                for &i in which {
                    (self.border_w[i], self.border_s[i], self.border_c[i]) = (wd, st, c);
                }
                if p == P::border {
                    self.forget(super::kept::parts("border-image"));
                }
            }
            P::border_radius => {
                let mut it = t.split(|t| *t == Tok::Delim('/'));
                let g = |t: &[Tok]| sides(&words(t), pln);
                let h = g(it.next()?)?;
                let v = it.next().map_or(Some(h.clone()), g)?;
                self.radius = std::array::from_fn(|i| (h[i].clone(), v[i].clone()));
            }
            P::border_top_left_radius | P::border_top_right_radius | P::border_bottom_right_radius | P::border_bottom_left_radius | P::border_start_start_radius | P::border_start_end_radius | P::border_end_end_radius | P::border_end_start_radius => {
                let a = pln(one)?;
                let b = w.get(1).map_or(Some(a.clone()), |t| pln(t))?;
                let i = match p {
                    P::border_top_left_radius | P::border_start_start_radius => 0,
                    P::border_top_right_radius | P::border_start_end_radius => 1,
                    P::border_bottom_right_radius | P::border_end_end_radius => 2,
                    _ => 3,
                };
                self.radius[i] = (a, b);
            }
            P::box_sizing => self.border_box = if one.is_ident("border-box") { true } else { first_only(one.is_ident("content-box"))?; false },
            P::overflow => {
                self.overflow_x = Overflow::parse(one)?;
                self.overflow_y = w.get(1).map_or(Some(self.overflow_x), |t| Overflow::parse(t))?;
            }
            P::overflow_x | P::overflow_inline => set!(overflow_x, Overflow::parse(one)),
            P::overflow_y | P::overflow_block => set!(overflow_y, Overflow::parse(one)),
            P::z_index => {
                self.z = match one {
                    Tok::Num(n) if n.fract() != 0. => return None,
                    Tok::Num(n) => Some(*n as i32),
                    t if t.is_ident("auto") => None,
                    t => Some(number(t, cx)?.round() as i32),
                }
            }
            P::aspect_ratio => {
                let n: Vec<f32> = w.iter().filter_map(|t| number(t, cx)).collect();
                self.aspect_auto = !n.is_empty() && w.iter().any(|t| t.is_ident("auto"));
                self.aspect_by = match n[..] {
                    [a] if a >= 0. => Some([a, 1.]),
                    [a, b] if a >= 0. && b >= 0. => Some([a, b]),
                    _ => {
                        first_only(one.is_ident("auto"))?;
                        None
                    }
                };
                // Nothing to go by if one of them is zero.
                self.aspect = self.aspect_by.filter(|r| r[0] > 0. && r[1] > 0.).map(|r| r[0] / r[1]);
            }
            P::vertical_align => match VAlign::parse(one) {
                Some(v) => (self.vertical_align, self.valign_len) = (v, None),
                None => (self.vertical_align, self.valign_len) = (VAlign::Baseline, Some(ln(one)?)),
            },
            P::flex_direction => set!(flex_dir, FlexDir::parse(one)),
            P::flex_wrap => set!(flex_wrap, Wrap::parse(one)),
            P::flex_flow => {
                for t in w.iter() {
                    match FlexDir::parse(t) {
                        Some(d) => self.flex_dir = d,
                        None => self.flex_wrap = Wrap::parse(t)?,
                    }
                }
            }
            P::flex => {
                if single && one.is_ident("none") {
                    (self.grow, self.shrink, self.basis) = (0., 0., Len::Auto);
                } else if single && one.is_ident("auto") {
                    (self.grow, self.shrink, self.basis) = (1., 1., Len::Auto);
                } else {
                    let mut n = vec![];
                    let mut b = None;
                    for t in w.iter() {
                        first_only(!negative(t))?;
                        match number(t, cx) {
                            Some(x) if n.len() < 2 => n.push(x),
                            _ => b = Some(basis(t)?),
                        }
                    }
                    self.grow = n.first().copied().unwrap_or(1.);
                    self.shrink = n.get(1).copied().unwrap_or(1.);
                    self.basis = b.unwrap_or(Len::Pct(0.));
                }
            }
            P::flex_grow | P::webkit_box_flex => set!(grow, if negative(one) { None } else { number(one, cx) }),
            P::flex_shrink => set!(shrink, if negative(one) { None } else { number(one, cx) }),
            P::flex_basis => set!(basis, basis(one)),
            P::order => self.order = number(one, cx)? as i32,
            P::align_items => set!(align_items, align_kw(t, false)),
            P::align_self => set!(align_self, self_kw(t, false)),
            P::anchor_name | P::anchor_scope | P::position_anchor | P::position_area | P::position_try_fallbacks | P::position_try_order | P::position_visibility => anchor::set(self, p, t)?,
            P::align_content => set!(align_content, align_kw(t, false)),
            P::justify_content => set!(justify_content, align_kw(t, true)),
            P::justify_items => set!(justify_items, align_legacy(t)),
            P::justify_self => set!(justify_self, self_kw(t, true)),
            P::place_items | P::place_content | P::place_self => {
                let mid = if p == P::place_self { mid_first(&w) } else { None };
                let (a, n) = mid.or_else(|| align_first(&w).filter(|a| !sideways(&w[..a.1])))?;
                let rest: Vec<Tok> = w[n..].iter().flat_map(|t| [Tok::Ws, (*t).clone()]).collect();
                let b = match &rest[..] {
                    [] => a,
                    t if p == P::place_items => align_legacy(t)?,
                    t if p == P::place_self => self_kw(t, true)?,
                    t => align_kw(t, true)?,
                };
                match p {
                    P::place_items => (self.align_items, self.justify_items) = (a, b),
                    P::place_content => (self.align_content, self.justify_content) = (a, b),
                    _ => (self.align_self, self.justify_self) = (a, b),
                }
            }
            P::gap | P::grid_gap => {
                let g = |t: &Tok| if t.is_ident("normal") { Some(Len::Auto) } else { pln(t) };
                self.row_gap = g(one)?;
                self.col_gap = w.get(1).map_or(Some(self.row_gap.clone()), |t| g(t))?;
            }
            P::row_gap | P::grid_row_gap => set!(row_gap, if one.is_ident("normal") { Some(Len::Auto) } else { pln(one) }),
            P::column_gap | P::grid_column_gap => set!(col_gap, if one.is_ident("normal") { Some(Len::Auto) } else { pln(one) }),
            P::grid_template_columns => self.grid_cols = Rc::new(tracks(t, cx)?),
            P::grid_template_rows => self.grid_rows = Rc::new(tracks(t, cx)?),
            P::grid if t.iter().any(|t| t.is_ident("auto-flow")) => {
                // One side lists tracks, the other says how those made automatically are.
                let (a, b) = t.split_at(t.iter().position(|t| *t == Tok::Delim('/'))?);
                let by_col = b.iter().any(|t| t.is_ident("auto-flow"));
                let (list, auto) = if by_col { (a, &b[1..]) } else { (&b[1..], a) };
                let auto = words(auto);
                let list = Rc::new(tracks(list, cx)?);
                let size: Rc<[Track]> = auto.iter().filter(|t| !t.is_ident("auto-flow") && !t.is_ident("dense")).map(|t| track(t, cx)).collect::<Option<_>>()?;
                (self.grid_flow_col, self.grid_dense) = (by_col, auto.iter().any(|t| t.is_ident("dense")));
                (self.grid_rows, self.grid_cols, self.auto_rows, self.auto_cols) = Default::default();
                self.grid_areas = Rc::new([]);
                if by_col {
                    (self.grid_rows, self.auto_cols) = (list, size);
                } else {
                    (self.grid_cols, self.auto_rows) = (list, size);
                }
            }
            P::grid_template | P::grid => {
                let mut it = t.split(|t| *t == Tok::Delim('/'));
                let rows = it.next()?;
                let none: Rc<[Track]> = Rc::new([]);
                if p == P::grid {
                    // `auto-flow [dense] <size of rows> / <columns>`, or the other way round.
                    let cols = it.clone().next();
                    let flow = |t: &[Tok]| t.iter().any(|t| t.is_ident("auto-flow"));
                    let col = cols.is_some_and(flow);
                    if col || flow(rows) {
                        let (auto, other) = if col { (cols?, rows) } else { (rows, cols?) };
                        let other = Rc::new(tracks(other, cx)?);
                        let size: Rc<[Track]> = words(auto).iter().filter(|t| !t.is_ident("auto-flow") && !t.is_ident("dense")).map(|t| track(t, cx)).collect::<Option<Vec<_>>>()?.into();
                        (self.grid_flow_col, self.grid_dense) = (col, auto.iter().any(|t| t.is_ident("dense")));
                        self.grid_areas = Rc::new([]);
                        (self.grid_rows, self.grid_cols, self.auto_rows, self.auto_cols) = if col { (other, Default::default(), none, size) } else { (Default::default(), other, size, none) };
                        return Some(());
                    }
                }
                let strs = areas(rows.iter().filter_map(|t| if let Tok::Str(s) = t { Some(&**s) } else { None }))?;
                let mut rest: Vec<Tok> = vec![];
                // Rows of areas without a size of their own are `auto`.
                let mut open = false;
                for t in words(rows).iter() {
                    match t {
                        Tok::Str(_) => {
                            if open {
                                rest.push(Tok::Ident("auto".into()));
                            }
                            open = true;
                        }
                        t => {
                            if open && matches!(t, Tok::Square(_)) {
                                rest.push(Tok::Ident("auto".into()));
                            }
                            open = false;
                            // The end of one row and the start of the next are the same line.
                            if let (Tok::Square(n), Some(Tok::Square(l))) = (t, rest.last()) {
                                let both = l.iter().chain([&Tok::Ws]).chain(n.iter()).cloned().collect::<Vec<_>>();
                                rest.pop();
                                rest.push(Tok::Square(both.into()));
                                continue;
                            }
                            rest.push((*t).clone());
                        }
                    }
                }
                if open && !rest.is_empty() {
                    rest.push(Tok::Ident("auto".into()));
                }
                let r = if trim(&rest).is_empty() { Tracks::default() } else { tracks(&rest, cx)? };
                let c = it.next().map_or(Some(Tracks::default()), |t| tracks(t, cx))?;
                if p == P::grid {
                    (self.grid_flow_col, self.grid_dense, self.auto_rows, self.auto_cols) = (false, false, none.clone(), none);
                }
                self.grid_rows = Rc::new(r);
                self.grid_cols = Rc::new(c);
                self.grid_areas = strs.into();
            }
            P::grid_template_areas if single && one.is_ident("none") => self.grid_areas = Rc::new([]),
            P::grid_template_areas => {
                let l = w.iter().map(|t| if let Tok::Str(s) = t { Some(&**s) } else { None }).collect::<Option<Vec<&str>>>()?;
                self.grid_areas = areas(l.into_iter())?.into();
            }
            P::grid_auto_columns => self.auto_cols = w.iter().map(|t| track(t, cx)).collect::<Option<Vec<_>>>()?.into(),
            P::grid_auto_rows => self.auto_rows = w.iter().map(|t| track(t, cx)).collect::<Option<Vec<_>>>()?.into(),
            P::grid_auto_flow => {
                self.grid_flow_col = w.iter().any(|t| t.is_ident("column"));
                self.grid_dense = w.iter().any(|t| t.is_ident("dense"));
            }
            P::grid_column | P::grid_row => {
                let v = grid_lines(t, cx, 2)?;
                let l = [v[0], second_line(&v, 1, v[0])];
                if p == P::grid_column {
                    self.grid_col = l
                } else {
                    self.grid_row = l
                }
            }
            P::grid_column_start => set!(grid_col[0], grid_line(t, cx)),
            P::grid_column_end => set!(grid_col[1], grid_line(t, cx)),
            P::grid_row_start => set!(grid_row[0], grid_line(t, cx)),
            P::grid_row_end => set!(grid_row[1], grid_line(t, cx)),
            P::grid_area => {
                let v = grid_lines(t, cx, 4)?;
                let cs = second_line(&v, 1, v[0]);
                self.grid_row = [v[0], second_line(&v, 2, v[0])];
                self.grid_col = [cs, second_line(&v, 3, cs)];
            }
            P::columns | P::column_count | P::column_width => {
                if p != P::column_width {
                    self.columns.0 = None;
                }
                if p != P::column_count {
                    self.columns.1 = Len::Auto;
                }
                for t in w.iter() {
                    match number(t, cx) {
                        Some(n) => self.columns.0 = Some(n.max(1.) as u32),
                        None => match sz(t)? {
                            Len::Auto => {}
                            l => self.columns.1 = l,
                        },
                    }
                }
            }
            P::font_family => {
                let v: Vec<Rc<str>> = split_comma(t)
                    .into_iter()
                    .map(|f| match f {
                        [Tok::Str(s)] => s.clone(),
                        f => f.iter().map(|t| if let Tok::Ident(i) = t { i.to_string() } else { " ".into() }).collect::<String>().into(),
                    })
                    .collect();
                self.font_family = v.into();
            }
            P::font_size => {
                let base = parent.font_size / parent.zoom * self.zoom;
                self.fs_abs = match one {
                    Tok::Ident(i) => i.to_ascii_lowercase().ends_with("er") && parent.fs_abs,
                    Tok::Pct(_) => parent.fs_abs,
                    Tok::Dim(_, u) => !matches!(&**u, "em" | "ex" | "ch" | "cap" | "ic" | "lh") || parent.fs_abs,
                    _ => true,
                };
                self.font_size = match one {
                    Tok::Ident(i) => {
                        let k = match i.to_ascii_lowercase().as_str() {
                            "xx-small" => 9.,
                            "x-small" => 10.,
                            "small" => 13.,
                            "medium" => 16.,
                            "large" => 18.,
                            "x-large" => 24.,
                            "xx-large" => 32.,
                            "xxx-large" => 48.,
                            "smaller" => base / 1.2 / self.zoom,
                            "larger" => base * 1.2 / self.zoom,
                            _ => return None,
                        };
                        k * self.zoom
                    }
                    t => {
                        let cx = Cx { em: base, zoom: self.zoom, ..cx.clone() };
                        first_only(!negative(t))?;
                        length(t, &cx)?.px(base).max(0.)
                    }
                }
            }
            P::font_weight => {
                self.font_weight = match one {
                    t if t.is_ident("normal") => 400,
                    t if t.is_ident("bold") => 700,
                    t if t.is_ident("bolder") => if parent.font_weight < 350 { 400 } else if parent.font_weight < 550 { 700 } else { 900 },
                    t if t.is_ident("lighter") => if parent.font_weight < 550 { 100 } else if parent.font_weight < 750 { 400 } else { 700 },
                    t => number(t, cx)?.clamp(1., 1000.) as u16,
                }
            }
            P::font_style => {
                first_only(["normal", "italic", "oblique"].iter().any(|k| one.is_ident(k)))?;
                self.italic = !one.is_ident("normal");
            }
            P::font_variant => {
                let w = words(t);
                let mut f = Forms::default();
                if single && one.is_ident("none") {
                    f.ligatures = 1;
                } else if !(single && one.is_ident("normal")) {
                    for x in w.iter().copied() {
                        let x = std::slice::from_ref(&x);
                        let to = [
                            (&mut f.ligatures, &forms::LIGATURES[1..], 1),
                            (&mut f.caps, forms::CAPS, 0),
                            (&mut f.numeric, forms::NUMERIC, 0),
                            (&mut f.east_asian, forms::EAST_ASIAN, 0),
                            (&mut f.place, forms::PLACE, 0),
                        ];
                        let (to, bit) = to.into_iter().find_map(|(to, l, skip)| Some((to, one_of(x, l)? << skip)))?;
                        first_only(*to & bit == 0)?;
                        *to |= bit;
                    }
                }
                let to = &mut self.ink.forms;
                (to.ligatures, to.caps, to.numeric, to.east_asian, to.place) = (f.ligatures, f.caps, f.numeric, f.east_asian, f.place);
            }
            P::font_variant_ligatures => self.ink.forms.ligatures = if one.is_ident("none") && single { 1 } else { set_of(&words(t), forms::LIGATURES).filter(|v| v & 1 == 0)? },
            P::font_variant_caps => self.ink.forms.caps = set_of(&words(t), forms::CAPS)?,
            P::font_variant_numeric => self.ink.forms.numeric = set_of(&words(t), forms::NUMERIC)?,
            P::font_variant_east_asian => self.ink.forms.east_asian = set_of(&words(t), forms::EAST_ASIAN)?,
            P::font_variant_position => self.ink.forms.place = set_of(&words(t), forms::PLACE)?,
            P::font_feature_settings | P::webkit_font_feature_settings => {
                self.ink.forms.feats = named(t, |v| match v {
                    None => Some(1),
                    Some(Tok::Num(n)) if *n >= 0. && n.fract() == 0. => Some(*n as u32),
                    Some(t) if t.is_ident("on") => Some(1),
                    Some(t) if t.is_ident("off") => Some(0),
                    _ => None,
                })?
            }
            P::font_variation_settings => self.ink.forms.axes = named(t, |v| number(v?, cx).map(f32::to_bits))?,
            P::font_stretch => {
                first_only(single)?;
                self.ink.forms.wide = stretch(one)?
            }
            P::font_kerning => {
                first_only(single && ["auto", "normal", "none"].iter().any(|k| one.is_ident(k)))?;
                self.ink.forms.no_kern = one.is_ident("none")
            }
            // What `lang` says, see `presentational`.
            P::webkit_locale => {
                let (Tok::Ident(l) | Tok::Str(l)) = one else { return None };
                let l = l.split('-').next().unwrap_or("").to_ascii_lowercase();
                self.ink.forms.arabic = matches!(l.as_str(), "ar" | "arz" | "ary" | "fa" | "ur" | "ps" | "ckb" | "sd" | "ug" | "ks" | "pnb" | "azb");
            }
            P::font_optical_sizing => {
                first_only(single && ["auto", "none"].iter().any(|k| one.is_ident(k)))?;
                self.ink.forms.no_size = one.is_ident("none")
            }
            P::font => {
                if single {
                    // Safari's own ones have to stay unknown, as sites ask `@supports` for them.
                    first_only(["caption", "icon", "menu", "message-box", "small-caption", "status-bar"].iter().any(|k| one.is_ident(k)))?;
                    self.font_family = Rc::new(["system-ui".into()]);
                    self.reset_forms();
                    return Some(());
                }
                let i = t.iter().position(|t| length(t, cx).is_some() || ["xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large", "xxx-large", "smaller", "larger"].iter().any(|k| t.is_ident(k)))?;
                // A size alone is not enough.
                first_only(t[i + 1..].iter().any(|t| matches!(t, Tok::Ident(_) | Tok::Str(_))))?;
                (self.font_weight, self.italic, self.line_height) = (400, false, LineHeight::Normal);
                self.reset_forms();
                for x in words(&t[..i]).iter().copied() {
                    if x.is_ident("italic") || x.is_ident("oblique") {
                        self.italic = true;
                    } else if x.is_ident("small-caps") {
                        self.ink.forms.caps = 1;
                    } else if let Some(w) = stretch(x).filter(|w| *w != 0) {
                        self.ink.forms.wide = w;
                    } else if !x.is_ident("normal") {
                        self.apply(Atom::new("font-weight"), std::slice::from_ref(x), parent, cx);
                    }
                }
                self.apply(Atom::new("font-size"), &t[i..=i], parent, cx)?;
                let mut rest = trim(&t[i + 1..]);
                if rest.first() == Some(&Tok::Delim('/')) {
                    rest = trim(&rest[1..]);
                    let cx = Cx { em: self.font_size, ..cx.clone() };
                    self.apply(Atom::new("line-height"), rest.get(..1)?, parent, &cx)?;
                    rest = trim(&rest[1..]);
                }
                self.apply(Atom::new("font-family"), rest, parent, cx)?;
            }
            P::line_height => {
                first_only(!negative(one))?;
                self.line_height = if one.is_ident("normal") {
                    LineHeight::Normal
                } else if let Some(n) = number(one, cx) {
                    LineHeight::Mul(n)
                } else {
                    LineHeight::Px(ln(one)?.px(cx.em))
                }
            }
            P::letter_spacing => self.letter_spacing = if one.is_ident("normal") { 0. } else { ln(one)?.px(cx.em) },
            P::word_spacing => self.word_spacing = if one.is_ident("normal") { 0. } else { ln(one)?.px(cx.em) },
            P::text_align => {
                (self.text_align, self.align_kids) = match one {
                    // Of `th`: only if nothing around it says otherwise.
                    t if t.is_ident("-internal-center") && parent.text_align != TextAlign::Start => (parent.text_align, parent.align_kids),
                    t if t.is_ident("-internal-center") => (TextAlign::Center, false),
                    t => (TextAlign::parse(t)?, matches!(t, Tok::Ident(i) if i.starts_with("-webkit-"))),
                }
            }
            P::text_indent => set!(text_indent, ln(one)),
            P::text_transform => set!(text_transform, TextTransform::parse(one)),
            P::white_space => {
                (self.ws_pre, self.ws_lines, self.ws_wrap) = match one {
                    t if t.is_ident("normal") => (false, false, true),
                    t if t.is_ident("nowrap") && single => (false, false, false),
                    t if t.is_ident("pre") => (true, true, false),
                    t if t.is_ident("pre-wrap") || t.is_ident("break-spaces") => (true, true, true),
                    t if t.is_ident("pre-line") => (false, true, true),
                    _ => {
                        // What it keeps, and whether lines break.
                        let (mut keep, mut wrap) = (None, None);
                        for t in w.iter() {
                            match ["collapse", "preserve", "preserve-breaks", "break-spaces"].iter().position(|k| t.is_ident(k)) {
                                Some(k) => first_only(keep.replace(k).is_none())?,
                                None => first_only((t.is_ident("wrap") || t.is_ident("nowrap")) && wrap.replace(t.is_ident("wrap")).is_none())?,
                            }
                        }
                        (matches!(keep, Some(1 | 3)), matches!(keep, Some(1..)), wrap.unwrap_or(true))
                    }
                };
                first_only(single || !["normal", "pre", "pre-wrap", "pre-line"].iter().any(|k| w.iter().any(|t| t.is_ident(k))))?;
                self.forget(&["white-space-collapse", "text-wrap-style"]);
                if let Some(t) = w.iter().find(|t| t.is_ident("break-spaces")) {
                    self.also("white-space-collapse", std::slice::from_ref(t), cx);
                }
            }
            P::white_space_collapse => (self.ws_pre, self.ws_lines) = (one.is_ident("preserve") || one.is_ident("break-spaces"), !one.is_ident("collapse")),
            P::text_wrap => {
                let words = |l: &[&str]| w.iter().filter(|t| l.iter().any(|k| t.is_ident(k))).count();
                first_only(words(&["wrap", "nowrap"]) < 2 && words(&["auto", "balance", "stable", "pretty"]) < 2 && words(&["wrap", "nowrap", "auto", "balance", "stable", "pretty"]) == w.len())?;
                (self.ws_wrap, self.balance) = (!w.iter().any(|x| x.is_ident("nowrap")), w.iter().any(|x| x.is_ident("balance")));
                self.forget(&["text-wrap-style"]);
                if let Some(t) = w.iter().find(|t| t.is_ident("stable") || t.is_ident("pretty")) {
                    self.also("text-wrap-style", std::slice::from_ref(t), cx);
                }
            }
            P::text_wrap_mode => self.ws_wrap = !one.is_ident("nowrap"),
            P::text_wrap_style => self.balance = one.is_ident("balance"),
            P::word_break => set!(word_break, WordBreak::parse(one)),
            P::overflow_wrap | P::word_wrap => set!(overflow_wrap, OverflowWrap::parse(one)),
            P::visibility => {
                first_only(["visible", "hidden", "collapse"].iter().any(|k| one.is_ident(k)))?;
                self.visible = one.is_ident("visible");
            }
            P::cursor => self.cursor = split_comma(t).last().and_then(|t| words(t).first().and_then(|t| Cursor::parse(t)))?,
            P::list_style_type => self.set_list(one)?,
            P::list_style_position => self.list_inside = one.is_ident("inside"),
            P::list_style => {
                (self.list_inside, self.list_style, self.ink.mark) = (false, ListStyle::Disc, None);
                self.forget(&["list-style-type", "list-style-image"]);
                for t in w.iter() {
                    if t.is_ident("inside") || t.is_ident("outside") {
                        self.list_inside = t.is_ident("inside");
                    } else {
                        let p = if self.set_list(t).is_some() { "list-style-type" } else { "list-style-image" };
                        self.also(p, std::slice::from_ref(t), cx);
                    }
                }
            }
            P::list_style_image => {}
            P::quotes => self.ink.quotes = match w[..] {
                [t] if t.is_ident("auto") => None,
                [t] if t.is_ident("none") => Some([].into()),
                _ if w.len() % 2 == 0 => Some(w.iter().map(|t| if let Tok::Str(s) = t { Some(s.clone()) } else { None }).collect::<Option<Vec<_>>>()?.into()),
                _ => return None,
            },
            P::pointer_events => self.pointer_events = !one.is_ident("none"),
            P::user_select | P::webkit_user_select => self.user_select = !one.is_ident("none"),
            P::border_collapse => self.border_collapse = one.is_ident("collapse"),
            P::caption_side => self.caption_bottom = one.is_ident("bottom"),
            P::border_spacing => {
                let a = length_px(one, cx)?;
                self.ink.border_spacing = (a, w.get(1).map_or(Some(a), |t| length_px(t, cx))?);
            }
            P::table_layout => self.table_fixed = one.is_ident("fixed"),
            P::direction => self.rtl = one.is_ident("rtl"),
            P::unicode_bidi => set!(bidi, Bidi::parse(one)),
            P::text_shadow => set!(ink.text_shadow, shadows(t, cx)),
            P::tab_size => self.ink.tab_size = match number(one, cx) { Some(n) => n, None => -length_px(one, cx)? },
            P::fill | P::stroke => {
                let v = match one {
                    t if t.is_ident("none") => SvgPaint::None,
                    t if t.is_ident("currentcolor") || t.is_ident("context-fill") || t.is_ident("context-stroke") => SvgPaint::Current,
                    Tok::Url(u) => SvgPaint::Url(Atom::new(u.rsplit('#').next().unwrap_or(""))),
                    t => SvgPaint::Color(color(t, cx)?),
                };
                if p == P::fill {
                    self.ink.fill = v
                } else {
                    self.ink.stroke = v
                }
            }
            P::stroke_width => self.ink.stroke_width = ln(one).or_else(|| number(one, cx).map(Len::Px))?,
            P::stroke_linecap => self.ink.stroke_cap = if one.is_ident("round") { 1 } else { 2 * one.is_ident("square") as u8 },
            P::stroke_linejoin => self.ink.stroke_join = if one.is_ident("round") { 1 } else { 2 * one.is_ident("bevel") as u8 },
            P::stroke_miterlimit => set!(ink.stroke_miter, number(one, cx)),
            P::stroke_dasharray => {
                self.ink.stroke_dash = if one.is_ident("none") { Rc::new([]) } else { t.iter().filter(|t| !matches!(t, Tok::Ws | Tok::Comma)).map(|t| number(t, cx).or_else(|| ln(t).map(|l| l.px(100.)))).collect::<Option<Vec<_>>>()?.into() }
            }
            P::stroke_dashoffset => self.ink.stroke_offset = number(one, cx).or_else(|| ln(one).map(|l| l.px(100.)))?,
            P::fill_opacity => self.ink.fill_opacity = num_or_pct(one, cx)?.clamp(0., 1.),
            P::stroke_opacity => self.ink.stroke_opacity = num_or_pct(one, cx)?.clamp(0., 1.),
            P::fill_rule => self.ink.fill_evenodd = one.is_ident("evenodd"),
            P::clip_rule => self.ink.clip_evenodd = one.is_ident("evenodd"),
            P::paint_order => self.ink.line_first = w.iter().position(|t| t.is_ident("stroke")).is_some_and(|i| w[..i].iter().all(|t| t.is_ident("markers"))),
            P::image_rendering => self.ink.pixelated = one.is_ident("pixelated") || one.is_ident("crisp-edges"),
            P::dominant_baseline | P::alignment_baseline => {
                let k = ["middle", "central", "hanging", "text-before-edge", "text-after-edge"].iter().position(|k| one.is_ident(k));
                self.ink.baseline = k.map(|k| k as u8 + 1).or(one.is_ident("text-top").then_some(4)).or((one.is_ident("ideographic") || one.is_ident("text-bottom")).then_some(5)).unwrap_or(0);
            }
            P::vector_effect => self.thin = one.is_ident("non-scaling-stroke"),
            P::transform_box => self.fill_box = ["fill-box", "stroke-box", "content-box", "border-box"].iter().any(|k| one.is_ident(k)),
            P::text_anchor => self.ink.text_anchor = if one.is_ident("middle") { 1 } else { 2 * one.is_ident("end") as u8 },
            P::stop_color => set!(stop_color, color(one, cx)),
            P::stop_opacity => self.stop_opacity = num_or_pct(one, cx)?.clamp(0., 1.),
            P::webkit_text_fill_color => self.ink.text_fill = col(one)?,
            P::webkit_text_stroke => {
                (self.ink.text_line, self.ink.text_line_c) = (0., None);
                for t in w.iter() {
                    if let Some(x) = bw(t) { self.ink.text_line = x } else { self.ink.text_line_c = col(t)? }
                }
            }
            P::webkit_text_stroke_width => set!(ink.text_line, bw(one)),
            P::webkit_text_stroke_color => self.ink.text_line_c = col(one)?,
            P::color_scheme => {
                let has = |k: &str| w.iter().any(|t| t.is_ident(k));
                self.dark = has("dark") && (cx.dark || !has("light"));
            }
            P::accent_color => self.ink.accent = if one.is_ident("auto") { None } else { Some(color(one, cx)?) },
            P::zoom => {
                let z = num_or_pct(one, cx).unwrap_or(1.).clamp(0.1, 10.);
                self.zoom = parent.zoom * z;
                self.font_size = self.font_size * z;
            }
            P::text_overflow => self.text_overflow = one.is_ident("ellipsis"),
            P::webkit_line_clamp => self.line_clamp = if one.is_ident("none") { 0 } else { number(one, cx)? as u32 },
            P::webkit_box_orient => {}
            P::content => {
                if one.is_ident("none") || one.is_ident("normal") {
                    self.content = one.is_ident("none").then(|| [].into());
                    return Some(());
                }
                let t = t.split(|t| *t == Tok::Delim('/')).next()?;
                let mut v = vec![];
                for t in words(t).iter().copied() {
                    v.push(match t {
                        Tok::Str(s) => Content::Str(s.clone()),
                        Tok::Func(n, a) if &**n == "attr" => match trim(a).first()? {
                            Tok::Ident(i) => Content::Attr(Atom::new(i)),
                            _ => return None,
                        },
                        Tok::Func(n, a) if &**n == "counter" || &**n == "counters" => match trim(a).first()? {
                            Tok::Ident(i) => {
                                let sep = a.iter().find_map(|t| if let Tok::Str(s) = t { Some(s.clone()) } else { None }).filter(|_| &**n == "counters");
                                Content::Counter(Atom::new(i), sep, a.iter().rev().find(|t| matches!(t, Tok::Ident(_))).and_then(ListStyle::parse).unwrap_or(ListStyle::Decimal))
                            }
                            _ => return None,
                        },
                        t if t.is_ident("open-quote") => Content::Quote(true, true),
                        t if t.is_ident("close-quote") => Content::Quote(false, true),
                        t if t.is_ident("no-open-quote") => Content::Quote(true, false),
                        t if t.is_ident("no-close-quote") => Content::Quote(false, false),
                        t => Content::Img(image(t, cx)?),
                    });
                }
                self.content = Some(v.into());
            }
            P::counter_reset | P::counter_increment => {
                let mut v = vec![];
                for (i, t) in w.iter().enumerate() {
                    if let Tok::Ident(n) = t {
                        if &**n != "none" {
                            v.push((Atom::new(n), w.get(i + 1).and_then(|t| number(t, cx)).map_or((p == P::counter_increment) as i32, |n| n as i32)));
                        }
                    }
                }
                if p == P::counter_reset {
                    self.counter_reset = v.into()
                } else {
                    self.counter_inc = v.into()
                }
            }
            P::container_type => {
                self.container_high = w.iter().any(|t| t.is_ident("size"));
                self.container = self.container_high || w.iter().any(|t| t.is_ident("inline-size"));
            }
            P::container_name => self.container_name = if let Tok::Ident(i) = one { Some(Atom::new(i)) } else { None },
            P::container => {
                let (name, kind) = t.iter().position(|t| *t == Tok::Delim('/')).map_or((t, &t[..0]), |i| (&t[..i], &t[i + 1..]));
                let fits = |p: &str, t: &[Tok]| super::kept::rule(p).is_some_and(|r| r.takes(t));
                first_only(fits("container-name", name) && (kind.is_empty() && !t.contains(&Tok::Delim('/')) || fits("container-type", kind)))?;
                self.forget(&["container-name", "container-type"]);
                self.container_name = if let Tok::Ident(i) = one { Some(Atom::new(i)) } else { None };
                self.container_high = w.iter().any(|t| t.is_ident("size"));
                self.container = self.container_high || w.iter().any(|t| t.is_ident("inline-size"));
                self.also("container-name", name, cx);
            }
            P::contain => self.contain = containment(&w)?,
            P::content_visibility => set!(skip, Skip::parse(one)),
            P::contain_intrinsic_size => {
                let (a, i) = blank(&w, 0, cx)?;
                self.blank = [a, if i < w.len() { blank(&w, i, cx).filter(|b| b.1 == w.len())?.0 } else { a }];
            }
            P::contain_intrinsic_width | P::contain_intrinsic_inline_size => self.blank[0] = blank(&w, 0, cx).filter(|b| b.1 == w.len())?.0,
            P::contain_intrinsic_height | P::contain_intrinsic_block_size => self.blank[1] = blank(&w, 0, cx).filter(|b| b.1 == w.len())?.0,
            P::perspective | P::webkit_perspective => self.perspective = if one.is_ident("none") { None } else { Some(length_px(one, cx).filter(|v| *v >= 0.)?) },
            P::appearance | P::webkit_appearance => self.appearance = !one.is_ident("none") && !one.is_ident("textfield"),
            P::object_fit => set!(object_fit, Fit::parse(one)),
            P::object_position => set!(object_pos, position(t, cx)),
            P::scrollbar_width => self.scrollbar_none = one.is_ident("none"),
            P::opacity => self.opacity = num_or_pct(one, cx)?.clamp(0., 1.),
            P::background_color => set!(bg_color, color(one, cx)),
            P::background_image => set!(bg_image, list(t, |t| opt_image(t, cx))),
            P::background_position => set!(bg_pos, list(t, |t| position(t, cx))),
            P::background_position_x => self.bg_pos = Rc::new([(position(t, cx)?.0, self.bg_pos[0].1.clone())]),
            P::background_position_y => {
                let y = if ln(one).is_some() { ln(one)? } else { position(t, cx)?.1 };
                self.bg_pos = Rc::new([(self.bg_pos[0].0.clone(), y)])
            }
            P::background_size => set!(bg_size, list(t, |t| bg_size(t, cx))),
            P::background_repeat => set!(bg_repeat, list(t, bg_repeat)),
            P::background_clip | P::webkit_background_clip => set!(bg_clip, list(t, |t| BgBox::parse(t.first()?))),
            P::background_origin => set!(bg_origin, list(t, |t| BgBox::parse(t.first()?))),
            P::background_attachment => self.bg_fixed = one.is_ident("fixed"),
            P::background => {
                let b = background(t, cx, BgBox::Padding)?;
                self.forget(&["background-attachment"]);
                self.bg_color = b.color;
                self.bg_image = b.image.into();
                self.bg_pos = b.pos.into();
                self.bg_size = b.size.into();
                self.bg_repeat = b.repeat.into();
                self.bg_clip = b.clip.into();
                self.bg_origin = b.origin.into();
                self.bg_fixed = b.fixed;
            }
            P::mask | P::webkit_mask => {
                let kept: Vec<Tok> = t.iter().filter(|t| Compose::parse(t).is_none() && !["alpha", "luminance", "match-source"].iter().any(|k| t.is_ident(k))).cloned().collect();
                let b = background(&kept, cx, BgBox::Border)?;
                self.mask_comp = split_comma(t).iter().map(|l| l.iter().find_map(Compose::parse).unwrap_or(Compose::Add)).collect();
                self.mask_clip = b.clip.into();
                self.mask_origin = b.origin.into();
                self.mask_image = b.image.into();
                self.mask_pos = b.pos.into();
                self.mask_size = b.size.into();
                self.mask_repeat = b.repeat.into();
            }
            P::mask_image | P::webkit_mask_image => set!(mask_image, list(t, |t| opt_image(t, cx))),
            P::mask_position | P::webkit_mask_position => set!(mask_pos, list(t, |t| position(t, cx))),
            P::mask_size | P::webkit_mask_size => set!(mask_size, list(t, |t| bg_size(t, cx))),
            P::mask_repeat | P::webkit_mask_repeat => set!(mask_repeat, list(t, bg_repeat)),
            P::mask_clip | P::webkit_mask_clip => set!(mask_clip, list(t, |t| BgBox::parse(t.first()?))),
            P::mask_origin | P::webkit_mask_origin => set!(mask_origin, list(t, |t| BgBox::parse(t.first()?))),
            P::mask_composite | P::webkit_mask_composite => set!(mask_comp, list(t, |t| Compose::parse(t.first()?))),
            P::box_shadow | P::webkit_box_shadow => set!(shadow, shadows(t, cx)),
            P::outline => {
                let (mut wd, mut st, mut c) = (3., BorderStyle::None, None);
                for t in w.iter() {
                    if let Some(x) = bw(t) {
                        wd = x
                    } else if t.is_ident("auto") {
                        // The one style that outlines do not have.
                        st = BorderStyle::Hidden
                    } else if let Some(x) = BorderStyle::parse(t) {
                        st = x
                    } else {
                        c = col(t)?
                    }
                }
                (self.outline_w, self.outline_s, self.outline_c) = (wd, st, c);
            }
            P::outline_width => set!(outline_w, bw(one)),
            P::outline_style => set!(outline_s, if one.is_ident("auto") { Some(BorderStyle::Hidden) } else { BorderStyle::parse(one).filter(|s| *s != BorderStyle::Hidden) }),
            P::outline_color => set!(outline_c, col(one)),
            P::outline_offset => set!(outline_off, length_px(one, cx)),
            P::transform | P::webkit_transform => set!(transform, transforms(t, cx)),
            P::translate => self.translate = if one.is_ident("none") { first_only(single)?; None } else if w.len() > 3 { return None } else { Some((ln(one)?, w.get(1).map_or(Some(Len::ZERO), |t| ln(t))?)) },
            P::rotate => {
                self.rotate = match &w[..] {
                    [t] if t.is_ident("none") => None,
                    [Tok::Num(_)] => return None,
                    [t] => Some((0, angle(t, cx)?)),
                    [n, a] => {
                        // The angle may come first.
                        let (n, a) = if matches!(n, Tok::Ident(_)) { (n, a) } else { (a, n) };
                        Some((["z", "x", "y"].iter().position(|k| n.is_ident(k))? as u8, angle(a, cx)?))
                    }
                    [x, y, z, a] => Some(match (number(x, cx)?, number(y, cx)?, number(z, cx)?, angle(a, cx)?) {
                        (0., 0., z, a) => (0, if z < 0. { -a } else { a }),
                        (x, y, _, a) => (if y.abs() > x.abs() { 2 } else { 1 }, a),
                    }),
                    _ => return None,
                }
            }
            P::scale => {
                self.scale = if one.is_ident("none") {
                    None
                } else {
                    let a = num_or_pct(one, cx)?;
                    // What is across the page is not drawn.
                    w.get(2).map_or(Some(0.), |t| num_or_pct(t, cx))?;
                    Some((a, w.get(1).map_or(Some(a), |t| num_or_pct(t, cx))?))
                }
            }
            P::transform_origin | P::webkit_transform_origin => {
                first_only(w.len() < 4)?;
                let n = if w.len() == 3 { t.iter().rposition(|t| *t == Tok::Ws).unwrap_or(t.len()) } else { t.len() };
                set!(origin, position(&t[..n], cx))
            }
            P::filter | P::webkit_filter => set!(filter, filters(t, cx)),
            P::backdrop_filter => set!(backdrop, filters(t, cx)),
            P::clip_path | P::webkit_clip_path => {
                self.clip_path = match one {
                    t if t.is_ident("none") => ClipPath::None,
                    Tok::Url(u) => ClipPath::Url(Atom::new(u.trim_start_matches('#'))),
                    Tok::Func(n, a) => {
                        let at = a.iter().position(|t| t.is_ident("at"));
                        let pos = at.map_or(Some((Len::Pct(0.5), Len::Pct(0.5))), |i| position(&a[i + 1..], cx))?;
                        let pre = &a[..at.unwrap_or(a.len())];
                        match &**n {
                            "inset" => {
                                let r = pre.iter().position(|t| t.is_ident("round"));
                                let v: Vec<Len> = words(&pre[..r.unwrap_or(pre.len())]).into_iter().map(|t| ln(t)).collect::<Option<_>>()?;
                                ClipPath::Inset(four(&v)?, r.and_then(|r| ln(words(&pre[r + 1..]).first()?)).unwrap_or(Len::ZERO))
                            }
                            // Counted from the top and left; `auto` is the edge.
                            "rect" => {
                                let [t, r, b, l] = words(pre)[..] else { return None };
                                let far = |t: &Tok| if t.is_ident("auto") { Some(Len::ZERO) } else { ln(t)?.rest() };
                                let near = |t: &Tok| if t.is_ident("auto") { Some(Len::ZERO) } else { ln(t) };
                                ClipPath::Inset([near(t)?, far(r)?, far(b)?, near(l)?], Len::ZERO)
                            }
                            "circle" => ClipPath::Circle(words(pre).first().and_then(|t| ln(t)), pos),
                            "ellipse" => {
                                let v = words(pre);
                                ClipPath::Ellipse(v.first().and_then(|t| ln(t)).unwrap_or(Len::Pct(0.5)), v.get(1).and_then(|t| ln(t)).unwrap_or(Len::Pct(0.5)), pos)
                            }
                            "polygon" => {
                                let mut v = vec![];
                                for p in split_comma(a) {
                                    let p = words(p);
                                    if p.len() == 2 {
                                        v.push((ln(p[0])?, ln(p[1])?));
                                    }
                                }
                                ClipPath::Polygon(v.into())
                            }
                            "path" => ClipPath::Path(a.iter().find_map(|t| if let Tok::Str(s) = t { Some(s.clone()) } else { None })?),
                            _ => return None,
                        }
                    }
                    _ => ClipPath::None,
                }
            }
            P::clip => {
                self.clip = match one {
                    t if t.is_ident("auto") => None,
                    Tok::Func(n, a) if &**n == "rect" => {
                        let v = a.iter().filter(|t| !matches!(t, Tok::Ws | Tok::Comma)).map(|t| if t.is_ident("auto") { Some(None) } else { length_px(t, cx).map(Some) }).collect::<Option<Vec<_>>>()?;
                        Some(v.try_into().ok()?)
                    }
                    _ => return None,
                }
            }
            P::mix_blend_mode => set!(blend, Blend::parse(one)),
            P::isolation => self.isolate = one.is_ident("isolate"),
            P::text_decoration | P::text_decoration_line => {
                let mut line = 0;
                if p == P::text_decoration {
                    (self.deco_color, self.deco_style, self.deco_thick) = (None, BorderStyle::Solid, None);
                }
                for t in w.iter() {
                    match t {
                        t if t.is_ident("underline") => line |= UNDERLINE,
                        t if t.is_ident("overline") => line |= OVERLINE,
                        t if t.is_ident("line-through") => line |= LINE_THROUGH,
                        t if ["none", "auto", "from-font", "blink", "wavy"].iter().any(|k| t.is_ident(k)) => {}
                        t => {
                            if let Some(s) = BorderStyle::parse(t) {
                                self.deco_style = s;
                            } else if let Some(l) = ln(t) {
                                self.deco_thick = Some(l.px(cx.em));
                            } else {
                                self.deco_color = col(t)?;
                            }
                        }
                    }
                }
                self.deco_line = line;
                if p == P::text_decoration {
                    self.forget(&["text-decoration-style", "text-decoration-thickness"]);
                    for (p, k) in [("text-decoration-style", "wavy"), ("text-decoration-thickness", "from-font")] {
                        if let Some(t) = w.iter().find(|t| t.is_ident(k)) {
                            self.also(p, std::slice::from_ref(t), cx);
                        }
                    }
                }
            }
            P::text_decoration_color => self.deco_color = col(one)?,
            P::text_decoration_style => self.deco_style = BorderStyle::parse(one).unwrap_or(BorderStyle::Solid),
            P::text_decoration_thickness => self.deco_thick = ln(one).map(|l| l.px(cx.em)),
            P::text_underline_offset => self.deco_offset = ln(one).map(|l| l.px(cx.em)),
            P::backface_visibility | P::webkit_backface_visibility => self.back_hidden = one.is_ident("hidden"),
            P::transform_style | P::webkit_transform_style => self.deep = one.is_ident("preserve-3d"),
            P::will_change => {
                (self.will, self.will_text) = if w.len() == 1 && one.is_ident("auto") {
                    (0, None)
                } else {
                    let names = list(t, |t| match &words(t)[..] {
                        [t @ Tok::Ident(n)] if !["auto", "none", "all", "initial", "inherit", "unset", "revert", "revert-layer", "default"].iter().any(|k| t.is_ident(k)) => Some(n.clone()),
                        _ => None,
                    })?;
                    (names.iter().fold(0, |m, n| m | will::of(n)), Some(names.join(", ").into()))
                }
            }
            P::webkit_app_region => self.drag_region = Some(one.is_ident("drag")),
            P::transition | P::webkit_transition => set!(transition, transitions(t, cx)),
            P::animation | P::webkit_animation => set!(animation, animations(t, cx)),
            P::transition_property | P::transition_duration | P::transition_delay | P::transition_timing_function => return self.apply_timing(p, t, cx),
            P::animation_name | P::animation_duration | P::animation_delay | P::animation_timing_function | P::animation_iteration_count | P::animation_direction | P::animation_fill_mode | P::animation_play_state => return self.apply_timing(p, t, cx),
            _ => {
                let p = prop.as_str();
                if let Some(l) = super::kept::expand(p, t) {
                    for (p, t) in l {
                        first_only(self.set(Atom::new(p), &t, parent, cx))?;
                    }
                    return Some(());
                }
                return first_only(is_ignored(p) || p.starts_with("transition-") || p.starts_with("animation-") && !p.starts_with("animation-timeline") && !p.starts_with("animation-range"));
            }
        }
        Some(())
    }

    fn apply_timing(&mut self, p: u32, t: &[Tok], cx: &Cx) -> Option<()> {
        let parts = split_comma(t);
        let times = || parts.iter().map(|t| time(t.first()?, cx)).collect::<Option<Vec<f32>>>();
        let eases = || parts.iter().map(|t| Easing::parse(t.first()?, cx)).collect::<Option<Vec<_>>>();
        let idents = || parts.iter().map(|t| if let Some(Tok::Ident(i) | Tok::Str(i)) = t.first() { Some(i.clone()) } else { None }).collect::<Option<Vec<_>>>();
        let tb = Transition { prop: Atom::new("all"), dur: 0., delay: 0., ease: Easing::EASE };
        let ab = Animation { name: Atom::new(""), dur: 0., delay: 0., ease: Easing::EASE, count: 1., reverse: false, alternate: false, fill_fwd: false, fill_back: false, paused: false };
        let (tr, an) = (self.transition.clone(), self.animation.clone());
        match p {
            P::transition_property => self.transition = relist(&tr, idents()?, tb, true, |t, v| t.prop = Atom::new(if &*v == "none" { "" } else { &v })),
            P::transition_duration => self.transition = relist(&tr, times()?, tb, false, |t, v| t.dur = v),
            P::transition_delay => self.transition = relist(&tr, times()?, tb, false, |t, v| t.delay = v),
            P::transition_timing_function => self.transition = relist(&tr, eases()?, tb, false, |t, v| t.ease = v),
            P::animation_name => self.animation = relist(&an, idents()?, ab, true, |a, v| a.name = Atom::new(if &*v == "none" { "" } else { &v })),
            P::animation_duration => self.animation = relist(&an, times()?, ab, false, |a, v| a.dur = v),
            P::animation_delay => self.animation = relist(&an, times()?, ab, false, |a, v| a.delay = v),
            P::animation_timing_function => self.animation = relist(&an, eases()?, ab, false, |a, v| a.ease = v),
            P::animation_iteration_count => {
                let v = parts.iter().map(|t| if t.first()?.is_ident("infinite") { Some(f32::INFINITY) } else { number(&t[0], cx) }).collect::<Option<Vec<_>>>()?;
                self.animation = relist(&an, v, ab, false, |a, v| a.count = v)
            }
            P::animation_direction => self.animation = relist(&an, idents()?, ab, false, |a, v| (a.reverse, a.alternate) = dir(&v)),
            P::animation_fill_mode => self.animation = relist(&an, idents()?, ab, false, |a, v| (a.fill_fwd, a.fill_back) = (matches!(&*v, "forwards" | "both"), matches!(&*v, "backwards" | "both"))),
            P::animation_play_state => self.animation = relist(&an, idents()?, ab, false, |a, v| a.paused = &*v == "paused"),
            _ => {}
        }
        Some(())
    }

    /// Final adjustments that depend on several properties at once.
    /// A field, a button or the like (`tag`) is never part of a table nor broken into lines. One without `look`, its
    /// appearance, is only what it has to be to have a size.
    pub fn as_control(&mut self, tag: &str, look: bool) {
        self.display = match self.display {
            Display::Contents if tag != "button" => Display::None,
            Display::Inline if look || !matches!(tag, "meter" | "progress") => Display::InlineBlock,
            Display::InlineTable | Display::Row | Display::RowGroup | Display::Cell | Display::Caption | Display::Col if look => Display::InlineBlock,
            Display::Table | Display::ListItem if look => Display::Block,
            d => d,
        };
    }

    fn reset_forms(&mut self) {
        self.forget(&["font-style", "font-kerning", "font-size-adjust", "font-variant-alternates", "font-variant-emoji", "font-language-override", "font-palette"]);
        let plain = Forms { arabic: self.ink.forms.arabic, ..Forms::default() };
        if self.ink.forms != plain {
            self.ink.forms = plain;
        }
    }

    /// `rtl`: lines run from right to left in the parent.
    pub fn finish(&mut self, is_root: bool, parent_display: Display, rtl: bool) {
        self.float = match self.float {
            Float::Start => if rtl { Float::Right } else { Float::Left },
            Float::End => if rtl { Float::Left } else { Float::Right },
            f => f,
        };
        self.clear = match self.clear {
            Clear::Start => if rtl { Clear::Right } else { Clear::Left },
            Clear::End => if rtl { Clear::Left } else { Clear::Right },
            c => c,
        };
        for i in 0..4 {
            if matches!(self.border_s[i], BorderStyle::None | BorderStyle::Hidden) {
                self.border_w[i] = 0.;
            }
        }
        // `<center>` moves a table, not the text in it.
        if self.align_kids && matches!(self.display, Display::Table | Display::InlineTable) {
            (self.text_align, self.align_kids) = (TextAlign::Start, false);
        }
        // One scrollable axis makes the other one `auto`.
        let scrolls = |o| !matches!(o, Overflow::Visible | Overflow::Clip);
        if scrolls(self.overflow_x) != scrolls(self.overflow_y) {
            if self.overflow_x == Overflow::Visible {
                self.overflow_x = Overflow::Auto
            } else if self.overflow_y == Overflow::Visible {
                self.overflow_y = Overflow::Auto
            }
        }
        let item = matches!(parent_display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid);
        if matches!(self.position, Position::Absolute | Position::Fixed) || item || parent_display == Display::WebkitBox {
            self.float = Float::None;
        }
        if self.float != Float::None || matches!(self.position, Position::Absolute | Position::Fixed) || item || is_root {
            self.display = match self.display {
                Display::Inline | Display::InlineBlock | Display::Ruby => Display::Block,
                Display::InlineFlex => Display::Flex,
                Display::InlineGrid => Display::Grid,
                Display::InlineTable => Display::Table,
                Display::Row | Display::RowGroup | Display::Cell | Display::Caption => Display::Block,
                d => d,
            };
        }
        self.outer = if self.display == Display::Contents { parent_display } else { self.display };
        anchor::without(self);
    }

    /// Finds equal styles, after `settle`. Now and then two of them have different keys.
    pub fn key(&self) -> u64 {
        use std::hash::Hasher;
        let mut h = crate::util::Fast::default();
        for l in [&self.width, &self.height, &self.min_w, &self.max_w, &self.min_h, &self.basis].into_iter().chain(&self.margin).chain(&self.padding).chain(&self.inset) {
            h.write_u64(match l {
                Len::Auto => 1,
                Len::Px(v) => 2 << 32 | v.to_bits() as u64,
                Len::Pct(v) => 3 << 32 | v.to_bits() as u64,
                _ => 4,
            });
        }
        for c in [&self.color, &self.bg_color] {
            h.write_u64((c.r.to_bits() as u64) << 32 | c.g.to_bits() as u64);
            h.write_u64((c.b.to_bits() as u64) << 32 | c.a.to_bits() as u64);
        }
        h.write_u64((self.font_size.to_bits() as u64) << 32 | (self.font_weight as u64) << 16 | (self.display as u64) << 8 | self.position as u64);
        h.write_usize(Rc::as_ptr(&self.ink.0) as usize);
        h.write_usize(Rc::as_ptr(&self.more.0) as usize);
        h.finish()
    }
    /// Shares the parts that are the same as in other styles.
    pub fn settle(&mut self) {
        thread_local!(static LAST: RefCell<(Vec<Part<Ink>>, Vec<Part<More>>, Vec<Part<Rare>>)> = RefCell::default());
        LAST.with_borrow_mut(|(ink, more, rare)| {
            self.ink.settle(ink);
            if let Some(m) = Rc::get_mut(&mut self.more.0) {
                m.rare.settle(rare);
                self.more.settle(more);
            }
        })
    }

    /// `transform-origin`. It stays `Auto` until it is set, as that means the corner in drawings.
    pub fn pivot(&self) -> (Len, Len) {
        if self.origin.0.is_auto() { (Len::Pct(0.5), Len::Pct(0.5)) } else { self.origin.clone() }
    }
    /// How wide the line around the box is that is drawn.
    pub fn outlined(&self) -> f32 {
        if self.outline_s == BorderStyle::None { 0. } else { self.outline_w }
    }
    pub fn has_transform(&self) -> bool {
        !self.transform.is_empty() || self.translate.is_some() || self.rotate.is_some() || self.scale.is_some()
    }
    pub fn clips(&self) -> bool {
        self.overflow_x != Overflow::Visible || self.overflow_y != Overflow::Visible || self.held() & hold::PAINT != 0
    }
    fn set_list(&mut self, t: &Tok) -> Option<()> {
        (self.list_style, self.ink.mark) = match t {
            Tok::Str(s) => (ListStyle::Decimal, Some(s.clone())),
            // Names without a style of theirs count like this.
            Tok::Ident(_) => (ListStyle::parse(t).unwrap_or(ListStyle::Decimal), None),
            _ => return None,
        };
        Some(())
    }
    /// What `clip` leaves of a box of this size.
    pub fn clip_rect(&self, w: f32, h: f32) -> Option<crate::gfx::Rect> {
        let [t, r, b, l] = self.clip.filter(|_| matches!(self.position, Position::Absolute | Position::Fixed))?;
        let (x, y) = (l.unwrap_or(0.), t.unwrap_or(0.));
        Some(crate::gfx::Rect::new(x, y, (r.unwrap_or(w) - x).max(0.), (b.unwrap_or(h) - y).max(0.)))
    }
    /// The picture that an element shows instead of what is in it: `content` with nothing but one.
    pub fn picture(&self) -> Option<&Rc<str>> {
        match self.content.as_deref() {
            Some([Content::Img(Image::Url(u))]) => Some(u),
            _ => None,
        }
    }
    /// How many quotations its contents leave open.
    pub fn opens(&self) -> i32 {
        let one = |c: &Content| if let Content::Quote(open, _) = c { *open as i32 * 2 - 1 } else { 0 };
        self.content.iter().flat_map(|c| c.iter()).map(one).sum::<i32>().max(0)
    }
    pub fn scrolls(&self) -> bool {
        matches!(self.overflow_x, Overflow::Auto | Overflow::Scroll | Overflow::Hidden) || matches!(self.overflow_y, Overflow::Auto | Overflow::Scroll | Overflow::Hidden)
    }
    /// Style of a box without an element of its own.
    pub fn anon(parent: &Style) -> Style {
        Style { display: Display::Block, border_w: [0.; 4], ..Style::inherit(parent) }
    }
    /// Takes over the inherited properties that only affect painting.
    pub fn repaint_from(&mut self, p: &Style) {
        (self.color, self.visible, self.cursor, self.pointer_events) = (p.color, p.visible, p.cursor, p.pointer_events);
        (self.ink.text_shadow, self.ink.text_fill, self.ink.fill, self.ink.stroke) = (p.ink.text_shadow.clone(), p.ink.text_fill, p.ink.fill, p.ink.stroke);
        (self.ink.text_line, self.ink.text_line_c, self.ink.line_first) = (p.ink.text_line, p.ink.text_line_c, p.ink.line_first);
    }

    /// What the difference to `o` means for the box: bits of `dom::Node::lay`, or 0
    /// when both are the same.
    pub fn change(&self, o: &Style) -> u8 {
        let mut m = 0;
        macro_rules! classes {
            ($t:ident { $($part:ident)* } $s:expr, $o:expr => $($bits:expr => $($f:ident)+;)+) => {{
                // Naming every field here means that none can be forgotten.
                let ($t { $($part: _,)* $($($f),+),+ }, o) = ($s, $o);
                $(if m & ($bits) != ($bits) && ($(*$f != o.$f)||+) { m |= $bits; })+
            }};
        }
        classes! { Style { ink more } self, o =>
            BUILD | BELOW => font_family font_size fs_abs font_weight italic line_height letter_spacing word_spacing text_align align_kids text_indent text_transform ws_pre ws_lines ws_wrap
                balance word_break overflow_wrap list_style list_inside border_collapse caption_bottom rtl zoom outer;
            PAINT | BELOW => color dark visible cursor pointer_events user_select;
            BUILD => display was_inline display_as bidi position float overflow_x overflow_y line_clamp container container_high contain skip top;
            SIZE => clear width height min_w min_h max_w max_h margin padding border_w border_box aspect aspect_by aspect_auto vertical_align valign_len flex_dir flex_wrap grow shrink basis order
                align_items align_self align_content justify_content justify_items justify_self row_gap col_gap text_overflow table_fixed;
            MOVE => inset;
            PAINT => takes border_s z appearance object_fit scrollbar_none opacity bg_color outline_w outline_s blend isolate deco_line will back_hidden deep;
        }
        if !self.ink.is(&o.ink) {
            classes! { Ink {} &*self.ink, &*o.ink =>
                BUILD | BELOW => border_spacing tab_size forms mark quotes kept;
                PAINT | BELOW => text_shadow fill stroke stroke_width stroke_cap stroke_join stroke_miter stroke_dash stroke_offset fill_opacity stroke_opacity fill_evenodd
                    clip_evenodd baseline pixelated
                    text_anchor text_fill text_line text_line_c line_first accent;
            }
        }
        if !self.more.is(&o.more) {
            classes! { More { rare } &*self.more, &*o.more =>
                PAINT => border_c radius object_pos bg_image bg_pos bg_size bg_repeat bg_clip bg_origin bg_fixed shadow outline_c outline_off transform translate rotate scale origin
                    fill_box thin deco_color deco_style deco_thick deco_offset transition animation;
            }
            if !self.rare.is(&o.rare) {
                classes! { Rare {} &*self.rare, &*o.rare =>
                    BUILD => content counter_reset counter_inc container_name anchors anchor_scope;
                    SIZE => blank grid_cols grid_rows auto_cols auto_rows grid_areas grid_flow_col grid_dense grid_col grid_row columns;
                    MOVE => anchor_to area tries spots try_order sight;
                    PAINT => mask_image mask_pos mask_size mask_repeat mask_clip mask_origin mask_comp filter backdrop clip_path clip stop_color stop_opacity drag_region perspective will_text own;
                }
            }
        }
        if m & BUILD == 0 && super::kept::ENDS.iter().any(|p| self.kept(p) != o.kept(p)) {
            m |= SIZE;
        }
        if self.fits() != o.fits() {
            m |= BUILD;
        }
        // These also hold the fixed and absolute boxes inside.
        let holds = |s: &Style| (s.holds(true, false), s.holds(false, false));
        if m & PAINT != 0 && holds(self) != holds(o) { m | MOVE } else { m }
    }

    pub fn stacking(&self) -> bool {
        self.stacking_inline() || self.has_transform() || self.perspective.is_some() || self.deep || self.will & will::BOX != 0 || self.held() & (hold::LAYOUT | hold::PAINT) != 0
    }
    /// The same for a part of a line, which cannot be transformed or held together.
    pub fn stacking_inline(&self) -> bool {
        (self.position != Position::Static && self.z.is_some()) || matches!(self.position, Position::Fixed | Position::Sticky) || self.opacity < 1. || !self.filter.is_empty() || !self.backdrop.is_empty()
            || self.isolate || self.blend != Blend::Normal || self.clip_path != ClipPath::None || self.mask_image.iter().any(|m| m.is_some()) || self.will & will::STACK != 0
    }
    /// Whether it is what `fixed`, or else absolute, boxes inside are placed in, though it need not be positioned itself.
    pub fn holds(&self, fixed: bool, inline: bool) -> bool {
        !self.filter.is_empty()
            || !self.backdrop.is_empty()
            || self.will & (will::HOLD | if fixed { 0 } else { will::HOLD_ABS }) != 0
            || !inline && (self.has_transform() || self.perspective.is_some() || self.deep || self.will & will::HOLD_BOX != 0 || self.held() & (hold::LAYOUT | hold::PAINT) != 0)
    }
    /// What `contain` and `content-visibility` hold together, as bits of `hold`, where they apply.
    pub fn held(&self) -> u8 {
        let all = self.contain
            | match self.skip {
                Skip::Visible => 0,
                Skip::Auto => hold::LAYOUT | hold::STYLE | hold::PAINT,
                Skip::Hidden => hold::SIZE | hold::LAYOUT | hold::STYLE | hold::PAINT,
            }
            | if self.container_high { hold::SIZE } else { 0 };
        match self.display {
            _ if all == 0 => 0,
            Display::None | Display::Contents | Display::Inline | Display::Ruby | Display::Row | Display::RowGroup | Display::Col => 0,
            Display::Table | Display::InlineTable | Display::Cell => all & !(hold::SIZE | hold::INLINE),
            _ => all,
        }
    }

    /// Writes the interpolation of `prop` between `a` and `b` into `self`.
    pub fn lerp_prop(&mut self, a: &Style, b: &Style, t: f32, prop: &str) {
        let f = |x: f32, y: f32| x + (y - x) * t;
        let c = |x: Rgba, y: Rgba| x.lerp(y, t);
        let oc = |x: Option<Rgba>, y: Option<Rgba>| if x == y { x } else { Some(x.unwrap_or(a.color).lerp(y.unwrap_or(b.color), t)) };
        let pl = |x: &(Len, Len), y: &(Len, Len)| (x.0.lerp(&y.0, t), x.1.lerp(&y.1, t));
        // Borders and outlines are whole pixels, but not nothing.
        let line = |x: f32, y: f32| if f(x, y) > 0. { f(x, y).floor().max(1.) } else { 0. };
        match prop {
            "opacity" => self.opacity = f(a.opacity, b.opacity),
            "color" => self.color = c(a.color, b.color),
            "background-color" => self.bg_color = c(a.bg_color, b.bg_color),
            "background-position" => self.bg_pos = if a.bg_pos.len() == b.bg_pos.len() { a.bg_pos.iter().zip(b.bg_pos.iter()).map(|(x, y)| pl(x, y)).collect() } else { b.bg_pos.clone() },
            "mask-position" => self.mask_pos = if a.mask_pos.len() == b.mask_pos.len() { a.mask_pos.iter().zip(b.mask_pos.iter()).map(|(x, y)| pl(x, y)).collect() } else { b.mask_pos.clone() },
            "background-size" | "mask-size" => {
                let one = |x: &BgSize, y: &BgSize| match (x, y) {
                    (BgSize::Len(a, b), BgSize::Len(c, d)) => BgSize::Len(a.lerp(c, t), b.lerp(d, t)),
                    _ => if t < 0.5 { x.clone() } else { y.clone() },
                };
                let (p, q) = if prop == "mask-size" { (&a.mask_size, &b.mask_size) } else { (&a.bg_size, &b.bg_size) };
                let v = if p.len() == q.len() { p.iter().zip(q.iter()).map(|(x, y)| one(x, y)).collect() } else { q.clone() };
                if prop == "mask-size" {
                    self.mask_size = v
                } else {
                    self.bg_size = v
                }
            }
            "border-top-color" => self.border_c[0] = oc(a.border_c[0], b.border_c[0]),
            "border-right-color" => self.border_c[1] = oc(a.border_c[1], b.border_c[1]),
            "border-bottom-color" => self.border_c[2] = oc(a.border_c[2], b.border_c[2]),
            "border-left-color" => self.border_c[3] = oc(a.border_c[3], b.border_c[3]),
            "outline-color" => self.outline_c = oc(a.outline_c, b.outline_c),
            "outline-width" => self.outline_w = line(a.outline_w, b.outline_w),
            "outline-offset" => self.outline_off = f(a.outline_off, b.outline_off),
            "text-decoration-color" => self.deco_color = oc(a.deco_color, b.deco_color),
            "fill" | "stroke" => {
                let g = |s: SvgPaint, col: Rgba| match s {
                    SvgPaint::Color(c) => Some(c),
                    SvgPaint::Current => Some(col),
                    _ => None,
                };
                let (x, y) = if prop == "fill" { (a.ink.fill, b.ink.fill) } else { (a.ink.stroke, b.ink.stroke) };
                if let (Some(x), Some(y)) = (g(x, a.color), g(y, b.color)) {
                    let v = SvgPaint::Color(c(x, y));
                    if prop == "fill" {
                        self.ink.fill = v
                    } else {
                        self.ink.stroke = v
                    }
                }
            }
            "stroke-dashoffset" => self.ink.stroke_offset = f(a.ink.stroke_offset, b.ink.stroke_offset),
            "stroke-width" => self.ink.stroke_width = a.ink.stroke_width.lerp(&b.ink.stroke_width, t),
            "stroke-dasharray" => {
                if a.ink.stroke_dash.len() == b.ink.stroke_dash.len() {
                    self.ink.stroke_dash = a.ink.stroke_dash.iter().zip(b.ink.stroke_dash.iter()).map(|(x, y)| f(*x, *y)).collect()
                } else {
                    copy_prop(self, if t < 0.5 { a } else { b }, prop);
                }
            }
            "stroke-opacity" => self.ink.stroke_opacity = f(a.ink.stroke_opacity, b.ink.stroke_opacity),
            "fill-opacity" => self.ink.fill_opacity = f(a.ink.fill_opacity, b.ink.fill_opacity),
            "stop-color" => self.stop_color = c(a.stop_color, b.stop_color),
            "font-size" => self.font_size = f(a.font_size, b.font_size),
            "font-weight" => self.font_weight = f(a.font_weight as f32, b.font_weight as f32).round() as u16,
            "line-height" => {
                self.line_height = match (a.line_height, b.line_height) {
                    (LineHeight::Mul(x), LineHeight::Mul(y)) => LineHeight::Mul(f(x, y)),
                    (LineHeight::Px(x), LineHeight::Px(y)) => LineHeight::Px(f(x, y)),
                    (x, y) => if t < 0.5 { x } else { y },
                }
            }
            "letter-spacing" => self.letter_spacing = f(a.letter_spacing, b.letter_spacing),
            "word-spacing" => self.word_spacing = f(a.word_spacing, b.word_spacing),
            "text-indent" => self.text_indent = a.text_indent.lerp(&b.text_indent, t),
            "width" => self.width = a.width.lerp(&b.width, t),
            "height" => self.height = a.height.lerp(&b.height, t),
            "min-width" => self.min_w = a.min_w.lerp(&b.min_w, t),
            "min-height" => self.min_h = a.min_h.lerp(&b.min_h, t),
            "max-width" => self.max_w = a.max_w.lerp(&b.max_w, t),
            "max-height" => self.max_h = a.max_h.lerp(&b.max_h, t),
            "top" => self.inset[0] = a.inset[0].lerp(&b.inset[0], t),
            "right" => self.inset[1] = a.inset[1].lerp(&b.inset[1], t),
            "bottom" => self.inset[2] = a.inset[2].lerp(&b.inset[2], t),
            "left" => self.inset[3] = a.inset[3].lerp(&b.inset[3], t),
            "margin-top" => self.margin[0] = a.margin[0].lerp(&b.margin[0], t),
            "margin-right" => self.margin[1] = a.margin[1].lerp(&b.margin[1], t),
            "margin-bottom" => self.margin[2] = a.margin[2].lerp(&b.margin[2], t),
            "margin-left" => self.margin[3] = a.margin[3].lerp(&b.margin[3], t),
            "padding-top" => self.padding[0] = a.padding[0].lerp(&b.padding[0], t),
            "padding-right" => self.padding[1] = a.padding[1].lerp(&b.padding[1], t),
            "padding-bottom" => self.padding[2] = a.padding[2].lerp(&b.padding[2], t),
            "padding-left" => self.padding[3] = a.padding[3].lerp(&b.padding[3], t),
            "border-top-left-radius" => self.radius[0] = pl(&a.radius[0], &b.radius[0]),
            "border-top-right-radius" => self.radius[1] = pl(&a.radius[1], &b.radius[1]),
            "border-bottom-right-radius" => self.radius[2] = pl(&a.radius[2], &b.radius[2]),
            "border-bottom-left-radius" => self.radius[3] = pl(&a.radius[3], &b.radius[3]),
            "border-top-width" => self.border_w[0] = line(a.border_w[0], b.border_w[0]),
            "border-right-width" => self.border_w[1] = line(a.border_w[1], b.border_w[1]),
            "border-bottom-width" => self.border_w[2] = line(a.border_w[2], b.border_w[2]),
            "border-left-width" => self.border_w[3] = line(a.border_w[3], b.border_w[3]),
            "z-index" => self.z = a.z.zip(b.z).map_or(if t < 0.5 { a.z } else { b.z }, |(x, y)| Some(f(x as f32, y as f32).round() as i32)),
            "order" => self.order = f(a.order as f32, b.order as f32).round() as i32,
            "flex-grow" => self.grow = f(a.grow, b.grow),
            "flex-shrink" => self.shrink = f(a.shrink, b.shrink),
            "flex-basis" => self.basis = a.basis.lerp(&b.basis, t),
            "row-gap" => self.row_gap = a.row_gap.lerp(&b.row_gap, t),
            "column-gap" => self.col_gap = a.col_gap.lerp(&b.col_gap, t),
            "object-position" => self.object_pos = pl(&a.object_pos, &b.object_pos),
            "translate" => {
                let z = (Len::ZERO, Len::ZERO);
                self.translate = Some(pl(a.translate.as_ref().unwrap_or(&z), b.translate.as_ref().unwrap_or(&z)));
            }
            "rotate" => {
                let on = b.rotate.or(a.rotate).map_or(0, |r| r.0);
                self.rotate = Some((on, f(a.rotate.map_or(0., |r| r.1), b.rotate.map_or(0., |r| r.1))));
            }
            "scale" => {
                let (a, b) = (a.scale.unwrap_or((1., 1.)), b.scale.unwrap_or((1., 1.)));
                self.scale = Some((f(a.0, b.0), f(a.1, b.1)));
            }
            "transform" => self.transform = lerp_transform(&a.transform, &b.transform, t),
            "transform-origin" => self.origin = pl(&a.pivot(), &b.pivot()),
            "box-shadow" | "text-shadow" => {
                let none = |s: &Shadow| Shadow { x: 0., y: 0., blur: 0., spread: 0., color: Rgba { a: 0., ..s.color }, inset: s.inset };
                let (p, q) = if prop == "box-shadow" { (&a.shadow, &b.shadow) } else { (&a.ink.text_shadow, &b.ink.text_shadow) };
                let v = (0..p.len().max(q.len()))
                    .map(|i| {
                        let y = q.get(i).copied().unwrap_or_else(|| none(&p[i]));
                        let x = p.get(i).copied().unwrap_or_else(|| none(&y));
                        Shadow { x: f(x.x, y.x), y: f(x.y, y.y), blur: f(x.blur, y.blur), spread: f(x.spread, y.spread), color: c(x.color, y.color), inset: y.inset }
                    })
                    .collect();
                if prop == "box-shadow" {
                    self.shadow = v
                } else {
                    self.ink.text_shadow = v
                }
            }
            "clip-path" => {
                self.clip_path = match (&a.clip_path, &b.clip_path) {
                    (ClipPath::Inset(x, r), ClipPath::Inset(y, q)) => ClipPath::Inset(std::array::from_fn(|i| x[i].lerp(&y[i], t)), r.lerp(q, t)),
                    (ClipPath::Circle(Some(r), x), ClipPath::Circle(Some(q), y)) => ClipPath::Circle(Some(r.lerp(q, t)), pl(x, y)),
                    (ClipPath::Ellipse(r, s, x), ClipPath::Ellipse(q, u, y)) => ClipPath::Ellipse(r.lerp(q, t), s.lerp(u, t), pl(x, y)),
                    (ClipPath::Polygon(x), ClipPath::Polygon(y)) if x.len() == y.len() => ClipPath::Polygon(x.iter().zip(y.iter()).map(|(x, y)| pl(x, y)).collect()),
                    (x, y) => if t < 0.5 { x.clone() } else { y.clone() },
                }
            }
            "clip" => {
                self.clip = match (&a.clip, &b.clip) {
                    (Some(x), Some(y)) if (0..4).all(|i| x[i].is_some() == y[i].is_some()) => Some(std::array::from_fn(|i| x[i].zip(y[i]).map(|(x, y)| f(x, y)))),
                    (x, y) => if t < 0.5 { *x } else { *y },
                }
            }
            "filter" | "backdrop-filter" => {
                let (x, y) = if prop == "filter" { (&a.filter, &b.filter) } else { (&a.backdrop, &b.backdrop) };
                let v = lerp_filter(x, y, t);
                if prop == "filter" {
                    self.filter = v
                } else {
                    self.backdrop = v
                }
            }
            "grid-template-rows" | "grid-template-columns" => {
                let rows = prop == "grid-template-rows";
                let (x, y) = if rows { (&a.grid_rows, &b.grid_rows) } else { (&a.grid_cols, &b.grid_cols) };
                if x.list.len() == y.list.len() {
                    let l = x.list.iter().zip(&y.list).map(|(x, y)| match (x, y) {
                        (Track::Fr(x), Track::Fr(y)) => Track::Fr(f(*x, *y)),
                        (Track::Len(x), Track::Len(y)) => Track::Len(x.lerp(y, t)),
                        (_, y) => y.clone(),
                    });
                    let v = Rc::new(Tracks { list: l.collect(), names: y.names.clone() });
                    if rows {
                        self.grid_rows = v
                    } else {
                        self.grid_cols = v
                    }
                } else {
                    copy_prop(self, if t < 0.5 { a } else { b }, prop);
                }
            }
            // Visible for the whole transition in both directions.
            "visibility" => self.visible = if a.visible != b.visible { t < 1. && t > 0. || b.visible && t >= 1. || a.visible && t <= 0. } else { b.visible },
            p => {
                copy_prop(self, if t < 0.5 { a } else { b }, p);
            }
        }
    }

    /// Whether `prop` has different computed values in the two styles.
    pub fn differs(&self, o: &Style, prop: &str) -> bool {
        !same_prop(self, o, prop)
    }
    /// Whether there is something between the two values, so that a transition can go there.
    pub fn mixes(&self, o: &Style, prop: &str) -> bool {
        let l = |a: &Len, b: &Len| a.mixes(b);
        match prop {
            "width" => l(&self.width, &o.width),
            "height" => l(&self.height, &o.height),
            "min-width" => l(&self.min_w, &o.min_w),
            "min-height" => l(&self.min_h, &o.min_h),
            "max-width" => l(&self.max_w, &o.max_w),
            "max-height" => l(&self.max_h, &o.max_h),
            "top" => l(&self.inset[0], &o.inset[0]),
            "right" => l(&self.inset[1], &o.inset[1]),
            "bottom" => l(&self.inset[2], &o.inset[2]),
            "left" => l(&self.inset[3], &o.inset[3]),
            "margin-top" => l(&self.margin[0], &o.margin[0]),
            "margin-right" => l(&self.margin[1], &o.margin[1]),
            "margin-bottom" => l(&self.margin[2], &o.margin[2]),
            "margin-left" => l(&self.margin[3], &o.margin[3]),
            "flex-basis" => l(&self.basis, &o.basis),
            "z-index" => self.z.is_some() && o.z.is_some(),
            "stroke-dasharray" => self.ink.stroke_dash.len() == o.ink.stroke_dash.len(),
            "grid-template-rows" => self.grid_rows.list.len() == o.grid_rows.list.len(),
            "grid-template-columns" => self.grid_cols.list.len() == o.grid_cols.list.len(),
            p => ANIMATABLE.iter().any(|g| *g == p || longhands(g).contains(&p)),
        }
    }
    /// Takes the value of one property from another style.
    pub fn take(&mut self, p: Atom, from: &Style) {
        copy_prop(self, from, if self.rtl { mirrored(p) } else { p }.as_str());
    }
}

/// The side that `margin-inline-start` and its like mean where lines run from right to left.
fn mirrored(p: Atom) -> Atom {
    let s = p.as_str();
    Atom::new(match s {
        "inset-inline-start" => "right",
        "inset-inline-end" => "left",
        "border-start-start-radius" => "border-top-right-radius",
        "border-start-end-radius" => "border-top-left-radius",
        "border-end-end-radius" => "border-bottom-left-radius",
        "border-end-start-radius" => "border-bottom-right-radius",
        _ if s.contains("-inline-start") => return Atom::new(&s.replace("-inline-start", "-right")),
        _ if s.contains("-inline-end") => return Atom::new(&s.replace("-inline-end", "-left")),
        _ => return p,
    })
}

/// What `transition: all` covers, some of it in groups that are quick to compare.
pub const ANIMATABLE: &[&str] = &[
    "opacity", "color", "background-color", "background-position", "background-size", "border-color", "border-width", "border-radius", "outline-color", "outline-width", "outline-offset", "text-decoration-color", "fill", "stroke", "stroke-dashoffset",
    "stroke-dasharray", "stroke-width", "fill-opacity", "stroke-opacity", "stop-color", "font-size", "font-weight", "line-height", "letter-spacing", "word-spacing", "text-indent", "width", "height", "min-width", "min-height", "max-width", "max-height",
    "top", "right", "bottom", "left", "margin", "padding", "flex-grow", "flex-shrink", "flex-basis", "order", "z-index", "row-gap", "column-gap", "object-position", "translate", "rotate", "scale", "transform", "transform-origin", "box-shadow",
    "text-shadow", "filter", "backdrop-filter", "clip-path", "mask-position", "mask-size", "visibility", "grid-template-rows", "grid-template-columns",
];

/// The properties that a name in `transition` or `@keyframes` stands for, as `lerp_prop` knows them.
pub fn longhands(p: &str) -> &'static [&'static str] {
    macro_rules! map {
        ($($($n:literal)|+ => [$($l:literal)*];)+) => { match p { $($($n)|+ => &[$($l),*],)+ _ => &[] } };
    }
    map! {
        "margin" => ["margin-top" "margin-right" "margin-bottom" "margin-left"];
        "margin-inline" => ["margin-left" "margin-right"];
        "margin-block" => ["margin-top" "margin-bottom"];
        "margin-inline-start" => ["margin-left"];
        "margin-inline-end" => ["margin-right"];
        "margin-block-start" => ["margin-top"];
        "margin-block-end" => ["margin-bottom"];
        "padding" => ["padding-top" "padding-right" "padding-bottom" "padding-left"];
        "padding-inline" => ["padding-left" "padding-right"];
        "padding-block" => ["padding-top" "padding-bottom"];
        "padding-inline-start" => ["padding-left"];
        "padding-inline-end" => ["padding-right"];
        "padding-block-start" => ["padding-top"];
        "padding-block-end" => ["padding-bottom"];
        "inset" => ["top" "right" "bottom" "left"];
        "inset-inline" => ["left" "right"];
        "inset-block" => ["top" "bottom"];
        "inset-inline-start" => ["left"];
        "inset-inline-end" => ["right"];
        "inset-block-start" => ["top"];
        "inset-block-end" => ["bottom"];
        "inline-size" => ["width"];
        "block-size" => ["height"];
        "min-inline-size" => ["min-width"];
        "min-block-size" => ["min-height"];
        "max-inline-size" => ["max-width"];
        "max-block-size" => ["max-height"];
        "border" => ["border-top-width" "border-right-width" "border-bottom-width" "border-left-width" "border-top-color" "border-right-color" "border-bottom-color" "border-left-color" "border-style"];
        "border-width" => ["border-top-width" "border-right-width" "border-bottom-width" "border-left-width"];
        "border-color" => ["border-top-color" "border-right-color" "border-bottom-color" "border-left-color"];
        "border-top" | "border-block-start" => ["border-top-width" "border-top-color" "border-top-style"];
        "border-right" | "border-inline-end" => ["border-right-width" "border-right-color" "border-right-style"];
        "border-bottom" | "border-block-end" => ["border-bottom-width" "border-bottom-color" "border-bottom-style"];
        "border-left" | "border-inline-start" => ["border-left-width" "border-left-color" "border-left-style"];
        "border-block-start-width" => ["border-top-width"];
        "border-inline-end-width" => ["border-right-width"];
        "border-block-end-width" => ["border-bottom-width"];
        "border-inline-start-width" => ["border-left-width"];
        "border-block-start-color" => ["border-top-color"];
        "border-inline-end-color" => ["border-right-color"];
        "border-block-end-color" => ["border-bottom-color"];
        "border-inline-start-color" => ["border-left-color"];
        "border-radius" => ["border-top-left-radius" "border-top-right-radius" "border-bottom-right-radius" "border-bottom-left-radius"];
        "border-start-start-radius" => ["border-top-left-radius"];
        "border-start-end-radius" => ["border-top-right-radius"];
        "border-end-end-radius" => ["border-bottom-right-radius"];
        "border-end-start-radius" => ["border-bottom-left-radius"];
        "background" => ["background-color" "background-position" "background-size" "background-image" "background-repeat" "background-clip"];
        "background-position-x" | "background-position-y" => ["background-position"];
        "-webkit-mask-position" => ["mask-position"];
        "-webkit-mask-size" => ["mask-size"];
        "mask" | "-webkit-mask" => ["mask-position" "mask-size" "mask-image" "mask-repeat"];
        "outline" => ["outline-color" "outline-width" "outline-style"];
        "text-decoration" => ["text-decoration-line" "text-decoration-color"];
        "font" => ["font-size" "font-weight" "line-height" "font-family" "font-style" "font-variant" "font-stretch" "font-feature-settings" "font-variation-settings" "font-kerning" "font-optical-sizing"];
        "font-variant" => ["font-variant-ligatures" "font-variant-caps" "font-variant-numeric" "font-variant-east-asian" "font-variant-position"];
        "-webkit-font-feature-settings" => ["font-feature-settings"];
        "flex" => ["flex-grow" "flex-shrink" "flex-basis"];
        "gap" | "grid-gap" => ["row-gap" "column-gap"];
        "grid-template" => ["grid-template-rows" "grid-template-columns" "grid-template-areas"];
        "-webkit-transform" => ["transform"];
        "-webkit-transform-origin" => ["transform-origin"];
        "-webkit-filter" => ["filter"];
        "-webkit-box-shadow" => ["box-shadow"];
        "-webkit-clip-path" => ["clip-path"];
    }
}

pub fn lerp_filter(a: &[FOp], b: &[FOp], t: f32) -> Rc<[FOp]> {
    let f = |x: f32, y: f32| x + (y - x) * t;
    let neutral = |o: &FOp| match o {
        FOp::Blur(_) => FOp::Blur(0.),
        FOp::Brightness(_) => FOp::Brightness(1.),
        FOp::Contrast(_) => FOp::Contrast(1.),
        FOp::Saturate(_) => FOp::Saturate(1.),
        FOp::Grayscale(_) => FOp::Grayscale(0.),
        FOp::Sepia(_) => FOp::Sepia(0.),
        FOp::Invert(_) => FOp::Invert(0.),
        FOp::Hue(_) => FOp::Hue(0.),
        FOp::Opacity(_) => FOp::Opacity(1.),
        FOp::Svg(i) => FOp::Svg(*i),
        FOp::Drop(s) => FOp::Drop(Shadow { x: 0., y: 0., blur: 0., color: s.color.mul_alpha(0.), ..*s }),
    };
    (0..a.len().max(b.len()))
        .map(|i| {
            let y = b.get(i).copied().unwrap_or_else(|| neutral(&a[i]));
            let x = a.get(i).copied().unwrap_or_else(|| neutral(&y));
            match (x, y) {
                (FOp::Blur(x), FOp::Blur(y)) => FOp::Blur(f(x, y)),
                (FOp::Brightness(x), FOp::Brightness(y)) => FOp::Brightness(f(x, y)),
                (FOp::Contrast(x), FOp::Contrast(y)) => FOp::Contrast(f(x, y)),
                (FOp::Saturate(x), FOp::Saturate(y)) => FOp::Saturate(f(x, y)),
                (FOp::Grayscale(x), FOp::Grayscale(y)) => FOp::Grayscale(f(x, y)),
                (FOp::Sepia(x), FOp::Sepia(y)) => FOp::Sepia(f(x, y)),
                (FOp::Invert(x), FOp::Invert(y)) => FOp::Invert(f(x, y)),
                (FOp::Hue(x), FOp::Hue(y)) => FOp::Hue(f(x, y)),
                (FOp::Opacity(x), FOp::Opacity(y)) => FOp::Opacity(f(x, y)),
                (FOp::Drop(x), FOp::Drop(y)) => FOp::Drop(Shadow { x: f(x.x, y.x), y: f(x.y, y.y), blur: f(x.blur, y.blur), color: x.color.lerp(y.color, t), ..y }),
                (_, y) => y,
            }
        })
        .collect()
}

pub fn lerp_transform(a: &[TOp], b: &[TOp], t: f32) -> Rc<[TOp]> {
    let f = |x: f32, y: f32| x + (y - x) * t;
    let neutral = |o: &TOp| match o {
        TOp::Translate(..) => TOp::Translate(Len::ZERO, Len::ZERO),
        TOp::Scale(..) => TOp::Scale(1., 1.),
        TOp::Rotate(_) => TOp::Rotate(0.),
        TOp::Turn(y, _) => TOp::Turn(*y, 0.),
        TOp::Skew(..) => TOp::Skew(0., 0.),
        TOp::Matrix(_) => TOp::Matrix([1., 0., 0., 1., 0., 0.]),
    };
    let n = a.len().max(b.len());
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let y = b.get(i).cloned().unwrap_or_else(|| neutral(&a[i]));
        let x = a.get(i).cloned().unwrap_or_else(|| neutral(&y));
        let op = match (&x, &y) {
            (TOp::Translate(a, b), TOp::Translate(c, d)) => TOp::Translate(a.lerp(c, t), b.lerp(d, t)),
            (TOp::Scale(a, b), TOp::Scale(c, d)) => TOp::Scale(f(*a, *c), f(*b, *d)),
            (TOp::Rotate(a), TOp::Rotate(b)) => TOp::Rotate(f(*a, *b)),
            (TOp::Turn(x, a), TOp::Turn(y, b)) if x == y => TOp::Turn(*x, f(*a, *b)),
            (TOp::Skew(a, b), TOp::Skew(c, d)) => TOp::Skew(f(*a, *c), f(*b, *d)),
            (TOp::Matrix(a), TOp::Matrix(b)) => TOp::Matrix(lerp_matrix(a, b, t)),
            // From here on the lists do not match: what they come to is turned from one to the other.
            _ => {
                let (a, b) = (a.get(i..).unwrap_or(&[]), b.get(i..).unwrap_or(&[]));
                if a.iter().chain(b).any(|o| matches!(o, TOp::Translate(x, y) if x.has_pct() || y.has_pct())) {
                    out.extend_from_slice(if t < 0.5 { a } else { b });
                } else {
                    out.push(TOp::Matrix(lerp_matrix(&crate::layout::ops_matrix(a, 0., 0.).0, &crate::layout::ops_matrix(b, 0., 0.).0, t)));
                }
                break;
            }
        };
        out.push(op);
    }
    out.into()
}

/// Goes from one matrix to the other by moving, turning and stretching.
fn lerp_matrix(a: &[f32; 6], b: &[f32; 6], t: f32) -> [f32; 6] {
    // The angle, the stretch along it, the second column as seen from there, and the way moved.
    let parts = |m: &[f32; 6]| {
        let r = m[1].atan2(m[0]);
        let (s, c) = r.sin_cos();
        (r, [m[0].hypot(m[1]), m[2] * c + m[3] * s, m[3] * c - m[2] * s, m[4], m[5]])
    };
    let ((ra, a), (rb, b)) = (parts(a), parts(b));
    let turn = (rb - ra + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    let (s, c) = (ra + turn * t).sin_cos();
    let [x, k, y, e, f]: [f32; 5] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
    [x * c, x * s, k * c - y * s, k * s + y * c, e, f]
}

#[cfg(test)]
mod size {
    #[test]
    fn style_size() {
        let n = std::mem::size_of::<super::Style>();
        println!("Style is {n} bytes");
        assert!(n < 2048);
    }
}
