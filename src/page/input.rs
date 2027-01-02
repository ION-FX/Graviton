//! Mouse, wheel, keyboard and clipboard input, focus, and the default actions of elements.
use super::caret;
use super::doc::Doc;
use super::{forms, frames};
use super::host::{Host, Nav};
use super::js::{checkpoint, call, eval, fire};
use super::media;
use super::popup::Popup;
use super::windows::{self, Way};
use super::worlds::Real;
use super::{Cmd, Out};
use crate::css::select::State;
use crate::css::select::{control_value, is_checked, is_disabled, is_mixed, is_text_input, MIXED};
use crate::css::style::*;
use crate::dom::*;
use crate::gfx::Rect;
use crate::layout::{BoxId, Kind as BoxKind};
use rquickjs::{Ctx, Object};
use std::time::{Duration, Instant};

/// Whether pages count as touched from the beginning, for tests.
pub static AT_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MouseKind {
    Move,
    Down,
    Up,
    Leave,
}
#[derive(Clone, Copy, Debug)]
pub struct Mouse {
    pub kind: MouseKind,
    pub x: f32,
    pub y: f32,
    /// Where that is on the screen, for `screenX` and `screenY`. Pages are told that the window begins at 0, 0, so it is
    /// counted from there, and a frame gets the same numbers as the page around it.
    pub on: (f32, f32),
    /// DOM numbering: 0 left, 1 middle, 2 right, 3 back, 4 forward.
    pub button: u8,
    pub mods: Mods,
}
#[derive(Clone, Debug, Default)]
pub struct Key {
    pub down: bool,
    pub key: String,
    pub code: String,
    pub mods: Mods,
    pub repeat: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Drag {
    #[default]
    None,
    Text,
    /// Scrollbar of a box: vertical, pointer offset inside the thumb.
    Bar(BoxId, bool, f32),
    Range(NodeId),
    /// The line in the control bar of a video.
    Film(NodeId),
    /// The options of a list, from the first one that was pressed on.
    List(NodeId, NodeId),
}

#[derive(Default)]
pub struct Ui {
    pub at: (f32, f32),
    /// The same place on the screen, see `Mouse`.
    on: (f32, f32),
    /// Where it has been since the last event that told of it.
    passed: Vec<Mouse>,
    over: NodeId,
    down: NodeId,
    buttons: u32,
    drag: Drag,
    /// Where the caret went with up or down, and the column it keeps to.
    goal: Option<(caret::Place, f32)>,
    last: Option<(Instant, f32, f32, u32)>,
    pub popup: Option<Popup>,
    /// Value of the focused control when it got focus, to decide on `change`.
    /// What a script said about showing where the focus is, for the next time it moves.
    pub ring: Option<bool>,
    start_value: String,
    cursor: Option<Cursor>,
    /// What is under the pointer may have changed since the last look, which was `looked`.
    pub stale: bool,
    pub looked: Option<Instant>,
    carry: Option<Carry>,
    pub guest: Option<super::drag::Guest>,
    status: String,
    undo: Vec<(NodeId, String, (usize, usize))>,
    /// Where something was typed, with what was there before; nothing for editors that show it elsewhere.
    pub typed: Vec<(NodeId, Option<String>)>,
    redo: Vec<(NodeId, String, (usize, usize))>,
    pub last_input: Option<Instant>,
    /// The page came from another one of this site that had input.
    pub touched: bool,
    /// Letters typed to find an option, and when the last one was.
    letters: (String, Option<Instant>),
    /// The list that was used last, the option that a range in it starts from, and what was chosen before.
    list: (NodeId, NodeId, Vec<NodeId>),
    /// A list of which several options can be chosen, and the one the keys have got to.
    lead: [NodeId; 2],
    /// Press inside a window-drag area.
    win: Option<(f32, f32)>,
    /// The login field that logins were asked for, whether it takes a one-time code, and its ticket.
    field: (NodeId, bool, u64),
    /// The ticket of the last list that went away.
    gone: u64,
    /// What had the focus when the button went down.
    had: NodeId,
    /// What the button went down on, in a field and on the page: selections that are dragged out hold on to it.
    grip: (usize, usize),
    hold: (caret::Place, caret::Place),
    /// What was pressed or had the focus last: Tab and the keys that scroll go on from there.
    pub start: NodeId,
    /// How far this event is from the last one.
    by: (f32, f32),
    /// The element that knows that it has captured the pointer.
    held: NodeId,
    /// The page wants no mouse events after the pointer event of this press.
    mute: bool,
    /// The element holding the pointer lock, or 0.
    pub locked: NodeId,
    /// Last raw pointer position reported while locked, for `movementX`/`movementY`.
    last_raw: (f32, f32),
    /// Swallow the Escape key release after Escape ended the pointer lock.
    esc_up: bool,
    /// The address of a link that the user has clicked on, or opened with the Enter key: the tab takes it from here.
    pub clicked: Option<String>,
    /// The Enter key is about to open the link that has the focus, which is as good as a click of the user's.
    keyed: bool,
    /// The number of the question for files that the page waits for an answer to, or 0.
    pub choice: u32,
}

/// Status strings used to ask the window to grab or release the pointer (never a link address).
pub const PLOCK_ON: &str = "\u{1}plock:1";
pub const PLOCK_OFF: &str = "\u{1}plock:0";

/// DOM `buttons` bitmask for a button number in DOM numbering.
pub fn button_bit(button: u8) -> u32 {
    [1, 4, 2, 8, 16].get(button as usize).copied().unwrap_or(0)
}

/// Movement reported for a locked pointer position `raw` after previous position `last`.
pub fn locked_delta(last: (f32, f32), raw: (f32, f32)) -> (f32, f32) {
    (raw.0 - last.0, raw.1 - last.1)
}

/// Physical `KeyboardEvent.code` for a `key` when the window did not supply one (e.g. synthetic keys).
pub fn dom_code_for_key(key: &str) -> String {
    match key {
        " " | "Spacebar" => return "Space".into(),
        "Shift" => return "ShiftLeft".into(),
        "Control" => return "ControlLeft".into(),
        "Alt" => return "AltLeft".into(),
        "Meta" => return "MetaLeft".into(),
        "ShiftLeft" | "ControlLeft" | "AltLeft" | "MetaLeft" => return key.into(),
        _ => {}
    }
    if matches!(key, "Enter" | "Tab" | "Backspace" | "Delete" | "Escape" | "CapsLock" | "ContextMenu" | "Insert" | "Home" | "End" | "PageUp" | "PageDown" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "NumLock" | "ScrollLock" | "Pause" | "PrintScreen") || key.starts_with('F') && key.len() <= 3 && key[1..].chars().all(|c| c.is_ascii_digit()) {
        return key.into();
    }
    let mut cs = key.chars();
    if let (Some(c), None) = (cs.next(), cs.next()) {
        if c.is_ascii_alphabetic() {
            return format!("Key{}", c.to_ascii_uppercase());
        }
        if c.is_ascii_digit() {
            return format!("Digit{c}");
        }
    }
    match key {
        "ShiftRight" => "ShiftRight".into(),
        "ControlRight" => "ControlRight".into(),
        "AltRight" => "AltRight".into(),
        "MetaRight" => "MetaRight".into(),
        _ => String::new(),
    }
}

/// An element that is being dragged, or could be once the pointer moves.
#[derive(Clone, Copy, Default)]
struct Carry {
    src: NodeId,
    from: (f32, f32),
    on: bool,
    over: NodeId,
    /// The page takes it where the pointer is.
    ok: bool,
}

impl Ui {
    /// The pointer was here, but there is something newer to tell already.
    pub fn passed(&mut self, m: Mouse) {
        // More than that comes together only if a page is busy for seconds.
        if self.passed.len() < 10_000 {
            self.passed.push(m);
        }
    }
    /// Everything that depends on the pointer is worked out and reported anew.
    pub fn look_again(&mut self, at: (f32, f32)) {
        self.at = at;
        self.cursor = None;
        self.stale = true;
    }
    /// Something is about to be typed into `n`, a control or an element with `contenteditable`.
    fn note(&mut self, d: &Doc, n: NodeId) {
        if !self.typed.iter().any(|t| t.0 == n) {
            self.typed.retain(|t| d.d.connected(t.0));
            // Code editors take the text out of a text area that nobody can see.
            let tiny = d.d.tag(n) == "textarea" && d.l.b[d.l.box_of(n) as usize].w < 20.;
            self.typed.push((n, (!tiny).then(|| if is_text_input(&d.d, n) { control_value(&d.d, n) } else { d.d.text_content(n) })));
        }
    }
    /// Whether the pointer is in the middle of something.
    pub fn busy(&self) -> bool {
        self.drag != Drag::None || self.carry.is_some() || self.win.is_some() || self.popup.is_some()
    }
    pub fn over(&self) -> NodeId {
        self.over
    }
    pub fn buttons(&self) -> u32 {
        self.buttons
    }
    /// How long until the element under the pointer should be looked up again.
    pub fn look_in(&self) -> Option<Duration> {
        let wait = self.looked.map_or(Duration::ZERO, |t| Duration::from_millis(100).saturating_sub(t.elapsed()));
        (self.stale && self.at.0 >= 0. && self.drag == Drag::None && self.popup.is_none() && self.carry.is_none()).then_some(wait)
    }
}

// ---------------------------------------------------------------- state helpers

pub fn set_value(d: &mut Doc, n: NodeId, v: &str) {
    if control_value(&d.d, n) == v && d.d.el(n).is_some_and(|e| e.value.is_some()) {
        return;
    }
    let single = d.d.tag(n) == "input";
    let v = if single { v.replace(['\n', '\r'], "") } else { v.replace("\r\n", "\n") };
    let end = v.chars().count();
    if let Some(e) = d.d.el_mut(n) {
        e.value = Some(v);
        e.sel = (end, end);
    }
    d.d.touch(n);
    d.d.lay(n, BUILD);
}
pub fn set_checked(d: &mut Doc, n: NodeId, v: bool) {
    if let Some(e) = d.d.el_mut(n) {
        e.checked = Some(v);
    }
    d.d.touch(n);
    d.need_paint = true;
}
pub fn set_mixed(d: &mut Doc, n: NodeId, on: bool) {
    if let Some(e) = d.d.el_mut(n) {
        e.value = on.then(|| MIXED.into());
    }
    d.d.touch(n);
    d.need_paint = true;
}
pub fn select_option(d: &mut Doc, n: NodeId, opt: NodeId) {
    if let Some(e) = d.d.el_mut(n) {
        e.checked = (opt == 0).then_some(false);
    }
    for o in forms::options(&d.d, n) {
        if let Some(e) = d.d.el_mut(o) {
            e.checked = Some(o == opt);
        }
        d.d.touch(o);
    }
    d.d.touch(n);
    d.d.lay(n, BUILD);
}

fn ty(d: &Dom, n: NodeId) -> String {
    d.attr(n, "type").unwrap_or("").trim().to_ascii_lowercase()
}
fn editable(d: &Dom, n: NodeId) -> bool {
    is_text_input(d, n) && !is_disabled(d, n) && d.attr(n, "readonly").is_none()
}

pub fn focusable(d: &Doc, n: NodeId) -> bool {
    let Some(e) = d.d.el(n) else { return false };
    if is_disabled(&d.d, n) || d.l.box_of(n) == 0 && !d.need_layout && d.d.moved.is_empty() {
        return false;
    }
    if !d.need_layout && d.l.box_of(n) != 0 && !d.l.b[d.l.box_of(n) as usize].style.visible {
        return false;
    }
    let can = match e.tag.as_str() {
        "a" | "area" => d.d.attr(n, "href").is_some() || d.d.attr(n, "tabindex").is_some(),
        "input" => ty(&d.d, n) != "hidden",
        "button" | "select" | "textarea" | "summary" => true,
        "iframe" | "object" | "embed" => d.imgs.frames.contains_key(&n),
        "dialog" if dialog(&d.d) == n => true,
        _ => d.d.attr(n, "tabindex").is_some() || d.d.attr(n, "contenteditable").is_some() && caret::host_of(&d.d, n) == n,
    };
    can && inert(&d.d, n) == 0
}
/// The dialog in front of everything else, or 0.
fn dialog(d: &Dom) -> NodeId {
    d.modal.iter().rev().copied().find(|&m| d.el(m).is_some() && d.connected(m) && d.attr(m, "open").is_some()).unwrap_or(0)
}
/// The outermost element around `n` that the page has taken out of use, or 0.
fn inert(d: &Dom, n: NodeId) -> NodeId {
    ancestors(d, n).into_iter().rfind(|&n| d.attr(n, "inert").is_some()).unwrap_or(0)
}

/// Whether `n` is a control that is switched off or in one, like the text of a button. The mouse does
/// nothing there.
fn off_at(d: &Dom, n: NodeId) -> bool {
    ancestors(d, n).into_iter().any(|n| !d.is_html(n, "fieldset") && is_disabled(d, n))
}

fn ancestors(d: &Dom, mut n: NodeId) -> Vec<NodeId> {
    let mut v = vec![];
    while n != 0 {
        if d.el(n).is_some() {
            v.push(n);
        }
        n = d.flat_parent(n);
    }
    v
}
/// Replaces the `:hover` or `:active` chain and restyles what changed.
fn set_chain(d: &mut Dom, hover: bool, new: Vec<NodeId>) {
    let old = std::mem::take(if hover { &mut d.hover } else { &mut d.active });
    for &n in old.iter().filter(|n| !new.contains(n)).chain(new.iter().filter(|n| !old.contains(n))) {
        if d.el(n).is_some() {
            d.touch_states(n, &[if hover { State::Hover } else { State::Active }]);
        }
    }
    *(if hover { &mut d.hover } else { &mut d.active }) = new;
}

/// Somebody has used this control: it may look wrong now.
fn tried(h: &Host, n: NodeId) {
    let mut d = h.doc.borrow_mut();
    if !d.d.tried.contains(&n) {
        d.d.tried.push(n);
        d.d.touch(n);
    }
}

// ---------------------------------------------------------------- focus

/// Focuses the first element that asked for it with `autofocus`, unless somebody was faster.
pub fn auto_focus(cx: &Ctx, h: &Host) {
    let n = h.s.borrow().auto;
    // Before the style sheets are there nobody can tell what is shown, and where.
    if n == 0 || n == NodeId::MAX || h.doc.borrow().sheets_pending() {
        return;
    }
    let (free, can) = {
        let mut d = h.doc.borrow_mut();
        d.flush();
        (d.d.focus == 0 && h.within.is_none() && !h.s.borrow().fragment, d.d.el(n).is_some() && d.d.connected(n) && focusable(&d, n))
    };
    // That happens once for a page.
    h.s.borrow_mut().auto = if can || !free { NodeId::MAX } else { 0 };
    if can && free {
        focus(cx, h, n, true, false);
    }
}

/// What is not shown any more does not keep the focus.
pub fn fix_focus(cx: &Ctx, h: &Host) {
    let gone = {
        let mut d = h.doc.borrow_mut();
        let d = &mut *d;
        let n = d.d.focus;
        n != 0 && {
            d.flush();
            d.l.box_of(n) == 0 && d.st.style_of(&d.d, n).display != Display::Contents && !ancestors(&d.d, n).into_iter().any(|n| d.d.tag(n) == "canvas")
        }
    };
    if gone {
        focus(cx, h, 0, false, false);
    }
}

pub fn focus(cx: &Ctx, h: &Host, n: NodeId, scroll: bool, key: bool) {
    let old = {
        let mut d = h.doc.borrow_mut();
        d.flush();
        let n = if n != 0 && focusable(&d, n) { n } else { 0 };
        if n == 0 && d.d.focus == 0 || n == d.d.focus {
            return;
        }
        d.d.focus
    };
    let target = if n != 0 && focusable(&h.doc.borrow(), n) { n } else { 0 };
    if old != 0 && is_text_input(&h.doc.borrow().d, old) {
        let changed = control_value(&h.doc.borrow().d, old) != h.ui.borrow().start_value;
        if changed {
            tried(h, old);
            fire(cx, h, old as i64, "Event", "change", true, false, None);
        }
    }
    if target != 0 {
        h.ui.borrow_mut().start = target;
    }
    let ev = |n: NodeId, t: &str, bubbles: bool, rel: NodeId| {
        if n != 0 {
            let o = Object::new(cx.clone()).unwrap();
            let _ = o.set("relatedTarget", rel);
            fire(cx, h, n as i64, "FocusEvent", t, bubbles, false, Some(o));
        }
    };
    if old != 0 {
        // As long as the old one hears that it is over, nothing has the focus.
        {
            let mut d = h.doc.borrow_mut();
            d.d.touch_focus(old);
            d.d.focus = 0;
            d.need_paint = true;
        }
        ev(old, "blur", false, target);
        ev(old, "focusout", true, target);
        if h.doc.borrow().d.focus != 0 {
            return;
        }
    }
    // It may be gone by now.
    let target = if target != 0 && focusable(&h.doc.borrow(), target) { target } else { 0 };
    {
        let mut d = h.doc.borrow_mut();
        d.d.touch_focus(target);
        (d.d.focus, d.d.key_focus) = (target, h.ui.borrow_mut().ring.take().unwrap_or(key || !d.d.by_mouse || target != 0 && is_text_input(&d.d, target)));
        d.need_paint = true;
        d.caret_on = true;
        if target != 0 && is_text_input(&d.d, target) {
            let v = control_value(&d.d, target);
            if key && d.d.tag(target) == "input" {
                let end = v.chars().count();
                d.d.el_mut(target).unwrap().sel = (0, end);
            }
            h.ui.borrow_mut().start_value = v;
        }
        // Text selection on the page does not survive moving into a field.
        let host = caret::host_of(&d.d, target);
        if target != 0 && is_text_input(&d.d, target) {
            d.d.sel = Default::default();
        } else if host != 0 && !d.d.contains(target, d.d.sel.1 .0) {
            let p = caret::step(&d, host, (host, 0), "start", None);
            d.select(p, p);
        }
    }
    frames::focus_moved(cx, h, old, target);
    if h.doc.borrow().d.focus == target {
        ev(target, "focus", false, old);
        ev(target, "focusin", true, old);
        if scroll && target != 0 {
            h.doc.borrow_mut().scroll_into_view(target, "needed", "needed", None);
        }
    }
}

/// The window of this page gets or loses the keyboard.
pub fn window_focus(cx: &Ctx, h: &Host, on: bool) {
    if !on {
        unlock_pointer(cx, h);
    }
    frames::focused(h, Cmd::Focus(on));
    {
        let mut d = h.doc.borrow_mut();
        d.focused = on;
        d.need_paint = true;
        if h.within.is_some() {
            let n = d.d.focus;
            d.d.touch_focus(n);
            d.d.aside = !on;
        }
    }
    fire(cx, h, -1, "FocusEvent", if on { "focus" } else { "blur" }, false, false, None);
}

/// Moves the focus to the next or the previous element that takes it.
pub fn tab(cx: &Ctx, h: &Host, back: bool) {
    let (n, round) = tab_stop(h, back);
    if h.within.is_some() && (round || n == 0) {
        focus(cx, h, 0, false, true);
        return h.send(Out::Tabbed(back));
    }
    let old = h.doc.borrow().d.focus;
    focus(cx, h, n, true, true);
    if n != old {
        frames::focused(h, Cmd::TabIn(back));
    }
    ask_logins(h, false);
}
/// Focus order for Tab: positive tabindex first, then tree order. Also returns whether it starts over.
fn tab_stop(h: &Host, back: bool) -> (NodeId, bool) {
    let mut d = h.doc.borrow_mut();
    d.flush();
    let scope = match dialog(&d.d) {
        0 => d.d.root,
        m => m,
    };
    let from = if d.d.focus != 0 { d.d.focus } else { h.ui.borrow().start };
    // Order, place in the tree, element.
    let mut v: Vec<(i32, u32, NodeId)> = vec![];
    let (mut st, mut no, mut at_from) = (vec![scope], 0, None);
    while let Some(n) = st.pop() {
        no += 1;
        if n == from {
            at_from = Some((i32::MAX, no));
        }
        if d.d.el(n).is_some() {
            let t = d.d.attr(n, "tabindex").and_then(|t| t.trim().parse::<i32>().ok()).unwrap_or(0);
            let b = d.l.box_of(n);
            if t >= 0 && n != scope && focusable(&d, n) && b != 0 && d.l.b[b as usize].style.visible {
                v.push((if t == 0 { i32::MAX } else { t }, no, n));
            }
        }
        let at = st.len();
        st.extend(d.d.flat_children(n));
        st[at..].reverse();
    }
    // Of a group of radio buttons only one takes part: the chosen one, or that with the focus.
    let mut groups: Vec<(NodeId, Vec<NodeId>)> = vec![];
    v.retain(|&(_, _, n)| {
        if !is_radio(&d.d, n) {
            return true;
        }
        if !groups.iter().any(|g| g.1.contains(&n)) {
            let l = radios(&d.d, n);
            let one = l.iter().copied().find(|&r| r == d.d.focus).or(l.iter().copied().find(|&r| is_checked(&d.d, r) && focusable(&d, r)));
            groups.push((one.unwrap_or(0), l));
        }
        groups.iter().any(|g| (g.0 == 0 || g.0 == n) && g.1.contains(&n))
    });
    v.sort_by_key(|e| (e.0, e.1));
    let n = v.len();
    if n == 0 {
        return (0, true);
    }
    // Where that is, or how many come before the place where it would be.
    let (i, on) = match v.iter().position(|e| e.2 == from) {
        Some(i) => (i, true),
        None => (at_from.map_or(if back { n } else { 0 }, |p| v.partition_point(|e| (e.0, e.1) < p)), false),
    };
    let to = if back { i.checked_sub(1) } else { Some(i + on as usize).filter(|i| *i < n) };
    (v[to.unwrap_or(if back { n - 1 } else { 0 })].2, to.is_none())
}

// ---------------------------------------------------------------- clicks

pub fn props<'js>(cx: &Ctx<'js>, h: &Host, button: u8, mods: Mods, detail: u32) -> Object<'js> {
    let o = Object::new(cx.clone()).unwrap();
    let u = h.ui.borrow();
    let k = h.doc.borrow().scale;
    let _ = o.set("clientX", (u.at.0 * k).round() / k);
    let _ = o.set("clientY", (u.at.1 * k).round() / k);
    let _ = o.set("screenX", u.on.0.round());
    let _ = o.set("screenY", u.on.1.round());
    let _ = o.set("movementX", (u.by.0 * k).round() / k);
    let _ = o.set("movementY", (u.by.1 * k).round() / k);
    let _ = o.set("pressure", if u.buttons != 0 { 0.5 } else { 0. });
    let _ = o.set("button", button);
    let _ = o.set("buttons", u.buttons);
    let _ = o.set("detail", detail);
    set_mods(&o, mods);
    o
}
fn set_mods(o: &Object, m: Mods) {
    let _ = o.set("ctrlKey", m.ctrl);
    let _ = o.set("shiftKey", m.shift);
    let _ = o.set("altKey", m.alt);
    let _ = o.set("metaKey", m.meta);
}

