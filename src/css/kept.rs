//! What each property takes, written as in the standards, and how a page reads it back. Some properties are only
//! kept: nothing here goes by them, but styles hand them on, and pages can ask for them.
use super::{anchor, computed};
use super::parse::{name_css, to_css, Tok};
use super::values::{angle, color, image, length, num, num_or_pct, number, position, time, Cx, Len};
use crate::util::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

/// What is done with a rule.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Use {
    /// The text is all that there is of the property.
    Keep,
    /// A style knows it, and the text is kept where that says more.
    Also,
    /// What does not fit is refused, and the rest is up to the style.
    Check,
    /// Only for scripts: pages are laid out without asking, as the style refuses the same.
    Text,
    /// The same, but the text is kept of the few values that say more than the style knows.
    Rare,
}

pub struct Rule {
    pub id: u32,
    pub name: &'static str,
    pub of: Use,
    pub inherited: bool,
    pub initial: &'static str,
    g: G,
}

#[derive(Debug)]
enum G {
    /// A word, and what it is computed to.
    Word(&'static str, &'static str),
    Sign(char),
    /// A type, and whether it has no negative values.
    Type(&'static str, bool),
    Func(&'static str, Box<G>),
    Row(Vec<G>),
    /// `&&`: all of them in any order.
    All(Vec<G>),
    /// `||`: at least one, in any order.
    Any(Vec<G>),
    One(Vec<G>),
    /// How many times, and whether with commas between them.
    Many(Box<G>, usize, usize, bool),
}

/// Parts of grammars with a name.
const PARTS: &[(&str, &str)] = &[
    ("blend", "normal|multiply|screen|overlay|darken|lighten|color-dodge|color-burn|hard-light|soft-light|difference|exclusion|hue|saturation|color|luminosity"),
    ("line", "none|hidden|dotted|dashed|solid|double|groove|ridge|inset|outset"),
    ("line-width", "thin=1px|medium=3px|thick=5px|<+length>"),
    ("box", "border-box|padding-box|content-box"),
    ("shape-box", "border-box|padding-box|content-box|margin-box|fill-box|stroke-box|view-box"),
    ("size", "<+length-percentage>|min-content|max-content|fit-content|stretch|-webkit-fill-available|-webkit-min-content|-webkit-max-content|-webkit-fit-content"),
    ("inset", "auto|<length-percentage>"),
    ("radius", "<+length-percentage>{1,2}"),
    ("gap", "normal|<+length-percentage>"),
    ("break", "auto|avoid|avoid-page|page|left|right|recto|verso|avoid-column|column"),
    ("pad", "auto|<+length-percentage>"),
    ("way", "start|end|center|flex-start|flex-end"),
    ("self", "stretch|first=? baseline|last baseline|[safe|unsafe]? [<way>|self-start|self-end]"),
    ("spread", "stretch|space-between|space-around|space-evenly"),
    ("sides", "[safe|unsafe]? [left|right]"),
    ("tiles", "repeat-x|repeat-y|[repeat|no-repeat|space|round]{1,2}"),
    ("ease", "linear|ease|ease-in|ease-out|ease-in-out|step-start|step-end|linear(<any>)|cubic-bezier(<any>)|steps(<count> [, [start|end=|jump-start=start|jump-end=|jump-none|jump-both]]?)"),
    ("track", "auto|<+length-percentage>|<flex>|min-content|max-content|minmax(<any>)|fit-content(<any>)"),
    ("grid-line", "auto|span? && [<integer>||<ident>]"),
    (
        "cursor",
        "auto|default|none|context-menu|help|pointer|progress|wait|cell|crosshair|text|vertical-text|alias|copy|move|no-drop|not-allowed|grab|grabbing|e-resize|n-resize|ne-resize|nw-resize|s-resize|se-resize|sw-resize|w-resize|ew-resize|ns-resize|nesw-resize|nwse-resize|col-resize|row-resize|all-scroll|zoom-in|zoom-out|-webkit-grab|-webkit-grabbing|-webkit-zoom-in|-webkit-zoom-out",
    ),
];

use Use::*;
/// Name, use, whether it is inherited, what it is without being set, and the values it takes.
#[rustfmt::skip]
const RULES: &[(&str, Use, bool, &str, &str)] = &[
    ("animation-composition", Keep, false, "replace", "[replace|add|accumulate]#"),
    ("background-blend-mode", Keep, false, "normal", "<blend>#"),
    ("border-image-outset", Keep, false, "0", "[<+number>|<+length>]{1,4}"),
    ("border-image-repeat", Keep, false, "stretch", "[stretch|repeat|round|space]{1,2}"),
    ("border-image-slice", Keep, false, "100%", "[<+number>|<+percentage>]{1,4} && fill?"),
    ("border-image-source", Keep, false, "none", "none|<image>"),
    ("border-image-width", Keep, false, "1", "[<+number>|<+length-percentage>|auto]{1,4}"),
    ("break-after", Keep, false, "auto", "<break>"),
    ("break-before", Keep, false, "auto", "<break>"),
    ("break-inside", Keep, false, "auto", "auto|avoid|avoid-page|avoid-column"),
    ("caret-color", Keep, true, "auto", "auto|<color>"),
    ("color-interpolation", Keep, true, "srgb", "auto|srgb|linearrgb"),
    ("color-interpolation-filters", Keep, true, "linearrgb", "auto|srgb|linearrgb"),
    ("column-fill", Keep, false, "balance", "balance|auto"),
    ("column-rule-color", Keep, false, "currentcolor", "<color>"),
    ("column-rule-style", Keep, false, "none", "<line>"),
    ("column-rule-width", Keep, false, "3px", "<line-width>"),
    ("column-span", Keep, false, "none", "none|all"),
    ("counter-set", Keep, false, "none", "none|<counter0>+"),
    ("cx", Keep, false, "0px", "<length-percentage>"),
    ("cy", Keep, false, "0px", "<length-percentage>"),
    ("d", Keep, false, "none", "none|path(<string>)"),
    ("empty-cells", Keep, true, "show", "show|hide"),
    ("field-sizing", Keep, false, "fixed", "fixed|content"),
    ("flood-color", Keep, false, "rgb(0, 0, 0)", "<color>"),
    ("flood-opacity", Keep, false, "1", "<alpha>"),
    ("font-language-override", Keep, true, "normal", "normal|<string>"),
    ("font-palette", Keep, true, "normal", "normal|light|dark|<dashed>"),
    ("font-size-adjust", Keep, true, "none", "none|[ex-height=|cap-height|ch-width|ic-width|ic-height]? [from-font|<+number>]"),
    ("font-synthesis-small-caps", Keep, true, "auto", "auto|none"),
    ("font-synthesis-style", Keep, true, "auto", "auto|none"),
    ("font-synthesis-weight", Keep, true, "auto", "auto|none"),
    ("font-variant-alternates", Keep, true, "normal", "normal|[stylistic(<ident>)||historical-forms||styleset(<ident>#)||character-variant(<ident>#)||swash(<ident>)||ornaments(<ident>)||annotation(<ident>)]"),
    ("font-variant-emoji", Keep, true, "normal", "normal|text|emoji|unicode"),
    ("forced-color-adjust", Keep, true, "auto", "auto|none|preserve-parent-color"),
    ("hyphens", Keep, true, "manual", "none|manual|auto"),
    ("image-orientation", Keep, true, "from-image", "none|from-image"),
    ("interpolate-size", Keep, true, "numeric-only", "numeric-only|allow-keywords"),
    ("lighting-color", Keep, false, "rgb(255, 255, 255)", "<color>"),
    ("line-break", Keep, true, "auto", "auto|loose|normal|strict|anywhere"),
    ("marker-end", Keep, true, "none", "none|<url>"),
    ("marker-mid", Keep, true, "none", "none|<url>"),
    ("marker-start", Keep, true, "none", "none|<url>"),
    ("mask-mode", Keep, false, "match-source", "[match-source|alpha|luminance]#"),
    ("mask-type", Keep, false, "luminance", "luminance|alpha"),
    ("math-style", Keep, true, "normal", "normal|compact"),
    ("orphans", Keep, true, "2", "<count>"),
    ("overflow-anchor", Keep, false, "auto", "auto|none"),
    ("overscroll-behavior-block", Keep, false, "auto", "auto|contain|none"),
    ("overscroll-behavior-inline", Keep, false, "auto", "auto|contain|none"),
    ("overscroll-behavior-x", Keep, false, "auto", "auto|contain|none"),
    ("overscroll-behavior-y", Keep, false, "auto", "auto|contain|none"),
    ("print-color-adjust", Keep, true, "economy", "economy|exact"),
    ("r", Keep, false, "0px", "<+length-percentage>"),
    ("resize", Keep, false, "none", "none|both|horizontal|vertical|block=vertical|inline=horizontal"),
    ("rx", Keep, false, "auto", "<pad>"),
    ("ry", Keep, false, "auto", "<pad>"),
    ("scroll-behavior", Keep, false, "auto", "auto|smooth"),
    ("scroll-margin-bottom", Keep, false, "0px", "<length>"),
    ("scroll-margin-left", Keep, false, "0px", "<length>"),
    ("scroll-margin-right", Keep, false, "0px", "<length>"),
    ("scroll-margin-top", Keep, false, "0px", "<length>"),
    ("scroll-padding-bottom", Keep, false, "auto", "<pad>"),
    ("scroll-padding-left", Keep, false, "auto", "<pad>"),
    ("scroll-padding-right", Keep, false, "auto", "<pad>"),
    ("scroll-padding-top", Keep, false, "auto", "<pad>"),
    ("scroll-snap-align", Keep, false, "none", "[none|start|end|center]{1,2}"),
    ("scroll-snap-stop", Keep, false, "normal", "normal|always"),
    ("scroll-snap-type", Keep, false, "none", "none|[x|y|block|inline|both] [mandatory|proximity=]?"),
    ("scrollbar-color", Keep, true, "auto", "auto|<color>{2,2}"),
    ("scrollbar-gutter", Keep, false, "auto", "auto|stable && both-edges?"),
    ("shape-outside", Keep, false, "none", "none|<shape>||[<box>|margin-box]|<image>"),
    ("shape-rendering", Keep, true, "auto", "auto|optimizespeed|crispedges|geometricprecision"),
    ("text-box-edge", Keep, true, "auto", "auto|[text|cap|ex|ideographic|ideographic-ink] [text|alphabetic|ideographic|ideographic-ink]?"),
    ("text-box-trim", Keep, false, "none", "none|trim-start|trim-end|trim-both"),
    ("text-align-last", Keep, true, "auto", "auto|start|end|left|right|center|justify"),
    ("text-decoration-skip-ink", Keep, true, "auto", "auto|none|all"),
    ("text-emphasis-color", Keep, true, "currentcolor", "<color>"),
    ("text-emphasis-position", Keep, true, "over", "[over|under] && [right=|left]?"),
    ("text-emphasis-style", Keep, true, "none", "none|filled|[filled=||open]||[dot|circle|double-circle|triangle|sesame]|<string>"),
    ("text-justify", Keep, true, "auto", "auto|none|inter-word|inter-character|distribute=inter-character"),
    ("-webkit-font-smoothing", Keep, true, "auto", "auto|none|antialiased|subpixel-antialiased"),
    ("text-rendering", Keep, true, "auto", "auto|optimizespeed|optimizelegibility|geometricprecision"),
    ("text-underline-position", Keep, true, "auto", "auto|[from-font|under]||[left|right]"),
    ("touch-action", Keep, false, "auto", "auto|none|manipulation|[pan-x||pan-y||pinch-zoom]"),
    ("transition-behavior", Keep, false, "normal", "[normal|allow-discrete]#"),
    ("view-transition-name", Keep, false, "none", "none|<ident>"),
    ("widows", Keep, true, "2", "<count>"),
    ("writing-mode", Keep, true, "horizontal-tb", "horizontal-tb"),
    ("x", Keep, false, "0px", "<length-percentage>"),
    ("y", Keep, false, "0px", "<length-percentage>"),

    ("anchor-name", Also, false, "none", "none|<dashed>#"),
    ("anchor-scope", Also, false, "none", "none|all|<dashed>#"),
    ("position-anchor", Also, false, "normal", "normal|none|auto|<dashed>"),
    ("position-area", Also, false, "none", "none|<area>"),
    ("position-try-fallbacks", Also, false, "none", "none|[<dashed>||<flips>|<area>]#"),
    ("position-try-order", Also, false, "normal", "normal|most-width|most-height|most-block-size|most-inline-size"),
    ("position-visibility", Also, false, "anchor-visible", "always|[[anchor-valid|anchors-valid=anchor-valid]||[anchor-visible|anchors-visible=anchor-visible]||no-overflow]"),
    ("alignment-baseline", Also, false, "baseline", "baseline|auto=baseline|alphabetic|ideographic|hanging|mathematical|central|middle|text-before-edge=text-top|text-after-edge=text-bottom|text-top|text-bottom"),
    ("background-attachment", Also, false, "scroll", "[scroll|fixed|local]#"),
    ("baseline-shift", Keep, false, "0px", "sub|super|<length-percentage>"),
    ("color-scheme", Also, true, "normal", "normal|<scheme>+ && only?"),
    ("container-name", Also, false, "none", "none|<ident>+"),
    ("container-type", Also, false, "normal", "normal|size|inline-size"),
    ("cursor", Also, true, "auto", "[<url> [<number>{2,2}]? ,]* <cursor>"),
    ("dominant-baseline", Also, true, "auto", "auto|alphabetic|ideographic|hanging|mathematical|central|middle|text-before-edge=text-top|text-after-edge=text-bottom|text-top|text-bottom"),
    ("font-kerning", Also, true, "auto", "auto|normal|none"),
    ("font-style", Also, true, "normal", "normal|italic|oblique <angle>?"),
    ("image-rendering", Also, true, "auto", "auto|smooth|crisp-edges|pixelated|-webkit-optimize-contrast"),
    ("list-style-image", Also, true, "none", "none|<image>"),
    ("list-style-type", Also, true, "disc", "none|disc|circle|square|decimal|<string>|<ident>|symbols(<any>)"),
    ("mix-blend-mode", Also, false, "normal", "<blend>|plus-lighter"),
    ("paint-order", Also, true, "normal", "normal|[fill||stroke||markers]"),
    ("pointer-events", Also, true, "auto", "auto|none|all|visible|visiblepainted|visiblefill|visiblestroke|painted|fill|stroke|bounding-box"),
    ("scrollbar-width", Also, false, "auto", "auto|thin|none"),
    ("stroke-linejoin", Also, true, "miter", "miter|round|bevel"),
    ("text-decoration-style", Also, false, "solid", "solid|double|dotted|dashed|wavy"),
    ("text-decoration-thickness", Also, false, "auto", "auto|from-font|<length-percentage>"),
    ("text-overflow", Also, false, "clip", "clip|ellipsis|<string>"),
    ("text-underline-offset", Also, true, "auto", "auto|<length-percentage>"),
    ("text-wrap-style", Also, true, "auto", "auto|balance|stable|pretty"),
    ("transform-box", Also, false, "view-box", "content-box|border-box|fill-box|stroke-box|view-box"),
    ("user-select", Also, true, "auto", "auto|none|all|text"),
    ("vector-effect", Also, false, "none", "none|non-scaling-stroke"),
    ("visibility", Also, true, "visible", "visible|hidden|collapse"),
    ("white-space-collapse", Also, true, "collapse", "collapse|preserve|preserve-breaks|break-spaces"),

    ("animation-direction", Check, false, "", "[normal|reverse|alternate|alternate-reverse]#"),
    ("animation-fill-mode", Check, false, "", "[none|forwards|backwards|both]#"),
    ("animation-iteration-count", Check, false, "", "[infinite|<+number>]#"),
    ("animation-name", Check, false, "", "[none|<ident>|<name>]#"),
    ("white-space", Text, true, "", "normal|nowrap|pre|pre-wrap|pre-line|[collapse|preserve|preserve-breaks|break-spaces]||[wrap|nowrap]"),
    ("animation-play-state", Check, false, "", "[running|paused]#"),
    ("appearance", Also, false, "none", "none|auto|button|checkbox|listbox|menulist|menulist-button|meter|progress-bar|push-button|radio|searchfield|slider-horizontal|square-button|textarea|textfield"),
    ("background-clip", Check, false, "", "[<box>|text]#"),
    // What boxes went by before there was `flex`.
    ("-webkit-box-align", Keep, false, "stretch", "stretch|start|end|center|baseline"),
    ("-webkit-box-direction", Keep, false, "normal", "normal|reverse"),
    ("-webkit-box-ordinal-group", Keep, false, "1", "<count>"),
    ("-webkit-box-orient", Keep, false, "horizontal", "horizontal|vertical|inline-axis|block-axis"),
    ("-webkit-box-pack", Keep, false, "start", "start|end|center|justify"),
    ("-webkit-background-clip", Check, false, "", "[<box>|text]#"),
    ("background-origin", Check, false, "", "<box>#"),
    ("background-repeat", Check, false, "", "<tiles>#"),
    ("backface-visibility", Check, false, "", "visible|hidden"),
    ("-webkit-backface-visibility", Check, false, "", "visible|hidden"),
    ("border-collapse", Check, true, "", "collapse|separate"),
    ("border-spacing", Check, true, "", "<+length>{1,2}"),
    ("caption-side", Check, true, "", "top|bottom"),
    ("clip-path", Also, false, "none", "none|<url>|<shape>||<shape-box>"),
    ("clip-rule", Check, true, "", "nonzero|evenodd"),
    ("column-count", Check, false, "", "auto|<count>"),
    ("column-width", Check, false, "", "auto|<+length>"),
    ("content", Check, false, "", "none|normal|[<string>|<image>|counter(<any>)|counters(<any>)|attr(<any>)|open-quote|close-quote|no-open-quote|no-close-quote]+ [/ [<string>|counter(<any>)|counters(<any>)|attr(<any>)]+]?"),
    ("counter-increment", Check, false, "", "none|<counter1>+"),
    ("counter-reset", Check, false, "", "none|<counter0>+"),
    ("direction", Check, true, "", "ltr|rtl"),
    ("fill-rule", Check, true, "", "nonzero|evenodd"),
    ("font-family", Check, true, "", "<family>#"),
    ("grid-auto-flow", Check, false, "", "[row|column]||dense"),
    ("isolation", Check, false, "", "auto|isolate"),
    ("list-style-position", Check, true, "", "inside|outside"),
    ("mask-clip", Check, false, "", "<box>#"),
    ("mask-origin", Check, false, "", "<box>#"),
    ("mask-repeat", Check, false, "", "<tiles>#"),
    ("mask-size", Check, false, "", "[cover|contain|<both>]#"),
    ("order", Check, false, "", "<integer>"),
    ("outline-style", Check, false, "", "auto|none|dotted|dashed|solid|double|groove|ridge|inset|outset"),
    ("stroke-dasharray", Also, true, "none", "none|[[<+svg-length>] [,]?]+"),
    ("stroke-linecap", Check, true, "", "butt|round|square"),
    ("stroke-miterlimit", Check, true, "", "<+number>"),
    ("tab-size", Check, true, "", "<+number>|<+length>"),
    ("table-layout", Check, false, "", "auto|fixed"),
    ("text-anchor", Check, true, "", "start|middle|end"),
    ("text-decoration-line", Check, false, "", "none|[underline||overline||line-through||blink]|spelling-error|grammar-error"),
    ("text-transform", Check, true, "", "none|[capitalize|uppercase|lowercase]||full-width||full-size-kana|math-auto"),
    ("text-wrap-mode", Check, true, "", "wrap|nowrap"),
    ("transform-style", Check, false, "", "flat|preserve-3d"),
    ("-webkit-transform-style", Check, false, "", "flat|preserve-3d"),
    ("transition-property", Check, false, "", "none|<property>#"),
    ("z-index", Check, false, "", "auto|<integer>"),
    ("zoom", Check, true, "", "normal|<+number>|<+percentage>"),

    ("animation-timing-function", Text, false, "", "<ease>#"),
    ("transition-timing-function", Text, false, "", "<ease>#"),
    ("backdrop-filter", Rare, false, "", "none|<url>"),
    ("filter", Rare, false, "", "none|<url>"),
    ("fill", Rare, true, "", "none|context-fill|context-stroke|<color>|<url> [none|<color>]?"),
    ("stroke", Rare, true, "", "none|context-fill|context-stroke|<color>|<url> [none|<color>]?"),
    ("grid-auto-columns", Text, false, "", "<track>+"),
    ("grid-auto-rows", Text, false, "", "<track>+"),
    ("grid-column-end", Text, false, "", "<grid-line>"),
    ("grid-column-start", Text, false, "", "<grid-line>"),
    ("grid-row-end", Text, false, "", "<grid-line>"),
    ("grid-row-start", Text, false, "", "<grid-line>"),
    ("perspective-origin", Keep, false, "50% 50%", "<position>"),
    ("transform-origin", Rare, false, "", "<place>"),
    ("translate", Rare, false, "", "none|<length-percentage> [<length-percentage> <length>?]?"),
    ("-webkit-text-stroke-width", Text, true, "", "<line-width>"),
    ("align-content", Rare, false, "", "normal|first=? baseline|last baseline|<spread>|[safe|unsafe]? <way>"),
    ("align-items", Rare, false, "", "normal|<self>"),
    ("align-self", Rare, false, "", "auto|normal|[safe|unsafe]? anchor-center|<self>"),
    ("aspect-ratio", Text, false, "", "auto||<ratio>"),
    ("background-position", Text, false, "", "<position>#"),
    ("background-size", Text, false, "", "[cover|contain|<two>]#"),
    ("block-size", Text, false, "", "auto|<size>"),
    ("border-bottom-left-radius", Text, false, "", "<radius>"),
    ("border-bottom-right-radius", Text, false, "", "<radius>"),
    ("border-bottom-width", Text, false, "", "<line-width>"),
    ("border-block-end-width", Text, false, "", "<line-width>"),
    ("border-block-start-width", Text, false, "", "<line-width>"),
    ("border-end-end-radius", Text, false, "", "<radius>"),
    ("border-end-start-radius", Text, false, "", "<radius>"),
    ("border-inline-end-width", Text, false, "", "<line-width>"),
    ("border-inline-start-width", Text, false, "", "<line-width>"),
    ("border-left-width", Text, false, "", "<line-width>"),
    ("border-right-width", Text, false, "", "<line-width>"),
    ("border-start-end-radius", Text, false, "", "<radius>"),
    ("border-start-start-radius", Text, false, "", "<radius>"),
    ("border-top-left-radius", Text, false, "", "<radius>"),
    ("border-top-right-radius", Text, false, "", "<radius>"),
    ("border-top-width", Text, false, "", "<line-width>"),
    ("bottom", Text, false, "", "<inset>"),
    ("box-shadow", Text, false, "", "none|[<color>? && <length>{2,4} && inset?]#"),
    ("column-gap", Text, false, "", "<gap>"),
    ("contain", Text, false, "", "none|strict|content|[[size|inline-size]||layout||style||paint]"),
    ("contain-intrinsic-height", Text, false, "", "auto? [none|<+length>]"),
    ("contain-intrinsic-width", Text, false, "", "auto? [none|<+length>]"),
    ("contain-intrinsic-block-size", Text, false, "", "auto? [none|<+length>]"),
    ("contain-intrinsic-inline-size", Text, false, "", "auto? [none|<+length>]"),
    ("fill-opacity", Text, true, "", "<alpha>"),
    ("flex-basis", Rare, false, "", "auto|content|<size>"),
    ("flex-grow", Text, false, "", "<+number>"),
    ("flex-shrink", Text, false, "", "<+number>"),
    ("font-size", Text, true, "", "xx-small|x-small|small|medium|large|x-large|xx-large|xxx-large|smaller|larger|math|<+length-percentage>"),
    ("font-weight", Text, true, "", "normal|bold|bolder|lighter|<weight>"),
    ("height", Text, false, "", "auto|<size>"),
    ("inline-size", Text, false, "", "auto|<size>"),
    ("inset-block-end", Text, false, "", "<inset>"),
    ("inset-block-start", Text, false, "", "<inset>"),
    ("inset-inline-end", Text, false, "", "<inset>"),
    ("inset-inline-start", Text, false, "", "<inset>"),
    ("justify-content", Rare, false, "", "normal|<spread>|[safe|unsafe]? <way>|<sides>"),
    ("justify-items", Rare, false, "", "normal|<self>|<sides>|legacy && [left|right|center]?"),
    ("justify-self", Rare, false, "", "auto|normal|[safe|unsafe]? anchor-center|<self>|<sides>"),
    ("left", Text, false, "", "<inset>"),
    ("letter-spacing", Rare, true, "", "normal|<length-percentage>"),
    ("line-height", Text, true, "", "normal|<+number>|<+length-percentage>"),
    ("margin-block-end", Text, false, "", "<inset>"),
    ("margin-block-start", Text, false, "", "<inset>"),
    ("margin-bottom", Text, false, "", "<inset>"),
    ("margin-inline-end", Text, false, "", "<inset>"),
    ("margin-inline-start", Text, false, "", "<inset>"),
    ("margin-left", Text, false, "", "<inset>"),
    ("margin-right", Text, false, "", "<inset>"),
    ("margin-top", Text, false, "", "<inset>"),
    ("max-block-size", Text, false, "", "none|<size>"),
    ("max-height", Text, false, "", "none|<size>"),
    ("max-inline-size", Text, false, "", "none|<size>"),
    ("max-width", Text, false, "", "none|<size>"),
    ("min-block-size", Text, false, "", "auto|<size>"),
    ("min-height", Text, false, "", "auto|<size>"),
    ("min-inline-size", Text, false, "", "auto|<size>"),
    ("min-width", Text, false, "", "auto|<size>"),
    ("object-position", Text, false, "", "<position>"),
    ("opacity", Text, false, "", "<alpha>"),
    ("outline-offset", Text, false, "", "<length>"),
    ("outline-width", Text, false, "", "<line-width>"),
    ("padding-block-end", Text, false, "", "<+length-percentage>"),
    ("padding-block-start", Text, false, "", "<+length-percentage>"),
    ("padding-bottom", Text, false, "", "<+length-percentage>"),
    ("padding-inline-end", Text, false, "", "<+length-percentage>"),
    ("padding-inline-start", Text, false, "", "<+length-percentage>"),
    ("padding-left", Text, false, "", "<+length-percentage>"),
    ("padding-right", Text, false, "", "<+length-percentage>"),
    ("padding-top", Text, false, "", "<+length-percentage>"),
    ("perspective", Text, false, "", "none|<+length>"),
    ("right", Text, false, "", "<inset>"),
    ("row-gap", Text, false, "", "<gap>"),
    ("scale", Rare, false, "", "none|<factor>{1,3}"),
    ("stop-opacity", Text, false, "", "<alpha>"),
    ("stroke-dashoffset", Rare, true, "", "<svg-length>"),
    ("stroke-opacity", Text, true, "", "<alpha>"),
    ("stroke-width", Text, true, "", "<+svg-length>"),
    ("text-indent", Text, true, "", "<length-percentage>"),
    ("text-shadow", Text, true, "", "none|[<color>? && <length>{2,3}]#"),
    ("top", Text, false, "", "<inset>"),
    ("width", Text, false, "", "auto|<size>"),
    ("word-spacing", Rare, true, "", "normal|<length-percentage>"),
];

/// Shorthands of properties that are kept, and how their longhands follow each other.
const SHORTHANDS: &[(&str, bool, &[&str])] = &[
    ("border-image", false, &["border-image-source", "border-image-slice", "border-image-width", "border-image-outset", "border-image-repeat"]),
    ("column-rule", false, &["column-rule-width", "column-rule-style", "column-rule-color"]),
    ("font-synthesis", false, &["font-synthesis-weight", "font-synthesis-style", "font-synthesis-small-caps"]),
    ("position-try", false, &["position-try-order", "position-try-fallbacks"]),
    ("marker", true, &["marker-start", "marker-mid", "marker-end"]),
    ("overscroll-behavior", true, &["overscroll-behavior-x", "overscroll-behavior-y"]),
    ("page-break-after", true, &["break-after"]),
    ("page-break-before", true, &["break-before"]),
    ("page-break-inside", true, &["break-inside"]),
    ("scroll-margin", true, &["scroll-margin-top", "scroll-margin-right", "scroll-margin-bottom", "scroll-margin-left"]),
    ("scroll-margin-block", true, &["scroll-margin-top", "scroll-margin-bottom"]),
    ("scroll-margin-inline", true, &["scroll-margin-left", "scroll-margin-right"]),
    ("scroll-padding", true, &["scroll-padding-top", "scroll-padding-right", "scroll-padding-bottom", "scroll-padding-left"]),
    ("scroll-padding-block", true, &["scroll-padding-top", "scroll-padding-bottom"]),
    ("scroll-padding-inline", true, &["scroll-padding-left", "scroll-padding-right"]),
    ("text-box", false, &["text-box-trim", "text-box-edge"]),
    ("text-emphasis", false, &["text-emphasis-style", "text-emphasis-color"]),
    ("-webkit-column-break-after", true, &["break-after"]),
    ("-webkit-column-break-before", true, &["break-before"]),
    ("-webkit-column-break-inside", true, &["break-inside"]),
    ("-webkit-print-color-adjust", true, &["print-color-adjust"]),
];

/// What changes where columns end, and how high boxes with text are.
pub const ENDS: [&str; 7] = ["break-after", "break-before", "break-inside", "column-fill", "column-span", "text-box-edge", "text-box-trim"];
pub fn names() -> impl Iterator<Item = &'static str> {
    RULES.iter().map(|r| r.0).chain(SHORTHANDS.iter().map(|s| s.0))
}
/// The longhands that a shorthand of these sets.
pub fn parts(p: &str) -> &'static [&'static str] {
    SHORTHANDS.iter().find(|s| s.0 == p).map_or(&[], |s| s.2)
}
/// The name without the directions of a text, which runs from left to right here.
pub fn plain(p: &str) -> &str {
    match p {
        "scroll-margin-block-start" => "scroll-margin-top",
        "scroll-margin-block-end" => "scroll-margin-bottom",
        "scroll-margin-inline-start" => "scroll-margin-left",
        "scroll-margin-inline-end" => "scroll-margin-right",
        "scroll-padding-block-start" => "scroll-padding-top",
        "scroll-padding-block-end" => "scroll-padding-bottom",
        "scroll-padding-inline-start" => "scroll-padding-left",
        "scroll-padding-inline-end" => "scroll-padding-right",
        "-webkit-user-select" => "user-select",
        "-webkit-appearance" => "appearance",
        "-webkit-clip-path" => "clip-path",
        p => p,
    }
}

