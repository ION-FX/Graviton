//! Files from other programs: dragged over a page and dropped on it, or pasted.
use super::host::Host;
use super::input::{self, props, Mods};
use super::js::{call, fire, Nul};
use super::worlds::Real;
use super::{files, frames, Out};
use crate::dom::NodeId;
use crate::given::Picked;
use rquickjs::Ctx;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Debug)]
pub enum Step {
    /// With the types of the files as far as they are known, and nothing else before they are dropped.
    Over(Vec<String>),
    Leave,
    Drop(Arc<Vec<Picked>>),
}
#[derive(Clone, Debug)]
pub struct Drag {
    pub x: f32,
    pub y: f32,
    pub mods: Mods,
    pub step: Step,
}

/// What it is above, and whether that takes the files.
#[derive(Clone, Copy, Default)]
pub struct Guest {
    over: NodeId,
    ok: bool,
}

pub fn drag(cx: &Ctx, h: &Host, m: Drag) {
    h.arm();
    let was = h.ui.borrow_mut().guest.take();
    let over = was.map_or(0, |g| g.over);
    h.ui.borrow_mut().at = (m.x, m.y);
    let t = if matches!(m.step, Step::Leave) { 0 } else { input::target_at(h, m.x, m.y) };
    let ev = |n: NodeId, ty: &str, rel: NodeId| {
        if n == 0 || h.doc.borrow().d.el(n).is_none() {
            return false;
        }
        let p = props(cx, h, 0, m.mods, 0);
        let _ = p.set("relatedTarget", rel);
        let _ = p.set("carried", true);
        !fire(cx, h, n as i64, "DragEvent", ty, true, ty != "dragleave", Some(p))
    };
    let none: Option<Vec<String>> = None;
    if over != t && over != 0 && !frames::drag(h, over, &Drag { step: Step::Leave, ..m.clone() }) {
        ev(over, "dragleave", t);
        if t == 0 || frames::is_kid(h, t) {
            call::<_, ()>(cx, h, "guest", (Nul(none.clone()),));
        }
    }
    if t == 0 || frames::drag(h, t, &m) {
        h.ui.borrow_mut().guest = (t != 0 && !matches!(m.step, Step::Drop(_))).then_some(Guest { over: t, ok: false });
        return;
    }
    // Files can be put into a field for them without any script.
    let field = || crate::css::select::is_file(&h.doc.borrow().d, t) && !crate::css::select::is_disabled(&h.doc.borrow().d, t);
    match m.step {
        Step::Over(kinds) => {
            call::<_, ()>(cx, h, "guest", (Nul(Some(kinds)),));
            if t != over {
                ev(t, "dragenter", over);
            }
            let asked = ev(t, "dragover", 0);
            let ok = if asked { call::<_, bool>(cx, h, "takes", ()) == Some(true) } else { field() };
            h.ui.borrow_mut().guest = Some(Guest { over: t, ok });
            h.send(Out::Dragged(ok));
        }
        Step::Drop(l) => {
            if was.is_some_and(|g| g.ok) {
                h.ui.borrow_mut().last_input = Some(Instant::now());
                if let Ok(v) = files::values(cx, h, &l) {
                    call::<_, ()>(cx, h, "guestFiles", (v,));
                }
                if !ev(t, "drop", 0) && field() {
                    h.worlds.while_real(|| Real::some(Some(t as i64), &["input", "change"]), || call::<_, ()>(cx, h, "dropInto", (t,)));
                }
            } else {
                ev(t, "dragleave", 0);
            }
            call::<_, ()>(cx, h, "guest", (Nul(none),));
        }
        Step::Leave => {}
    }
}
