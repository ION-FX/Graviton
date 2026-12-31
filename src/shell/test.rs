//! `graviton --ui`: the whole browser without a display, driven by a list of actions. Used for
//! tests and screenshots.
use super::*;
use crate::gfx::image::encode_png;
use crate::gfx::Bitmap;
use std::sync::Mutex;

#[derive(Default)]
struct Shown {
    px: Bitmap,
    title: String,
    clip: String,
    frames: usize,
    cursor: String,
    /// The number of the last notice.
    notice: u16,
    /// Pointer lock holds the cursor hidden until the page or user releases it.
    locked: bool,
    /// The size before the window filled the screen.
    small: Option<(i32, i32)>,
    /// For the timeline: when the picture changed, and the sums of the colours in its squares.
    film: Vec<(Instant, Vec<[u32; 3]>)>,
}
/// Side of those squares.
const SQUARE: i32 = 20;
fn squares(b: &Bitmap, old: Option<&Vec<[u32; 3]>>, part: IRect) -> Vec<[u32; 3]> {
    let (w, h) = (b.w / SQUARE, b.h / SQUARE);
    let mut v = old.filter(|o| o.len() == (w * h) as usize).cloned().unwrap_or_else(|| vec![[0; 3]; (w * h) as usize]);
    for y in part.y0 / SQUARE..((part.y1 + SQUARE - 1) / SQUARE).min(h) {
        for x in part.x0 / SQUARE..((part.x1 + SQUARE - 1) / SQUARE).min(w) {
            let mut s = [0; 3];
            for r in y * SQUARE..(y + 1) * SQUARE {
                let at = (r * b.w + x * SQUARE) as usize;
                b.px[at..at + SQUARE as usize].iter().for_each(|p| (0..3).for_each(|i| s[i] += p >> (8 * i) & 255));
            }
            v[(y * w + x) as usize] = s;
        }
    }
    v
}
/// Prints when what happened while the page loaded, and how much of the last picture was there.
fn timeline(film: &[(Instant, Vec<[u32; 3]>)]) {
    let marks = crate::util::marks();
    let Some(t0) = marks.iter().find(|m| m.1 == "go").map(|m| m.0) else { return };
    let ms = |t: Instant| t.saturating_duration_since(t0).as_millis();
    let last = |w: &str| marks.iter().rev().find(|m| m.1 == w).map_or("-".into(), |m| ms(m.0).to_string());
    let Some((_, end)) = film.last() else { return };
    let differ = |a: &Vec<[u32; 3]>, b: &Vec<[u32; 3]>| if a.len() != b.len() { f64::MAX } else { a.iter().zip(b).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 5 * (SQUARE * SQUARE) as u32)).count() as f64 };
    let gap = |a: &Vec<[u32; 3]>| differ(a, end);
    let from = film.iter().rev().find(|f| f.0 <= t0).map_or(f64::MAX, |f| gap(&f.1)).min(end.len() as f64).max(1.);
    let seen: Vec<(u128, f64)> = film.iter().filter(|f| f.0 > t0).map(|f| (ms(f.0), 1. - (gap(&f.1) / from).min(1.))).collect();
    let when = |p: f64| seen.iter().rposition(|s| s.1 < p).map_or(seen.first(), |i| seen.get(i + 1)).map_or("-".into(), |s| s.0.to_string());
    let (mut index, mut at) = (0., (0, 0.));
    for s in &seen {
        index += (s.0 - at.0) as f64 * (1. - at.1);
        at = *s;
    }
    // Something of the new page itself.
    let new = marks.iter().rev().find(|m| m.1 == "committed").map_or(t0, |m| m.0);
    let old = film.iter().rev().find(|f| f.0 <= new).map(|f| &f.1);
    let first = film.iter().find(|f| f.0 > new && old.is_none_or(|o| differ(o, &f.1) > end.len() as f64 * 0.02)).map_or("-".into(), |f| ms(f.0).to_string());
    println!("timeline: committed {} first {first} half {} most {} DOMContentLoaded {} load {} | speed index {index:.0}", last("committed"), when(0.5), when(0.85), last("DOMContentLoaded"), last("load"));
}
/// The last is the size of the screen that the window can fill.
struct Memory(Arc<Mutex<Shown>>, Sender<Ev>, (i32, i32));