fn rules() -> &'static HashMap<&'static str, Rule> {
    static ALL: OnceLock<HashMap<&'static str, Rule>> = OnceLock::new();
    ALL.get_or_init(|| RULES.iter().enumerate().map(|(i, r)| (r.0, Rule { id: i as u32, name: r.0, of: r.1, inherited: r.2, initial: r.3, g: grammar(r.4) })).collect())
}
pub fn rule(p: &str) -> Option<&'static Rule> {
    rules().get(plain(p))
}
/// The same by the number of a name, for those that a style knows.
pub fn rule_of(p: crate::dom::Atom) -> Option<&'static Rule> {
    static FIRST: OnceLock<Vec<Option<&'static Rule>>> = OnceLock::new();
    match FIRST.get_or_init(|| super::props::NAMES.iter().map(|n| rule(n)).collect()).get(p.raw() as usize) {
        Some(r) => *r,
        None => rule(p.as_str()),
    }
}

/// The texts of a style by the number of their rule.
pub type Kept = Option<Rc<[(u32, Rc<str>)]>>;
pub fn get(k: &Kept, id: u32) -> Option<&Rc<str>> {
    k.as_ref()?.iter().find(|k| k.0 == id).map(|k| &k.1)
}
pub fn put(k: &mut Kept, id: u32, v: Option<Rc<str>>) {
    if get(k, id) == v.as_ref() {
        return;
    }
    let mut l: Vec<_> = k.iter().flat_map(|l| l.iter()).filter(|k| k.0 != id).cloned().collect();
    l.extend(v.map(|v| (id, v)));
    l.sort_unstable_by_key(|k| k.0);
    *k = (!l.is_empty()).then(|| l.into());
}