fn is_radio(d: &Dom, n: NodeId) -> bool {
    d.is_html(n, "input") && ty(d, n) == "radio"
}
/// The radio buttons of which only one can be chosen together with `n`.
pub fn radios(d: &Dom, n: NodeId) -> Vec<NodeId> {
    let (form, name) = (d.form_of(n), d.attr(n, "name").unwrap_or(""));
    if name.is_empty() {
        return vec![n];
    }
    let top = d.root_of(n, false);
    let mut v = vec![];
    let mut o = d.next_in(top, top);
    while o != 0 {
        if is_radio(d, o) && d.attr(o, "name") == Some(name) && d.form_of(o) == form {
            v.push(o);
        }
        o = d.next_in(o, top);
    }
    v
}

/// Fires `click` and performs the element's default action.
pub fn click(cx: &Ctx, h: &Host, n: NodeId, at: Option<(Mods, u32, u8)>) {
    // Whether the user does it, with the mouse or a key, and not a script.
    let keyed = std::mem::take(&mut h.ui.borrow_mut().keyed);
    let real = at.is_some() || keyed;
    let (mods, detail, button) = at.unwrap_or_default();
    let mut mixed = false;
    let undo = {
        let mut d = h.doc.borrow_mut();
        if d.d.el(n).is_none() || is_disabled(&d.d, n) {
            return;
        }
        // Checkboxes change before the event and revert if it is cancelled.
        match ty(&d.d, n).as_str() {
            "checkbox" if d.d.is_html(n, "input") => {
                let on = is_checked(&d.d, n);
                mixed = is_mixed(&d.d, n);
                set_mixed(&mut d, n, false);
                set_checked(&mut d, n, !on);
                Some(vec![(n, on)])
            }
            "radio" if d.d.is_html(n, "input") => {
                let mut old = vec![(n, is_checked(&d.d, n))];
                old.extend(radios(&d.d, n).into_iter().filter(|&o| o != n && is_checked(&d.d, o)).map(|o| (o, true)));
                for &(o, _) in &old {
                    set_checked(&mut d, o, o == n);
                }
                Some(old)
            }
            _ => None,
        }
    };
    let p = props(cx, h, button, mods, detail);
    let go = fire(cx, h, n as i64, "PointerEvent", if button == 0 { "click" } else { "auxclick" }, true, true, Some(p));
    if !go {
        for (o, on) in undo.unwrap_or_default() {
            set_checked(&mut h.doc.borrow_mut(), o, on);
        }
        if mixed {
            set_mixed(&mut h.doc.borrow_mut(), n, true);
        }
        return;
    }
    if let Some(old) = undo {
        if old[0].1 != is_checked(&h.doc.borrow().d, n) {
            tried(h, n);
            fire(cx, h, n as i64, "Event", "input", true, false, None);
            fire(cx, h, n as i64, "Event", "change", true, false, None);
        }
        return;
    }
    let chain = ancestors(&h.doc.borrow().d, n);
    for a in chain {
        let (tag, t) = {
            let d = h.doc.borrow();
            (d.d.tag(a), ty(&d.d, a))
        };
        match tag {
            "a" | "area" => {
                let (Some(href), target, dl) = ({
                    let d = h.doc.borrow();
                    (d.d.attr(a, "href").or_else(|| d.d.attr(a, "xlink:href")).map(str::to_string), d.d.attr(a, "target").map(str::to_string).or_else(|| d.base_says("target")).unwrap_or_default(), d.d.attr(a, "download").map(str::to_string))
                }) else {
                    continue;
                };
                let way = {
                    let d = h.doc.borrow();
                    let quiet = d.rel(a, "noreferrer");
                    // A window without a name does not get to know this page unless that is said.
                    let named = !target.is_empty() && !target.starts_with('_');
                    Way { link: !quiet && !d.rel(a, "noopener") && (named || d.rel(a, "opener")), quiet, asked: at.is_some() }
                };
                return follow(cx, h, &href, &target, dl, mods, button, way, real);
            }
            "input" | "button" if is_disabled(&h.doc.borrow().d, a) => return,
            "input" | "button" if button == 0 => {
                let f = h.doc.borrow().d.form_of(a);
                let kind = if tag == "button" && !matches!(t.as_str(), "button" | "reset") { "submit" } else { &t };
                match kind {
                    "submit" | "image" if f != 0 => {
                        let r = h.doc.borrow().bounding(a);
                        let (x, y) = if at.is_some() { h.ui.borrow().at } else { (r.x, r.y) };
                        submit(cx, h, f, (a, (x - r.x).round(), (y - r.y).round()));
                    }
                    "file" if tag == "input" => {
                        call::<_, ()>(cx, h, "choose", (a,));
                    }
                    "reset" if f != 0 => {
                        call::<_, ()>(cx, h, "reset", (f,));
                    }
                    _ if h.doc.borrow().d.attr(a, "popovertarget").is_some() => {
                        call::<_, ()>(cx, h, "popBy", (a,));
                    }
                    _ => {}
                }
                return;
            }
            "label" if button == 0 => {
                let c = {
                    let d = h.doc.borrow();
                    match d.d.attr(a, "for") {
                        Some(id) => d.d.by_id(id),
                        None => {
                            let mut c = d.d.next_in(a, a);
                            while c != 0 && !(matches!(d.d.tag(c), "input" | "select" | "textarea" | "button") && ty(&d.d, c) != "hidden") {
                                c = d.d.next_in(c, a);
                            }
                            c
                        }
                    }
                };
                if c != 0 && !h.doc.borrow().d.contains(c, n) {
                    focus(cx, h, c, false, false);
                    click(cx, h, c, None);
                }
                return;
            }
            "summary" if button == 0 => {
                let p = h.doc.borrow().d.n(a).parent;
                if h.doc.borrow().d.is_html(p, "details") {
                    return call::<_, ()>(cx, h, "unfold", (p,)).unwrap_or(());
                }
            }
            _ => {}
        }
    }
}

/// `by`: the button, and where on it.
fn submit(cx: &Ctx, h: &Host, form: NodeId, by: (NodeId, f32, f32)) {
    let real = || if h.nested.get() { None } else { Real::some(Some(form as i64), &["submit"]) };
    h.worlds.while_real(real, || call::<_, ()>(cx, h, "submit", (form, by.0, by.1, by.2)));
}
/// Goes to a `javascript:` address.
pub fn run_address(cx: &Ctx, h: &Host, href: &str) {
    // Pages of extensions have no such scripts: the address can come from a website.
    if !h.allowed(|a| a.scripts) || h.site().is_ext() {
        return;
    }
    let code = String::from_utf8_lossy(&crate::net::url::percent_decode(href.trim().split_once(':').map_or("", |x| x.1))).into_owned();
    if !h.doc.borrow_mut().may_address(href.trim()) {
        return h.log("error", format!("The Content Security Policy of the page does not allow this address: {href:.100}"));
    }
    // It is a script of the page, also if one of an extension has clicked on the link.
    let cx = &h.worlds.at(cx, 0);
    let strict = h.doc.borrow().csp.strict() != 0;
    let code = if strict { super::js::call::<_, Option<String>>(cx, h, "addressText", (code,)).flatten() } else { Some(code) };
    if let Some(code) = code {
        super::js::starts_at(cx, None, (1, 1), true);
        eval(cx, h, &code, "javascript:");
    }
}
/// `real`: the user has clicked on the link, or opened it with a key.
fn follow(cx: &Ctx, h: &Host, href: &str, target: &str, dl: Option<String>, mods: Mods, button: u8, way: Way, real: bool) {
    let Some(u) = h.doc.borrow().resolve(href) else { return };
    if u.scheme == "javascript" {
        return run_address(cx, h, href);
    }
    let url = u.to_string();
    if let Some(name) = dl {
        // The link of a certificate warning is for the tab to follow, and nothing to fetch.
        if u.scheme == "graviton-cert" {
            return;
        }
        // A script may click on such a link too, but nobody gets a file from a page that they have not used. What is
        // in a sandbox has no word that lets it save files, so there somebody has to have done something just now.
        let used = {
            let i = h.ui.borrow();
            if h.allow.get().is_some() { i.last_input.is_some_and(|t| t.elapsed() < super::tab::EXTERNAL_WINDOW) } else { i.touched || i.last_input.is_some() }
        };
        if !real && !used {
            return h.log("warn", format!("A page tried to save a file that nobody asked for: {url:.200}"));
        }
        return h.save(url, name);
    }
    let named = frames::by_name(h, target).is_some();
    let target = if !named && frames::is_name(h, target) { "" } else { target };
    let away = button == 1 || mods.ctrl || mods.meta || mods.shift;
    if !h.allowed(|a| a.popups) && (away || !named && !matches!(target.to_ascii_lowercase().as_str(), "" | "_self" | "_top" | "_parent")) {
        return h.log("warn", format!("A frame without permission tried to open a tab: {url}"));
    }
    if button == 1 || mods.ctrl || mods.meta {
        return h.open_tab(url, !mods.shift, way.quiet);
    }
    // It may be the name of a frame beside this one.
    let other = !named && !target.starts_with('_') && frames::kin(h);
    if mods.shift || !named && !other && !matches!(target.to_ascii_lowercase().as_str(), "" | "_self" | "_top" | "_parent") {
        // A script may click on a link too, but not for a tab that nobody has asked for.
        let target = if mods.shift { "" } else { target };
        windows::open(h, Nav { url, target: target.into(), ..Default::default() }, Way { link: way.link && !mods.shift, ..way });
        return;
    }
    if real {
        // Some links are for the user alone to follow, see `Tab::requests`.
        h.ui.borrow_mut().clicked = Some(url.clone());
    }
    h.go_to(cx, Nav { url, target: target.into(), ..Default::default() });
}

