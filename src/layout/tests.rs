use super::*;
use crate::css::cascade::*;
use crate::css::parse::parse_sheet;

struct NoRes;
impl Res for NoRes {
    fn natural(&self, _: NodeId) -> Option<(f32, f32)> {
        Some((40., 20.))
    }
    fn image(&self, _: &str) -> Option<(f32, f32)> {
        None
    }
}

/// Lays out `<style>css</style>html` in an 800×600 viewport.
fn page(css: &str, html: &str) -> (Dom, Layout) {
    let mut d = crate::html::parse_document(format!("<!doctype html><body>{html}"));
    let mut st = Stylist::new(Env { vw: 800., vh: 600., dpr: 1., dark: false, reduced_motion: false });
    // The second one is as wide, for systems without the first.
    let base = "body{margin:0;font:10px/20px 'DejaVu Sans Mono','Courier New'}";
    let r = parse_sheet(&format!("{base}{css}"), &mut st.layers, None);
    st.sheets.push(Sheet { scope: 0, rules: Rc::new(r), media: vec![], at: 0 });
    st.rebuild(&mut d);
    st.restyle(&mut d);
    let l = layout(&mut d, &st, &mut Fonts::default(), &NoRes, 800., 600.);
    (d, l)
}
/// Windows made for a page are as wide as what is in it, and as high as that then is. Asking again changes nothing.
#[test]
fn as_large_as_needed() {
    let needs = |css: &str, html: &str| {
        let (mut d, mut st) = (crate::html::parse_document(format!("<!doctype html><body>{html}")), Stylist::new(Env { vw: 25., vh: 25., dpr: 1., dark: false, reduced_motion: false }));
        let r = parse_sheet(&format!("body{{margin:0;font:10px/20px 'DejaVu Sans Mono','Courier New'}}{css}"), &mut st.layers, None);
        st.sheets.push(Sheet { scope: 0, rules: Rc::new(r), media: vec![], at: 0 });
        st.rebuild(&mut d);
        st.restyle(&mut d);
        let mut l = Layout { fit: true, ..Layout::default() };
        let mut size = (25., 25.);
        for _ in 0..4 {
            l.update(&mut d, &st, &mut Fonts::default(), &NoRes, size, false);
            if size == l.needs {
                return (size.0.round(), size.1.round());
            }
            size = l.needs;
        }
        panic!("{size:?}, then {:?}", l.needs)
    };
    assert_eq!(needs("body{width:200px;margin:8px}", "<div style='height:30px'></div><p style='margin:10px 0 0'>x"), (216., 76.));
    assert_eq!(needs("p{margin:0;white-space:nowrap}", "<p>0123456789"), (60., 20.));
    assert_eq!(needs("#a{position:absolute;top:50px;height:70px;width:9px}body{min-width:120px}", "<div id=a></div>"), (120., 120.));
    assert_eq!(needs("html{width:300px;height:100px;padding-left:10%}", ""), (300., 100.));
}
fn r(p: &(Dom, Layout), id: &str) -> [i32; 4] {
    let b = p.1.bounding(&p.0, p.0.by_id(id));
    [b.x, b.y, b.w, b.h].map(|v| v.round() as i32)
}