impl Rule {
    /// The value as text if it is one: as it is computed on an element, or as it stands in a style sheet.
    pub fn text(&self, t: &[Tok], cx: Option<&Cx>) -> Option<String> {
        let t: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
        let mut out = vec![];
        (anchor::with(anchor::level(self.name), || self.g.eat(&t, cx, &mut out))? == t.len() && !t.is_empty()).then(|| {
            let s = join(&out);
            match self.name {
                _ if s.is_empty() => self.initial.to_string(),
                // What comes anyway is left out.
                "paint-order" if s != "normal" => {
                    let l: Vec<String> = t.iter().map(|t| to_css(std::slice::from_ref(*t)).to_ascii_lowercase()).collect();
                    let rest: Vec<&str> = ["fill", "stroke", "markers"].into_iter().filter(|w| *w != l[0]).collect();
                    if l.len() > 1 && l[1] != rest[0] { l[..2].join(" ") } else { l[0].clone() }
                }
                "grid-auto-flow" if s == "row dense" => "dense".into(),
                "position-visibility" => s.replace("anchors-", "anchor-"),
                "background-repeat" | "mask-repeat" => s.replace("no-repeat repeat", "repeat-y").split(", ").map(|s| if s == "repeat no-repeat" { "repeat-x" } else { s }).collect::<Vec<_>>().join(", "),
                // There, this box goes without saying.
                "shape-outside" if s.contains('(') => s.trim_end_matches(" margin-box").into(),
                "stroke-dasharray" => s.replace(',', "").split(' ').fold((String::new(), 0i32), |(s, d), w| (if s.is_empty() { w.into() } else { format!("{s}{} {w}", if d == 0 { "," } else { "" }) }, d + w.matches('(').count() as i32 - w.matches(')').count() as i32)).0,
                "animation-timing-function" | "transition-timing-function" => s.replace(",)", ")"),
                "d" | "clip-path" => path(&s),
                "white-space" => match &*s {
                    "collapse" | "wrap" | "collapse wrap" => "normal".into(),
                    "collapse nowrap" => "nowrap".into(),
                    "preserve nowrap" => "pre".into(),
                    "preserve wrap" | "preserve" => "pre-wrap".into(),
                    "preserve-breaks wrap" | "preserve-breaks" => "pre-line".into(),
                    "break-spaces wrap" => "break-spaces".into(),
                    _ => s,
                },
                _ => s,
            }
        })
    }
    /// Whether the style of an element does not say all of this value, for `Rare`.
    pub fn odd(&self, t: &[Tok]) -> bool {
        let far = |t: &Tok| matches!(t, Tok::Pct(_) | Tok::Func(..));
        match self.name {
            "letter-spacing" | "word-spacing" | "stroke-dashoffset" => t.iter().any(far),
            "translate" | "scale" | "transform-origin" => t.iter().filter(|t| **t != Tok::Ws).count() > 2,
            "fill" | "stroke" | "filter" | "backdrop-filter" => t.iter().any(|t| matches!(t, Tok::Url(_)) || matches!(t, Tok::Func(n, _) if n.eq_ignore_ascii_case("url"))),
            // Alone it is what it takes from around it, and there is no such thing here.
            "justify-items" if t.len() == 1 && t[0].is_ident("legacy") => false,
            _ => t.iter().any(|t| ["unsafe", "legacy", "content"].iter().any(|k| t.is_ident(k)) || self.name.ends_with("-self") && t.is_ident("normal")),
        }
    }
    pub fn takes(&self, t: &[Tok]) -> bool {
        // Of a filter only the kinds are here that are not drawn.
        matches!(self.name, "filter" | "backdrop-filter") || self.text(t, None).is_some()
    }
}