// ---------------------------------------------------------------- mouse

fn listens(h: &Host, t: &str) -> bool {
    h.s.borrow().listens.contains(t)
}

/// The place in the text under a point of the viewport.
pub fn text_pos(d: &Doc, x: f32, y: f32) -> Option<caret::Place> {
    let mut b = d.l.hit(&d.d, x, y);
    while b != 0 && d.l.b[b as usize].inl.is_none() {
        // Nearest inline container below a block that was hit in its padding.
        let kid = d.l.b[b as usize].kids.iter().copied().filter(|&k| d.l.b[k as usize].inl.is_some()).min_by(|&p, &q| {
            let dist = |k: BoxId| {
                let r = d.l.rect(&d.d, k);
                (r.y - y).max(y - r.bottom()).max(0.)
            };
            dist(p).total_cmp(&dist(q))
        });
        b = kid.unwrap_or(d.l.b[b as usize].cp);
    }
    if b == 0 {
        return None;
    }
    let (px, py) = d.l.to_view(&d.d, b).invert()?.apply(x, y);
    let at = d.l.text_at(b, px, py);
    let i = d.l.b[b as usize].inl.as_ref()?;
    let mut best = None;
    for t in &i.items {
        if let crate::layout::Item::Text { b: k, s, e } = t {
            if at >= *s && best.is_none_or(|(_, _, o)| at > o || at <= *e) {
                let n = d.l.b[*k as usize].node;
                if n != 0 && at <= *e {
                    return Some(caret::written(d, n, at - s));
                }
                best = Some((n, e - s, *e));
            }
        }
    }
    best.filter(|b| b.0 != 0).map(|b| caret::written(d, b.0, b.1))
}

/// Character index in a text field under a viewport point.
fn field_pos(d: &Doc, n: NodeId, x: f32, y: f32) -> usize {
    let b = d.l.field_text(n);
    if b == 0 {
        return 0;
    }
    let v = control_value(&d.d, n);
    if v.is_empty() {
        return 0;
    }
    let Some(m) = d.l.to_view(&d.d, b).invert() else { return 0 };
    let (px, py) = m.apply(x, y);
    let at = d.l.text_at(b, px, py) as usize;
    if ty(&d.d, n) == "password" { at / '•'.len_utf8() } else { v.char_indices().take_while(|c| c.0 < at).count() }
}

/// Thumb rectangle of a scrollbar, matching what the painter draws.
fn thumb(d: &Doc, b: BoxId, vertical: bool) -> Option<(Rect, Rect)> {
    let e = &d.l.b[b as usize];
    let (mx, my) = d.l.max_scroll(b);
    let on = if b == 0 {
        let s = d.l.root_scrolls(&d.d);
        if vertical { s.1 } else { s.0 }
    } else {
        matches!(if vertical { e.style.overflow_y } else { e.style.overflow_x }, Overflow::Auto | Overflow::Scroll)
    };
    if !on || e.style.scrollbar_none || (if vertical { my } else { mx }) <= 0.5 {
        return None;
    }
    let p = if b == 0 { Rect::new(0., 0., d.vw, d.vh) } else { d.l.rect(&d.d, b).inset(e.bw) };
    let (sx, sy) = d.l.scroll_of(&d.d, b);
    let back = d.l.runs_back(b);
    Some(if vertical {
        let len = (p.h * p.h / (p.h + my)).max(24.).min(p.h);
        let sy = if back.1 { sy + my } else { sy };
        (Rect::new(p.right() - 12., p.y, 12., p.h), Rect::new(p.right() - 12., p.y + (p.h - len) * sy / my, 12., len))
    } else {
        let len = (p.w * p.w / (p.w + mx)).max(24.).min(p.w);
        let sx = if back.0 { sx + mx } else { sx };
        (Rect::new(p.x, p.bottom() - 12., p.w, 12.), Rect::new(p.x + (p.w - len) * sx / mx, p.bottom() - 12., len, 12.))
    })
}
fn bar_at(d: &Doc, x: f32, y: f32) -> Option<(BoxId, bool, Rect)> {
    let mut b = d.l.hit(&d.d, x, y);
    loop {
        for v in [true, false] {
            if let Some((track, t)) = thumb(d, b, v) {
                if track.contains(x, y) {
                    return Some((b, v, t));
                }
            }
        }
        if b == 0 {
            return None;
        }
        b = d.l.b[b as usize].cp;
    }
}

pub fn target_at(h: &Host, x: f32, y: f32) -> NodeId {
    let cap = h.s.borrow().capture;
    let mut d = h.doc.borrow_mut();
    if cap != 0 && d.d.connected(cap) {
        return cap;
    }
    d.flush();
    let b = d.l.hit(&d.d, x, y);
    let n = d.l.owner(&d.d, b);
    // Next to a dialog there is only the dialog.
    let m = dialog(&d.d);
    if m != 0 && !ancestors(&d.d, n).contains(&m) && !d.d.full.iter().any(|&f| ancestors(&d.d, n).contains(&f)) {
        return m;
    }
    let n = match inert(&d.d, n) {
        0 => n,
        i => d.d.flat_parent(i),
    };
    if n == 0 { d.d.html() } else { n }
}

/// Tells the elements that have got or lost the pointer.
fn recapture(cx: &Ctx, h: &Host, mods: Mods) {
    let cap = h.s.borrow().capture;
    let cap = if cap != 0 && h.doc.borrow().d.connected(cap) { cap } else { 0 };
    let old = std::mem::replace(&mut h.ui.borrow_mut().held, cap);
    for (n, ty) in [(old, "lostpointercapture"), (cap, "gotpointercapture")] {
        if old != cap && n != 0 && listens(h, ty) && h.doc.borrow().d.el(n).is_some() {
            let p = props(cx, h, 0, mods, 0);
            let _ = p.set("button", -1);
            fire(cx, h, n as i64, "PointerEvent", ty, true, false, Some(p));
        }
    }
}

/// Updates hover state, enter/leave events, cursor and link status for the element under the pointer.
pub fn hover(cx: &Ctx, h: &Host, t: NodeId) {
    let old = {
        let mut u = h.ui.borrow_mut();
        (u.stale, u.looked) = (false, Some(Instant::now()));
        u.over
    };
    let old = if h.doc.borrow().d.el(old).is_some() { old } else { 0 };
    if t != old {
        h.ui.borrow_mut().over = t;
        let (a, b) = {
            let mut d = h.doc.borrow_mut();
            let (a, b) = (ancestors(&d.d, old), ancestors(&d.d, t));
            set_chain(&mut d.d, true, b.clone());
            // The control bar shows below the pointer.
            d.need_paint |= !d.imgs.film.is_empty() && a.iter().chain(&b).any(|n| d.d.tag(*n) == "video");
            (a, b)
        };
        // First the pointer has come, and then the mouse.
        for (cls, pre) in [("PointerEvent", "pointer"), ("MouseEvent", "mouse")] {
            let ev = |n: NodeId, name: &str, bubbles: bool, rel: NodeId| {
                let ty = format!("{pre}{name}");
                if n != 0 && listens(h, &ty) {
                    let p = props(cx, h, 0, Mods::default(), 0);
                    let _ = p.set("relatedTarget", rel);
                    // Nothing was pressed for it, and only `mousemove` says how far the pointer went.
                    let _ = (p.set("movementX", 0), p.set("movementY", 0));
                    if pre == "pointer" {
                        let _ = p.set("button", -1);
                    }
                    fire(cx, h, n as i64, cls, &ty, bubbles, bubbles, Some(p));
                }
            };
            ev(old, "out", true, t);
            for &n in a.iter().filter(|n| !b.contains(n)) {
                ev(n, "leave", false, t);
            }
            ev(t, "over", true, old);
            for &n in b.iter().rev().filter(|n| !a.contains(n)) {
                ev(n, "enter", false, old);
            }
        }
    }
    let (cur, status) = {
        let mut d = h.doc.borrow_mut();
        let d = &mut *d;
        let mut cur = Cursor::Default;
        let mut link = String::new();
        if t != 0 && d.d.el(t).is_some() {
            cur = d.st.style_of(&d.d, t).cursor;
            let l = ancestors(&d.d, t).into_iter().find(|&n| matches!(d.d.tag(n), "a" | "area") && d.d.attr(n, "href").is_some());
            if let Some(u) = l.and_then(|l| d.resolve(d.d.attr(l, "href").unwrap())) {
                link = u.to_string();
            }
            if cur == Cursor::Auto {
                let (x, y) = h.ui.borrow().at;
                let b = d.l.hit(&d.d, x, y);
                let text = is_text_input(&d.d, t) || matches!(d.l.b[b as usize].kind, BoxKind::Text(_)) && d.l.b[b as usize].style.user_select;
                cur = if !link.is_empty() { Cursor::Pointer } else if text { Cursor::Text } else { Cursor::Default };
            }
        }
        (cur, link)
    };
    let (cur, status) = if h.ui.borrow().locked != 0 { (Cursor::None, String::new()) } else { frames::shown(h, t).unwrap_or((cur, status)) };
    let mut u = h.ui.borrow_mut();
    if u.cursor != Some(cur) {
        u.cursor = Some(cur);
        h.send(Out::Cursor(cur));
    }
    if u.status != status {
        u.status = status.clone();
        h.send(Out::Status(status));
    }
}

/// Signal from script (`N.observed` with a bit above MutationObserver's): lock to `n` or release.
/// Only native state here; script owns `pointerLockElement` and its `pointerlockchange` events.
pub fn plock_signal(h: &Host, n: NodeId, on: bool) {
    if on {
        if n == 0 || !h.doc.borrow().d.connected(n) || h.doc.borrow().d.el(n).is_none() {
            return;
        }
        let mut u = h.ui.borrow_mut();
        if u.at.0 < 0. {
            let d = h.doc.borrow();
            u.at = (d.vw / 2., d.vh / 2.);
        }
        u.locked = n;
        u.last_raw = u.at;
        u.by = (0., 0.);
        u.over = n;
        u.cursor = Some(Cursor::None);
        drop(u);
        h.send(Out::Cursor(Cursor::None));
        h.send(Out::Status(PLOCK_ON.into()));
    } else {
        let mut u = h.ui.borrow_mut();
        let had = std::mem::replace(&mut u.locked, 0) != 0;
        (u.by, u.cursor) = ((0., 0.), None);
        drop(u);
        if had {
            h.send(Out::Status(PLOCK_OFF.into()));
            h.send(Out::Cursor(Cursor::Default));
        }
    }
}

/// Ends pointer lock from the browser side (Escape, window blur, tab hidden, navigation).
pub fn unlock_pointer(cx: &Ctx, h: &Host) {
    if h.ui.borrow().locked == 0 {
        return;
    }
    plock_signal(h, 0, false);
    call::<_, ()>(cx, h, "unlocked", ());
    checkpoint(cx, h);
    let (x, y) = h.ui.borrow().at;
    let t = target_at(h, x, y);
    hover(cx, h, t);
}

/// Mouse events while locked go to the locked element, with a fixed `clientX`/`clientY` and real deltas.
fn mouse_locked(cx: &Ctx, h: &Host, m: Mouse, n: NodeId, passed: &[Mouse]) {
    let (mut from, still) = (h.ui.borrow().last_raw, (h.ui.borrow().at, h.ui.borrow().on));
    {
        let mut u = h.ui.borrow_mut();
        if m.kind == MouseKind::Move {
            u.by = locked_delta(u.last_raw, (m.x, m.y));
            u.last_raw = (m.x, m.y);
        } else {
            u.by = (0., 0.);
        }
        let bit = button_bit(m.button);
        match m.kind {
            MouseKind::Down => u.buttons |= bit,
            MouseKind::Up => u.buttons &= !bit,
            _ => {}
        }
    }
    match m.kind {
        MouseKind::Move => {
            let k = h.doc.borrow().scale;
            let round = |v: f32| (v * k).round() / k;
            let all: Vec<[f32; 6]> = passed.iter().chain([&m]).map(|m| {
                let by = locked_delta(from, (m.x, m.y));
                from = (m.x, m.y);
                [round(still.0 .0), round(still.0 .1), still.1 .0.round(), still.1 .1.round(), round(by.0), round(by.1)]
            }).collect();
            for (cls, ty) in [("PointerEvent", "pointerrawupdate"), ("PointerEvent", "pointermove"), ("MouseEvent", "mousemove")] {
                if listens(h, ty) && (ty != "pointerrawupdate" || h.secure()) {
                    let p = props(cx, h, 0, m.mods, 0);
                    if cls == "PointerEvent" {
                        let _ = (p.set("button", -1), p.set("places", all.concat()));
                    }
                    fire(cx, h, n as i64, cls, ty, true, ty != "pointerrawupdate", Some(p));
                }
            }
        }
        MouseKind::Down => {
            let p = props(cx, h, m.button, m.mods, 1);
            fire(cx, h, n as i64, "PointerEvent", "pointerdown", true, true, Some(p));
            let p = props(cx, h, m.button, m.mods, 1);
            fire(cx, h, n as i64, "MouseEvent", "mousedown", true, true, Some(p));
            if m.button == 0 {
                focus(cx, h, n, false, false);
            }
        }
        MouseKind::Up => {
            let p = props(cx, h, m.button, m.mods, 0);
            fire(cx, h, n as i64, "PointerEvent", "pointerup", true, true, Some(p));
            let p = props(cx, h, m.button, m.mods, 1);
            fire(cx, h, n as i64, "MouseEvent", "mouseup", true, true, Some(p));
            let p = props(cx, h, m.button, m.mods, 1);
            match m.button {
                0 => { fire(cx, h, n as i64, "PointerEvent", "click", true, true, Some(p)); }
                1 | 2 => { fire(cx, h, n as i64, "PointerEvent", "auxclick", true, true, Some(p)); }
                _ => {}
            }
            // No `contextmenu` while locked: right button is aim-down-sights for games.
        }
        MouseKind::Leave => {}
    }
}