#[test]
fn margins_collapse() {
    let p = page("#a{margin:10px 0}#b{margin:30px 0 5px}#c{margin-top:20px}#d{margin:7px;border:1px solid}#e{margin-top:9px;height:3px}", "<div id=a>x</div><div id=b><div id=c>y</div></div><div></div><div id=d><div id=e></div></div>");
    assert_eq!(r(&p, "a"), [0, 10, 800, 20]);
    assert_eq!(r(&p, "b"), [0, 60, 800, 20]);
    assert_eq!(r(&p, "c"), [0, 60, 800, 20]);
    assert_eq!(r(&p, "d"), [7, 87, 786, 14]);
    assert_eq!(r(&p, "e"), [8, 97, 784, 3]);
}
#[test]
fn blocks_in_inline_elements() {
    // Heights in percent look through the element, which has no size of its own.
    let css = "#h{height:100px;padding:5px}span{width:50px;height:30px}#b{height:50%;position:relative}#c{position:absolute;top:0;left:0;right:0;bottom:10px}#d{height:100%}";
    let p = page(css, "<div id=h><span id=s><span><div id=b><div id=c></div></div></span></span></div>");
    assert_eq!((r(&p, "s"), r(&p, "b"), r(&p, "c")), ([5, 5, 790, 50], [5, 5, 790, 50], [5, 5, 790, 40]));
    // Without a height around them there is nothing to take a part of. Margins still get out.
    let p = page("#d{height:100%;margin-bottom:20px}", "<div id=h><span><div id=d>x</div></span></div><div id=e>y</div>");
    assert_eq!((r(&p, "d"), r(&p, "e")), ([0, 0, 800, 20], [0, 40, 800, 20]));
}
#[test]
fn floats_and_clear() {
    let p = page("#l{float:left;width:100px;height:50px}#r{float:right;width:60px;height:30px}#bfc{overflow:hidden;height:10px}#c{clear:both;height:5px}#w{display:flow-root}", "<div id=w><div id=l></div><div id=r></div><div id=t>text</div><div id=bfc></div><div id=c></div></div>");
    assert_eq!(r(&p, "l"), [0, 0, 100, 50]);
    assert_eq!(r(&p, "r"), [740, 0, 60, 30]);
    assert_eq!(r(&p, "bfc"), [100, 20, 640, 10]);
    assert_eq!(r(&p, "c"), [0, 50, 800, 5]);
    assert_eq!(p.1.bounding(&p.0, p.0.n(p.0.by_id("t")).first).x, 100.);
}
#[test]
fn flex_grow_shrink_and_alignment() {
    let p = page("#f{display:flex;width:400px;height:100px;align-items:center;gap:10px}#a{flex:1;height:20px}#b{flex:2 0 0;align-self:stretch}#c{width:60px;height:30px;margin-left:auto}", "<div id=f><div id=a></div><div id=b></div><div id=c></div></div>");
    assert_eq!(r(&p, "a"), [0, 40, 107, 20]);
    assert_eq!(r(&p, "b"), [117, 0, 213, 100]);
    assert_eq!(r(&p, "c"), [340, 35, 60, 30]);
    let p = page("#f{display:flex;flex-wrap:wrap;width:100px;justify-content:space-between}#f>*{width:40px;height:10px}", "<div id=f><i id=a></i><i id=b></i><i id=c></i></div>");
    assert_eq!((r(&p, "b"), r(&p, "c"), r(&p, "f")), ([60, 0, 40, 10], [0, 10, 40, 10], [0, 0, 100, 20]));
    let p = page("#f{display:flex;flex-direction:column;min-height:100px}#b{flex:1}#c{height:20px}", "<div id=f><div id=a>x</div><div id=b></div><div id=c></div></div>");
    assert_eq!((r(&p, "b"), r(&p, "c")), ([0, 20, 800, 60], [0, 80, 800, 20]));
}
#[test]
fn blank_text_is_no_flex_item() {
    let p = page("#f{display:flex;white-space:pre}#g{display:grid;white-space:pre-wrap}i{width:40px;height:10px}", "<div id=f>\n\n<i id=a></i>\n\n\n<i id=b></i>\n</div><div id=g>\n<i id=c></i>\n\n</div>");
    assert_eq!((r(&p, "f"), r(&p, "a"), r(&p, "b")), ([0, 0, 800, 10], [0, 0, 40, 10], [40, 0, 40, 10]));
    assert_eq!((r(&p, "g"), r(&p, "c")), ([0, 10, 800, 10], [0, 10, 40, 10]));
}
#[test]
fn webkit_box_keeps_inline_children() {
    let p = page("div{display:-webkit-box;width:200px}.c{-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}b{width:30px;height:5px}", "<div id=f><span id=a>468</span><span id=b> co</span></div><div class=c id=g>one <span id=c>two</span> three</div><div id=h><b id=d style='display:block'></b><b id=e style='display:block'></b></div>");
    assert_eq!((r(&p, "f"), r(&p, "a")[..3].to_vec(), r(&p, "b")[1]), ([0, 0, 200, 20], vec![0, 4, 18], 4));
    assert_eq!((r(&p, "g"), r(&p, "c")[0]), ([0, 20, 200, 20], 24));
    assert_eq!((r(&p, "d"), r(&p, "e")), ([0, 40, 30, 5], [30, 40, 30, 5]));
}
#[test]
fn flex_item_min_content_and_overflow() {
    // Text keeps its longest word unless the item clips.
    let p = page("#f{display:flex;width:50px}#b{min-width:0;overflow:hidden}", "<div id=f><div id=a>abcdefghijkl</div><div id=b>abcdefghijkl</div></div>");
    let (a, b) = (r(&p, "a"), r(&p, "b"));
    assert!(a[2] >= 70, "{a:?}");
    assert_eq!(b[2], 0);
}
#[test]
fn wrapping_columns_stretch_their_items() {
    let p = page(".f{display:flex;flex-flow:column wrap}.f>*{height:20px}b{display:block;width:100px;height:10px}#d{height:50px}#e{align-content:flex-start}", "<div class=f><div id=a><b></b></div></div><div class=f id=d><div id=x><b></b></div><div><b></b></div><div id=y><b></b></div></div><div class=f id=e><div id=z><b></b></div></div>");
    assert_eq!((r(&p, "a"), r(&p, "x"), r(&p, "y"), r(&p, "z")), ([0, 0, 800, 20], [0, 20, 400, 20], [400, 20, 400, 20], [0, 70, 100, 20]));
}
#[test]
fn unbreakable_text_keeps_its_spaces() {
    let p = page("#f{display:flex;width:20px}#a{white-space:nowrap}#b{white-space:pre}span{display:inline-block}", "<div id=f><div id=a>aa bb cc</div><div id=b>aa bb cc</div></div><span id=c>aa&nbsp;bb&nbsp;cc</span>");
    let w = |i| r(&p, i)[2];
    assert_eq!((w("a"), w("b")), (w("c"), w("c")));
}
#[test]
fn words_that_break_anywhere_are_narrow() {
    let p = page("div{display:flex;width:60px}#a{overflow-wrap:anywhere}#c{overflow-wrap:break-word}i{flex:none;width:20px}", "<div><span id=a>abcdefghijkl</span><i id=b></i></div><div><span id=c>abcdefghijkl</span><i id=d></i></div>");
    if !crate::gfx::font::system_fonts().is_empty() {
        assert_eq!((r(&p, "a")[2..].to_vec(), r(&p, "b")[0]), (vec![40, 40], 40));
        assert_eq!((r(&p, "c")[2..].to_vec(), r(&p, "d")[0]), (vec![72, 20], 72));
    }
}
#[test]
fn balanced_lines() {
    let p = page("div{width:100px}#a,#b{text-wrap:balance}", "<div id=a>aaaa bbbb cccc <i id=x>dd</i></div><div id=c>aaaa bbbb cccc <i id=y>dd</i></div><div id=b>aaaa bbbb</div>");
    if crate::gfx::font::system_fonts().is_empty() {
        return;
    }
    assert_eq!((r(&p, "a")[3], r(&p, "c")[3], r(&p, "b")[3]), (40, 40, 20));
    // Greedy leaves "dd" alone on the second line; balanced takes "cccc" along.
    assert_eq!((r(&p, "y")[0], r(&p, "x")[0]), (0, 30));
}
#[test]
fn grid_tracks_and_areas() {
    let p = page("#g{display:grid;grid-template-columns:100px 1fr 2fr;gap:10px;width:430px}#d{grid-column:2/-1}#g>*{height:10px}", "<div id=g><i id=a></i><i id=b></i><i id=c></i><i id=d></i></div>");
    assert_eq!((r(&p, "b"), r(&p, "c"), r(&p, "d")), ([110, 0, 103, 10], [223, 0, 207, 10], [110, 20, 320, 10]));
    let p = page("#g{display:grid;grid-template-columns:repeat(auto-fill,minmax(100px,1fr));width:350px}#g>*{height:10px}", "<div id=g><i id=a></i><i id=b></i><i></i><i id=d></i></div>");
    assert_eq!((r(&p, "b"), r(&p, "d")), ([117, 0, 117, 10], [0, 10, 117, 10]));
    let p = page("#g{display:grid;grid-template:'h h' 20px 's m' 1fr/50px 1fr;height:100px;width:200px}#h{grid-area:h}#s{grid-area:s}#m{grid-area:m}", "<div id=g><i id=m></i><i id=h></i><i id=s></i></div>");
    assert_eq!((r(&p, "h"), r(&p, "s"), r(&p, "m")), ([0, 0, 200, 20], [0, 20, 50, 80], [50, 20, 150, 80]));
}
#[test]
fn wide_items_leave_flexible_columns_alone() {
    // A list that scrolls below a title with a link at the right.
    let p = page("#g{display:grid;grid-template-columns:minmax(0,1fr) auto;width:300px}#b{width:40px}#c{grid-column:1/-1}#c>i{display:block;width:900px}#g>*{height:10px}", "<div id=g><i id=a></i><i id=b></i><div id=c><i></i></div></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c")), ([0, 0, 260, 10], [260, 0, 40, 10], [0, 10, 300, 10]));
}
#[test]
fn grid_items_in_one_line() {
    // The pictures of a slide show: all in the first row, so each gets a column of its own.
    let p = page("#g{display:grid;grid-template-rows:20px;grid-auto-columns:100%;width:200px}#g>*{grid-row:1}", "<div id=g><i id=a></i><i id=b></i><i id=c></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c")), ([0, 0, 200, 20], [200, 0, 200, 20], [400, 0, 200, 20]));
    // Those that say more come first, and the others go around them. One that says nothing sees all these columns.
    let p = page("#g{display:grid;grid-auto-columns:50px;grid-auto-rows:10px}#g>*{grid-row:1}#b{grid-column:2}#c{grid-column:span 2}#g>#d{grid-row:auto;grid-column:span 3}", "<div id=g><i id=a></i><i id=c></i><i id=b></i><i id=d></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c")), ([0, 0, 50, 10], [50, 0, 50, 10], [100, 0, 100, 10]));
    assert_eq!(r(&p, "d"), [0, 10, 150, 10]);
    let p = page("#g{display:grid;grid-auto-flow:column;grid-template-columns:30px 30px;grid-auto-rows:10px}#g>*{grid-column:2}", "<div id=g><i id=a></i><i id=b></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([30, 0, 30, 10], [30, 10, 30, 10]));
}
#[test]
fn narrowest_grids() {
    // Long lines that are cut off beside a picture, and the columns of Tailwind.
    let p = page("#o,#q{display:flex;width:300px}#o>i,#q>i{flex:none;width:50px}#g{display:grid;width:100%;grid-template-columns:minmax(80px,60%) minmax(40px,40%)}#t{grid-column:1/-1;overflow:hidden}b{display:block;width:900px;height:10px}#h{display:grid;flex:1;grid-template-columns:repeat(2,minmax(0,1fr))}#h>*{height:10px}", "<div id=o><i></i><div id=g><div id=t><b></b></div></div></div><div id=q><i></i><div id=h><p id=u><b></b></p><p></p></div></div>");
    assert_eq!((r(&p, "g"), r(&p, "t")[2], r(&p, "h")[2], r(&p, "u")[2]), ([50, 0, 250, 10], 250, 250, 125));
}
#[test]
fn containers_do_not_get_their_width_from_inside() {
    let p = page("#g{display:grid;grid-template-columns:auto 1fr;width:300px}#c,#f{container-type:inline-size}#w,#v{width:500px;height:10px}#g>b{width:20px}#o{display:flex;width:300px}#f{flex:1}#o i{width:40px}", "<div id=g><b></b><div id=a><div id=c><div id=w></div></div></div></div><div id=o><div id=f><div id=v></div></div><i></i></div>");
    assert_eq!((r(&p, "a")[2], r(&p, "c"), r(&p, "f")), (280, [20, 0, 280, 10], [0, 10, 260, 10]));
}
#[test]
fn absolute_and_percentages() {
    let p = page("#r{position:relative;width:200px;height:100px;margin:10px;padding:5px;box-sizing:border-box}#a{position:absolute;inset:0}#b{position:absolute;right:10px;bottom:10px;width:50%;height:20px}#c{position:absolute;left:0;right:0;margin:auto;width:50px;height:5px}#d{height:50%}", "<div id=r><i id=a></i><i id=b></i><div id=d></div><i id=c></i></div>");
    assert_eq!(r(&p, "a"), [10, 10, 200, 100]);
    assert_eq!(r(&p, "b"), [100, 80, 100, 20]);
    assert_eq!(r(&p, "c"), [85, 60, 50, 5]);
    assert_eq!(r(&p, "d")[3], 45);
}
#[test]
fn inline_wrapping_and_boxes() {
    // DejaVu Sans Mono advances 6.02px at 10px.
    let p = page("#d{width:70px}#s{padding:0 3px;border:1px solid}img{width:20px;height:40px}", "<div id=d>aaaa bbbb cccc <span id=s>dd</span></div><p id=q>x<img id=i>y</p>");
    if crate::gfx::font::system_fonts().is_empty() {
        return;
    }
    assert_eq!(r(&p, "d")[3], 40);
    let s = r(&p, "s");
    assert_eq!((s[0], s[2]), (30, 20));
    // The image sits on the baseline and grows the line.
    let (i, q) = (r(&p, "i"), r(&p, "q"));
    assert_eq!(i[1], q[1]);
    assert!(q[3] > 40 && q[3] < 52, "{q:?}");
}
#[test]
fn ellipsis_and_clamp() {
    let p = page("#a{width:50px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis}#b{width:60px;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}", "<div id=a>abcdefghijklmnop</div><div id=b>one two three four five six seven eight</div>");
    let b = &p.1.b[p.1.box_of(p.0.by_id("a")) as usize];
    let l = &b.inl.as_ref().unwrap().lines[0];
    assert!(l.w <= 50.1, "{}", l.w);
    assert_eq!(r(&p, "b")[3], 40);
}
#[test]
fn fixed_tables() {
    let p = page("table{border-spacing:0;width:100%;table-layout:fixed}td{padding:0;height:20px;white-space:nowrap}#a{width:60px}.w{width:200px}", "<div class=w><table id=t><tr><td id=a>a<td id=b>b<td id=c>c<tr><td>x<td>a very long text that does not fit in here<td>y</table></div>");
    assert_eq!(r(&p, "t"), [0, 0, 200, 40]);
    assert_eq!(r(&p, "a"), [0, 0, 60, 20]);
    assert_eq!(r(&p, "b"), [60, 0, 70, 20]);
    assert_eq!(r(&p, "c"), [130, 0, 70, 20]);
}
#[test]
fn picture_ratios() {
    // The picture is 40×20.
    let (d, l) = page("img{display:block;width:80px}", "<img><img style='aspect-ratio:1'><img style='aspect-ratio:auto 1'><img width=10 height=10 style='height:auto'><img style='width:auto;aspect-ratio:1'><img style='height:8px;aspect-ratio:1'>");
    let sizes: Vec<_> = (1..d.nodes.len() as NodeId).filter(|&n| d.tag(n) == "img").map(|n| { let b = &l.b[l.box_of(n) as usize]; (b.w, b.h) }).collect();
    assert_eq!(sizes, [(80., 40.), (80., 80.), (80., 40.), (80., 40.), (40., 40.), (80., 8.)]);
}

#[test]
fn fields_clip() {
    // Hidden overflow of a field neither moves its baseline nor lets it shrink in a flex line.
    let p = page(".f{display:flex;width:300px}input{border:0;padding:0;font:10px 'DejaVu Sans Mono','Courier New'}#b{width:80px}", "<div class=f><input id=a value='some very long text that is much wider than the field'><i id=x style='width:290px;flex:none'></i></div><div>t<input id=b value=abc><span id=s style='display:inline-block;line-height:normal'>abc</span></div>");
    assert!(p.1.b[p.1.box_of(p.0.by_id("b")) as usize].style.clips());
    assert!(r(&p, "a")[2] > 60);
    assert_eq!((r(&p, "b")[1], r(&p, "b")[3]), (r(&p, "s")[1], r(&p, "s")[3]));
}
#[test]
fn tables() {
    let p = page("table{border-spacing:0;width:300px}td{padding:0;height:20px}#a{width:100px}", "<table id=t><tr><td id=a>a<td id=b>b<tr><td id=c colspan=2>c</table>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c"), r(&p, "t")), ([0, 0, 100, 20], [100, 0, 200, 20], [0, 20, 300, 20], [0, 0, 300, 40]));
}
#[test]
fn lines_of_cells() {
    // Cells of a row stand on one line, which can make the row higher. One without text stands on the end of its contents.
    let css = "table{border-spacing:0}td{padding:0;vertical-align:baseline}u{display:block;height:30px}";
    let p = page(&format!("{css}#a{{padding-top:10px}}"), "<table id=t><tr><td id=a>a<td><b id=b>b</b><td style='vertical-align:top'><b id=c>c</b><td id=e><tr><td><b id=d>d</b><td><u id=u></u></table>");
    let base = r(&p, "u")[1] + 30 - r(&p, "d")[1];
    assert_eq!((r(&p, "a")[1], r(&p, "b")[1], r(&p, "c")[1], r(&p, "u")[1]), (0, 14, 4, 30));
    assert!((5..15).contains(&base), "{base}");
    // A table in a line stands on its first row. An `inline-block` around one does not: its rows are no lines.
    let p = page(&format!("{css}table{{display:inline-table}}"), "<div><b id=x>x</b><table><tr><td><b id=a>a</b><tr><td>b</table></div>");
    assert_eq!(r(&p, "x")[1], r(&p, "a")[1]);
    let p = page(&format!("{css}#i{{display:inline-block}}"), "<div><b id=x>x</b><div id=i><table><tr><td>a<tr><td>b</table></div></div>");
    assert_eq!(r(&p, "x")[1] + base, r(&p, "i")[1] + 40);
}
#[test]
fn a_great_many_of_something() {
    // Numbers from a page that no one means.
    for css in ["column-width:1e-30px;column-gap:0", "column-count:4294967295", "columns:2;orphans:18446744073709500000;widows:51618", "columns:2;orphans:3;widows:18446744073709551615"] {
        let p = page("#a{width:100px}", &format!("<div id=a style='{css}'>a<br>b<br>c</div>"));
        assert_eq!(r(&p, "a")[2], 100, "{css}");
    }
    // Floats next to all of them, further down each time.
    let deep: String = (0..40).map(|i| format!("<div style='display:flow-root'><div style='float:left;width:1px;height:5px'></div><div style='float:left;clear:left;width:{}px;height:1000px'></div>", 1. + (1u64 << (i % 20)) as f32 / 1e5)).collect();
    let p = page("#a{height:9px}", &format!("{deep}<div id=a></div>"));
    assert_eq!(r(&p, "a")[3], 9);
}