/// What a shorthand gives its longhands, as they would be written by themselves.
pub fn expand(p: &str, t: &[Tok]) -> Option<Vec<(&'static str, Vec<Tok>)>> {
    let (_, sides, l) = SHORTHANDS.iter().find(|s| s.0 == p)?;
    let t: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
    let back = |t: &[&Tok]| -> Vec<Tok> { t.iter().flat_map(|t| [(*t).clone(), Tok::Ws]).collect() };
    if *sides {
        if t.is_empty() || t.len() > l.len().max(1) || p == "marker" && t.len() != 1 {
            return None;
        }
        let at = |i: usize| if i < t.len() { i } else if i == 3 && t.len() > 1 { 1 } else if l.len() == 4 { 0 } else { t.len() - 1 };
        return l.iter().enumerate().map(|(i, n)| rule(n)?.takes(&back(&t[at(i)..=at(i)])).then(|| (*n, back(&t[at(i)..=at(i)])))).collect();
    }
    if p == "font-synthesis" {
        let word = |n: &str| t.iter().any(|t| t.is_ident(&n[15..]));
        let none = t.len() == 1 && t[0].is_ident("none");
        return (none || !t.is_empty() && t.iter().filter(|t| l.iter().any(|n| t.is_ident(&n[15..]))).count() == t.len()).then(|| l.iter().map(|n| (*n, vec![Tok::Ident(if word(n) { "auto" } else { "none" }.into())])).collect());
    }
    let mut got: Vec<Option<Vec<Tok>>> = vec![None; l.len()];
    let mut i = 0;
    if p == "position-try" && !t.is_empty() {
        // First the order, where there is one, and always some places.
        let n = rule(l[0])?.g.eat(&t, None, &mut vec![]).filter(|n| t.len() > *n).unwrap_or(0);
        let places = back(&t[n..]);
        let order = if n > 0 { back(&t[..n]) } else { vec![Tok::Ident("initial".into())] };
        return rule(l[1])?.takes(&places).then(|| vec![(l[0], order), (l[1], places)]);
    }
    if p == "text-box" && t.len() == 1 && t[0].is_ident("normal") {
        return Some(l.iter().map(|n| (*n, vec![Tok::Ident("initial".into())])).collect());
    }
    while i < t.len() {
        // After the slices of a border picture come its widths, and then how far it goes out.
        let after = *t[i] == Tok::Delim('/') && p == "border-image";
        i += after as usize;
        if after && got[1].is_none() {
            return None;
        }
        if after && got[2].is_none() && t.get(i) == Some(&&Tok::Delim('/')) {
            got[2] = Some(vec![Tok::Num(1.)]);
            i += 1;
        }
        let from = if !after { 0..l.len() } else if got[2].is_none() { 2..3 } else { 3..4 };
        let (k, n) = from.filter(|&k| got[k].is_none() && (after || p != "border-image" || !(2..4).contains(&k))).filter_map(|k| Some((k, rule(l[k])?.g.eat(&t[i..], None, &mut vec![])?))).max_by_key(|m| (m.1, usize::MAX - m.0))?;
        if n == 0 {
            return None;
        }
        got[k] = Some(back(&t[i..i + n]));
        i += n;
    }
    if p == "text-box" && got[0].is_none() {
        // Who says up to where means both sides.
        got[0] = Some(vec![Tok::Ident("trim-both".into())]);
    }
    (!t.is_empty()).then(|| l.iter().zip(got).map(|(n, v)| (*n, v.unwrap_or_else(|| vec![Tok::Ident("initial".into())]))).collect())
}