pub fn mouse(cx: &Ctx, h: &Host, m: Mouse) {
    h.arm();
    let passed = std::mem::take(&mut h.ui.borrow_mut().passed);
    if m.kind == MouseKind::Down {
        h.doc.borrow_mut().d.by_mouse = true;
    }
    if h.ui.borrow().locked != 0 {
        let n = h.ui.borrow().locked;
        if !h.doc.borrow().d.connected(n) || h.doc.borrow().d.el(n).is_none() {
            unlock_pointer(cx, h);
        } else if m.kind == MouseKind::Leave {
            return;
        } else {
            return mouse_locked(cx, h, m, n, &passed);
        }
    }
    if m.kind == MouseKind::Leave {
        frames::mouse(cx, h, m, &[]);
        if h.ui.borrow().drag == Drag::None && h.ui.borrow().carry.is_none() {
            h.ui.borrow_mut().at = (-1., -1.);
            hover(cx, h, 0);
        }
        return;
    }
    let from = h.ui.borrow().at;
    {
        let mut u = h.ui.borrow_mut();
        u.by = if m.kind == MouseKind::Move && u.at.0 >= 0. { (m.x - u.at.0, m.y - u.at.1) } else { (0., 0.) };
        (u.at, u.on) = ((m.x, m.y), m.on);
        let bit = button_bit(m.button);
        match m.kind {
            MouseKind::Down => u.buttons |= bit,
            MouseKind::Up => u.buttons &= !bit,
            _ => {}
        }
    }
    if h.ui.borrow().popup.is_some() && popup_mouse(cx, h, m) {
        return;
    }
    if frames::mouse(cx, h, m, &passed) {
        return;
    }
    if m.kind == MouseKind::Down {
        let had = h.doc.borrow().d.focus;
        h.ui.borrow_mut().had = had;
    }
    match m.kind {
        MouseKind::Move => mouse_move(cx, h, m, from, &passed),
        MouseKind::Down => mouse_down(cx, h, m),
        _ => mouse_up(cx, h, m),
    }
}

fn mouse_move(cx: &Ctx, h: &Host, m: Mouse, from: (f32, f32), passed: &[Mouse]) {
    let win = h.ui.borrow().win;
    if let Some((x, y)) = win {
        if (m.x - x).abs() + (m.y - y).abs() > 3. {
            {
                let mut u = h.ui.borrow_mut();
                // The window manager takes over; there will be no release.
                (u.win, u.drag, u.down, u.buttons) = (None, Drag::None, 0, 0);
            }
            set_chain(&mut h.doc.borrow_mut().d, false, vec![]);
            h.send(Out::DragWindow);
        }
        return;
    }
    let drag = h.ui.borrow().drag;
    if let Drag::Bar(b, v, grab) = drag {
        let mut d = h.doc.borrow_mut();
        if (b as usize) < d.l.b.len() {
            if let Some((track, t)) = thumb(&d, b, v) {
                let (mx, my) = d.l.max_scroll(b);
                let (sx, sy) = d.l.scroll_of(&d.d, b);
                let n = if b == 0 { 0 } else { d.l.b[b as usize].node };
                let back = d.l.runs_back(b);
                if v {
                    let from = if back.1 { my } else { 0. };
                    d.set_scroll(n, sx, (m.y - grab - track.y) / (track.h - t.h).max(1.) * my - from);
                } else {
                    let from = if back.0 { mx } else { 0. };
                    d.set_scroll(n, (m.x - grab - track.x) / (track.w - t.w).max(1.) * mx - from, sy);
                }
            }
        }
        return;
    }
    if carry_on(cx, h, m) {
        return;
    }
    recapture(cx, h, m.mods);
    let t = target_at(h, m.x, m.y);
    let k = h.doc.borrow().scale;
    let round = |v: f32| (v * k).round() / k;
    let mut at = from;
    let all: Vec<[f32; 6]> = passed.iter().chain([&m]).map(|m| {
        let by = if at.0 >= 0. { (m.x - at.0, m.y - at.1) } else { (0., 0.) };
        at = (m.x, m.y);
        [round(m.x), round(m.y), m.on.0.round(), m.on.1.round(), round(by.0), round(by.1)]
    }).collect();
    let moved = |ty: &str| {
        if listens(h, ty) {
            let p = props(cx, h, 0, m.mods, 0);
            let _ = (p.set("button", -1), p.set("places", all.concat()));
            fire(cx, h, t as i64, "PointerEvent", ty, true, ty == "pointermove", Some(p));
        }
    };
    // This one does not wait for anything, so it also comes before what `hover` tells.
    if h.secure() {
        moved("pointerrawupdate");
    }
    hover(cx, h, t);
    moved("pointermove");
    if listens(h, "mousemove") && !h.ui.borrow().mute {
        fire(cx, h, t as i64, "MouseEvent", "mousemove", true, true, Some(props(cx, h, 0, m.mods, 0)));
    }
    match drag {
        Drag::Text => {
            let mut d = h.doc.borrow_mut();
            d.flush();
            let f = d.d.focus;
            if f != 0 && is_text_input(&d.d, f) {
                let v: Vec<char> = control_value(&d.d, f).chars().collect();
                let clicks = h.ui.borrow().last.map_or(1, |l| l.3);
                let ((g, end), (a, z)) = (h.ui.borrow().grip, around_in(&v, field_pos(&d, f, m.x, m.y).min(v.len()), clicks, ty(&d.d, f) == "password"));
                d.d.el_mut(f).unwrap().sel = if a < g { (end, a) } else { (g, z.max(end)) };
                d.need_paint = true;
            } else {
                let (g, end) = h.ui.borrow().hold;
                let host = caret::host_of(&d.d, g.0);
                if let Some(p) = if host != 0 { Some(caret::near(&d, host, m.x, m.y)) } else { text_pos(&d, m.x, m.y) } {
                    let (a, z) = around(&d, p, h.ui.borrow().last.map_or(1, |l| l.3));
                    if caret::cmp(&d.d, a, g).is_lt() {
                        d.select(end, a);
                    } else {
                        let z = if caret::cmp(&d.d, z, end).is_lt() { end } else { z };
                        d.select(g, z);
                    }
                }
            }
        }
        Drag::Range(n) => range_to(cx, h, n, m.x),
        Drag::List(n, from) => list_to(h, n, from, m.x, m.y),
        Drag::Film(n) => {
            let k = {
                let d = h.doc.borrow();
                media::along(&d.l.bounding(&d.d, n), m.x, d.d.tag(n) == "audio")
            };
            film(cx, h, n, "seek", k as f64);
        }
        _ => {}
    }
}

/// Drag and drop. Returns whether the movement belongs to a drag.
fn carry_on(cx: &Ctx, h: &Host, m: Mouse) -> bool {
    let Some(mut c) = h.ui.borrow().carry else { return false };
    let alive = |n: NodeId| h.doc.borrow().d.el(n).is_some();
    let ev = |n: NodeId, ty: &str, rel: NodeId| {
        let p = props(cx, h, 0, m.mods, 0);
        let _ = p.set("relatedTarget", rel);
        let _ = p.set("carried", true);
        alive(n) && !fire(cx, h, n as i64, "DragEvent", ty, true, !matches!(ty, "dragleave" | "dragend"), Some(p))
    };
    if !c.on {
        if (m.x - c.from.0).abs().max((m.y - c.from.1).abs()) < 4. {
            return false;
        }
        c.on = true;
        // Its scripts are to hear where it began.
        let at = std::mem::replace(&mut h.ui.borrow_mut().at, c.from);
        let no = ev(c.src, "dragstart", 0);
        h.ui.borrow_mut().at = at;
        if no || !alive(c.src) {
            h.ui.borrow_mut().carry = None;
            return false;
        }
        fire(cx, h, c.src as i64, "PointerEvent", "pointercancel", true, false, None);
        h.s.borrow_mut().capture = 0;
        recapture(cx, h, m.mods);
        set_chain(&mut h.doc.borrow_mut().d, false, vec![]);
    }
    h.ui.borrow_mut().carry = Some(c);
    ev(c.src, "drag", 0);
    let t = target_at(h, m.x, m.y);
    if t != c.over {
        ev(t, "dragenter", c.over);
        ev(c.over, "dragleave", t);
        c.over = t;
    }
    let asked = ev(t, "dragover", 0);
    c.ok = asked && call::<_, bool>(cx, h, "takes", ()) == Some(true);
    let mut u = h.ui.borrow_mut();
    if u.carry.is_some() {
        u.carry = Some(c);
        let cur = if c.ok { Cursor::Grabbing } else { Cursor::NotAllowed };
        if u.cursor != Some(cur) {
            u.cursor = Some(cur);
            h.send(Out::Cursor(cur));
        }
    }
    true
}

/// Ends a drag, with a drop if `drop` and the page wants it. Returns whether there was one.
fn put_down(cx: &Ctx, h: &Host, mods: Mods, drop: bool) -> bool {
    let Some(c) = h.ui.borrow_mut().carry.take().filter(|c| c.on) else { return false };
    let ev = |n: NodeId, ty: &str| {
        if h.doc.borrow().d.el(n).is_some() {
            let p = props(cx, h, 0, mods, 0);
            let _ = p.set("carried", true);
            fire(cx, h, n as i64, "DragEvent", ty, true, ty == "drop", Some(p));
        }
    };
    let done = drop && c.ok;
    ev(c.over, if done { "drop" } else { "dragleave" });
    call::<_, ()>(cx, h, "carried", (done,));
    ev(c.src, "dragend");
    let mut u = h.ui.borrow_mut();
    (u.down, u.drag) = (0, Drag::None);
    let at = u.at;
    u.look_again(at);
    true
}

/// Where in the control bar of a video or sound a point is, if `n` is one that has it.
fn film_at(h: &Host, n: NodeId, x: f32, y: f32) -> Option<(NodeId, Option<media::Hit>)> {
    let d = h.doc.borrow();
    if !matches!(d.d.tag(n), "video" | "audio") || d.d.attr(n, "controls").is_none() {
        return None;
    }
    let r = d.l.bounding(&d.d, n);
    Some((n, media::hit(&r, x, y, d.d.tag(n) == "audio")))
}
fn film(cx: &Ctx, h: &Host, n: NodeId, what: &str, v: f64) {
    call::<_, ()>(cx, h, "mediaDo", (n, what, v));
}

fn range_to(cx: &Ctx, h: &Host, n: NodeId, x: f32) {
    let (old, new) = {
        let d = h.doc.borrow();
        let r = d.l.bounding(&d.d, n);
        let l = forms::Steps::of(&d.d, n);
        let (lo, hi) = (l.lo.unwrap_or(0.), l.hi.unwrap_or(0.));
        (l.near(l.now), l.near(lo + (hi - lo).max(0.) * ((x - r.x - 8.) / (r.w - 16.).max(1.)).clamp(0., 1.) as f64))
    };
    if old != new {
        set_value(&mut h.doc.borrow_mut(), n, &new);
        fire(cx, h, n as i64, "Event", "input", true, false, None);
    }
}

/// Changes a number or a slider with a key.
fn step_to(cx: &Ctx, h: &Host, n: NodeId, new: String) {
    if control_value(&h.doc.borrow().d, n) == new {
        return;
    }
    set_value(&mut h.doc.borrow_mut(), n, &new);
    h.ui.borrow_mut().start_value = new;
    fire(cx, h, n as i64, "Event", "input", true, false, None);
    fire(cx, h, n as i64, "Event", "change", true, false, None);
}

fn mouse_down(cx: &Ctx, h: &Host, m: Mouse) {
    let bar = {
        let mut d = h.doc.borrow_mut();
        d.flush();
        if m.button == 0 { bar_at(&d, m.x, m.y) } else { None }
    };
    if let Some((b, v, t)) = bar {
        let grab = if t.contains(m.x, m.y) { if v { m.y - t.y } else { m.x - t.x } } else if v { t.h / 2. } else { t.w / 2. };
        h.ui.borrow_mut().drag = Drag::Bar(b, v, grab);
        return mouse_move(cx, h, m, (m.x, m.y), &[]);
    }
    let t = target_at(h, m.x, m.y);
    hover(cx, h, t);
    let clicks = {
        let win = h.privileged && m.button == 0 && drags_window(&mut h.doc.borrow_mut(), t);
        let mut u = h.ui.borrow_mut();
        u.win = win.then_some((m.x, m.y));
        let n = match u.last {
            Some((at, x, y, n)) if at.elapsed() < Duration::from_millis(450) && (x - m.x).abs() < 4. && (y - m.y).abs() < 4. => n % 3 + 1,
            _ => 1,
        };
        u.last = Some((Instant::now(), m.x, m.y, n));
        (u.down, u.start) = (t, t);
        n
    };
    {
        let mut d = h.doc.borrow_mut();
        let a = ancestors(&d.d, t);
        set_chain(&mut d.d, false, a);
    }
    let p = props(cx, h, m.button, m.mods, 0);
    let mute = !fire(cx, h, t as i64, "PointerEvent", "pointerdown", true, true, Some(p));
    h.ui.borrow_mut().mute = mute;
    let off = off_at(&h.doc.borrow().d, t);
    let go = !mute && {
        let p = props(cx, h, m.button, m.mods, clicks);
        off || fire(cx, h, t as i64, "MouseEvent", "mousedown", true, true, Some(p))
    };
    if !go || m.button > 2 {
        return;
    }
    // Most of a connection to another server can be made before the button is let go.
    if let Some(u) = crate::net::url::Url::parse(&h.ui.borrow().status).filter(|_| m.button < 2) {
        crate::net::net().warm(u, &h.site());
    }
    let f = {
        let d = h.doc.borrow();
        let l = ancestors(&d.d, t);
        // A label moves focus to its control on click, not here.
        l.iter().copied().find(|&n| focusable(&d, n)).filter(|_| !l.iter().any(|&n| is_disabled(&d.d, n)))
    };
    // The page around tells a frame that it has the focus too, but only after this click.
    if h.within.is_some() && !h.doc.borrow().focused {
        window_focus(cx, h, true);
    }
    // The right button selects what the menu is about but otherwise leaves the page as it is.
    if m.button != 2 || f.is_some() {
        focus(cx, h, f.unwrap_or(0), false, false);
    }
    if m.button != 0 {
        return;
    }
    if let Some((n, Some(media::Hit::Line(k)))) = film_at(h, t, m.x, m.y) {
        h.ui.borrow_mut().drag = Drag::Film(n);
        return film(cx, h, n, "seek", k as f64);
    }
    let tag = h.doc.borrow().d.tag(t);
    if let Some(f) = f {
        let kind = ty(&h.doc.borrow().d, f);
        if h.doc.borrow().d.tag(f) == "select" {
            let list = forms::list_rows(&h.doc.borrow().d, f).is_some();
            return if list { list_down(h, f, t, m.mods) } else { open_select(h, f) };
        }
        if tag == "input" && kind == "range" {
            let v = control_value(&h.doc.borrow().d, f);
            let mut u = h.ui.borrow_mut();
            (u.drag, u.start_value) = (Drag::Range(f), v);
            drop(u);
            return range_to(cx, h, f, m.x);
        }
        let mut d = h.doc.borrow_mut();
        if is_text_input(&d.d, f) {
            let at = field_pos(&d, f, m.x, m.y);
            let v: Vec<char> = control_value(&d.d, f).chars().collect();
            let l = around_in(&v, at.min(v.len()), clicks, ty(&d.d, f) == "password");
            let e = d.d.el_mut(f).unwrap();
            e.sel = if clicks == 1 && m.mods.shift { (e.sel.0, at) } else { l };
            let mut u = h.ui.borrow_mut();
            (u.drag, u.grip) = (Drag::Text, if clicks == 1 { (e.sel.0, e.sel.0) } else { l });
            d.need_paint = true;
            return;
        }
        if d.d.tag(f) == "button" {
            return;
        }
    }
    let src = {
        let d = h.doc.borrow();
        let l = ancestors(&d.d, t);
        // Links and pictures can be dragged by themselves, but only matter to pages that listen.
        l.into_iter().find(|&n| match d.d.attr(n, "draggable") {
            Some(v) => v.eq_ignore_ascii_case("true"),
            None => (d.d.tag(n) == "a" && d.d.attr(n, "href").is_some() || d.d.tag(n) == "img") && listens(h, "dragstart"),
        })
    };
    if let Some(src) = src {
        h.ui.borrow_mut().carry = Some(Carry { src, from: (m.x, m.y), ..Default::default() });
        return;
    }
    // Nothing begins in a box to tick or the like, as there is no text.
    if tag == "input" && !is_text_input(&h.doc.borrow().d, t) {
        return;
    }
    // Pages can forbid that something gets selected.
    if !off && listens(h, "selectstart") && !fire(cx, h, t as i64, "Event", "selectstart", true, true, None) {
        return;
    }
    let mut d = h.doc.borrow_mut();
    let d = &mut *d;
    d.flush();
    let host = caret::host_of(&d.d, t);
    d.need_paint |= d.d.sel.0 != d.d.sel.1;
    // What cannot be selected, like many buttons, leaves alone what is.
    if host == 0 && !d.st.style_of(&d.d, t).user_select {
        return;
    }
    let p = if host != 0 { Some(caret::near(d, host, m.x, m.y)) } else { text_pos(d, m.x, m.y) };
    let Some(p) = p else {
        d.d.sel = Default::default();
        return;
    };
    let a = if m.mods.shift && d.d.sel.0 .0 != 0 { d.d.sel.0 } else { p };
    let l = if clicks == 1 { (a, a) } else { around(d, p, clicks) };
    d.select(l.0, if clicks == 1 { p } else { l.1 });
    d.caret_on = true;
    let mut u = h.ui.borrow_mut();
    (u.drag, u.hold) = (Drag::Text, l);
}
/// What clicks take at a place in the text of the page: two a word, three a paragraph.
fn around(d: &Doc, p: caret::Place, clicks: u32) -> (caret::Place, caret::Place) {
    let Some(v) = d.d.text_of(p.0).filter(|_| clicks > 1).map(|t| t.chars().collect::<Vec<_>>()) else { return (p, p) };
    if clicks > 2 {
        return caret::paragraph(d, p);
    }
    // Offsets count UTF-16 units, words are found in characters.
    let unit = |i: usize| v[..i].iter().map(|c| c.len_utf16() as u32).sum::<u32>();
    let (a, z) = word_at(&v, (0..=v.len()).find(|&i| unit(i) >= p.1).unwrap_or(0));
    ((p.0, unit(a)), (p.0, unit(z)))
}
/// The same in a field. Where the words of a password end is nobody's business.
fn around_in(v: &[char], at: usize, clicks: u32, secret: bool) -> (usize, usize) {
    match clicks {
        2 if secret => (0, v.len()),
        2 => word_at(v, at),
        3 => (v[..at].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1), v[at..].iter().position(|c| *c == '\n').map_or(v.len(), |i| at + i + 1)),
        _ => (at, at),
    }
}
fn drags_window(d: &mut Doc, t: NodeId) -> bool {
    let l = ancestors(&d.d, t);
    l.iter().find_map(|&n| d.st.style_of(&d.d, n).drag_region).unwrap_or(false)
}