#[test]
fn flex_corners() {
    // Reversed rows start at the right, also when they are too long.
    let p = page("div{display:flex;flex-direction:row-reverse;width:100px}i{width:40px;height:10px;flex:none}", "<div><i id=a></i></div><div style='justify-content:space-between'><i id=b></i><i></i><i id=c></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c")), ([60, 0, 40, 10], [60, 10, 40, 10], [-20, 10, 40, 10]));
    // Without a height for the column, items are as high as their contents.
    let p = page("#f{display:flex;flex-direction:column}#a{flex:1 1 0%}#b{flex:1 1 0}#c{flex:0 0 5px}", "<div id=f><div id=a>a</div><div id=b>b</div><div id=c>c</div></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c"), r(&p, "f")), ([0, 0, 800, 20], [0, 20, 800, 20], [0, 40, 800, 20], [0, 0, 800, 60]));
    // Only the part inside the padding shrinks.
    let p = page("#f{display:flex;width:200px}#f>*{box-sizing:border-box;width:200px;height:9px}#a{padding:0 40px}", "<div id=f><i id=a></i><i id=b></i></div>");
    assert_eq!((r(&p, "a")[2], r(&p, "b")[2]), (125, 75));
    // A card that is as high as its contents: `height: 100%` means nothing in there.
    let p = page("#f{display:flex;flex-direction:column;width:100px}img{display:block;width:100%;height:100%}", "<div id=f><div id=b><img id=a>x</div><div id=c>y</div></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c")), ([0, 0, 100, 50], [0, 0, 100, 70], [0, 70, 100, 20]));
    // Lines that share the height leave nothing for `wrap-reverse` to move them by.
    let p = page("#f{display:flex;flex-wrap:wrap-reverse;width:50px;height:100px}i{width:50px;height:10px}", "<div id=f><i id=a></i><i id=b></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([0, 90, 50, 10], [0, 40, 50, 10]));
    let p = page("#f{display:flex;flex-direction:column;width:20px}#a{aspect-ratio:1}#c{width:fit-content}", "<div id=f><div id=a>a b c</div></div><div id=g style='float:left;width:min-content'><div id=c>aaa bbb</div></div>");
    if !crate::gfx::font::system_fonts().is_empty() {
        assert_eq!((r(&p, "a"), r(&p, "g")[2]), ([0, 0, 20, 40], 18));
    }
    // The picture is 40×20: it fills a column, and keeps its ratio in a row with a height.
    let p = page("div{display:flex}#f{flex-direction:column;width:100px}#g{height:60px}", "<div id=f><img id=a></div><div id=g><img id=b></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([0, 0, 100, 50], [0, 50, 120, 60]));
}
#[test]
fn children_of_contents_are_items() {
    let p = page("#f{display:flex;gap:5px}i{padding:3px}#c{display:contents}", "<div id=f><div id=c><i id=a>a</i><i id=b>b</i></div></div>");
    let (a, b) = (r(&p, "a"), r(&p, "b"));
    assert_eq!((a[3], b[3], b[0]), (26, 26, a[0] + a[2] + 5));
}
#[test]
fn pictures_as_high_as_the_header() {
    // The picture is 40×20.
    let p = page("#h,#f{height:60px}#h a{float:left;height:100%}#f{display:flex}img{height:100%;vertical-align:top}#g{height:100px}#c{height:50%}", "<div id=h><a id=a><img></a><a id=b>x</a></div><div id=f><a id=d><b><img></b></a><i id=e>x</i></div><div id=g><img id=c><div>x</div></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")[0]), ([0, 0, 120, 60], 120));
    assert_eq!((r(&p, "d"), r(&p, "e")[0]), ([0, 60, 120, 60], 120));
    assert_eq!(r(&p, "c"), [0, 120, 100, 50]);
}
#[test]
fn grid_minimums_and_baselines() {
    let p = page("#g{display:grid;grid-template-columns:1fr 1fr;width:100px}#a{min-width:0}#b{grid-column:1/-1}", "<div id=g><div id=a>abcdefghijklmnopqrstuvwxyz</div><i id=c></i><div id=b>abcdefghijklmnopqrstuvwxyz</div></div>");
    assert_eq!((r(&p, "a")[2], r(&p, "c")[0], r(&p, "b")[2]), (50, 50, 100));
    let p = page("#g{display:grid;height:50px}#a{overflow:auto}#b{height:90px}", "<div id=g><div id=a><div id=b></div></div></div>");
    assert_eq!(r(&p, "a")[3], 50);
    let p = page("#g{display:grid;grid:auto-flow/50px 50px;align-items:baseline}#a{padding-top:30px}", "<div id=g><div id=a>a</div><div id=b>b</div><div id=c>c</div></div>");
    assert_eq!((r(&p, "b"), r(&p, "c")), ([50, 30, 50, 20], [0, 50, 50, 20]));
}
/// A grid with two columns and two rows that are 50px and 100px, or 30px and 60px. All else starts from it.
const TWO: &str = "#g{display:grid;position:relative;grid-template:30px 60px/50px 100px;width:150px}";
/// What is out of the flow finds its place in the part of the grid that it asks for.
#[test]
fn boxes_outside_the_flow_in_grids() {
    let css = |s: &str| format!("{TWO}#g{{padding:5px;gap:10px;width:160px}}#g i{{position:absolute}}{s}");
    // All of its area, also for what is deeper inside. Lines that are not there are the edges, and so is `auto`.
    let p = page(&css("#g i{inset:0}#a{grid-area:2/2/3/3}#b{grid-column:2}#c{grid-column:auto/2}#d{grid-area:1/7/9/9}"), "<div id=g><i id=a></i><i id=b></i><p><i id=c></i></p><i id=d></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([65, 45, 100, 60], [65, 0, 105, 110]));
    assert_eq!((r(&p, "c"), r(&p, "d")), ([0, 0, 55, 110], [0, 5, 170, 105]));
    // Sizes and offsets are parts of the area.
    let p = page(&css("#a{grid-area:2/2/3/3;width:50%;height:50%;left:10%;bottom:10%}"), "<div id=g><i id=a></i></div>");
    assert_eq!(r(&p, "a"), [75, 69, 50, 30]);
    // Without offsets it is aligned there as an item is, and takes no more room than it needs.
    let p = page(&css("#g i{width:20px;height:10px}#a{grid-area:2/2/3/3;place-self:end center}#b{grid-column:2;justify-self:end}#g #c{width:auto;height:auto;grid-area:1/2/2/3;justify-self:end}"), "<div id=g><i id=a></i><i id=b></i><i id=c>ab</i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c")), ([105, 95, 20, 10], [150, 0, 20, 10], [153, 5, 12, 20]));
    // A grid that does not hold it has one place for all: what is inside of its padding.
    let p = page(&css("#g{position:static}#a{grid-area:2/2}#b{place-self:end}#g i{width:20px;height:10px}"), "<div id=g><i id=a></i><i id=b></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([5, 5, 20, 10], [145, 95, 20, 10]));
    // Columns count from the right there.
    let p = page(&css("#g{direction:rtl}#a{grid-area:1/1/2/2;inset:0}#b{grid-area:1/2/2/3;width:20px;height:10px}"), "<div id=g><i id=a></i><i id=b></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([115, 5, 50, 30], [85, 5, 20, 10]));
}
/// Between two offsets, alignment decides where a box is and that it is no larger than needed.
#[test]
fn alignment_between_offsets() {
    let p = page("#g{position:relative;width:200px;height:100px}i{position:absolute;inset:10px 20px}#a{place-self:center}#b{justify-self:end;height:20px}#c{align-self:end;height:200px}", "<div id=g><i id=a>ab</i><i id=b>ab</i><i id=c></i><i id=d></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([94, 40, 12, 20], [168, 10, 12, 20]));
    // What is too large is moved so that as little as possible of it is outside, and the start is not.
    assert_eq!((r(&p, "c"), r(&p, "d")), ([20, 0, 160, 200], [20, 10, 160, 80]));
    let y = |s: &str| r(&page(&format!("#g{{position:relative;width:100px;height:100px}}#a{{position:absolute;{s}}}"), "<div id=g><i id=a></i></div>"), "a")[1];
    assert_eq!([y("top:20px;bottom:10px;height:95px;align-self:center"), y("top:-20px;bottom:-10px;height:160px;align-self:center"), y("top:20px;bottom:10px;height:95px")], [5, -20, 20]);
    // One can scroll to the end, which may be outside then.
    assert_eq!([y("top:20px;bottom:10px;height:95px;align-self:start} #g{overflow:auto"), y("top:20px;bottom:10px;height:95px;align-self:end} #g{overflow:auto")], [20, 0]);
    // It is the box that counts for this and not the area in the grid.
    assert_eq!(y("top:20px;bottom:10px;height:95px;align-self:start;grid-area:2/1/3/2} #g{display:grid;grid:20px 50px/100px"), 5);
}
/// Offsets in percent of items that are moved are parts of their area.
#[test]
fn moved_grid_items() {
    let p = page(&format!("{TWO}i{{position:relative;left:10%;top:50%}}"), "<div id=g><i id=a></i><i id=b></i><i></i><i id=c></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c")), ([5, 15, 50, 30], [60, 15, 100, 30], [60, 60, 100, 60]));
}
/// Parts of a height that comes from the rows are told once that height is known.
#[test]
fn rows_in_percent_of_the_content() {
    let p = page("#g{display:grid;grid-template-rows:50% 25%;row-gap:10%}i{height:40px}", "<div id=g><i id=a></i><i id=b></i></div><div id=z>x</div>");
    assert_eq!((r(&p, "g")[3], r(&p, "b")[1], r(&p, "z")[1]), (80, 48, 80));
}
/// How often tracks repeat depends on the limits of a size that is not known, and empty rows collapse as well.
#[test]
fn repeated_rows() {
    let auto = |s: &str| r(&page(&format!("#g{{display:grid;grid:repeat(auto-fill,30px)/50px;{s}}}#a{{grid-row:-2}}"), "<div id=g><i id=a></i></div>"), "a")[1];
    assert_eq!([auto("max-height:100px"), auto("min-height:100px"), auto("height:100px"), auto("max-height:20px;min-height:70px"), auto("")], [60, 90, 60, 30, 0]);
    let p = page("#g{display:grid;grid:repeat(auto-fit,30px)/50px;gap:10px;height:200px;align-content:end}#b{grid-row:4}", "<div id=g><i id=a></i><i id=b></i></div>");
    assert_eq!((r(&p, "a")[1], r(&p, "b")[1]), (130, 170));
    // It is not only the first 1000 that count.
    let p = page("#g{display:grid;grid-template-rows:repeat(5000,1px)}#a{grid-row:-1001}", "<div id=g><i id=a></i></div>");
    assert_eq!(r(&p, "a")[1], 4000);
}
/// Lines are found by their names, how often these come, and areas.
#[test]
fn named_grid_lines() {
    let at = |s: &str| {
        let p = page(&format!("#g{{display:grid;grid-template:'. b b .' 10px/[a] 10px [a] 20px [a c] 30px [a] 40px;grid-auto-columns:5px}}#a{{grid-column:{s}}}"), "<div id=g><i id=a></i></div>");
        let [x, _, w, _] = r(&p, "a");
        (x, w)
    };
    assert_eq!([at("a 2"), at("a -1"), at("a 2/a 4"), at("a 5")], [(10, 20), (60, 40), (10, 50), (105, 5)]);
    assert_eq!([at("1/span a 2"), at("a 2/span c"), at("span a 2/5"), at("span a/span a")], [(0, 30), (10, 20), (30, 70), (0, 10)]);
    assert_eq!([at("b"), at("b-start/b-end"), at("c"), at("nobody/span 1")], [(10, 50), (10, 50), (30, 30), (105, 5)]);
    // Those of tracks that repeat come again each time. If both lines are in the wrong order, they change places.
    let p = page("#g{display:grid;grid-template-columns:repeat(auto-fill,[x] 20px [y] 30px);width:150px}#a{grid-column:x 2/y 3}#b{grid-column:4/2}", "<div id=g><i id=a></i><i id=b></i></div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([50, 0, 70, 0], [20, 0, 50, 0]));
}
/// Tracks without a size in the style take turns, and before the grid they do so backwards.
#[test]
fn implicit_tracks_take_turns() {
    let p = page("#g{display:grid;grid-template-columns:50px;grid-auto-columns:10px 20px}#a{grid-column:-5}#b{grid-column:3}", "<div id=g><i id=a></i><i id=b></i></div>");
    assert_eq!((r(&p, "a")[0], r(&p, "a")[2], r(&p, "b")[0], r(&p, "b")[2]), (0, 20, 110, 20));
}
/// Flexible rows share the least height of the grid, and grow no further than its largest one.
#[test]
fn flexible_rows_within_limits() {
    let rows = |s: &str| {
        let p = page(&format!("#g{{display:grid;grid-template-rows:1fr 2fr;{s}}}#a{{min-height:20px}}#c{{height:90px}}#b{{min-height:0}}"), "<div id=g><i id=a></i><i id=b><i id=c style='display:block'></i></i></div>");
        (r(&p, "a")[3], r(&p, "b")[3], r(&p, "g")[3])
    };
    assert_eq!([rows(""), rows("min-height:300px"), rows("max-height:80px")], [(45, 90, 135), (100, 200, 300), (27, 53, 80)]);
}
/// An item that covers several flexible tracks makes them larger by their shares.
#[test]
fn wide_items_over_flexible_columns() {
    let p = page("#g{display:inline-grid;grid-template-columns:minmax(auto,1fr) minmax(auto,3fr)}#a{grid-column:1/3;min-width:80px}#g>*{height:10px}", "<div id=g><i id=a></i><i id=b></i><i id=c></i></div>");
    assert_eq!((r(&p, "b")[2], r(&p, "c")[2]), (20, 60));
}
/// Tracks with a largest size do not grow past it for what is in them, and items that scroll need no room.
#[test]
fn smallest_sizes_of_items() {
    let p = page("#g{display:grid;grid-template-columns:minmax(auto,40px) minmax(auto,40px) 1fr;width:0}#g>i{height:10px}u{display:block;width:90px;height:5px}#b{overflow:hidden}", "<div id=g><i id=a><u></u></i><i id=b><u></u></i></div>");
    assert_eq!((r(&p, "a")[2], r(&p, "b")[2]), (40, 0));
    // The height of a row, too, and what aligned items need above them is a part of that.
    let p = page("#g{display:grid;grid-template:minmax(auto,45px)/50px 50px;height:0;align-items:baseline}#a{padding-top:20px}#b{padding-bottom:20px}#c{grid-row:2}", "<div id=g><i id=a>a</i><i id=b>b</i><i id=c></i></div>");
    assert_eq!((r(&p, "b")[1], r(&p, "c")[1]), (20, 45));
}
/// Alignment by the direction of the item itself, by left and right, and not beyond the start if that is asked for.
#[test]
fn items_on_all_sides() {
    let x = |s: &str, dir: &str| r(&page(&format!("{TWO}#g{{direction:{dir}}}#a{{width:20px;height:10px;{s}}}"), "<div id=g><i id=a></i></div>"), "a")[0];
    let ltr = |s| x(s, "ltr");
    assert_eq!([ltr("justify-self:left"), ltr("justify-self:right"), ltr("justify-self:self-end"), ltr("justify-self:self-start;direction:rtl"), ltr("justify-self:self-end;direction:rtl")], [0, 30, 30, 30, 0]);
    assert_eq!([x("justify-self:left", "rtl"), x("justify-self:right", "rtl"), x("justify-self:self-start;direction:ltr", "rtl"), x("justify-self:end", "rtl")], [100, 130, 100, 100]);
    assert_eq!([ltr("width:70px;justify-self:end"), ltr("width:70px;justify-self:safe end"), ltr("width:70px;justify-self:safe center"), ltr("width:70px;justify-self:unsafe center")], [-20, 0, 0, -10]);
    // Automatic margins only take the room that there is.
    assert_eq!([ltr("margin-left:auto"), ltr("width:70px;margin-left:auto")], [30, 0]);
    let y = |s: &str| r(&page(&format!("#g{{display:grid;grid-template-rows:30px;height:20px;{s}}}"), "<div id=g><i id=a></i></div>"), "a")[1];
    assert_eq!([y("align-content:end"), y("align-content:safe end"), y("align-content:right")], [-10, 0, 0]);
}
/// Items can be aligned by their last lines, and the grid itself by its first and by its last row.
#[test]
fn last_baselines() {
    let p = page("#g{display:grid;grid-template-columns:50px 50px 50px;align-items:last baseline}#a{padding-bottom:7px}", "<div id=g><i id=a>a<br>a</i><i id=b>b</i><i id=c>c<br>c<br>c</i></div>");
    assert_eq!((r(&p, "a")[1], r(&p, "b")[1], r(&p, "c")[1], r(&p, "g")[3]), (20, 40, 0, 67));
    // On a line it is the first row that counts, with the item that is aligned by it.
    let p = page("#g{display:inline-grid;grid-template-columns:50px 50px}#b{align-self:baseline;padding-top:9px}#x{display:inline-block}", "<div><b id=x>x</b><div id=g><i id=a>a</i><i id=b>b</i><i>c</i></div></div>");
    assert_eq!((r(&p, "x")[1], r(&p, "g")[1]), (9, 0));
    // Other items of a grid are aligned by what is last in there.
    let p = page("#g{display:grid;grid-template-columns:50px 50px;align-items:last baseline}#a{display:flex;flex-wrap:wrap}#a>*{width:50px}", "<div id=g><div id=a><i>a</i><i>b</i></div><i id=b>b</i></div>");
    assert_eq!(r(&p, "b")[1], 20);
    // What scrolls has no baseline outside of it.
    let p = page("#g{display:grid;grid-template-columns:50px 50px;align-items:baseline}#a{overflow:hidden;height:30px}#a>i{display:block;margin-top:90px}", "<div id=g><div id=a><i>a</i></div><canvas id=b></canvas></div>");
    assert_eq!((r(&p, "a")[1], r(&p, "g")[3]), (120, 150));
}
/// So can those of flex containers. All that share a baseline are together at the end of the line for that.
#[test]
fn last_baselines_of_flex() {
    let at = |s: &str| {
        let p = page(&format!("#g{{display:flex;width:200px;height:100px;{s}}}#a{{width:30px;padding-bottom:7px}}#b{{width:50px;padding-top:4px}}"), "<div id=g><i id=a>a<br>a</i><i id=b>b</i></div>");
        let of = |id| [r(&p, id)[0], r(&p, id)[1]];
        [of("a"), of("b")]
    };
    assert_eq!([at("align-items:baseline"), at("align-items:last baseline")], [[[0, 4], [30, 0]], [[0, 53], [30, 69]]]);
    assert_eq!([at("align-items:baseline;flex-wrap:wrap-reverse"), at("align-items:last baseline;flex-wrap:wrap-reverse")], [[[0, 53], [30, 49]], [[0, 0], [30, 16]]]);
    // In a column it is the left edges that are on one line.
    assert_eq!([at("align-items:last baseline;flex-flow:column"), at("align-items:baseline;flex-flow:column;direction:rtl")], [[[150, 0], [150, 47]]; 2]);
    // The baseline of a container is that of the item that one sees first, whatever the order in the page is.
    let p = page("#f,#g{display:flex}#g{flex-direction:row-reverse}#f{align-items:baseline}#d{padding-top:9px}", "<div id=f><i id=a>a</i><div id=g><i>c</i><i id=d>d</i></div></div>");
    assert_eq!(r(&p, "a")[1], 9);
}
/// Pictures keep their size in an area unless they are told to fill it.
#[test]
fn pictures_in_grids() {
    let size = |s: &str| {
        let [_, _, w, h] = r(&page(&format!("{TWO}#g{{grid-template:60px/100px}}#a{{{s}}}"), "<div id=g><img id=a></div>"), "a");
        (w, h)
    };
    assert_eq!([size(""), size("justify-self:stretch"), size("align-self:stretch"), size("place-self:stretch")], [(40, 20), (100, 50), (120, 60), (100, 60)]);
}
/// One can scroll to all of the areas of items, not only to the items.
#[test]
fn areas_that_scroll() {
    let p = page("#g{display:grid;grid:200px/300px;width:100px;height:50px;overflow:auto;padding:5px}#a{width:9px;height:9px}", "<div id=g><i id=a></i></div>");
    let b = &p.1.b[p.1.box_of(p.0.by_id("g")) as usize];
    assert_eq!((b.sw, b.sh), (310., 210.));
}
/// An item is drawn as a whole, above those before it with all that sticks out of them.
#[test]
fn items_one_after_the_other() {
    for how in ["grid", "flex;flex-direction:column"] {
        let p = page(&format!("#g{{display:{how}}}#g>i{{height:30px}}#f{{float:left;width:50px;height:60px}}"), "<div id=g><i id=a><b id=f></b></i><i id=b></i></div>");
        assert_eq!((p.1.hits(&p.0, 10., 45.)[0], p.1.hits(&p.0, 10., 15.)[0]), (p.0.by_id("b"), p.0.by_id("f")));
    }
}
/// Text is as wide as its letters, without anything added to it.
#[test]
fn whole_widths() {
    let p = page("#g{display:inline-grid}i{letter-spacing:4px}", "<div id=g><i id=a>abcde</i></div>");
    let w = p.1.bounding(&p.0, p.0.by_id("g")).w;
    assert_eq!((w * 64.).fract(), 0., "{w}");
    assert!((50. ..50.2).contains(&w), "{w}");
}
#[test]
fn table_corners() {
    let css = "table{border-spacing:0}td,th{padding:0;height:20px}";
    let p = page(&format!("{css}table{{width:300px}}"), "<table><col style='width:50px'><col><tr><td id=a>a<td id=b>b</table><table><tr><td id=c>c<td style='max-width:0;width:100%' id=d>abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz</table>");
    assert_eq!((r(&p, "a")[2], r(&p, "b")[2], r(&p, "c")[2] + r(&p, "d")[2]), (50, 250, 300));
    // Rows share what a tall cell needs, and only those of the body what the table has too much.
    let p = page(css, "<table><tr><td rowspan=2 style='height:100px'><td id=a>a<tr><td id=b>b</table><table style='height:100px'><thead><tr><th id=c>c<tbody><tr><td id=d>d</table>");
    assert_eq!((r(&p, "a")[3], r(&p, "b")[3], r(&p, "c")[3], r(&p, "d")[3]), (50, 50, 20, 80));
    // Borders of rows need room when they collapse. Captions can be below.
    let p = page(&format!("{css}table{{border-collapse:collapse}}thead{{border-bottom:2px solid}}tr+tr{{border-top:1px solid}}caption{{caption-side:bottom}}"), "<table id=t><caption id=k>k</caption><thead><tr><th>a<tbody><tr><td id=b>b<tr><td id=c>c</table>");
    assert_eq!((r(&p, "b")[1], r(&p, "c")[1], r(&p, "k")[1], r(&p, "t")[3]), (22, 43, 63, 83));
    // Columns in percent widen the table, and what is in percent fills the cell.
    let p = page(css, "<table id=t><tr><td>a<td width='100%'><div id=a style='height:100%'>x</div><td style='height:50px'></table>");
    assert_eq!((r(&p, "t")[2], r(&p, "a")[3]), (800, 50));
}
#[test]
fn replaced_sizes_and_ratio() {
    let p = page("#a{width:100px}#b{max-width:10px}#c{width:100px;aspect-ratio:2}img,#c{display:block}", "<img id=a><img id=b><div id=c></div>");
    assert_eq!((r(&p, "a"), r(&p, "b"), r(&p, "c")), ([0, 0, 100, 50], [0, 50, 10, 5], [0, 55, 100, 50]));
}
#[test]
fn transforms_scroll_and_sticky() {
    let mut p = page("#t{width:100px;height:100px;transform:translateX(50%) scale(.5)}#s{height:50px;overflow:auto}#k{position:sticky;top:0;height:10px}#x{height:500px}", "<div id=t></div><div id=s><div id=k></div><div id=x></div></div>");
    assert_eq!(r(&p, "t"), [75, 25, 50, 50]);
    let s = p.0.by_id("s");
    assert_eq!(p.1.max_scroll(p.1.box_of(s)).1, 460.);
    p.0.el_mut(s).unwrap().scroll.1 = 100.;
    assert_eq!((r(&p, "k")[1], r(&p, "x")[1]), (100, 10));
    // The head of a column stays while its table is there.
    let mut p = page("#s{height:50px;overflow:auto;padding:5px}th{position:sticky;top:0;padding:0}td{height:300px}table{border-spacing:0}", "<div id=s><table><thead><tr><th id=k>k<tbody><tr><td></table></div>");
    let s = p.0.by_id("s");
    p.0.el_mut(s).unwrap().scroll.1 = 100.;
    assert_eq!(r(&p, "k")[1], 5);
}
#[test]
fn inline_block_shrinks_and_block_in_inline() {
    let p = page("#a{display:inline-block;padding:5px}#e{display:block;height:7px}", "<div id=a>abc</div><a id=l><span id=e></span></a><button id=b>OK</button>");
    let a = r(&p, "a");
    assert!(a[2] > 25 && a[2] < 32 && a[3] == 30, "{a:?}");
    assert_eq!(r(&p, "e")[2], 800);
    assert!(r(&p, "b")[2] < 40);
}
#[test]
fn block_align_content() {
    let p = page("div{height:50px;align-content:center}div+div{align-content:end}p{height:10px;margin:0}", "<div><p id=a></p></div><div><p id=b></p></div>");
    assert_eq!((r(&p, "a")[1], r(&p, "b")[1]), (20, 90));
}
/// Every level measures and then places its child; the work must not double each time.
#[test]
fn deep_flex_is_linear() {
    let html = format!("{}<i id=x>x</i>{}", "<div><div class=r>".repeat(40), "</div></div>".repeat(40));
    let t = std::time::Instant::now();
    let p = page("div{display:flex;flex-direction:column}.r{flex-direction:row}", &html);
    assert!(r(&p, "x")[3] > 0 && t.elapsed().as_secs() < 5);
}

/// Pictures whose sizes the test decides.
struct Pics(std::cell::RefCell<HashMap<NodeId, (f32, f32)>>);
impl Res for Pics {
    fn natural(&self, n: NodeId) -> Option<(f32, f32)> {
        self.0.borrow().get(&n).copied()
    }
    fn image(&self, _: &str) -> Option<(f32, f32)> {
        None
    }
    fn broken(&self, n: NodeId) -> bool {
        n % 3 == 0
    }
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
    fn pick<'a>(&mut self, l: &[&'a str]) -> &'a str {
        l[self.below(l.len())]
    }
}