impl Window for Memory {
    fn buffer(&mut self, w: i32, h: i32) -> &mut [u32] {
        let mut s = self.0.lock().unwrap();
        if (s.px.w, s.px.h) != (w, h) {
            s.px = Bitmap::new(w, h);
        }
        let (p, n) = (s.px.px.as_mut_ptr(), s.px.px.len());
        // SAFETY: only `run` looks at the pixels, on this same thread and never while the
        // browser is composing.
        unsafe { std::slice::from_raw_parts_mut(p, n) }
    }
    fn present(&mut self, parts: &[IRect]) {
        let mut s = self.0.lock().unwrap();
        s.frames += 1;
        if crate::util::TIMELINE.load(std::sync::atomic::Ordering::Relaxed) {
            let mut v = s.film.last().map(|f| f.1.clone());
            for r in parts {
                v = Some(squares(&s.px, v.as_ref(), *r));
            }
            s.film.extend(v.map(|v| (Instant::now(), v)));
        }
    }
    fn title(&mut self, t: &str) {
        self.0.lock().unwrap().title = t.into();
    }
    fn cursor(&mut self, c: Cursor, e: Option<Edge>) {
        let mut s = self.0.lock().unwrap();
        if !s.locked {
            s.cursor = e.map_or_else(|| format!("{c:?}"), |e| format!("{e:?}"));
        }
    }
    fn mouse_lock(&mut self, on: bool) {
        let mut s = self.0.lock().unwrap();
        s.locked = on;
        s.cursor = if on { "None".into() } else { "Default".into() };
    }
    fn minimize(&mut self) {}
    fn toggle_max(&mut self) {}
    fn fullscreen(&mut self, on: bool) {
        let mut s = self.0.lock().unwrap();
        let size = if on { self.2 } else { s.small.unwrap_or(self.2) };
        s.small = on.then_some((s.px.w, s.px.h));
        let _ = self.1.send(Ev::Win(WinEv::Fullscreen(on)));
        let _ = self.1.send(Ev::Win(WinEv::Size(size.0, size.1)));
    }
    fn raise(&mut self) {}
    fn notice(&mut self, c: &super::notice::Card) -> bool {
        println!("notice {}: {} | {} | {}{}", c.no, c.from, c.what.title, c.what.body, if c.what.icon.is_empty() { "" } else { " | icon" });
        self.0.lock().unwrap().notice = c.no;
        self.1.send(Ev::Win(WinEv::Notice(c.no, super::notice::Deed::Shown))).is_ok()
    }
    fn hide_notice(&mut self, no: u16) {
        println!("notice {no} is taken away");
    }
    fn grab(&mut self, _: Edge) {}
    fn dragged(&mut self, ok: bool) {
        println!("dragged: {}", if ok { "yes" } else { "no" });
    }
    fn copy(&mut self, t: &str) {
        self.0.lock().unwrap().clip = t.into();
    }
    fn paste(&mut self) {
        let _ = self.1.send(Ev::Win(WinEv::Paste(self.0.lock().unwrap().clip.clone())));
    }
}

/// `key` and physical `code` for a `--do key:NAME` argument such as `w`, `Space` or `ShiftLeft`.
fn key_code_for(k: &str) -> (String, String) {
    let named = match k {
        "Space" | "space" => Some((" ", "Space")),
        "ShiftLeft" => Some(("Shift", "ShiftLeft")),
        "ShiftRight" => Some(("Shift", "ShiftRight")),
        "ControlLeft" => Some(("Control", "ControlLeft")),
        "ControlRight" => Some(("Control", "ControlRight")),
        _ => None,
    };
    if let Some((key, code)) = named {
        return (key.into(), code.into());
    }
    let mut cs = k.chars();
    let code = match (cs.next(), cs.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => format!("Key{}", c.to_ascii_uppercase()),
        (Some(c), None) if c.is_ascii_digit() => format!("Digit{c}"),
        _ => k.into(),
    };
    (k.into(), code)
}