fn mouse_up(cx: &Ctx, h: &Host, m: Mouse) {
    h.ui.borrow_mut().win = None;
    if put_down(cx, h, m.mods, true) {
        return;
    }
    let (drag, down, clicks) = {
        let mut u = h.ui.borrow_mut();
        (std::mem::take(&mut u.drag), std::mem::take(&mut u.down), u.last.map_or(1, |l| l.3))
    };
    if let Drag::Bar(..) = drag {
        return;
    }
    recapture(cx, h, m.mods);
    let t = target_at(h, m.x, m.y);
    let p = props(cx, h, m.button, m.mods, 0);
    fire(cx, h, t as i64, "PointerEvent", "pointerup", true, true, Some(p));
    let off = off_at(&h.doc.borrow().d, t);
    if !std::mem::take(&mut h.ui.borrow_mut().mute) && !off {
        let p = props(cx, h, m.button, m.mods, clicks);
        fire(cx, h, t as i64, "MouseEvent", "mouseup", true, true, Some(p));
    }
    h.s.borrow_mut().capture = 0;
    recapture(cx, h, m.mods);
    if !h.doc.borrow().d.pop.is_empty() && down != 0 {
        call::<_, ()>(cx, h, "popOut", (down, t));
    }
    set_chain(&mut h.doc.borrow_mut().d, false, vec![]);
    if matches!(drag, Drag::Range(n) if control_value(&h.doc.borrow().d, n) != h.ui.borrow().start_value) {
        let Drag::Range(n) = drag else { return };
        fire(cx, h, n as i64, "Event", "change", true, false, None);
    }
    if let Drag::List(n, _) = drag {
        list_up(cx, h, n);
    }
    // The click goes to the closest common ancestor of press and release.
    let c = {
        let d = h.doc.borrow();
        if down == 0 || d.d.el(down).is_none() || d.d.el(t).is_none() {
            0
        } else {
            let a = ancestors(&d.d, down);
            ancestors(&d.d, t).into_iter().find(|n| a.contains(n)).unwrap_or(0)
        }
    };
    if c == 0 || m.button != 2 && off_at(&h.doc.borrow().d, c) {
        return;
    }
    match m.button {
        0 => {
            // The control bar does its work unless the page wants the click for itself.
            if let (Some((n, hit)), Drag::None | Drag::Text) = (film_at(h, c, m.x, m.y), drag) {
                let p = props(cx, h, 0, m.mods, clicks);
                if fire(cx, h, n as i64, "PointerEvent", "click", true, true, Some(p)) {
                    // A double click fills the screen, and undoes what its first half did.
                    let twice = clicks == 2 && hit.is_none() && h.doc.borrow().d.tag(n) == "video";
                    film(cx, h, n, if hit == Some(media::Hit::Mute) { "mute" } else if hit == Some(media::Hit::Full) { "full" } else { "toggle" }, 0.);
                    if twice {
                        film(cx, h, n, "full", 0.);
                    }
                }
                return;
            }
            // Dragging out a selection is not a click on a link.
            let link = |d: &Dom| ancestors(d, c).into_iter().any(|n| d.tag(n) == "a" && d.attr(n, "href").is_some());
            let selected = drag == Drag::Text && clicks == 1 && link(&h.doc.borrow().d) && !h.doc.borrow().selected_text().is_empty();
            if !selected {
                click(cx, h, c, Some((m.mods, clicks, 0)));
                let (now, had) = (h.doc.borrow().d.focus, h.ui.borrow().had);
                if now != 0 && (now == c || now != had) {
                    ask_logins(h, false);
                }
                if clicks == 2 && h.doc.borrow().d.el(c).is_some() {
                    let p = props(cx, h, 0, m.mods, 2);
                    fire(cx, h, c as i64, "MouseEvent", "dblclick", true, true, Some(p));
                }
            }
        }
        1 => click(cx, h, c, Some((m.mods, 1, 1))),
        2 => {
            let p = props(cx, h, 2, m.mods, 0);
            if fire(cx, h, c as i64, "PointerEvent", "contextmenu", true, true, Some(p)) {
                let d = h.doc.borrow();
                let l = ancestors(&d.d, c);
                let link = l.iter().find(|&&n| d.d.tag(n) == "a").and_then(|&n| d.resolve(d.d.attr(n, "href")?)).map_or(String::new(), |u| u.to_string());
                let img = if d.d.tag(c) == "img" { d.imgs.status(c).3.to_string() } else { String::new() };
                h.send(Out::Menu { x: m.x, y: m.y, link, img, text: d.selected_text(), editable: editable(&d.d, d.d.focus) && d.d.focus == c });
            }
        }
        _ => {}
    }
}

pub fn wheel(cx: &Ctx, h: &Host, x: f32, y: f32, dx: f32, dy: f32, mods: Mods, smooth: bool) {
    h.arm();
    {
        let mut u = h.ui.borrow_mut();
        u.by = (0., 0.);
        if u.locked == 0 {
            u.at = (x, y);
        }
    }
    let locked = h.ui.borrow().locked;
    if locked != 0 {
        // Wheel still reaches games while locked (weapon switch), without moving the page.
        for ty in ["wheel", "mousewheel"] {
            let p = props(cx, h, 0, mods, 0);
            let _ = p.set("deltaX", dx);
            let _ = p.set("deltaY", dy);
            fire(cx, h, locked as i64, "WheelEvent", ty, true, true, Some(p));
        }
        return;
    }
    shut_logins(h);
    if h.ui.borrow().popup.is_some() {
        if let Some(p) = &mut h.ui.borrow_mut().popup {
            p.scroll(dy);
        }
        h.doc.borrow_mut().need_paint = true;
        return;
    }
    let (dx, dy) = if mods.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
    let t = target_at(h, x, y);
    if frames::wheel(h, t, Cmd::Wheel { x, y, dx, dy, mods, smooth }) {
        return;
    }
    if listens(h, "wheel") || listens(h, "mousewheel") {
        for ty in ["wheel", "mousewheel"] {
            let p = props(cx, h, 0, mods, 0);
            let _ = p.set("deltaX", dx);
            let _ = p.set("deltaY", dy);
            if !fire(cx, h, t as i64, "WheelEvent", ty, true, true, Some(p)) {
                return;
            }
        }
    }
    let mut d = h.doc.borrow_mut();
    d.flush();
    let b = d.l.hit(&d.d, x, y);
    roll(h, &mut d, b, dx, dy, smooth);
}
/// Scrolls the closest box around `b` that can still go that way.
pub fn roll(h: &Host, d: &mut Doc, mut b: BoxId, dx: f32, dy: f32, smooth: bool) {
    d.st.now = h.now() / 1000.;
    loop {
        let e = &d.l.b[b as usize];
        let (ax, ay) = if b == 0 { d.l.root_scrolls(&d.d) } else { (matches!(e.style.overflow_x, Overflow::Auto | Overflow::Scroll), matches!(e.style.overflow_y, Overflow::Auto | Overflow::Scroll)) };
        let n = if b == 0 { d.d.html() } else { e.node };
        // Continue from where a running glide is heading.
        let (sx, sy) = d.glides.get(&n).map_or(d.l.scroll_of(&d.d, b), |g| g.1);
        let to = d.l.within(b, (sx + dx, sy + dy), d.l.max_scroll(b));
        let (nx, ny) = (if ax { to.0 } else { sx }, if ay { to.1 } else { sy });
        if (nx - sx).abs() > 0.01 || (ny - sy).abs() > 0.01 {
            return d.scroll_to(n, nx, ny, Some(smooth));
        }
        if b == 0 {
            if h.within.is_some() {
                h.send(Out::Rolled { dx, dy, smooth });
            }
            return;
        }
        b = e.cp;
    }
}

// ---------------------------------------------------------------- lists

/// Which options of a list are chosen.
fn list_state(d: &Dom, n: NodeId) -> Vec<NodeId> {
    forms::options(d, n).into_iter().filter(|&o| crate::css::select::is_checked(d, o)).collect()
}
/// Chooses just the options in `to`.
fn list_set(d: &mut Doc, n: NodeId, to: &[NodeId]) {
    for o in forms::options(&d.d, n) {
        let on = to.contains(&o);
        if let Some(e) = d.d.el_mut(o).filter(|e| e.checked != Some(on)) {
            e.checked = Some(on);
            d.d.touch(o);
        }
    }
    d.d.touch(n);
    d.need_paint = true;
}
/// Those between two options that can be chosen.
fn list_span(d: &Dom, n: NodeId, a: NodeId, z: NodeId) -> Vec<NodeId> {
    let l = forms::options(d, n);
    let at = |x: NodeId| l.iter().position(|&o| o == x);
    let (Some(a), Some(z)) = (at(a), at(z)) else { return vec![] };
    l[a.min(z)..=a.max(z)].iter().copied().filter(|&o| !is_disabled(d, o)).collect()
}
fn list_down(h: &Host, n: NodeId, t: NodeId, mods: Mods) {
    let mut d = h.doc.borrow_mut();
    let o = ancestors(&d.d, t).into_iter().find(|&o| d.d.is_html(o, "option")).unwrap_or(0);
    if is_disabled(&d.d, n) || o != 0 && is_disabled(&d.d, o) {
        return;
    }
    let was = list_state(&d.d, n);
    let mut u = h.ui.borrow_mut();
    let from = if mods.shift && u.list.0 == n && d.d.el(u.list.1).is_some() { u.list.1 } else { o };
    if o != 0 {
        let many = d.d.attr(n, "multiple").is_some();
        let to = match (many, mods.ctrl || mods.meta, mods.shift) {
            (true, _, true) => list_span(&d.d, n, from, o),
            (true, true, _) if was.contains(&o) => was.iter().copied().filter(|&x| x != o).collect(),
            (true, true, _) => was.iter().copied().chain([o]).collect(),
            _ => vec![o],
        };
        list_set(&mut d, n, &to);
    }
    (u.list, u.lead) = ((n, from, was), [n, o]);
    u.drag = Drag::List(n, from);
}
/// The mouse went on while the button is down.
fn list_to(h: &Host, n: NodeId, from: NodeId, x: f32, y: f32) {
    let t = target_at(h, x, y);
    let mut d = h.doc.borrow_mut();
    let Some(o) = ancestors(&d.d, t).into_iter().find(|&o| d.d.is_html(o, "option") && forms::list_of(&d.d, o) == n && !is_disabled(&d.d, o)) else { return };
    let to = if d.d.attr(n, "multiple").is_some() && from != 0 { list_span(&d.d, n, from, o) } else { vec![o] };
    if o != from || d.d.attr(n, "multiple").is_none() {
        list_set(&mut d, n, &to);
    }
}
fn list_up(cx: &Ctx, h: &Host, n: NodeId) {
    let was = std::mem::take(&mut h.ui.borrow_mut().list.2);
    if h.doc.borrow().d.el(n).is_some() && list_state(&h.doc.borrow().d, n) != was {
        picked(cx, h, n);
    }
}

// ---------------------------------------------------------------- select popup