const RULES: &str = "
    body{--w:30px;--a:12px} ul{padding-left:20px} li{display:list-item} td,th{padding:1px;border:1px solid} table{border-spacing:2px} td{display:table-cell} tr{display:table-row}
    table{display:table} tbody{display:table-row-group} caption{display:table-caption} div,p,ul,section{display:block} script,style,template{display:none}
    .flex{display:flex;gap:4px} .col{display:flex;flex-direction:column} .wrap{display:flex;flex-wrap:wrap;align-items:center} .grid{display:grid;grid-template-columns:repeat(3,1fr);gap:3px}
    .auto{display:grid;grid-template-columns:auto minmax(20px,1fr);grid-auto-rows:minmax(10px,auto)} .grow{flex:1} .basis{flex:0 1 40%}
    .left{float:left;width:60px} .right{float:right} .clear{clear:both} .root{display:flow-root} .cols{columns:2} .hide{display:none} .bare{display:contents} .ib{display:inline-block} .in{display:inline} .blk{display:block}
    .rel{position:relative;top:3px;left:5%} .abs{position:absolute;top:10px;right:5px} .stat{position:absolute} .fill{position:absolute;inset:0} .fix{position:fixed;bottom:2px;left:2px} .stick{position:sticky;top:0} .z{z-index:2}
    .all{column-span:all} .three{columns:30px 3;column-gap:5px} .whole{break-inside:avoid} .next{break-before:column} .low{column-fill:auto;height:40px} .scroll{overflow:auto;height:50px} .clip{overflow:hidden} .half{width:50%} .tall{height:60px} .pct{height:50%} .minh{min-height:30px} .maxw{max-width:90px} .ratio{aspect-ratio:2;width:40px} .fit{width:fit-content}
    .m{margin:7px 3px} .neg{margin-top:-6px} .mauto{margin:0 auto;width:40px} .pad{padding:4px 5%} .bord{border:2px solid} .big{font-size:16px} .loose{line-height:2} .pre{white-space:pre-wrap} .nowrap{white-space:nowrap} .break{overflow-wrap:anywhere;width:30px}
    .center{text-align:center} .just{text-align:justify} .mid{vertical-align:middle} .vtop{vertical-align:top} .upper{text-transform:uppercase} .clamp{display:-webkit-box;-webkit-line-clamp:2} .dots{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
    .bef::before{content:'>> '} .aft::after{content:attr(title);position:absolute;left:3px} .dec{list-style:decimal} .ins{list-style-position:inside} .coll{border-collapse:collapse} .fixed{table-layout:fixed;width:100%}
    .moved{transform:translate(5px,5px)} .shade{box-shadow:0 0 8px} .glow{text-shadow:1px 1px 4px red} .red{color:red} .faint{opacity:.5} .blur{filter:blur(2px)} .line{outline:3px solid}
    .hold{position:relative;display:grid;grid:20px auto/30% 1fr} .area{grid-area:2/2} .last{align-items:last baseline;justify-items:end} .part{left:10%;top:20%}
    .cont{container-type:inline-size} @container (min-width:200px){.q{width:50px;height:20px}} .v{width:var(--w)} .mid2{align-content:center;height:50px} .ord{order:-1} .self{align-self:flex-end} .base{align-items:baseline}
    p:first-child{padding-top:2px} li:nth-child(2n){margin-left:4px} .def{--a:5px} .calc{--b:calc(var(--a)*2);min-height:var(--b)} .use{margin-left:var(--b,var(--a))} .gen::before{content:'v';padding-left:var(--a,3px)} .red + *{padding-left:6px} div:empty{height:4px}
    .anc{anchor-name:--x} .ancs{anchor-name:--x,--y;anchor-scope:--y} .by{position:absolute;position-anchor:--x;position-area:bottom} .acen{position:absolute;position-anchor:--x;justify-self:anchor-center;top:anchor(--y top,3px);width:anchor-size(width,20px)}
    .try{position:absolute;position-anchor:--y;left:anchor(right,5px);top:anchor(bottom);position-try-fallbacks:flip-block,--p,top left}
";
const CLASSES: &[&str] = &[
    "flex", "col", "wrap", "grid", "auto", "grow", "basis", "left", "right", "clear", "root", "cols", "hide", "bare", "ib", "in", "blk", "rel", "abs", "stat", "fill", "fix", "stick", "z", "scroll", "clip", "half", "tall", "pct", "minh", "maxw", "ratio", "fit", "m", "neg", "mauto",
    "pad", "bord", "big", "loose", "pre", "nowrap", "break", "center", "just", "mid", "vtop", "upper", "clamp", "dots", "bef", "aft", "dec", "ins", "coll", "fixed", "moved", "shade", "glow", "red", "faint", "blur", "line", "cont", "q", "v", "def", "calc", "use", "gen", "mid2", "ord", "self", "base",
    "hold", "area", "last", "part", "cols", "three", "all", "whole", "next", "low", "anc", "ancs", "by", "acen", "try",
];
const STYLES: &[&str] = &[
    "", "width:80px", "height:33px", "height:auto;width:20%", "margin:5px 10%", "padding:3px", "top:7px;left:9px", "left:20%;bottom:4px", "color:blue", "--w:55px", "--a:22px", "--b:7px;--w:1em", "--a:inherit;--b:initial", "width:inherit", "margin:inherit;border-left:inherit", "text-decoration:inherit", "text-decoration:underline", "font-size:12px", "min-width:50px", "max-height:12px", "transform:rotate(9deg)", "opacity:.3", "flex-grow:2", "border-left:5px solid", "z-index:3",
    "background:red", "letter-spacing:1px", "vertical-align:top", "text-indent:12px", "display:inline-flex", "display:none", "position:relative", "position:absolute;left:0", "overflow:hidden",
    "contain:size", "contain:content", "contain:strict;contain-intrinsic-size:auto 20px 9px", "content-visibility:auto", "content-visibility:hidden", "container-type:size;height:30px", "perspective:90px", "transform-style:preserve-3d", "scale:1", "rotate:x 60deg", "will-change:transform,opacity", "will-change:position", "mask:none",
    "clip:rect(1px,20px,auto,2px)", "position:absolute;clip:rect(1px,20px,auto,2px)", "list-style:'- '", "list-style:lower-greek inside", "display:table;height:9px", "display:table-cell;float:left", "font-variant:small-caps", "font-kerning:none",
    "quotes:'<' '>'", "text-transform:uppercase", "text-transform:capitalize", "height:80%", "grid-column:2/3;position:absolute;right:0", "grid-row:auto/2;position:absolute", "place-self:center", "columns:2", "column-span:all", "break-inside:avoid", "columns:4;max-height:50px",
    "anchor-name:--x", "position:absolute;left:30px;anchor-name:--y", "position:fixed;position-anchor:--x;position-area:right span-top;position-try-fallbacks:flip-inline", "position:absolute;left:anchor(--x left);right:anchor(--y right,0px)", "width:anchor-size(--x width,12px)",
    "position:absolute;position-anchor:--x;position-area:top;position-try:most-height --p,bottom", "flex-direction:column-reverse;overflow:auto;height:30px", "text-box:trim-both cap alphabetic", "text-box-trim:trim-end", "text-box-edge:ex", "position:relative;top:30%", "position:relative;bottom:40%;height:50%",
];
/// Style sheets that come and go.
const SHEETS: &[&str] = &[
    ".red{color:green} .bord{border-width:1px}", "p,.ib{margin:4px}", "@media (min-width:300px){.flex{gap:9px} .q{height:7px}}", "body{--w:70px;--b:3px}", ".v{--w:20px}", "@layer a{.m{margin:1px}} @layer b{.m{margin:12px} .pad{padding:2px}}", "@layer b{.pad{padding:9px}} @layer c{.pad{padding:1px}}",
    ".grid > *{padding:1px} .flex .big{font-size:20px}", ".aft::after{content:'zz'} .bef::before{color:red}", ".bef::before{content:open-quote 'z'} .bef::after{content:close-quote}", "@namespace s 'http://www.w3.org/2000/svg'; s|*{width:9px} :not(s|*){text-indent:3px}", "@property --w{syntax:'*';inherits:false;initial-value:12px}", "@container (max-width:150px){.q{height:44px}}", "html{font-size:20px} .half{height:2rem}", "*{box-sizing:border-box}",
    ".hide{display:block} .in{display:none}", "li:nth-child(3){margin-left:9px} .m + .pad{padding:8px}", "b::part(x),div::part(x){height:12px} :is(.a,section) p{width:44px}",
    "@position-try --p{left:0;top:anchor(top);width:30px}", "@position-try --p{right:0;bottom:0;position-area:none} .abs{anchor-name:--y}",
];
/// For shadow trees.
const SCOPED: &[&str] = &[":host{border:1px solid} b{margin:2px}", "::slotted(*){margin:3px} p{padding:5px}", ":host(.red) p{height:9px} .big{font-size:22px}"];
const TEXTS: &[&str] = &["", " ", "word", "two words", "a longer run of text that has to be broken over lines", "Averylongwordthatdoesnotfitanywhere", "x\ny  z", "\n  "];

/// Appends some markup of up to `depth` levels.
fn scribble(r: &mut Rng, depth: usize, out: &mut String) {
    for _ in 0..1 + r.below(4) {
        match if depth == 0 { r.below(3) } else { r.below(14) } {
            0 | 1 => *out += r.pick(TEXTS),
            2 => *out += r.pick(&["<img alt=pic>", "<br>", "<input value=abc>", "<input type=checkbox>", "<input placeholder=hint>", "<textarea>t</textarea>", "<select><option>one<option>three</select>", "<svg viewBox='0 0 4 2'></svg>", "<button>go</button>"]),
            3 => {
                let (a, b) = (r.below(4), r.below(4));
                *out += "<table><caption>c</caption><tbody>";
                for y in 0..=a {
                    *out += "<tr>";
                    for x in 0..=b {
                        *out += &format!("<td colspan={}>{}</td>", 1 + (x + y == 2) as u32, r.pick(TEXTS));
                    }
                    *out += "</tr>";
                }
                *out += "</tbody></table>";
            }
            4 => {
                *out += &format!("<ul class='{}'>", r.pick(CLASSES));
                for _ in 0..1 + r.below(4) {
                    *out += "<li>";
                    scribble(r, depth - 1, out);
                    *out += "</li>";
                }
                *out += "</ul>";
            }
            k => {
                let tag = ["div", "div", "div", "p", "section", "span", "span", "b", "a"][k - 5];
                *out += &format!("<{tag} class='{} {}' title=T>", r.pick(CLASSES), if r.below(2) == 0 { r.pick(CLASSES) } else { "" });
                scribble(r, depth - 1, out);
                *out += &format!("</{tag}>");
            }
        }
    }
}

fn dump(d: &Dom, l: &Layout, b: BoxId, depth: usize, out: &mut String) {
    let e = &l.b[b as usize];
    *out += &format!("{:1$}{b} {2:?} {3}#{4} .{5} {6} {7:?} m{8:?} seen {9}\n", "", depth * 2, e.kind, d.tag(e.node), e.node, d.attr(e.node, "class").unwrap_or(""), d.attr(e.node, "style").unwrap_or(""), (e.x, e.y, e.w, e.h), e.m, e.seen);
    e.kids.iter().for_each(|&k| dump(d, l, k, depth + 1, out));
}
/// Panics unless both layouts describe the same picture.
fn compare(d: &Dom, a: &Layout, b: &Layout) {
    let near = |x: f32, y: f32| x == y || (x - y).abs() < 0.02 + 1e-5 * x.abs();
    let rect = |x: &Rect, y: &Rect| near(x.x, y.x) && near(x.y, y.y) && near(x.w, y.w) && near(x.h, y.h);
    let opt = |x: Option<f32>, y: Option<f32>| x.is_some() == y.is_some() && near(x.unwrap_or(0.), y.unwrap_or(0.));
    let mut ids: HashMap<BoxId, BoxId> = HashMap::default();
    ids.insert(0, 0);
    let mut list = vec![(0, 0)];
    let mut todo = vec![(a.root, b.root)];
    while let Some((i, j)) = todo.pop() {
        ids.insert(i, j);
        list.push((i, j));
        let (x, y) = (&a.b[i as usize], &b.b[j as usize]);
        let shape = |x: &LBox| (x.node, x.pseudo, x.kind.clone(), x.kids.len());
        if shape(x) != shape(y) {
            let (mut s, mut t) = (String::new(), String::new());
            dump(d, a, i, 0, &mut s);
            dump(d, b, j, 0, &mut t);
            panic!("tree {s}should be {t}");
        }
        todo.extend(x.kids.iter().copied().zip(y.kids.iter().copied()));
    }
    let cut = |l: &Layout, b: BoxId| l.cuts.get(&b).map(|c| (c.parts.len(), c.rules.len(), c.h.round()));
    for &(i, j) in &list {
        if cut(a, i) != cut(b, j) {
            let (mut s, mut p) = (String::new(), i);
            while p != 0 {
                let e = &a.b[p as usize];
                s += &format!("\n  {p} {:?} {}#{} .{} {} at {:?}", e.kind, d.tag(e.node), e.node, d.attr(e.node, "class").unwrap_or(""), d.attr(e.node, "style").unwrap_or(""), (e.x, e.y, e.w, e.h));
                p = e.parent;
            }
            panic!("pieces {:?} should be {:?}: {s}", a.cuts.get(&i), b.cuts.get(&j));
        }
    }
    // Inner boxes first, where differences start.
    for (i, j) in list.into_iter().rev() {
        let (x, y) = (&a.b[i as usize], &b.b[j as usize]);
        let name = || {
            let mut s = String::new();
            if let Ok(up) = std::env::var("DUMP") {
                let (mut p, mut q) = (i, j);
                for _ in 0..up.parse::<u32>().unwrap() { (p, q) = (a.b[p as usize].parent, b.b[q as usize].parent); }
                dump(d, a, p, 0, &mut s);
                s += "should be\n";
                dump(d, b, q, 0, &mut s);
            }
            let mut p = i;
            while p != 0 {
                let e = &a.b[p as usize];
                s += &format!("\n  {p} {:?} {}#{} .{} {} at {:?}", e.kind, d.tag(e.node), e.node, d.attr(e.node, "class").unwrap_or(""), d.attr(e.node, "style").unwrap_or(""), (e.x, e.y, e.w, e.h));
                p = e.parent;
            }
            s
        };
        // A text takes no notice of where its element goes.
        let plain = |s: &Rc<Style>| if let Kind::Text(_) | Kind::Br = x.kind { crate::css::anchor::nowhere(s) } else { s.clone() };
        assert_eq!(plain(&x.style).change(&plain(&y.style)), 0, "style of {}", name());
        assert_eq!(ids[&x.cp], y.cp, "coordinate parent of {}", name());
        assert!(near(x.w, y.w) && near(x.h, y.h), "size {:?} should be {:?}: {}", (x.w, x.h), (y.w, y.h), name());
        // Text without fragments and columns have no position.
        assert!(near(x.x, y.x) && near(x.y, y.y) || matches!(x.kind, Kind::Text(_) | Kind::Br | Kind::Col { .. }), "position {:?} should be {:?}: {}", (x.x, x.y), (y.x, y.y), name());
        assert!((0..4).all(|k| near(x.pad[k], y.pad[k]) && near(x.bw[k], y.bw[k]) && near(x.m[k], y.m[k])), "edges {:?} should be {:?}: {}", (x.pad, x.bw, x.m), (y.pad, y.bw, y.m), name());
        assert!(near(x.sw, y.sw) && near(x.sh, y.sh) && rect(&x.ink, &y.ink), "bounds {:?} should be {:?}: {}", (x.sw, x.sh, x.ink), (y.sw, y.sh, y.ink), name());
        assert!(opt(x.base, y.base) && opt(x.last_base, y.last_base), "baselines of {}", name());
        assert_eq!(x.marker, y.marker, "marker of {}", name());
        assert_eq!(x.inl.is_some(), y.inl.is_some());
        let (Some(p), Some(q)) = (&x.inl, &y.inl) else { continue };
        assert_eq!((&p.text, p.lines.len()), (&q.text, q.lines.len()), "lines of {}", name());
        for (l, m) in p.lines.iter().zip(&q.lines) {
            assert!(near(l.x, m.x) && near(l.y, m.y) && near(l.w, m.w) && near(l.h, m.h) && near(l.base, m.base) && l.frags.len() == m.frags.len(), "line {l:?} should be {m:?} in {}", name());
            for (f, g) in l.frags.iter().zip(&m.frags) {
                assert!(ids[&f.b] == g.b && ids[&f.layer] == g.layer && rect(&Rect::new(f.x, f.y, f.w, f.h), &Rect::new(g.x, g.y, g.w, g.h)), "{f:?} should be {g:?} in {}", name());
            }
        }
    }
    let lost: Vec<_> = a.b.iter().enumerate().filter(|(i, x)| x.seen != 0 && !ids.contains_key(&(*i as BoxId))).map(|(i, x)| (i, x.parent, x.node, d.tag(x.node), d.connected(x.node))).collect();
    assert!(lost.is_empty(), "boxes without a place: {lost:?}");
    let live = |l: &Layout| l.b.iter().filter(|x| x.seen != 0).count();
    assert_eq!((live(a), a.b.len() - a.free.len()), (live(b), b.b.len() - b.free.len()), "boxes in use");
    assert!((0..a.of.len()).all(|n| a.of[n] == 0 || a.b[a.of[n] as usize].node == n as NodeId));
    let order = |l: &Layout, f: &dyn Fn(BoxId) -> BoxId| {
        let mut v: Vec<_> = l.stacks.iter().map(|(b, s)| (f(*b), s.iter().map(|s| (s.0, f(s.1))).collect::<Vec<_>>())).collect();
        v.sort();
        (v, l.fixed.iter().map(|&b| f(b)).collect::<Vec<_>>(), l.has_sticky)
    };
    assert_eq!(order(a, &|b| ids[&b]), order(b, &|b| b), "stacking order");
}

/// The row below a head gets higher with its contents, also after the head has changed its height.
#[test]
fn growth_reaches_boxes_that_kept_a_size() {
    let mut d = crate::html::parse_document("<!doctype html><body><div id=g><div id=h></div><div id=p><div id=c><div id=x></div></div></div></div>".into());
    let mut st = Stylist::new(Env { vw: 400., vh: 300., dpr: 1., dark: false, reduced_motion: false });
    let rules = parse_sheet("body{margin:0}#g{display:grid;grid-template-rows:auto 1fr;height:100px}#h{height:10px}#p,#c{display:flex}#c{flex:1}", &mut st.layers, None);
    st.sheets.push(Sheet { scope: 0, rules: Rc::new(rules), media: vec![], at: 0 });
    st.rebuild(&mut d);
    let (mut fonts, mut l) = (Fonts::default(), Layout::default());
    for (i, (id, h, want)) in [("x", 10, 90.), ("h", 20, 80.), ("x", 200, 200.), ("h", 30, 200.), ("x", 40, 70.)].into_iter().enumerate() {
        let n = d.by_id(id);
        d.set_attr(n, "style", &format!("height:{h}px"));
        st.restyle(&mut d);
        l.flush(&mut d, &mut st, &mut fonts, &NoRes, (400., 300.), i == 0);
        assert_eq!(l.bounding(&d, d.by_id("p")).h, want, "{id} {h}");
    }
}

/// Random changes, laid out step by step, must end up where layout from scratch does.
/// `SEED=n` runs one round and prints what it does, `ROUNDS=n` runs more of them from there.
#[test]
fn patches_match_layout_from_scratch() {
    let var = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let (seed, rounds) = (var("SEED"), var("ROUNDS"));
    let first = seed.unwrap_or(0);
    for n in first..first + rounds.unwrap_or(if seed.is_some() { 1 } else { 25 }) {
        let mut r = Rng(n * 7919 + 1);
        let mut html = String::new();
        (0..3).for_each(|_| scribble(&mut r, 4, &mut html));
        let mut d = crate::html::parse_document(format!("<!doctype html><body>{html}"));
        let mut st = Stylist::new(Env { vw: 400., vh: 300., dpr: 1., dark: false, reduced_motion: false });
        let rules = parse_sheet(&format!("body{{margin:0;font:10px/14px 'DejaVu Sans Mono','Courier New'}}{RULES}"), &mut st.layers, None);
        st.sheets.push(Sheet { scope: 0, rules: Rc::new(rules), media: vec![], at: 0 });
        st.rebuild(&mut d);
        st.restyle(&mut d);
        let (mut fonts, res) = (Fonts::default(), Pics(Default::default()));
        let mut l = Layout::default();
        let mut size = (400., 300.);
        l.flush(&mut d, &mut st, &mut fonts, &res, size, true);
        for step in 0..60 {
            let mut log = vec![];
            for _ in 0..1 + r.below(3) {
                let els: Vec<NodeId> = (1..d.nodes.len() as NodeId).filter(|&n| d.connected(n) && d.el(n).is_some() && !matches!(d.tag(n), "html" | "head" | "script")).collect();
                let e = els[r.below(els.len())];
                let texts: Vec<NodeId> = (1..d.nodes.len() as NodeId).filter(|&n| d.connected(n) && matches!(d.n(n).data, Data::Text(_))).collect();
                let kind = r.below(if n % 2 == 0 { 16 } else { 7 });
                log.push(format!("{kind} on {}#{e}", d.tag(e)));
                match kind {
                    0 | 1 => {
                        let c = format!("{} {}", r.pick(CLASSES), if r.below(3) == 0 { r.pick(CLASSES) } else { "" });
                        log.push(c.clone());
                        d.set_attr(e, "class", &c);
                    }
                    2..=4 => {
                        let s = r.pick(STYLES);
                        log.push(s.into());
                        d.set_attr(e, "style", s);
                    }
                    5 if !texts.is_empty() => d.set_text(texts[r.below(texts.len())], r.pick(TEXTS)),
                    6 => {
                        let c = format!("{} {}", d.attr(e, "class").unwrap_or(""), r.pick(&["moved", "faint", "red", "z", "glow", "shade", "tall", "m"]));
                        d.set_attr(e, "class", &c);
                    }
                    7 => {
                        let mut s = String::new();
                        scribble(&mut r, 2, &mut s);
                        let f = crate::html::Parser::parse_fragment(&mut d, "div", Ns::Html, &s, false);
                        let kids: Vec<_> = d.children(e).chain([0]).collect();
                        d.insert(e, f, kids[r.below(kids.len())]);
                    }
                    8 if d.tag(e) != "body" => d.detach(e),
                    9 if d.tag(e) != "body" => {
                        let to = els[r.below(els.len())];
                        log.push(format!("to {}#{to}", d.tag(to)));
                        // Nothing goes into itself, also not by way of its shadow tree.
                        let mut up = to;
                        while up != 0 && up != e {
                            up = if let Data::Shadow { host } = d.n(up).data { host } else { d.n(up).parent };
                        }
                        if up == 0 {
                            let first = Some(d.n(to).first).filter(|f| *f != e).unwrap_or(d.n(e).next);
                            d.insert(to, e, first);
                        }
                    }
                    10 => {
                        let (k, v) = [("colspan", "2"), ("rowspan", "2"), ("value", "changed"), ("value", ""), ("placeholder", "type here"), ("title", "Title"), ("alt", "other"), ("type", "text"), ("hidden", ""), ("slot", "n")][r.below(10)];
                        d.set_attr(e, k, v);
                    }
                    11 => {
                        let imgs: Vec<_> = els.iter().copied().filter(|&n| d.tag(n) == "img").collect();
                        if !imgs.is_empty() {
                            let i = imgs[r.below(imgs.len())];
                            res.0.borrow_mut().insert(i, (r.below(90) as f32, 5. + r.below(50) as f32));
                            d.lay(i, BUILD);
                        }
                    }
                    12 if r.below(4) == 0 => {
                        size = (200. + r.below(300) as f32, 300.);
                        (st.env.vw, st.env.vh) = size;
                        st.rebuild(&mut d);
                    }
                    13 | 14 => {
                        let i = r.below(st.sheets.len() + 1);
                        match r.below(3) {
                            0 if i > 0 && i < st.sheets.len() => drop(st.sheets.remove(i)),
                            1 if i < st.sheets.len() => {
                                let s = st.sheets.remove(i);
                                st.sheets.push(s);
                            }
                            _ => {
                                let s = r.pick(SHEETS);
                                log.push(s.into());
                                let s = Sheet { scope: 0, rules: Rc::new(parse_sheet(s, &mut st.layers, None)), media: vec![], at: 0 };
                                st.sheets.insert(i, s);
                            }
                        }
                        st.rebuild(&mut d);
                    }
                    15 if matches!(d.tag(e), "div" | "section" | "span") && d.el(e).unwrap().shadow == 0 => {
                        let s = d.alloc(Data::Shadow { host: e });
                        d.el_mut(e).unwrap().shadow = s;
                        d.restyle_below(e);
                        d.lay(e, BUILD);
                        let f = crate::html::Parser::parse_fragment(&mut d, "div", Ns::Html, "<b part=x class=red>x</b><slot></slot><p class=big>y<slot name=n></slot></p>", false);
                        d.insert(s, f, 0);
                        let rules = Rc::new(parse_sheet(r.pick(SCOPED), &mut st.layers, None));
                        st.sheets.push(Sheet { scope: s, rules, media: vec![], at: 0 });
                        st.rebuild(&mut d);
                    }
                    _ => {}
                }
            }
            if seed.is_some() && rounds.is_none() {
                eprintln!("seed {n} step {step}: {log:?}");
            }
            st.restyle(&mut d);
            l.flush(&mut d, &mut st, &mut fonts, &res, size, false);
            if step % 7 == 3 {
                l.rest();
                st.rest();
            }
            assert!((1..d.nodes.len()).all(|n| d.nodes[n].lay & 128 == 0), "seed {n} step {step}: {:?} still listed", (1..d.nodes.len()).filter(|&n| d.nodes[n].lay & 128 != 0).collect::<Vec<_>>());
            // Styles first, then boxes made from them.
            let mut new = Stylist::new(st.env.clone());
            new.layers.names = st.layers.names.clone();
            new.sheets = st.sheets.iter().map(|s| Sheet { scope: s.scope, rules: s.rules.clone(), media: vec![], at: 0 }).collect();
            new.cont_w = st.cont_w.clone();
            new.rebuild(&mut d);
            new.restyle(&mut d);
            // Hands the document back.
            d.has_seen.clear();
            st.rebuild(&mut d);
            for (i, s) in st.styles.iter().enumerate().filter(|s| d.connected(s.0 as NodeId)) {
                let bits = match (s, &new.styles[i]) {
                    (Some(a), Some(b)) => a.change(b),
                    (a, b) => (a.is_some() != b.is_some()) as u8,
                };
                assert!(bits == 0, "seed {n} step {step} after {log:?}: style {bits} of {}#{i} .{} (some: {}) in {:?}", d.tag(i as u32), d.attr(i as u32, "class").unwrap_or(""), s.is_some(), std::iter::successors(Some(d.flat_parent(i as u32)), |&p| Some(d.flat_parent(p)).filter(|p| *p != 0)).map(|p| (p, d.tag(p), d.n(p).parent, st.styles[p as usize].as_ref().map(|s| s.display))).collect::<Vec<_>>());
            }
            for e in (1..d.nodes.len() as NodeId).filter(|&n| d.connected(n) && new.styles[n as usize].is_some()).collect::<Vec<_>>() {
                for v in ["--w", "--a", "--b"] {
                    assert_eq!(st.var_of(&d, e, v), new.var_of(&d, e, v), "seed {n} step {step} after {log:?}: {v} of {}#{e}", d.tag(e));
                }
            }
            let pseudos: Vec<_> = st.pseudos.iter().filter(|p| d.connected(p.0 .0) && new.pseudos.get(p.0) != Some(p.1)).map(|p| p.0).chain(new.pseudos.keys().filter(|k| !st.pseudos.contains_key(k))).collect();
            assert!(pseudos.is_empty(), "seed {n} step {step} after {log:?}: {pseudos:?}");
            std::mem::take(&mut d.moved).into_iter().for_each(|n| d.nodes[n as usize].lay = 0);
            let full = layout(&mut d, &st, &mut Fonts::default(), &res, size.0, size.1);
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compare(&d, &l, &full))).is_ok();
            assert!(ok, "seed {n} step {step} after {log:?}");
        }
    }
}
#[test]
fn clearfix_and_blocks_beside_floats() {
    // An empty box below the floats holds the one around it open.
    let css = ".f{float:left;width:100px;height:50px}#t::after{content:'';display:table;clear:both}";
    let p = page(css, "<div id=a><div class=f></div><div style='clear:both'></div></div><div id=t><div class=f></div></div><div id=n><div class=f></div><br style='clear:both'></div>");
    assert_eq!((r(&p, "a"), r(&p, "t"), r(&p, "n")), ([0, 0, 800, 50], [0, 50, 800, 50], [0, 100, 800, 50]));
    // Margins count from the edge of the container, and long words do not push a box down.
    let p = page(css, "<div class=f></div><div id=a style='overflow:hidden;margin-left:120px'>x</div><div id=b style='overflow:hidden;margin-left:20px;width:auto'>x</div>");
    assert_eq!((r(&p, "a"), r(&p, "b")), ([120, 0, 680, 20], [100, 20, 700, 20]));
    let p = page(css, "<div class=f style='width:790px'></div><div id=a style='overflow:hidden'>unbreakable</div>");
    assert_eq!(r(&p, "a"), [790, 0, 10, 20]);
    // `min-height` keeps the last margin inside.
    let p = page("p{margin:0 0 20px}", "<div style='min-height:50px'><p>x</p></div><div id=b>y</div>");
    assert_eq!(r(&p, "b")[1], 50);
}
#[test]
fn line_ends() {
    let p = page("div{width:60px}", "<div id=a>aaaaaa&shy;bbbbbb</div><div id=b>aaaaaaaa<wbr>bbbbbb</div><div id=c>aaaa-<b>bbbbbb</b></div><div id=d style='word-break:keep-all'>中文字符中文 中文字符中文</div>");
    assert_eq!(["a", "b", "c", "d"].map(|i| r(&p, i)[3]), [40; 4]);
    let i = p.1.b.iter().find_map(|b| b.inl.as_ref()).unwrap();
    // Six letters and the hyphen.
    assert!(matches!(&i.lines[0].frags[0].k, FragKind::Text { g, .. } if g.len() == 7) && matches!(&i.lines[1].frags[0].k, FragKind::Text { g, .. } if g.len() == 6));
    let ends = |p: char, a: char, b: char| inline::may_break(Some(p), a, b, false);
    assert!(ends('x', '。', '中') && ends('1', '-', '2') && ends('x', ')', '(') && !ends('(', '-', '2') && !ends('x', '“', '中') && !ends('x', '—', '—'));
    // Tabs go to the next stop.
    let p = page("pre{margin:0;tab-size:8;font-family:inherit}", "<pre>a\t<i id=a>x</i>\nabcdefgh\t<i id=b>x</i></pre>");
    let em = r(&p, "a")[2] as f32;
    assert!((r(&p, "a")[0] as f32 - 8. * em).abs() < 2. && (r(&p, "b")[0] as f32 - 16. * em).abs() < 4., "{:?} {:?}", r(&p, "a"), r(&p, "b"));
}
#[test]
fn line_clamp_counts_the_lines_of_blocks() {
    let p = page("#c{width:100px;display:-webkit-box;-webkit-line-clamp:3;-webkit-box-orient:vertical;overflow:hidden}p{margin:0 0 5px}", "<div id=c><p>one</p><p id=b>one two three four five six seven eight nine ten</p><p>more</p></div><div id=e>x</div>");
    assert_eq!((r(&p, "c"), r(&p, "b"), r(&p, "e")[1]), ([0, 0, 100, 65], [0, 25, 100, 40], 65));
}
#[test]
fn counters_nest() {
    let p = page("ol{counter-reset:i;list-style:none}li{counter-increment:i}li::before{content:counters(i,'.') counter(i,upper-roman)}", "<ol><li>a<ol><li>b</li><li>c</li></ol></li><li>d</li></ol>");
    let mut t: Vec<&str> = p.1.b.iter().filter_map(|b| b.inl.as_ref()).map(|i| i.text.as_str()).collect();
    t.sort();
    assert_eq!(t, ["1.1Ib", "1.2IIc", "1Ia", "2IId"]);
}