fn join(l: &[String]) -> String {
    let mut s = String::new();
    for p in l.iter().filter(|p| !p.is_empty()) {
        if !s.is_empty() && p != "," {
            s.push(' ');
        }
        s += p;
    }
    s
}

// ---------------------------------------------------------------- grammars

fn grammar(s: &'static str) -> G {
    let mut l = vec![];
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let from = i;
        i += match b[i] {
            b' ' => {
                i += 1;
                continue;
            }
            b'|' | b'&' if b.get(i + 1) == Some(&b[i]) => 2,
            b'<' | b'{' => s[i..].find(['>', '}']).unwrap() + 1,
            c if c.is_ascii_alphanumeric() || c == b'-' => {
                let n = s[i..].find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '=').unwrap_or(s.len() - i);
                n + (b.get(i + n) == Some(&b'(')) as usize
            }
            _ => 1,
        };
        l.push(&s[from..i]);
    }
    let mut at = 0;
    let g = level(&l, &mut at, 0);
    debug_assert_eq!(at, l.len(), "{s}");
    g
}
/// From the loosest sign, `|`, to the closest: words next to each other.
fn level(l: &[&'static str], at: &mut usize, n: usize) -> G {
    if n == 3 {
        let mut v = vec![];
        while *at < l.len() && !matches!(l[*at], "|" | "||" | "&&" | "]" | ")") {
            v.push(term(l, at));
        }
        return if v.len() == 1 { v.pop().unwrap() } else { G::Row(v) };
    }
    let mut v = vec![level(l, at, n + 1)];
    while l.get(*at) == Some(&["|", "||", "&&"][n]) {
        *at += 1;
        v.push(level(l, at, n + 1));
    }
    match (v.len(), n) {
        (1, _) => v.pop().unwrap(),
        (_, 0) => G::One(v),
        (_, 1) => G::Any(v),
        _ => G::All(v),
    }
}
fn term(l: &[&'static str], at: &mut usize) -> G {
    let t = l[*at];
    *at += 1;
    let mut g = match t {
        "[" => {
            let g = level(l, at, 0);
            *at += 1;
            g
        }
        "," | "/" => G::Sign(t.as_bytes()[0] as char),
        t if t.starts_with('<') => {
            let n = &t[1..t.len() - 1];
            match PARTS.iter().find(|p| p.0 == n) {
                Some(p) => grammar(p.1),
                None => n.strip_prefix('+').map_or(G::Type(n, false), |n| G::Type(n, true)),
            }
        }
        t if t.ends_with('(') => {
            let g = level(l, at, 0);
            *at += 1;
            G::Func(&t[..t.len() - 1], Box::new(g))
        }
        t => t.split_once('=').map_or(G::Word(t, t), |(a, b)| G::Word(a, b)),
    };
    while let Some(t) = l.get(*at) {
        let (a, b) = match *t {
            "?" => (0, 1),
            "*" => (0, usize::MAX),
            "+" | "#" => (1, usize::MAX),
            t if t.starts_with('{') => t[1..t.len() - 1].split_once(',').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())).unwrap(),
            _ => break,
        };
        g = G::Many(Box::new(g), a, b, *t == "#");
        *at += 1;
    }
    g
}