fn open_select(h: &Host, n: NodeId) {
    let mut d = h.doc.borrow_mut();
    if is_disabled(&d.d, n) {
        return;
    }
    d.flush();
    let p = Popup::open(&d, n);
    d.need_paint = true;
    drop(d);
    h.ui.borrow_mut().popup = p;
}
fn choose(cx: &Ctx, h: &Host, i: Option<usize>) {
    // Where several options can be chosen, the list stays open and each one is switched on or off.
    let many = {
        let mut u = h.ui.borrow_mut();
        let mut d = h.doc.borrow_mut();
        match (&mut u.popup, i) {
            (Some(p), Some(i)) if p.keys.is_empty() && d.d.attr(p.node, "multiple").is_some() => p.items.get_mut(i).filter(|i| !i.disabled).map(|it| {
                it.on = !it.on;
                if let Some(e) = d.d.el_mut(it.node) {
                    e.checked = Some(it.on);
                }
                d.d.touch(p.node);
                d.d.lay(p.node, BUILD);
                d.need_paint = true;
                p.node
            }),
            _ => None,
        }
    };
    if let Some(n) = many {
        return picked(cx, h, n);
    }
    let p = h.ui.borrow_mut().popup.take();
    h.doc.borrow_mut().need_paint = true;
    let (Some(p), Some(i)) = (p, i) else { return };
    let Some(it) = p.items.get(i).filter(|i| !i.disabled) else { return };
    if let Some(key) = p.keys.get(i) {
        let (_, code, ticket) = h.ui.borrow().field;
        return h.send(Out::Pick { ticket, url: h.doc.borrow().url.to_string(), code, key: key.clone() });
    }
    pick(cx, h, p.node, it.node);
}
fn pick(cx: &Ctx, h: &Host, sel: NodeId, opt: NodeId) {
    if opt == 0 || forms::selected_option(&h.doc.borrow().d, sel) == opt {
        return;
    }
    select_option(&mut h.doc.borrow_mut(), sel, opt);
    picked(cx, h, sel);
}
fn picked(cx: &Ctx, h: &Host, sel: NodeId) {
    tried(h, sel);
    h.s.borrow_mut().epoch += 1;
    fire(cx, h, sel as i64, "Event", "input", true, false, None);
    fire(cx, h, sel as i64, "Event", "change", true, false, None);
}
/// Returns whether the event was for the list and not for the page.
fn popup_mouse(cx: &Ctx, h: &Host, m: Mouse) -> bool {
    let hit = h.ui.borrow().popup.as_ref().map(|p| (p.hit(m.x, m.y), !p.keys.is_empty(), p.since));
    let Some(((inside, item), logins, since)) = hit else { return false };
    if logins {
        // A click that was meant for something else, just before the list appeared, chooses nothing.
        if inside && m.kind != MouseKind::Move && since.elapsed() < Duration::from_millis(400) {
            return true;
        }
        if !inside {
            if m.kind == MouseKind::Down {
                shut_logins(h);
            }
            return false;
        }
    }
    match m.kind {
        MouseKind::Move => {
            if let Some(p) = &mut h.ui.borrow_mut().popup {
                if item.is_some() && p.hover != item {
                    p.hover = item;
                    h.doc.borrow_mut().need_paint = true;
                }
            }
        }
        MouseKind::Down if !inside => choose(cx, h, None),
        MouseKind::Up if item.is_some() => choose(cx, h, item),
        _ => {}
    }
    true
}

// ---------------------------------------------------------------- logins

/// The form of a field, or everything around it, and its fields that can be filled in.
fn login_scope(d: &Doc, n: NodeId) -> (NodeId, Vec<NodeId>) {
    // Fields may be in components of their own, inside the form.
    let up = ancestors(&d.d, n);
    let top = Some(d.d.form_of(n)).filter(|f| *f != 0).or(up.iter().copied().find(|&a| d.d.is_html(a, "form"))).or(up.last().copied()).unwrap_or(n);
    let seen = |i: NodeId| {
        let b = d.l.box_of(i);
        b != 0 && d.l.b[b as usize].style.visible && d.l.bounding(&d.d, i).w > 4.
    };
    (top, forms::inputs(&d.d, top).into_iter().filter(|&i| i == n || editable(&d.d, i) && seen(i)).collect())
}

/// Asks for logins if the focus is in an empty field for signing in, or in any field if somebody wants
/// that.
pub fn ask_logins(h: &Host, asked: bool) {
    static TICKET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    // Logins belong to the site of the page or frame itself; a sandbox without an origin has none, and neither has
    // a page that its own server has put into one.
    if h.privileged || h.origin() == "null" {
        return;
    }
    let url = h.doc.borrow().url.to_string();
    let mut d = h.doc.borrow_mut();
    let n = d.d.focus;
    if n == 0 || !editable(&d.d, n) || !asked && !control_value(&d.d, n).is_empty() {
        return;
    }
    d.flush();
    let path = url.splitn(4, '/').nth(3).unwrap_or("");
    let kind = forms::login_field(&d.d, n, login_scope(&d, n).0, path);
    let Some(code) = kind.or(asked.then_some(false)) else { return };
    let ticket = TICKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    h.ui.borrow_mut().field = (n, code, ticket);
    h.send(Out::Field { ticket, url, code, asked });
}
pub fn show_logins(h: &Host, ticket: u64, head: String, rows: Vec<(String, String)>) {
    let before = h.ui.borrow().popup.as_ref().is_some_and(|p| !p.keys.is_empty());
    shut_logins(h);
    let (n, _, t) = h.ui.borrow().field;
    let mut d = h.doc.borrow_mut();
    // Without lines there is nothing to show. What was sent away meanwhile does not come back.
    if t != ticket || n == 0 || d.d.focus != n || h.ui.borrow().popup.is_some() || rows.is_empty() || h.ui.borrow().gone == ticket && !before {
        return;
    }
    d.flush();
    let p = Popup::logins(&d, n, head, rows);
    d.need_paint = true;
    drop(d);
    h.ui.borrow_mut().popup = p;
}
fn shut_logins(h: &Host) {
    let mut u = h.ui.borrow_mut();
    if u.popup.as_ref().is_some_and(|p| !p.keys.is_empty()) {
        u.popup = None;
        u.gone = u.field.2;
        h.doc.borrow_mut().need_paint = true;
    }
}
/// Types a login into the fields it was chosen for. Sending the form is left to the user.
pub fn fill(cx: &Ctx, h: &Host, f: &super::Filled) {
    h.arm();
    let (n, code, t) = std::mem::take(&mut h.ui.borrow_mut().field);
    if n == 0 || t != f.ticket || h.doc.borrow().d.el(n).is_none() || !h.doc.borrow().d.connected(n) {
        return;
    }
    let put = |n: NodeId, text: &str| {
        if text.is_empty() {
            return;
        }
        edit(cx, h, n, Some((0, usize::MAX)), text, "insertReplacementText");
        if h.doc.borrow().d.el(n).is_some() {
            fire(cx, h, n as i64, "Event", "change", true, false, None);
        }
        if h.doc.borrow().d.focus == n {
            let v = control_value(&h.doc.borrow().d, n);
            h.ui.borrow_mut().start_value = v;
        }
    };
    let fields = {
        let mut d = h.doc.borrow_mut();
        d.flush();
        login_scope(&d, n).1
    };
    if code {
        // Some pages have a box for every digit.
        let one = |i: &NodeId| h.doc.borrow().d.attr(*i, "maxlength").is_some_and(|m| m.trim() == "1");
        if one(&n) {
            let boxes: Vec<NodeId> = fields.iter().copied().skip_while(|i| *i != n).filter(one).collect();
            return boxes.into_iter().zip(f.code.chars()).for_each(|(i, c)| put(i, c.encode_utf8(&mut [0; 4])));
        }
        return put(n, &f.code);
    }
    let (user, pass) = forms::login_pair(&h.doc.borrow().d, n, &fields);
    if let Some(u) = user {
        put(u, &f.user);
    }
    if let Some(p) = pass.filter(|&p| h.doc.borrow().d.el(p).is_some()) {
        put(p, &f.pass);
        focus(cx, h, p, true, true);
    }
}

// ---------------------------------------------------------------- keyboard and editing

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn word_at(v: &[char], at: usize) -> (usize, usize) {
    if v.is_empty() {
        return (0, 0);
    }
    let i = at.min(v.len() - 1);
    let k = |c: char| if is_word(c) { 0 } else if c.is_whitespace() { 1 } else { 2 };
    let w = k(v[i]);
    let (mut a, mut z) = (i, i + 1);
    while a > 0 && k(v[a - 1]) == w {
        a -= 1;
    }
    while z < v.len() && k(v[z]) == w {
        z += 1;
    }
    (a, z)
}
/// The next place for the caret, not inside of what is one character to the reader.
fn char_step(v: &[char], mut i: usize, back: bool) -> usize {
    let glued = |i: usize| i > 0 && i < v.len() && caret::joined(|k| v[k], i);
    if back {
        i = i.saturating_sub(1);
        while glued(i) {
            i -= 1;
        }
    } else if i < v.len() {
        i += 1;
        while glued(i) {
            i += 1;
        }
    }
    i
}
pub fn word_step(v: &[char], mut i: usize, back: bool) -> usize {
    if back {
        while i > 0 && !is_word(v[i - 1]) {
            i -= 1;
        }
        while i > 0 && is_word(v[i - 1]) {
            i -= 1;
        }
    } else {
        while i < v.len() && !is_word(v[i]) {
            i += 1;
        }
        while i < v.len() && is_word(v[i]) {
            i += 1;
        }
    }
    i
}

fn key_code(k: &Key) -> u32 {
    const NAMED: [(&str, u32); 23] = [("Enter", 13), ("Tab", 9), ("Backspace", 8), ("Delete", 46), ("Escape", 27), (" ", 32), ("ArrowLeft", 37), ("ArrowUp", 38), ("ArrowRight", 39), ("ArrowDown", 40), ("Home", 36), ("End", 35), ("PageUp", 33), ("PageDown", 34), ("Insert", 45), ("Shift", 16), ("Control", 17), ("Alt", 18), ("Meta", 91), ("CapsLock", 20), ("ContextMenu", 93), ("Pause", 19), ("NumLock", 144)];
    // Signs have the number of their key, whatever else is on it.
    const SIGNS: [(&str, &str, u32); 16] = [(";:", "Semicolon", 186), ("=+", "Equal", 187), (",<", "Comma", 188), ("-_", "Minus", 189), (".>", "Period", 190), ("/?", "Slash", 191), ("`~", "Backquote", 192), ("[{", "BracketLeft", 219), ("\\|", "Backslash", 220), ("]}", "BracketRight", 221), ("'\"", "Quote", 222), ("\0", "NumpadMultiply", 106), ("\0", "NumpadAdd", 107), ("\0", "NumpadSubtract", 109), ("\0", "NumpadDecimal", 110), ("\0", "NumpadDivide", 111)];
    if let Some(n) = NAMED.iter().find(|n| n.0 == k.key) {
        return n.1;
    }
    if k.key.len() > 1 && k.key.starts_with('F') {
        return 111 + k.key[1..].parse::<u32>().unwrap_or(0);
    }
    if let Some(d) = k.code.strip_prefix("Numpad").and_then(|d| d.parse::<u32>().ok()) {
        return 96 + d;
    }
    let c = k.key.chars().next().unwrap_or('\0');
    if c.is_ascii_alphanumeric() {
        return c.to_ascii_uppercase() as u32;
    }
    if let Some(d) = k.code.strip_prefix("Digit").or(k.code.strip_prefix("Key")).and_then(|d| d.chars().next()) {
        return d as u32;
    }
    SIGNS.iter().find(|s| s.1 == k.code).or(SIGNS.iter().find(|s| s.0.contains(c) && k.code.is_empty())).map_or(0, |s| s.2)
}

/// Replaces the selection of the focused field, with `beforeinput` and `input` events.
fn edit(cx: &Ctx, h: &Host, n: NodeId, range: Option<(usize, usize)>, text: &str, kind: &str) {
    if !editable(&h.doc.borrow().d, n) {
        return;
    }
    let ev = |t: &str, c: bool| {
        let o = Object::new(cx.clone()).unwrap();
        let _ = o.set("inputType", kind);
        if !text.is_empty() {
            let _ = o.set("data", text);
        }
        fire(cx, h, n as i64, "InputEvent", t, true, c, Some(o))
    };
    if !ev("beforeinput", true) || h.doc.borrow().d.el(n).is_none() {
        return;
    }
    {
        let mut d = h.doc.borrow_mut();
        let v: Vec<char> = control_value(&d.d, n).chars().collect();
        let s = d.d.el(n).unwrap().sel;
        let (a, z) = range.unwrap_or((s.0.min(s.1), s.0.max(s.1)));
        let (a, z) = (a.min(v.len()), z.min(v.len()));
        let mut ins: Vec<char> = text.chars().filter(|c| *c != '\r').collect();
        if d.d.tag(n) == "input" {
            ins.retain(|c| *c != '\n');
            if ty(&d.d, n) == "number" {
                ins.retain(|c| c.is_ascii_digit() || "+-.eE,".contains(*c));
            }
        }
        if let Some(max) = d.d.attr(n, "maxlength").and_then(|m| m.trim().parse::<usize>().ok()) {
            ins.truncate(max.saturating_sub(v.len() - (z - a)));
        }
        if a == z && ins.is_empty() {
            return;
        }
        let mut u = h.ui.borrow_mut();
        u.note(&d, n);
        u.redo.clear();
        // Typing runs undo together.
        if !(kind == "insertText" && u.undo.last().is_some_and(|l| l.0 == n && s.1 > l.2 .1 && s.1 - l.2 .1 < 20 && s.0 == s.1)) {
            if u.undo.len() > 100 {
                u.undo.remove(0);
            }
            u.undo.push((n, v.iter().collect(), s));
        }
        let new: String = v[..a].iter().chain(&ins).chain(&v[z..]).collect();
        set_value(&mut d, n, &new);
        let at = a + ins.len();
        d.d.el_mut(n).unwrap().sel = (at, at);
        d.caret_on = true;
    }
    ev("input", false);
}

/// Takes back the last change to a field, or makes it again.
fn recall(cx: &Ctx, h: &Host, n: NodeId, back: bool) {
    if !editable(&h.doc.borrow().d, n) {
        return;
    }
    let (v, s) = {
        let mut u = h.ui.borrow_mut();
        let u = &mut *u;
        let (from, to) = if back { (&mut u.undo, &mut u.redo) } else { (&mut u.redo, &mut u.undo) };
        let Some(i) = from.iter().rposition(|l| l.0 == n) else { return };
        let (_, v, s) = from.remove(i);
        let d = h.doc.borrow();
        to.push((n, control_value(&d.d, n), d.d.el(n).map_or((0, 0), |e| e.sel)));
        (v, s)
    };
    set_value(&mut h.doc.borrow_mut(), n, &v);
    if let Some(e) = h.doc.borrow_mut().d.el_mut(n) {
        e.sel = s;
    }
    let o = Object::new(cx.clone()).unwrap();
    let _ = o.set("inputType", if back { "historyUndo" } else { "historyRedo" });
    fire(cx, h, n as i64, "InputEvent", "input", true, false, Some(o));
}