pub fn run(a: &[String], start: Start) -> i32 {    let dir = start.dir.clone();
    let val = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let size = |s: &str| s.split_once('x').and_then(|(w, h)| Some((w.parse::<i32>().ok()?, h.parse::<i32>().ok()?)));
    let scale = val("--scale").and_then(|s| s.parse().ok()).unwrap_or(1.);
    let _ = std::fs::create_dir_all(&dir);
    // Pictures are saved where the command line says.
    let shots = a.iter().filter_map(|x| std::path::absolute(x.strip_prefix("shot:")?).ok()?.parent().map(PathBuf::from)).collect();
    let guests = exts::guests(&start.exts);
    if let Err(e) = close_in(&start, false, shots, || Ok(())) {
        eprintln!("{e}");
        return 1;
    }
    #[cfg(windows)]
    let start = Start { locked: start.locked && outside::works(&dir), ..start };
    crate::util::TIMELINE.store(a.iter().any(|x| x == "--timeline"), std::sync::atomic::Ordering::Relaxed);
    let (tx, rx) = channel();
    let shown = Arc::new(Mutex::new(Shown::default()));
    let screen = val("--screen").and_then(|s| size(&s)).unwrap_or((1920, 1080));
    let win = Memory(shown.clone(), tx.clone(), screen);
    let mut b = Browser::new(Box::new(win), tx.clone(), rx, Options { dir, size: val("--size").and_then(|s| size(&s)).unwrap_or((1400, 880)), scale, screen, urls: start.urls, apart: start.locked, headless: true, guests });
    let ms = |n: u64| Some(Instant::now() + Duration::from_millis(n));
    b.run(ms(700));
    for (i, x) in a.iter().enumerate() {
        if x != "--do" {
            continue;
        }
        let Some((kind, arg)) = a.get(i + 1).and_then(|x| x.split_once(':')) else { continue };
        let n: Vec<f32> = arg.split(',').filter_map(|v| v.parse().ok()).collect();
        let at = |i: usize| n.get(i).copied().unwrap_or(0.);
        let send = |e| {
            let _ = tx.send(Ev::Win(e));
        };
        let mouse = |kind, button| send(WinEv::Mouse { kind, x: at(0), y: at(1), button, mods: Mods::default() });
        let press = |k: &str| {
            // `ctrl+shift+t`
            let mut m = Mods::default();
            let mut key = k;
            while let Some((p, r)) = key.split_once('+').filter(|(_, r)| !r.is_empty()) {
                match p {
                    "ctrl" => m.ctrl = true,
                    "shift" => m.shift = true,
                    "alt" => m.alt = true,
                    _ => break,
                }
                key = r;
            }
            for down in [true, false] {
                let (key, code) = key_code_for(key);
                send(WinEv::Key(Key { down, key, code, mods: m, repeat: false }));
            }
        };
        let mut settle = 300;
        match kind {
            "move" => mouse(MouseKind::Move, 0),
            "down" => mouse(MouseKind::Down, 0),
            "up" => mouse(MouseKind::Up, 0),
            "click" | "rclick" | "mclick" => {
                let k = ["click", "mclick", "rclick"].iter().position(|x| *x == kind).unwrap() as u8;
                mouse(MouseKind::Move, 0);
                mouse(MouseKind::Down, k);
                mouse(MouseKind::Up, k);
            }
            "scroll" => send(WinEv::Wheel { x: at(0), y: at(1), dx: 0., dy: at(2), mods: Mods::default() }),
            "type" => arg.chars().for_each(|c| press(&c.to_string())),
            "key" => press(arg),
            "size" => {
                if let Some((w, h)) = size(arg) {
                    send(WinEv::Size(w, h));
                }
            }
            // Files from another program: `drop:X,Y,FILE,FILE`, or `drag` without letting go. `clip` pastes a picture.
            "drag" | "drop" => {
                let uris: Vec<String> = arg.split(',').skip(2).map(|p| p.bytes().fold("file://".to_string(), |s, b| if b.is_ascii_alphanumeric() || b == b'/' { s + &(b as char).to_string() } else { format!("{s}%{b:02X}") })).collect();
                send(WinEv::Drag(give::Guest::Over { x: at(0), y: at(1), names: give::names(&uris) }));
                b.run(ms(300));
                if kind == "drop" {
                    send(WinEv::Drag(give::Guest::Drop { uris }));
                }
            }
            "clip" => send(WinEv::Clip { text: String::new(), uris: vec![], png: std::fs::read(arg).ok() }),
            "wait" => settle = arg.parse().unwrap_or(500),
            // What the user does with the last notice: `click` or `close`.
            "notice" => {
                let no = shown.lock().unwrap().notice;
                send(WinEv::Notice(no, if arg == "click" { super::notice::Deed::Clicked } else { super::notice::Deed::Closed }));
            }
            // Runs script in the interface or in the active page; prints `eval` results.
            "ui" => b.ui.send(Cmd::Eval(arg.into())),
            "page" => b.send(Cmd::Eval(arg.into())),
            "shot" => {
                if let Err(e) = std::fs::write(arg, encode_png(&shown.lock().unwrap().px)) {
                    eprintln!("{arg}: {e}");
                }
                settle = 0;
            }
            // Everything drawn piece by piece must look like a complete repaint.
            "check" => {
                let old = shown.lock().unwrap().px.clone();
                send(WinEv::Hidden(true));
                send(WinEv::Hidden(false));
                b.run(ms(900));
                let new = shown.lock().unwrap().px.clone();
                let far = |a: u32, b: u32| (0..4).map(|i| (a >> (8 * i) & 255).abs_diff(b >> (8 * i) & 255)).max().unwrap();
                let (mut n, mut max, mut area) = (0, 0, IRect::default());
                for (i, d) in old.px.iter().zip(&new.px).map(|(a, b)| far(*a, *b)).enumerate().filter(|d| d.1 > 2) {
                    let (x, y) = (i as i32 % old.w, i as i32 / old.w);
                    (n, max, area) = (n + 1, max.max(d), area.or(&IRect { x0: x, y0: y, x1: x + 1, y1: y + 1 }));
                }
                println!("check {arg}: {n} pixels differ by up to {max} in {area:?}");
                settle = 0;
            }
            // Which cursor shows up along a line: `x0,x1,step,y`.
            "sweep" => {
                let (mut x, mut last) = (at(0), String::new());
                print!("sweep y={}:", at(3));
                while x < at(1) {
                    send(WinEv::Mouse { kind: MouseKind::Move, x, y: at(3), button: 0, mods: Mods::default() });
                    b.run(ms(40));
                    let c = shown.lock().unwrap().cursor.clone();
                    if c != last {
                        print!(" {c}@{x}");
                        last = c;
                    }
                    x += at(2).max(1.);
                }
                println!();
                settle = 0;
            }
            "cursor" => {
                println!("cursor {arg}: {}", shown.lock().unwrap().cursor);
                settle = 0;
            }
            "uimem" => {
                b.ui.send(Cmd::Mem);
                settle = 300;
            }
            "mem" => {
                b.tabs.iter().filter(|t| t.id == b.active).for_each(|t| if let Some(h) = &t.live { h.send(Cmd::Mem) });
                settle = 300;
            }
            "verify" => {
                b.tabs.iter().filter(|t| t.id == b.active).for_each(|t| if let Some(h) = &t.live { h.send(Cmd::Verify) });
                settle = 600;
            }
            "state" => {
                let s = shown.lock().unwrap();
                println!("title={:?} clip={:?} frames={} rss={:.0}MB focus={:?} cursor={}", s.title, s.clip, s.frames, used_mb(), b.focus, s.cursor);
                b.tabs.iter().for_each(|t| println!("  tab {} {:?} {} live={} active={}", t.id, t.title, t.url, t.live.is_some(), t.id == b.active));
                settle = 0;
            }
            // The extensions, and what they have said.
            "exts" => {
                for x in b.exts.hub.list().as_arr() {
                    println!("  extension {} {:?} {} on={} runs={} {}", x.s("id"), x.s("name"), x.s("version"), x.b("on"), x.b("runs"), x.s("trouble"));
                    b.exts.hub.lines(x.s("id")).as_arr().iter().for_each(|l| println!("    {}: {}", l.s("level"), l.s("text")));
                }
                settle = 0;
            }
            _ => eprintln!("unknown action {kind}"),
        }
        b.run(ms(settle));
        if b.quit {
            break;
        }
    }
    b.shut_down();
    timeline(&shown.lock().unwrap().film);
    0
}