impl G {
    /// Adds the text of what it takes from the front, and tells how much that was.
    fn eat(&self, t: &[&Tok], cx: Option<&Cx>, out: &mut Vec<String>) -> Option<usize> {
        match self {
            G::Word(w, as_) => {
                t.first()?.is_ident(w).then_some(())?;
                // A word that may be left out is, and one with another name gets that on the element.
                out.push(if as_.is_empty() || cx.is_some() { as_ } else { w }.to_string());
                Some(1)
            }
            G::Sign(c) => {
                (**t.first()? == if *c == ',' { Tok::Comma } else { Tok::Delim(*c) }).then_some(())?;
                out.push(c.to_string());
                Some(1)
            }
            G::Type(k, above) => typed(k, *above, t, cx, out),
            G::Func(n, g) => {
                let Tok::Func(m, a) = t.first()? else { return None };
                let a: Vec<&Tok> = a.iter().filter(|t| **t != Tok::Ws).collect();
                let mut o = vec![];
                (m.eq_ignore_ascii_case(n) && g.eat(&a, cx, &mut o)? == a.len()).then_some(())?;
                out.push(format!("{n}({})", join(&o)));
                Some(1)
            }
            G::Row(l) => {
                let from = out.len();
                let mut at = 0;
                for g in l {
                    let Some(n) = g.eat(&t[at..], cx, out) else {
                        out.truncate(from);
                        return None;
                    };
                    at += n;
                }
                Some(at)
            }
            G::One(l) => {
                let mut best: Option<(usize, Vec<String>)> = None;
                for g in l {
                    let mut o = vec![];
                    if let Some(n) = g.eat(t, cx, &mut o).filter(|n| best.as_ref().is_none_or(|b| b.0 < *n)) {
                        best = Some((n, o));
                    }
                }
                let (n, o) = best?;
                out.extend(o);
                Some(n)
            }
            G::All(l) | G::Any(l) => {
                let mut got: Vec<Option<Vec<String>>> = l.iter().map(|_| None).collect();
                let mut at = 0;
                'more: loop {
                    for (g, got) in l.iter().zip(&mut got).filter(|g| g.1.is_none()) {
                        let mut o = vec![];
                        if let Some(n) = g.eat(&t[at..], cx, &mut o).filter(|n| *n > 0) {
                            at += n;
                            *got = Some(o);
                            continue 'more;
                        }
                    }
                    break;
                }
                let all = l.iter().zip(&got).all(|(g, got)| got.is_some() || matches!(g, G::Many(_, 0, ..)));
                (at > 0 && (all || matches!(self, G::Any(_)))).then_some(())?;
                out.extend(got.into_iter().flatten().flatten());
                Some(at)
            }
            G::Many(g, min, max, commas) => {
                let mut v: Vec<String> = vec![];
                let mut at = 0;
                while v.len() < *max {
                    let from = at + (*commas && !v.is_empty()) as usize;
                    if from > at && t.get(at) != Some(&&Tok::Comma) || from > t.len() {
                        break;
                    }
                    let mut o = vec![];
                    let Some(n) = g.eat(&t[from..], cx, &mut o).filter(|n| *n > 0) else { break };
                    at = from + n;
                    v.push(join(&o));
                }
                (v.len() >= *min).then_some(())?;
                // The same again goes without saying.
                match (*min, *max) {
                    (1, 4) => {
                        if v.len() == 4 && v[3] == v[1] {
                            v.pop();
                        }
                        if v.len() == 3 && v[2] == v[0] {
                            v.pop();
                        }
                        if v.len() == 2 && v[1] == v[0] {
                            v.pop();
                        }
                    }
                    (1, 2 | 3) if v.len() == 2 && v[1] == v[0] => {
                        v.pop();
                    }
                    _ => {}
                }
                for (i, s) in v.into_iter().enumerate() {
                    out.extend((i > 0 && *commas).then(|| ",".to_string()));
                    out.push(s);
                }
                Some(at)
            }
        }
    }
}

/// `path("M0 0L1,2")` with a space between all letters and numbers.
fn path(s: &str) -> String {
    let Some(d) = s.strip_prefix("path(\"").and_then(|s| s.strip_suffix("\")")) else { return s.into() };
    let mut out = String::new();
    let (mut dot, mut last) = (false, ' ');
    for c in d.chars() {
        let word = c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E');
        let start = word || c == '.' && dot || matches!(c, '-' | '+') && !matches!(last, 'e' | 'E');
        if c.is_ascii_whitespace() || c == ',' || start {
            dot = false;
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        }
        if c.is_ascii_whitespace() || c == ',' {
            last = ' ';
            continue;
        }
        dot |= c == '.';
        out.push(c);
        if word {
            out.push(' ');
        }
        last = c;
    }
    format!("path(\"{}\")", out.trim_end())
}

/// Stands for the colour of the text in what is kept.
pub const OWN: &str = "\u{1}";