/// Moves the caret of a text field. Returns false if the key does nothing there.
fn caret_key(h: &Host, n: NodeId, k: &Key) -> bool {
    let mut d = h.doc.borrow_mut();
    d.flush();
    let v: Vec<char> = control_value(&d.d, n).chars().collect();
    let (area, secret) = (d.d.tag(n) == "textarea", ty(&d.d, n) == "password");
    let (a, c) = d.d.el(n).unwrap().sel;
    let (c, a) = (c.min(v.len()), a.min(v.len()));
    let b = d.l.field_text(n);
    let text: String = v.iter().collect();
    let byte = |i: usize| text.char_indices().nth(i).map_or(text.len(), |x| x.0) as u32;
    let (x, y, lh) = if area { d.l.caret(b, byte(c)) } else { Default::default() };
    // What is at a point of the text, which wraps.
    let at = |x: f32, y: f32| {
        let q = d.l.text_at(b, x, y) as usize;
        text.char_indices().take_while(|c| c.0 < q).count()
    };
    let row = |z: bool| {
        let q = d.l.row(b, byte(c));
        text.char_indices().take_while(|c| c.0 < if z { q.1 } else { q.0 } as usize).count()
    };
    let end = || {
        let i = row(true);
        // The end of a wrapped line is also the start of the next one, where the caret would be shown.
        if i > 0 && d.l.caret(b, byte(i)).1 > y + 0.5 { i - 1 } else { i }
    };
    let up = matches!(k.key.as_str(), "ArrowUp" | "PageUp");
    let mut goal = None;
    // In text that runs to the left, the left arrow goes on.
    let back = (k.key == "ArrowLeft") != d.l.back(b, if secret { 0 } else { byte(c) });
    let to = match k.key.as_str() {
        "ArrowLeft" | "ArrowRight" if k.mods.ctrl && secret => if back { 0 } else { v.len() },
        "ArrowLeft" | "ArrowRight" if k.mods.ctrl => word_step(&v, c, back),
        "ArrowLeft" | "ArrowRight" if a != c && !k.mods.shift => if back { a.min(c) } else { a.max(c) },
        "ArrowLeft" | "ArrowRight" => char_step(&v, c, back),
        "Home" => if area && !k.mods.ctrl { row(false) } else { 0 },
        "End" => if area && !k.mods.ctrl { end() } else { v.len() },
        "ArrowUp" | "ArrowDown" | "PageUp" | "PageDown" if area => {
            let x = h.ui.borrow().goal.filter(|g| g.0 == (n, c as u32)).map_or(x, |g| g.1);
            let far = if k.key.starts_with("Page") { (d.l.bounding(&d.d, n).h - lh).max(lh) } else { lh };
            let y = y + lh / 2. + if up { -far } else { far };
            let last = d.l.b[b as usize].inl.as_ref().and_then(|i| i.lines.last()).map_or(0., |l| l.y + l.h);
            goal = Some(x);
            if y < 0. { 0 } else if y > last { v.len() } else { at(x, y) }
        }
        "ArrowUp" => 0,
        "ArrowDown" => v.len(),
        _ => return false,
    };
    h.ui.borrow_mut().goal = goal.map(|x| ((n, to as u32), x));
    let e = d.d.el_mut(n).unwrap();
    e.sel = (if k.mods.shift { a } else { to }, to);
    d.need_paint = true;
    d.caret_on = true;
    true
}

/// Something is typed into an element with `contenteditable`; `edit.js` does the rest.
fn typed(cx: &Ctx, h: &Host, kind: &str, text: &str) {
    let host = h.host();
    h.ui.borrow_mut().note(&h.doc.borrow(), host);
    let real = || Real::some(Some(host as i64), &["beforeinput", "input"]);
    let on = h.worlds.while_real(real, || call::<_, bool>(cx, h, "typed", (host, kind, text))).unwrap_or(false);
    checkpoint(cx, h);
    if on {
        h.worlds.while_real(real, || call::<_, ()>(cx, h, "typedOn", ()));
        checkpoint(cx, h);
    }
    let mut d = h.doc.borrow_mut();
    d.caret_on = true;
    if host_of_focus(&d) != 0 {
        d.follow_caret();
    }
}
fn host_of_focus(d: &Doc) -> NodeId {
    if d.d.focus == 0 { 0 } else { caret::host_of(&d.d, d.d.focus) }
}
impl Host {
    /// The element with `contenteditable` that has the focus, or 0.
    pub fn host(&self) -> NodeId {
        host_of_focus(&self.doc.borrow())
    }
}

/// Keys in an element with `contenteditable`. Returns false for those that do nothing there.
fn host_key(cx: &Ctx, h: &Host, k: &Key, ch: bool) -> bool {
    let (ctrl, shift) = (k.mods.ctrl, k.mods.shift);
    if ch {
        typed(cx, h, "insertText", &k.key);
        return true;
    }
    if k.mods.alt || k.mods.meta {
        return false;
    }
    let kind = match k.key.as_str() {
        "Enter" if shift || ctrl => "insertLineBreak",
        "Enter" => "insertParagraph",
        "Backspace" if ctrl => "deleteWordBackward",
        "Backspace" => "deleteContentBackward",
        "Delete" if ctrl => "deleteWordForward",
        "Delete" => "deleteContentForward",
        "z" | "Z" if ctrl => if shift { "historyRedo" } else { "historyUndo" },
        "y" if ctrl => "historyRedo",
        "b" if ctrl => "formatBold",
        "i" if ctrl => "formatItalic",
        "u" if ctrl => "formatUnderline",
        _ => "",
    };
    if !kind.is_empty() {
        typed(cx, h, kind, "");
        return true;
    }
    along_text(h, h.host(), k)
}
/// Moves the caret in the text of `host`, or the end of the selection.
fn along_text(h: &Host, host: NodeId, k: &Key) -> bool {
    let (ctrl, shift) = (k.mods.ctrl, k.mods.shift);
    let mut d = h.doc.borrow_mut();
    d.flush();
    let (a, z) = d.d.sel;
    if z.0 == 0 || !d.d.contains(host, z.0) {
        return false;
    }
    let how = match k.key.as_str() {
        // In text that runs to the left, the left arrow goes on.
        "ArrowLeft" | "ArrowRight" => match (ctrl, (k.key == "ArrowLeft") != caret::turned(&d, z)) {
            (true, true) => "wordLeft",
            (true, false) => "wordRight",
            (_, true) => "left",
            _ => "right",
        },
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        "Home" => if ctrl { "start" } else { "lineStart" },
        "End" => if ctrl { "end" } else { "lineEnd" },
        _ => return false,
    };
    let goal = matches!(how, "up" | "down").then(|| h.ui.borrow().goal.filter(|g| g.0 == z).map(|g| g.1).or_else(|| caret::spot(&d, z).map(|r| r.x))).flatten();
    let to = if a != z && !shift && matches!(how, "left" | "right") {
        // The selection goes away, to that side of it.
        if (caret::cmp(&d.d, a, z) == std::cmp::Ordering::Less) == (how == "left") { a } else { z }
    } else {
        caret::step(&d, host, z, how, goal)
    };
    d.select(if shift { a } else { to }, to);
    (d.caret_on, d.need_paint) = (true, true);
    h.ui.borrow_mut().goal = goal.map(|g| (to, g));
    d.follow_caret();
    true
}

pub fn key(cx: &Ctx, h: &Host, k: Key) {
    h.arm();
    if k.down {
        h.doc.borrow_mut().d.by_mouse = false;
    }
    if k.key == "Escape" {
        if k.down && h.ui.borrow().locked != 0 {
            unlock_pointer(cx, h);
            h.ui.borrow_mut().esc_up = true;
            return;
        }
        if !k.down && h.ui.borrow().esc_up {
            h.ui.borrow_mut().esc_up = false;
            return;
        }
    }
    if frames::focused(h, Cmd::Key(k.clone())) {
        return;
    }
    let t = {
        let d = h.doc.borrow();
        if d.d.focus != 0 { d.d.focus } else if d.d.body() != 0 { d.d.body() } else { d.d.html() }
    };
    if t == 0 {
        return;
    }
    if k.down && h.ui.borrow().popup.is_some() && popup_key(cx, h, &k) {
        return;
    }
    if h.ui.borrow().carry.is_some_and(|c| c.on) {
        if k.down && k.key == "Escape" {
            put_down(cx, h, k.mods, false);
        }
        return;
    }
    let code = key_code(&k);
    let dom_code = if k.code.is_empty() { dom_code_for_key(&k.key) } else { k.code.clone() };
    let ev = |ty: &str| {
        let o = Object::new(cx.clone()).unwrap();
        let _ = o.set("key", k.key.as_str());
        let _ = o.set("code", dom_code.as_str());
        let _ = o.set("repeat", k.repeat);
        let _ = o.set("location", if dom_code.starts_with("Numpad") { 3 } else if dom_code.ends_with("Right") && k.key.len() > 2 && !k.key.starts_with("Arrow") { 2 } else { dom_code.ends_with("Left") as u32 * (!k.key.starts_with("Arrow") && k.key.len() > 2) as u32 });
        let _ = o.set("keyCode", if ty == "keypress" { k.key.chars().next().map_or(0, |c| c as u32) } else { code });
        if ty == "keypress" {
            let _ = o.set("charCode", k.key.chars().next().map_or(0, |c| c as u32));
        }
        set_mods(&o, k.mods);
        fire(cx, h, t as i64, "KeyboardEvent", ty, true, true, Some(o))
    };
    if !k.down {
        let ok = ev("keyup");
        let (tag, focused) = {
            let d = h.doc.borrow();
            (d.d.tag(t), d.d.focus == t)
        };
        let press = tag == "button" || tag == "summary" || tag == "input" && matches!(ty(&h.doc.borrow().d, t).as_str(), "checkbox" | "radio" | "button" | "submit" | "reset" | "file");
        if ok && focused && k.key == " " && press {
            click(cx, h, t, None);
        }
        return;
    }
    if !ev("keydown") {
        return;
    }
    // Handlers may have moved the focus.
    let t = {
        let d = h.doc.borrow();
        if d.d.focus != 0 { d.d.focus } else { t }
    };
    let ch = k.key.chars().count() == 1 && !k.mods.ctrl && !k.mods.meta && !k.mods.alt;
    let (field, tag) = {
        let d = h.doc.borrow();
        (d.d.focus == t && is_text_input(&d.d, t), d.d.tag(t))
    };
    if (ch || k.key == "Enter") && !ev("keypress") {
        return;
    }
    if k.mods.ctrl && !k.mods.alt {
        match k.key.to_ascii_lowercase().as_str() {
            "a" => return select_all(h),
            "c" => return copy(cx, h, false),
            "x" => return copy(cx, h, true),
            "z" if field => return recall(cx, h, t, !k.mods.shift),
            "y" if field => return recall(cx, h, t, false),
            _ => {}
        }
    }
    if k.key == "Tab" && !k.mods.ctrl && !k.mods.alt {
        return tab(cx, h, k.mods.shift);
    }
    if field {
        if ch {
            return edit(cx, h, t, None, &k.key, "insertText");
        }
        let (sel, len, v) = {
            let d = h.doc.borrow();
            let v: Vec<char> = control_value(&d.d, t).chars().collect();
            (d.d.el(t).unwrap().sel, v.len(), v)
        };
        match k.key.as_str() {
            "Backspace" | "Delete" => {
                let back = k.key == "Backspace";
                let r = if sel.0 != sel.1 {
                    None
                } else if k.mods.ctrl {
                    let w = if ty(&h.doc.borrow().d, t) != "password" { word_step(&v, sel.1.min(len), back) } else if back { 0 } else { len };
                    Some((w.min(sel.1), w.max(sel.1)))
                } else if back {
                    // An accent goes by itself, but not a part of an emoji.
                    let i = sel.1.min(len);
                    let mark = i > 0 && matches!(v[i - 1], '\u{300}'..='\u{36f}');
                    Some((if mark { i - 1 } else { char_step(&v, i, true) }, i))
                } else {
                    Some((sel.1, char_step(&v, sel.1.min(len), false)))
                };
                let word = k.mods.ctrl && sel.0 == sel.1;
                return edit(cx, h, t, r, "", if word { if back { "deleteWordBackward" } else { "deleteWordForward" } } else if back { "deleteContentBackward" } else { "deleteContentForward" });
            }
            "ArrowUp" | "ArrowDown" if ty(&h.doc.borrow().d, t) == "number" => {
                let new = {
                    let d = h.doc.borrow();
                    editable(&d.d, t).then(|| forms::Steps::of(&d.d, t).go(if k.key == "ArrowUp" { 1. } else { -1. }))
                };
                return new.into_iter().for_each(|v| step_to(cx, h, t, v));
            }
            "Enter" if tag == "textarea" => return edit(cx, h, t, None, "\n", "insertLineBreak"),
            "Enter" => {
                let changed = control_value(&h.doc.borrow().d, t) != h.ui.borrow().start_value;
                if changed {
                    h.ui.borrow_mut().start_value = control_value(&h.doc.borrow().d, t);
                    fire(cx, h, t as i64, "Event", "change", true, false, None);
                }
                return implicit_submit(cx, h, t);
            }
            _ => {
                if caret_key(h, t, &k) {
                    return;
                }
            }
        }
    }
    if h.host() != 0 && host_key(cx, h, &k, ch) {
        return;
    }
    let focused = h.doc.borrow().d.focus == t;
    if focused && tag == "input" && !(k.mods.ctrl || k.mods.alt || k.mods.meta) && other_input_key(cx, h, t, &k.key) {
        return;
    }
    match (tag, k.key.as_str()) {
        ("a" | "button" | "summary", "Enter") if focused => {
            // The user opens the link, which `click` could not tell from a script that does.
            h.ui.borrow_mut().keyed = tag == "a";
            return click(cx, h, t, None);
        }
        ("input", "Enter") if focused => {
            return match ty(&h.doc.borrow().d, t).as_str() {
                "checkbox" | "radio" | "range" => implicit_submit(cx, h, t),
                _ => click(cx, h, t, None),
            }
        }
        ("select", _) if focused && select_key(cx, h, t, &k) => return,
        (_, "Escape") => {
            if h.doc.borrow().d.pop.is_empty() || call::<_, bool>(cx, h, "popEsc", ()) != Some(true) {
                let m = dialog(&h.doc.borrow().d);
                if m != 0 {
                    call::<_, ()>(cx, h, "closeDialog", (m,));
                }
            }
            return;
        }
        ("button" | "summary", " ") => return,
        ("input", " ") => return,
        _ => {}
    }
    // What is selected on the page grows and shrinks.
    let body = {
        let d = h.doc.borrow();
        if k.mods.shift && d.d.sel.0 != d.d.sel.1 { d.d.body() } else { 0 }
    };
    if body != 0 && along_text(h, body, &k) {
        return;
    }
    if k.mods.ctrl || k.mods.alt || k.mods.meta {
        return;
    }
    let mut d = h.doc.borrow_mut();
    let page = (d.vh * 0.9).max(40.);
    let (dx, mut dy) = match k.key.as_str() {
        "ArrowDown" => (0., 60.),
        "ArrowUp" => (0., -60.),
        "ArrowRight" => (60., 0.),
        "ArrowLeft" => (-60., 0.),
        "PageDown" => (0., page),
        "PageUp" => (0., -page),
        " " => (0., if k.mods.shift { -page } else { page }),
        "Home" => (0., -1e9),
        "End" => (0., 1e9),
        _ => return,
    };
    d.flush();
    // Around the focus, or else where the page was clicked last.
    let from = if d.d.focus != 0 { t } else { h.ui.borrow().start };
    let mut n = if from != 0 && d.d.connected(from) { from } else { t };
    while n != 0 && d.l.box_of(n) == 0 {
        n = d.d.flat_parent(n);
    }
    let b = d.l.box_of(n);
    if dy.abs() == page {
        // A page of what scrolls there.
        let mut c = b;
        while c != 0 && !(matches!(d.l.b[c as usize].style.overflow_y, Overflow::Auto | Overflow::Scroll) && d.l.max_scroll(c).1 > 0.) {
            c = d.l.b[c as usize].cp;
        }
        if c != 0 {
            dy = (d.l.b[c as usize].h * 0.9).min(page).copysign(dy);
        }
    }
    roll(h, &mut d, b, dx, dy, true);
}

/// Keys that move a slider or go through a group of radio buttons.
fn other_input_key(cx: &Ctx, h: &Host, n: NodeId, key: &str) -> bool {
    let by: i32 = match key {
        "ArrowUp" | "ArrowRight" => 1,
        "ArrowDown" | "ArrowLeft" => -1,
        "PageUp" => 10,
        "PageDown" => -10,
        "Home" => -9999,
        "End" => 9999,
        _ => return false,
    };
    let kind = ty(&h.doc.borrow().d, n);
    if kind == "range" {
        let new = {
            let d = h.doc.borrow();
            let l = forms::Steps::of(&d.d, n);
            let far = ((l.hi.unwrap_or(0.) - l.lo.unwrap_or(0.)) / l.step / 10.).max(1.);
            if by.abs() > 10 { l.near(if by > 0 { f64::MAX } else { f64::MIN }) } else { l.go(if by.abs() == 10 { far * by.signum() as f64 } else { by as f64 }) }
        };
        step_to(cx, h, n, new);
        return true;
    }
    if kind != "radio" || by.abs() > 1 {
        return false;
    }
    let to = {
        let d = h.doc.borrow();
        let l: Vec<NodeId> = radios(&d.d, n).into_iter().filter(|&r| r == n || focusable(&d, r)).collect();
        let i = l.iter().position(|&r| r == n).unwrap_or(0);
        // Down and right lead to the next one.
        l[if key == "ArrowDown" || key == "ArrowRight" { i + 1 } else { i + l.len() - 1 } % l.len()]
    };
    if to != n {
        focus(cx, h, to, true, true);
        click(cx, h, to, None);
    }
    true
}