#[test]
fn size_far_down() {
    // The lower edge is in a range where numbers are further apart than where the upper one is.
    for y in ["500.1", "1000.3", "4000.7", "16300.1"] {
        let p = page(&format!("#s{{height:{y}px}}#a{{width:300px;height:150px}}"), "<div id=s></div><div id=a></div>");
        let b = p.1.bounding(&p.0, p.0.by_id("a"));
        assert_eq!((b.w, b.h), (300., 150.), "{y}");
    }
}

#[test]
fn text_in_both_directions() {
    // Each letter is 6 pixels wide.
    let p = page("p{margin:0}i,u{font-style:normal}", "<p dir=rtl><i id=a>ab</i> <i id=b>cd</i><u id=c>!</u></p><p><bdo dir=rtl><i id=d>ab</i><i id=e>cd</i></bdo></p>");
    assert_eq!(["a", "b", "c", "d", "e"].map(|i| r(&p, i)).map(|b| (b[0], b[2])), [(770, 12), (788, 12), (764, 6), (12, 12), (0, 12)]);
    // Boxes stand in the same order as letters would.
    let p = page("b{display:inline-block;height:9px;width:30px}#a{width:40px}#f{direction:rtl;display:flex;flex-direction:column;width:100px}#f b{display:block}", "<div dir=rtl><b id=a></b><b id=b></b></div><div><b id=c></b><bdo dir=rtl><b id=d></b><b id=e></b></bdo></div><div id=f><b id=g></b></div>");
    assert_eq!(["a", "b", "c", "d", "e", "g"].map(|i| r(&p, i)[0]), [760, 730, 0, 60, 30, 70]);
    // Padding is on the side where an element starts.
    let p = page("i{padding-inline-start:10px;padding-inline-end:4px}", "<p dir=rtl>x<i id=a>ab<b id=b>c</b></i></p>");
    assert_eq!((r(&p, "a")[2], r(&p, "b")[0] - r(&p, "a")[0]), (32, 16));
}