fn reserved(s: &str) -> bool {
    ["initial", "inherit", "unset", "revert", "revert-layer", "default"].iter().any(|k| s.eq_ignore_ascii_case(k))
}
fn px(v: f32) -> String {
    format!("{}px", num(v))
}
/// Tokens as other browsers write them, with a space after each comma.
fn tidy(t: &[Tok]) -> String {
    let mut out: Vec<Tok> = vec![];
    for t in t {
        match t {
            Tok::Ws if matches!(out.last(), None | Some(Tok::Ws)) => {}
            Tok::Comma => {
                if out.last() == Some(&Tok::Ws) {
                    out.pop();
                }
                out.extend([Tok::Comma, Tok::Ws]);
            }
            Tok::Func(n, a) => out.push(Tok::Func(n.clone(), super::parse::tokenize(&tidy(a)).into())),
            t => out.push(t.clone()),
        }
    }
    to_css(&out).trim().to_string()
}
/// Sums of plain lengths in the order that others write them: numbers, percentages, then units by their names.
fn sum(t: &[Tok]) -> Option<Vec<(String, f64)>> {
    let mut all: Vec<(String, f64)> = vec![];
    let mut term: Option<(String, f64)> = None;
    let (mut sign, mut op) = (1., ' ');
    let mut end = |term: &mut Option<(String, f64)>, sign: f64| -> Option<()> {
        let (u, n) = term.take()?;
        match all.iter_mut().find(|a| a.0 == u) {
            Some(a) => a.1 += n * sign,
            None => all.push((u, n * sign)),
        }
        Some(())
    };
    for t in t {
        let v = match t {
            Tok::Ws => continue,
            Tok::Delim(c @ ('+' | '-')) if term.is_some() && op == ' ' => {
                end(&mut term, sign)?;
                sign = if *c == '+' { 1. } else { -1. };
                continue;
            }
            Tok::Delim(c @ ('*' | '/')) if term.is_some() && op == ' ' => {
                op = *c;
                continue;
            }
            Tok::Num(n) => vec![(String::new(), *n)],
            Tok::Pct(n) => vec![("%".into(), *n as f64)],
            Tok::Dim(n, u) => vec![(u.to_ascii_lowercase(), *n as f64)],
            Tok::Paren(a) => sum(a)?,
            Tok::Func(n, a) if n.eq_ignore_ascii_case("calc") => sum(a)?,
            _ => return None,
        };
        let [v] = &v[..] else { return None };
        term = Some(match (term.take(), op) {
            (None, ' ') => v.clone(),
            (Some(a), '*') if v.0.is_empty() => (a.0, a.1 * v.1),
            (Some(a), '*') if a.0.is_empty() => (v.0.clone(), a.1 * v.1),
            (Some(a), '/') if v.0.is_empty() && v.1 != 0. => (a.0, a.1 / v.1),
            _ => return None,
        });
        op = ' ';
    }
    if op != ' ' {
        return None;
    }
    end(&mut term, sign)?;
    all.sort_by_key(|a| (a.0 != "", a.0 != "%", a.0.clone()));
    Some(all)
}
/// A `calc()` as it stands in a style sheet.
pub fn calc(t: &Tok) -> String {
    if let Some(s) = Some(t).filter(|t| anchor::inside(t)).and_then(anchor::said) {
        return s;
    }
    let Tok::Func(n, a) = t else { return to_css(std::slice::from_ref(t)) };
    let Some(l) = sum(a).filter(|_| n.eq_ignore_ascii_case("calc")) else { return tidy(std::slice::from_ref(t)) };
    let mut s = String::from("calc(");
    for (i, (u, n)) in l.iter().enumerate() {
        s += match (i, *n < 0.) {
            (0, _) => "",
            (_, true) => " - ",
            _ => " + ",
        };
        s += &num(if i > 0 { n.abs() } else { *n } as f32);
        s += u;
    }
    s + ")"
}

fn typed(kind: &str, above: bool, t: &[&Tok], cx: Option<&Cx>, out: &mut Vec<String>) -> Option<usize> {
    let any;
    let c = match cx {
        Some(c) => c,
        None => {
            any = Cx::plain(1280., 800.);
            &any
        }
    };
    let one = *t.first()?;
    if above && super::values::negative(one) {
        return None;
    }
    let low = if above { 0. } else { f32::NEG_INFINITY };
    let fun = matches!(one, Tok::Func(..));
    let ident = |t: &Tok| match t {
        Tok::Ident(i) if !reserved(i) => Some(name_css(i)),
        _ => None,
    };
    let len = |t: &Tok, pct: bool| -> Option<String> {
        if matches!(t, Tok::Ident(_)) {
            return None;
        }
        let l = length(t, c)?;
        let l = match l {
            Len::Px(p) => Len::Px(p.max(low)),
            l if pct => l,
            _ => return None,
        };
        Some(match (t, cx) {
            (_, Some(_)) => match l {
                Len::Px(p) => px(p),
                l => l.to_css(),
            },
            (Tok::Num(_), _) => "0px".into(),
            (Tok::Dim(n, u), _) => format!("{}{}", num(*n), u.to_ascii_lowercase()),
            (t, _) => calc(t),
        })
    };
    let num_ = |t: &Tok| -> Option<String> {
        match t {
            Tok::Num(n) => Some(num(*n as f32)),
            Tok::Func(..) => number(t, c).map(|n| if cx.is_some() { num(n.max(low)) } else { calc(t) }),
            _ => None,
        }
    };
    let whole = |t: &Tok| -> Option<String> {
        match t {
            Tok::Num(n) if n.fract() == 0. => Some(n.to_string()),
            Tok::Func(..) => number(t, c).map(|n| if cx.is_some() { (n + 0.5).floor().to_string() } else { calc(t) }),
            _ => None,
        }
    };
    // Parts of several words.
    match kind {
        "position" => {
            let n = t.iter().take(4).take_while(|t| matches!(t, Tok::Pct(_) | Tok::Num(_) | Tok::Dim(..) | Tok::Func(..)) || ["left", "right", "top", "bottom", "center"].iter().any(|k| t.is_ident(k))).count();
            let v: Vec<Tok> = t[..n].iter().map(|t| (*t).clone()).collect();
            let (x, y) = position(&v, c)?;
            if cx.is_some() {
                out.extend([x.to_css(), y.to_css()]);
                return Some(n);
            }
            let up = |t: &Tok| t.is_ident("top") || t.is_ident("bottom");
            let mut w: Vec<String> = t[..n].iter().map(|t| if let Tok::Ident(i) = t { i.to_ascii_lowercase() } else { len(t, true).unwrap_or_default() }).collect();
            match n {
                1 if up(one) => w.insert(0, "center".into()),
                1 => w.push("center".into()),
                2 if up(one) || t[1].is_ident("left") || t[1].is_ident("right") => w.swap(0, 1),
                4 if up(one) => w.rotate_left(2),
                _ => {}
            }
            out.extend(w);
            return Some(n);
        }
        "counter0" | "counter1" => {
            let n = ident(one).filter(|_| !one.is_ident("none"))?;
            let v = t.get(1).and_then(|t| whole(t));
            let used = 1 + v.is_some() as usize;
            out.push(format!("{n} {}", v.unwrap_or(kind[7..].into())));
            return Some(used);
        }
        "ratio" => {
            let a = typed("number", true, t, cx, out)?;
            out.push("/".into());
            if t.get(a) == Some(&&Tok::Delim('/')) {
                return Some(a + 1 + typed("number", true, &t[a + 1..], cx, out)?);
            }
            out.push("1".into());
            return Some(a);
        }
        "two" | "both" => {
            let one = |t: &Tok| if t.is_ident("auto") { Some("auto".to_string()) } else if super::values::negative(t) { None } else { len(t, true) };
            let a = one(t[0])?;
            let b = t.get(1).and_then(|t| one(t));
            let n = 1 + b.is_some() as usize;
            let b = b.unwrap_or("auto".into());
            out.extend(if a == "auto" && b == "auto" { vec![a] } else { vec![a, b] });
            return Some(n);
        }
        "place" => {
            let n = t.len().min(3);
            let v: Vec<Tok> = t[..n.min(2)].iter().map(|t| (*t).clone()).collect();
            let z = t.get(2).map(|t| len(t, false));
            let (x, y) = position(&v, c)?;
            if cx.is_some() {
                out.extend([x.to_css(), y.to_css()]);
            } else {
                typed("position", false, &t[..n.min(2)], cx, out)?;
            }
            if let Some(z) = z {
                out.push(z?);
            }
            return Some(n);
        }
        "family" => {
            if let Tok::Str(s) = one {
                let plain = !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !s.starts_with(|c: char| c.is_ascii_digit() || c == '-');
                out.push(if plain { s.to_string() } else { calc(one) });
                return Some(1);
            }
            let n = t.iter().take_while(|t| matches!(t, Tok::Ident(_))).count();
            (n > 0 && (n > 1 || ident(one).is_some())).then_some(())?;
            out.extend(t[..n].iter().filter_map(|t| if let Tok::Ident(i) = t { Some(name_css(i)) } else { None }));
            return Some(n);
        }
        "flips" => return anchor::flips(t, out),
        "area" => return anchor::area(t, cx.is_some(), out),
        "any" => {
            out.push(t.iter().map(|t| calc(t)).collect::<Vec<_>>().join(" ").replace(" , ", ", "));
            return Some(t.len());
        }
        _ => {}
    }
    out.push(match kind {
        "length" => len(one, false)?,
        "length-percentage" => len(one, true)?,
        "svg-length" => match num_(one) {
            Some(n) => n + if cx.is_some() { "px" } else { "" },
            None => len(one, true)?,
        },
        "percentage" => match one {
            Tok::Pct(_) => len(one, true)?,
            Tok::Func(..) if matches!(length(one, c)?, Len::Pct(_)) => len(one, true)?,
            _ => return None,
        },
        "number" => num_(one)?,
        "integer" => whole(one)?,
        "count" => whole(one).filter(|_| fun || matches!(one, Tok::Num(n) if *n >= 1.))?,
        "weight" => num_(one).filter(|_| fun || matches!(one, Tok::Num(n) if (1. ..=1000.).contains(n)))?,
        "alpha" | "factor" => match one {
            Tok::Num(_) | Tok::Pct(_) | Tok::Func(..) => {
                let v = num_or_pct(one, c)?;
                if fun && cx.is_none() { calc(one) } else { num(if kind == "alpha" && cx.is_some() { v.clamp(0., 1.) } else { v }) }
            }
            _ => return None,
        },
        "color" => {
            let v = color(one, c)?;
            match one {
                _ if cx.is_some() && one.is_ident("currentcolor") => OWN.into(),
                Tok::Ident(i) if cx.is_none() => i.to_ascii_lowercase(),
                Tok::Func(n, a) if cx.is_none() && (!["rgb", "rgba", "hsl", "hsla", "hwb"].iter().any(|k| n.eq_ignore_ascii_case(k)) || a.iter().any(|t| t.is_ident("from"))) => tidy(&[one.clone()]),
                _ => v.to_css(),
            }
        }
        "url" => match one {
            Tok::Url(u) => format!("url(\"{u}\")"),
            Tok::Func(n, a) if n.eq_ignore_ascii_case("url") => match &a[..] {
                [Tok::Str(u)] => format!("url(\"{u}\")"),
                _ => return None,
            },
            _ => return None,
        },
        "image" => {
            let i = image(one, c)?;
            if cx.is_some() { computed::image(&Some(i)) } else { tidy(&[one.clone()]) }
        }
        "shape" => match one {
            Tok::Func(n, _) if ["inset", "circle", "ellipse", "polygon", "path", "rect", "xywh"].iter().any(|k| n.eq_ignore_ascii_case(k)) => tidy(&[one.clone()]),
            _ => return None,
        },
        "flex" => match one {
            Tok::Dim(n, u) if u.eq_ignore_ascii_case("fr") && *n >= 0. => format!("{}fr", num(*n)),
            _ => return None,
        },
        "string" => matches!(one, Tok::Str(_)).then(|| calc(one))?,
        "name" => match one {
            Tok::Str(s) => name_css(s),
            _ => return None,
        },
        "ident" => ident(one).filter(|_| !one.is_ident("none"))?,
        "scheme" => ident(one).filter(|_| !["none", "normal", "only"].iter().any(|k| one.is_ident(k)) || one.is_ident("none"))?,
        "property" => match one {
            Tok::Ident(i) if i.starts_with("--") => i.to_string(),
            _ => ident(one).filter(|_| !one.is_ident("none"))?,
        },
        "dashed" => ident(one).filter(|n| n.starts_with("--"))?,
        "angle" => {
            let a = angle(one, c).filter(|_| !matches!(one, Tok::Num(_)))?;
            if cx.is_some() { format!("{}deg", num(a)) } else { calc(one) }
        }
        "time" => {
            let a = time(one, c)?;
            if cx.is_some() { format!("{}s", num(a)) } else { calc(one) }
        }
        k => unreachable!("{k}"),
    });
    Some(1)
}