fn implicit_submit(cx: &Ctx, h: &Host, n: NodeId) {
    let (f, b) = {
        let d = h.doc.borrow();
        let f = d.d.form_of(n);
        if f == 0 {
            return;
        }
        // Controls can belong to a form that they are not in.
        let (mut b, mut fields) = (0, 0);
        let mut c = d.d.next_in(d.d.root, d.d.root);
        while c != 0 && b == 0 {
            let input = d.d.is_html(c, "input");
            if (input || d.d.is_html(c, "button")) && d.d.form_of(c) == f {
                let t = ty(&d.d, c);
                if if input { matches!(t.as_str(), "submit" | "image") } else { !matches!(t.as_str(), "button" | "reset") } {
                    b = c;
                }
                fields += (input && is_text_input(&d.d, c)) as u32;
            }
            c = d.d.next_in(c, d.d.root);
        }
        // Without a button, only a single field is enough to know that this was the last.
        if b == 0 && fields > 1 {
            return;
        }
        (f, b)
    };
    if b != 0 {
        click(cx, h, b, None);
    } else {
        submit(cx, h, f, (0, 0., 0.));
    }
}

/// All letters typed shortly after each other, this one included. A space alone does something else.
fn letters(h: &Host, k: &Key) -> Option<String> {
    if k.key.chars().count() != 1 || k.mods.ctrl || k.mods.alt || k.mods.meta {
        return None;
    }
    let mut u = h.ui.borrow_mut();
    let (l, at) = &mut u.letters;
    if at.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
        l.clear();
    }
    if l.is_empty() && k.key == " " {
        return None;
    }
    l.push_str(&k.key.to_lowercase());
    *at = Some(Instant::now());
    Some(l.clone())
}

/// Keys for a `<select>` whose list is closed.
fn select_key(cx: &Ctx, h: &Host, n: NodeId, k: &Key) -> bool {
    let found = letters(h, k);
    let rows = forms::list_rows(&h.doc.borrow().d, n);
    if rows.is_some() && (matches!(k.key.as_str(), "Enter") || k.mods.alt) {
        return false;
    }
    let many = rows.is_some() && h.doc.borrow().d.attr(n, "multiple").is_some();
    if many && k.key == "a" && k.mods.ctrl {
        let was = list_state(&h.doc.borrow().d, n);
        let all: Vec<NodeId> = { let d = h.doc.borrow(); forms::options(&d.d, n).into_iter().filter(|&o| !is_disabled(&d.d, o)).collect() };
        list_set(&mut h.doc.borrow_mut(), n, &all);
        if was != all {
            picked(cx, h, n);
        }
        return true;
    }
    if rows.is_none() && found.is_none() && matches!(k.key.as_str(), "Enter" | " ") || k.mods.alt && matches!(k.key.as_str(), "ArrowDown" | "ArrowUp") {
        open_select(h, n);
        return true;
    }
    let to = {
        let d = h.doc.borrow();
        let o: Vec<NodeId> = forms::options(&d.d, n).into_iter().filter(|&o| !is_disabled(&d.d, o) && d.d.attr(o, "hidden").is_none()).collect();
        let (all, mut at) = (forms::options(&d.d, n), forms::selected_option(&d.d, n));
        let lead = h.ui.borrow().lead;
        if many && lead[0] == n && all.contains(&lead[1]) {
            at = lead[1];
        }
        // The chosen one may be one that cannot be chosen again.
        let i = o.iter().position(|&x| x == at);
        let before = || all.iter().take_while(|&&x| x != at).filter(|x| o.contains(x)).count();
        let last = o.len().saturating_sub(1);
        let up = |by: usize| i.unwrap_or_else(before).saturating_sub(by);
        let down = |by: usize| i.map_or_else(|| if at == 0 { by - 1 } else { before() + by - 1 }, |i| i + by).min(last);
        let j = match (found, k.key.as_str()) {
            (Some(l), _) => match super::popup::ahead(&o.iter().map(|&x| forms::option_text(&d.d, x)).collect::<Vec<_>>(), i, &l) {
                Some(j) => j,
                None => return true,
            },
            _ if k.mods.ctrl || k.mods.alt || k.mods.meta => return false,
            (_, "ArrowDown" | "ArrowRight") => down(1),
            (_, "ArrowUp" | "ArrowLeft") => up(1),
            (_, "PageDown") => down(10),
            (_, "PageUp") => up(10),
            (_, "Home") => 0,
            (_, "End") => last,
            _ => return false,
        };
        o.get(j).copied().unwrap_or(0)
    };
    if rows.is_some() {
        if many && to != 0 {
            let was = list_state(&h.doc.borrow().d, n);
            let from = { let u = h.ui.borrow(); if k.mods.shift && u.list.0 == n && u.list.1 != 0 { u.list.1 } else { to } };
            let l = list_span(&h.doc.borrow().d, n, from, to);
            list_set(&mut h.doc.borrow_mut(), n, &l);
            {
                let mut u = h.ui.borrow_mut();
                (u.list, u.lead) = ((n, from, vec![]), [n, to]);
            }
            if was != l {
                picked(cx, h, n);
            }
        } else {
            pick(cx, h, n, to);
        }
        h.doc.borrow_mut().scroll_into_view(to, "nearest", "nearest", Some(false));
        return true;
    }
    pick(cx, h, n, to);
    true
}

/// Returns whether the key was for the list and not for the page.
fn popup_key(cx: &Ctx, h: &Host, k: &Key) -> bool {
    let found = if h.ui.borrow().popup.as_ref().is_some_and(|p| p.keys.is_empty()) { letters(h, k) } else { None };
    let mut u = h.ui.borrow_mut();
    let Some(p) = &mut u.popup else { return false };
    if !p.keys.is_empty() && !(matches!(k.key.as_str(), "ArrowDown" | "ArrowUp" | "Escape") || k.key == "Enter" && p.hover.is_some()) {
        // Somebody types: the list goes away.
        drop(u);
        if !matches!(k.key.as_str(), "Shift" | "Control" | "Alt" | "Meta") {
            shut_logins(h);
        }
        return false;
    }
    let done = match k.key.as_str() {
        "ArrowDown" => {
            p.step(1);
            None
        }
        "ArrowUp" => {
            p.step(-1);
            None
        }
        _ if found.is_some() => {
            p.find(&found.unwrap());
            None
        }
        "PageDown" | "PageUp" => {
            (0..10).for_each(|_| p.step(if k.key == "PageDown" { 1 } else { -1 }));
            None
        }
        "Home" | "End" => {
            p.hover = None;
            p.step(if k.key == "Home" { 1 } else { -1 });
            None
        }
        "Enter" | " " => Some(p.hover),
        "Escape" | "Tab" => Some(None),
        _ => None,
    };
    drop(u);
    h.doc.borrow_mut().need_paint = true;
    if let Some(i) = done {
        choose(cx, h, i);
    }
    true
}

// ---------------------------------------------------------------- clipboard

pub fn select_all(h: &Host) {
    let mut d = h.doc.borrow_mut();
    d.flush();
    let f = d.d.focus;
    d.need_paint = true;
    if f != 0 && is_text_input(&d.d, f) {
        let n = control_value(&d.d, f).chars().count();
        d.d.el_mut(f).unwrap().sel = (0, n);
        return;
    }
    let host = caret::host_of(&d.d, f);
    if host != 0 {
        let z = caret::len(&d.d, host);
        return d.select((host, 0), (host, z));
    }
    let (mut a, mut z) = (0, 0);
    let mut n = d.d.next_in(d.d.root, d.d.root);
    while n != 0 {
        let b = d.l.box_of(n);
        if b != 0 && matches!(d.l.b[b as usize].kind, BoxKind::Text(_)) {
            if a == 0 {
                a = n;
            }
            z = n;
        }
        n = d.d.next_in(n, d.d.root);
    }
    d.select((a, 0), (z, u32::MAX));
}
pub fn copy(cx: &Ctx, h: &Host, cut: bool) {
    let (t, text) = {
        let d = h.doc.borrow();
        (if d.d.focus != 0 { d.d.focus } else { d.d.body() }, d.selected_text())
    };
    let ty = if cut { "cut" } else { "copy" };
    let own = h.worlds.while_real(|| Real::some(Some(t as i64), &[ty]), || call::<_, Option<String>>(cx, h, "clip", (t, ty, text.as_str()))).flatten();
    if let Some(s) = own {
        return h.send(Out::Copy(s));
    }
    if text.is_empty() || cut && h.host() == 0 && !editable(&h.doc.borrow().d, t) {
        return;
    }
    h.send(Out::Copy(text));
    if cut && h.host() != 0 {
        typed(cx, h, "deleteByCut", "");
    } else if cut {
        edit(cx, h, t, None, "", "deleteByCut");
    }
}
pub fn paste(cx: &Ctx, h: &Host, text: &str, files: &[crate::given::Picked]) {
    h.arm();
    let t = {
        let d = h.doc.borrow();
        if d.d.focus != 0 { d.d.focus } else { d.d.body() }
    };
    let files = super::files::values(cx, h, files).unwrap_or_default();
    let send = || h.worlds.while_real(|| Real::some(Some(t as i64), &["paste"]), || call::<_, Option<String>>(cx, h, "clip", (t, "paste", text, files))).flatten();
    if t == 0 || send().is_some() || text.is_empty() {
        return;
    }
    if h.host() != 0 {
        typed(cx, h, "insertFromPaste", text);
    } else if is_text_input(&h.doc.borrow().d, t) {
        // A field has one line: words stay apart.
        let area = h.doc.borrow().d.tag(t) == "textarea";
        let line = if area { text.to_string() } else { text.trim_end_matches(['\r', '\n']).replace("\r\n", " ").replace(['\r', '\n'], " ") };
        edit(cx, h, t, None, &line, "insertFromPaste");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn words() {
        let v: Vec<char> = "ab cd-e  f".chars().collect();
        assert_eq!((word_at(&v, 1), word_at(&v, 3), word_at(&v, 5), word_at(&v, 99)), ((0, 2), (3, 5), (5, 6), (9, 10)));
        let v: Vec<char> = "a👍🏽e\u{301}🇸🇪🇳🇴".chars().collect();
        assert_eq!([1, 3, 5, 7, 9].map(|i| (char_step(&v, i, true), char_step(&v, i, false))), [(0, 3), (1, 5), (3, 7), (5, 9), (7, 9)]);
        let k = |key: &str, code: &str| key_code(&Key { key: key.into(), code: code.into(), ..Default::default() });
        assert_eq!([k("a", "KeyQ"), k("!", "Digit1"), k("ö", "Semicolon"), k("?", "Slash"), k("5", "Numpad5"), k("ф", "KeyA"), k("F5", "F5"), k("[", "")], [65, 49, 186, 191, 101, 65, 116, 219]);
        let v: Vec<char> = "ab cd-e  f".chars().collect();
        let l: Vec<char> = "ab cd\nef gh\n".chars().collect();
        assert_eq!((around_in(&l, 4, 3, false), around_in(&l, 7, 3, false), around_in(&l, 7, 2, false), around_in(&l, 7, 2, true)), ((0, 6), (6, 12), (6, 8), (0, 12)));
        assert_eq!((word_step(&v, 5, true), word_step(&v, 0, false), word_step(&v, 5, false)), (3, 2, 7));
    }
    /// A page that was busy hears of the pointer once, but of all the places that it was at. And what is to be ticked
    /// is no text that somebody begins to select.
    #[test]
    fn nothing_of_the_pointer_is_lost() {
        crate::page::worlds::tests::page("<body style='margin:0'><input type=checkbox style='position:absolute;left:100px;top:100px;width:20px;height:20px;margin:0'><p style='position:absolute;left:0;top:200px;margin:0'>text</p>", |js, said| {
            js.cx.with(|cx| {
                let h = &js.host;
                let to = |kind, x: f32, y: f32| Mouse { kind, x, y, on: (x + 5., y + 50.), button: 0, mods: Mods::default() };
                cx.eval::<(), _>("for (const t of ['pointerrawupdate', 'pointermove', 'mousemove', 'selectstart', 'click']) addEventListener(t, e => {
                    const l = e.getCoalescedEvents ? e.getCoalescedEvents() : [], v = e => [e.clientX, e.clientY, e.screenX, e.screenY, e.movementX, e.movementY].join();
                    console.log(e.type + ' ' + e.target.nodeName + (e.type === 'mousemove' ? ' ' + v(e) : '') + l.map(c => ' ' + v(c) + (c !== e && c.isTrusted && c instanceof PointerEvent && c.target === e.target && c.type === e.type && !c.bubbles && !c.getCoalescedEvents().length ? '' : '!')).join(''));
                })").unwrap();
                mouse(&cx, h, to(MouseKind::Move, 10., 10.));
                h.ui.borrow_mut().passed(to(MouseKind::Move, 30., 11.));
                h.ui.borrow_mut().passed(to(MouseKind::Move, 60., 80.));
                mouse(&cx, h, to(MouseKind::Move, 105., 106.));
                for (x, y) in [(105., 106.), (5., 205.)] {
                    mouse(&cx, h, to(MouseKind::Down, x, y));
                    mouse(&cx, h, to(MouseKind::Up, x, y));
                }
            });
            let l = ["10,10,15,60,10,10", "30,11,35,61,20,1 60,80,65,130,30,69 105,106,110,156,45,26"];
            let moved = |to: &str, l: &str, sum: &str| ["pointerrawupdate", "pointermove"].map(|t| format!("log: {t} {to} {l}")).into_iter().chain([format!("log: mousemove {to} {sum}")]).collect::<Vec<_>>();
            let want = [moved("BODY", l[0], l[0]), moved("INPUT", l[1], "105,106,110,156,95,96"), vec!["log: click INPUT".into(), "log: selectstart P".into(), "log: click P".into()]].concat();
            assert_eq!(said(), want);
        });
    }

    #[test]
    fn pointer_lock_deltas_and_codes() {
        assert_eq!(locked_delta((100., 200.), (130., 180.)), (30., -20.));
        assert_eq!(locked_delta((10., 10.), (4., 19.)), (-6., 9.));
        assert_eq!([0, 1, 2, 3, 4].map(button_bit), [1, 4, 2, 8, 16]);
        assert_eq!(button_bit(9), 0);
        let c = |k| dom_code_for_key(k);
        assert_eq!([c("w"), c("W"), c("a"), c("s"), c("d"), c("1"), c(" ")], ["KeyW", "KeyW", "KeyA", "KeyS", "KeyD", "Digit1", "Space"]);
        assert_eq!([c("Shift"), c("Control"), c("Alt"), c("Meta"), c("ArrowUp"), c("Enter")], ["ShiftLeft", "ControlLeft", "AltLeft", "MetaLeft", "ArrowUp", "Enter"]);
        assert_eq!(c("ShiftLeft"), "ShiftLeft");
        assert_eq!(c("é"), "");
        assert_eq!(c("F12"), "F12");
    }
}