#[test]
fn lines_break_between_words() {
    let at = |t: &str| {
        let c: Vec<char> = t.chars().collect();
        (1..c.len()).filter(|&i| inline::may_break(i.checked_sub(2).map(|p| c[p]), c[i - 1], c[i], false)).collect::<Vec<_>>()
    };
    // A number stays with the word before it, and a hyphen with the word that it begins.
    assert_eq!((at("ה-13"), at("ה–13"), at("-אב"), at("-اب")), (vec![], vec![], vec![], vec![]));
    assert_eq!((at("אב-גד"), at("ab-cd"), at("a-1"), at("مه؟اب")), (vec![3], vec![3], vec![2], vec![3]));
}

#[test]
fn beside_an_anchor() {
    let css = "#c{position:relative;width:400px;height:300px}#a{position:absolute;left:100px;top:100px;width:50px;height:40px;anchor-name:--a}#t{position:absolute;position-anchor:--a;width:20px;height:10px;";
    let at = |c: &str| r(&page(&format!("{css}{c}}}@position-try --p{{top:0;left:anchor(right)}}"), "<div id=c><div id=a></div><div id=t></div></div>"), "t");
    // The middle of the free room beside it, if that is not at a corner.
    assert_eq!(["position-area:bottom", "position-area:top left", "position-area:right", "position-area:span-right bottom"].map(at), [[115, 140, 20, 10], [80, 90, 20, 10], [150, 115, 20, 10], [100, 140, 20, 10]]);
    assert_eq!(["left:anchor(right);top:anchor(bottom)", "right:anchor(left);bottom:anchor(25%);width:anchor-size(width)", "justify-self:anchor-center;top:3px"].map(at), [[150, 140, 20, 10], [50, 100, 50, 10], [115, 3, 20, 10]]);
    // One that is not there.
    assert_eq!(["left:anchor(--b right,7px)", "position-anchor:--b;position-area:bottom;left:0;top:0"].map(at), [[7, 0, 20, 10], [0, 0, 20, 10]]);
    // Where there is no room, it goes to another place.
    assert_eq!(["position-area:bottom;height:170px;position-try-fallbacks:top,right span-all", "position-area:left;width:120px;position-try-fallbacks:flip-inline", "top:anchor(bottom);height:200px;position-try-fallbacks:--p"].map(at), [[150, 35, 20, 170], [150, 115, 120, 10], [150, 0, 20, 200]]);
    assert_eq!(at("position-area:left;position-try:most-width top left,right"), [150, 115, 20, 10]);
}
#[test]
fn which_anchor() {
    // The last one that has its place before. One that is kept to itself is not known outside.
    let css = ".a{width:10px;height:10px;anchor-name:--a}#t{position:absolute;left:anchor(--a right);top:anchor(--a top)}#s{anchor-scope:--a}";
    let p = page(css, "<div class=a></div><div class=a></div><div id=s><div class=a></div></div><div id=t></div><div style='position:absolute;top:90px' class=a></div>");
    assert_eq!(r(&p, "t")[..2], [10, 10]);
    // Nor is one inside of the box, also where that is held by part of a line.
    let p = page(".a{width:10px;height:10px;anchor-name:--a}#s{position:relative}#t{position:absolute;left:anchor(--a right,3px);top:0}", "<div class=a></div>x<span id=s>y<div id=t><div class=a></div></div></span>");
    assert_eq!(r(&p, "t")[0], 9);
}
#[test]
fn scrolled_from_the_end() {
    let size = |css: &str| {
        let p = page(&format!("#s{{display:flex;width:50px;height:50px;overflow:auto;{css}}}#s div{{flex:none;width:40px;height:40px}}"), "<div id=s><div id=x></div><div></div><div id=z></div></div>");
        let b = p.1.box_of(p.0.by_id("s"));
        (p.1.max_scroll(b), p.1.runs_back(b), r(&p, "z")[..2] == [0, 0], [r(&p, "x")[0], r(&p, "x")[1]])
    };
    assert_eq!(size("flex-direction:column"), ((0., 70.), (false, false), false, [0, 0]));
    assert_eq!(size("flex-direction:column-reverse"), ((0., 70.), (false, true), false, [0, 10]));
    assert_eq!(size("flex-direction:row-reverse"), ((70., 0.), (true, false), false, [10, 0]));
    assert_eq!(size("flex-direction:row-reverse;direction:rtl"), ((70., 0.), (false, false), false, [0, 0]));
}
#[test]
fn larger_than_what_is_around_it() {
    // Up and down it sticks out on both sides, but not where lines start.
    let p = page("#c{position:relative;width:100px;height:100px;top:200px}#t{position:absolute;inset:0;margin:auto;width:140px;height:160px}", "<div id=c><div id=t></div></div>");
    assert_eq!(r(&p, "t"), [0, 170, 140, 160]);
}