#[cfg(test)]
mod tests {
    use super::super::parse::{to_css, tokenize};
    use super::super::style::{cx_for, Style};
    use super::*;
    #[test]
    fn values_by_their_grammar() {
        let cx = Cx { em: 20., ..cx_for(&Style::default(), 16., 1000., 500., false) };
        // As it stands in a style, and on an element.
        for (p, v, said, got) in [
            ("hyphens", "auto", "auto", "auto"),
            ("hyphens", "foo", "-", "-"),
            ("hyphens", "auto auto", "-", "-"),
            ("caret-color", "RED", "red", "rgb(255, 0, 0)"),
            ("scroll-snap-type", "x proximity", "x", "x"),
            ("scroll-snap-type", "mandatory", "-", "-"),
            ("scroll-snap-align", "center center", "center", "center"),
            ("border-image-width", "1 1em 1 1em", "1 1em", "1 20px"),
            ("border-image-slice", "fill 20", "20 fill", "20 fill"),
            ("border-image-slice", "-1", "-", "-"),
            ("scrollbar-color", "red blue", "red blue", "rgb(255, 0, 0) rgb(0, 0, 255)"),
            ("scrollbar-color", "red", "-", "-"),
            ("touch-action", "pan-y pan-x", "pan-x pan-y", "pan-x pan-y"),
            ("paint-order", "stroke fill markers", "stroke", "stroke"),
            ("grid-auto-flow", "dense row", "dense", "dense"),
            ("text-emphasis-style", "circle filled", "circle", "circle"),
            ("text-emphasis-position", "left under", "under left", "under left"),
            ("cursor", "url(a.png) 2 3, pointer", "url(\"a.png\") 2 3, pointer", "url(\"a.png\") 2 3, pointer"),
            ("cursor", "url(a.png)", "-", "-"),
            ("counter-set", "a 2 b", "a 2 b 0", "a 2 b 0"),
            ("align-items", "first baseline", "baseline", "baseline"),
            ("align-items", "auto", "-", "-"),
            ("width", "calc(1px + 2em)", "calc(2em + 1px)", "41px"),
            ("width", "calc(2 * (3px + 1px))", "calc(8px)", "8px"),
            ("width", "calc(10% - 5px)", "calc(10% - 5px)", "calc(10% - 5px)"),
            ("width", "1x", "-", "-"),
            ("opacity", "150%", "1.5", "1"),
            ("aspect-ratio", "0.5", "0.5 / 1", "0.5 / 1"),
            ("aspect-ratio", "16 / 9 auto", "auto 16 / 9", "auto 16 / 9"),
            ("object-position", "top left", "left top", "0% 0%"),
            ("object-position", "10px", "10px center", "10px 50%"),
            ("background-size", "10px, cover", "10px auto, cover", "10px auto, cover"),
            ("box-shadow", "inset 0 0 1px 2px red", "red 0px 0px 1px 2px inset", "rgb(255, 0, 0) 0px 0px 1px 2px inset"),
            ("font-family", "\"a\", \"b c\", serif", "a, \"b c\", serif", "a, \"b c\", serif"),
            ("math-style", "", "-", "-"),
        ] {
            let of = |cx| rule(p).unwrap().text(&tokenize(v), cx).unwrap_or("-".into());
            assert_eq!((&*of(None), &*of(Some(&cx))), (said, got), "{p}: {v}");
        }
    }
    #[test]
    fn rules_fit_themselves() {
        let cx = cx_for(&Style::default(), 16., 1000., 500., false);
        for (i, r) in RULES.iter().enumerate() {
            assert!(RULES[..i].iter().all(|o| o.0 != r.0), "{} twice", r.0);
            if matches!(r.1, Keep | Also) {
                assert_eq!(rule(r.0).unwrap().text(&tokenize(r.3), Some(&cx)).map(|t| t.replace(OWN, "currentcolor")).as_deref(), Some(r.3), "{}", r.0);
            }
        }
    }
    #[test]
    fn shorthands_of_kept_properties() {
        for (p, v, want) in [
            ("scroll-margin", "1px 2px", "scroll-margin-top:1px;scroll-margin-right:2px;scroll-margin-bottom:1px;scroll-margin-left:2px"),
            ("overscroll-behavior", "none", "overscroll-behavior-x:none;overscroll-behavior-y:none"),
            ("overscroll-behavior", "none foo", "-"),
            ("column-rule", "red 2px solid", "column-rule-width:2px;column-rule-style:solid;column-rule-color:red"),
            ("text-emphasis", "red", "text-emphasis-style:initial;text-emphasis-color:red"),
            ("font-synthesis", "style", "font-synthesis-weight:none;font-synthesis-style:auto;font-synthesis-small-caps:none"),
            ("border-image", "url(a) 30 / 2px / 3px round", "border-image-source:url(\"a\");border-image-slice:30;border-image-width:2px;border-image-outset:3px;border-image-repeat:round"),
            ("border-image", "url(a) 30 / / 3px", "border-image-source:url(\"a\");border-image-slice:30;border-image-width:1;border-image-outset:3px;border-image-repeat:initial"),
            ("border-image", "foo", "-"),
            ("border-image", "", "-"),
        ] {
            let got = expand(p, &tokenize(v)).map_or("-".into(), |l| l.iter().map(|(n, t)| format!("{n}:{}", to_css(t).trim())).collect::<Vec<_>>().join(";"));
            assert_eq!(got, want, "{p}: {v}");
        }
    }
}
