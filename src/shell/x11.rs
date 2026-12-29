//! The X11 window: a frameless toplevel that shows a shared-memory buffer. On Wayland it runs
//! through XWayland. A thread of its own waits for events and translates them.
use super::give::{names, Guest};
use super::{Edge, Ev, WinEv, Window};
use crate::css::style::Cursor;
use crate::gfx::IRect;
use crate::page::input::{Key, Mods, MouseKind};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::cursor::Handle as Cursors;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::CURRENT_TIME;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        WM_PROTOCOLS, WM_DELETE_WINDOW, WM_CHANGE_STATE, WM_STATE, _NET_WM_PING, _NET_WM_NAME, _NET_WM_PID, _NET_WM_ICON, _NET_WM_STATE,
        _NET_WM_STATE_MAXIMIZED_VERT, _NET_WM_STATE_MAXIMIZED_HORZ, _NET_WM_STATE_HIDDEN, _NET_WM_STATE_FULLSCREEN, _NET_WM_MOVERESIZE, _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_NORMAL, _NET_ACTIVE_WINDOW, _MOTIF_WM_HINTS, UTF8_STRING, CLIPBOARD, TARGETS, INCR, GRAVITON_CLIP, URIS: b"text/uri-list", PNG: b"image/png",
        XdndAware, XdndEnter, XdndPosition, XdndStatus, XdndLeave, XdndDrop, XdndFinished, XdndSelection, XdndTypeList, XdndActionCopy, GRAVITON_DRAG,
    }
}

/// So long may another program take to answer, each time it is asked for what is on the clipboard. What comes
/// later is dropped: the user may be in another page by then.
const LATE: Duration = Duration::from_secs(5);

/// What the window and its event thread both use.
struct Shared {
    conn: RustConnection,
    win: u32,
    root: u32,
    a: Atoms,
    /// Time stamp of the last input and its position on the screen.
    time: AtomicU32,
    at: Mutex<(i16, i16)>,
    /// Text this program put on the clipboard.
    clip: Mutex<String>,
    /// When the last piece of a large text from another program came, until all are there.
    piece: Mutex<Option<Instant>>,
    /// Whether the clipboard has been asked for since the event thread looked last.
    anew: AtomicBool,
    /// The window that files are dragged from.
    guest: AtomicU32,
    /// Whether the pointer is locked for a page: hidden, grabbed and recentered.
    locked: AtomicBool,
    lock_geo: Mutex<LockGeo>,
}

/// Geometry for recentering a locked pointer without counting our own warps as motion.
#[derive(Clone, Copy, Default)]
struct LockGeo {
    /// Root position of the pointer when lock began (anchor before the first warp).
    px_root: i32,
    py_root: i32,
    /// Center of the window in root and window coordinates.
    cx_root: i32,
    cy_root: i32,
    cx_loc: f32,
    cy_loc: f32,
    /// Window-local anchor for the continuous virtual position sent to the browser.
    ax_loc: f32,
    ay_loc: f32,
}

pub struct X11 {
    s: Arc<Shared>,
    gc: u32,
    depth: u8,
    shm: bool,
    buf: Buffer,
    cursors: Option<Cursors>,
    loaded: HashMap<&'static str, u32>,
    shown: Option<(Cursor, Option<Edge>)>,
}

extern "C" {
    fn memfd_create(name: *const std::ffi::c_char, flags: u32) -> i32;
    fn ftruncate(fd: i32, len: i64) -> i32;
    fn mmap(at: *mut std::ffi::c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut std::ffi::c_void;
    fn munmap(at: *mut std::ffi::c_void, len: usize) -> i32;
}

/// Pixels of the window, shared with the X server where possible.
enum Buffer {
    None,
    Shared { seg: u32, px: *mut u32, w: i32, h: i32, cap: usize },
    Own { px: Vec<u32>, w: i32, h: i32 },
}

/// The line to the X server, the number of the screen, and the settings of the desktop.
pub struct Display(RustConnection, usize, Option<x11rb::resource_manager::Database>);
/// Everything that needs files of the user: the key to the display, and settings.
pub fn connect() -> Result<Display, String> {
    let (conn, n) = RustConnection::connect(None).map_err(|x| format!("cannot open a window: {x}"))?;
    let db = x11rb::resource_manager::new_from_default(&conn).ok();
    Ok(Display(conn, n, db))
}

/// Opens the window; returns it with its size, the scale of the desktop, and the size of the monitor.
pub fn open(Display(conn, n, db): Display, tx: Sender<Ev>) -> Result<(X11, (i32, i32), f32, (i32, i32)), String> {
    let e = |e: &dyn std::fmt::Display| format!("cannot open a window: {e}");
    let screen = conn.setup().roots[n].clone();
    let a = Atoms::new(&conn).map_err(|x| e(&x))?.reply().map_err(|x| e(&x))?;
    // 24-bit colour in the usual byte order is all that is supported.
    let vis = screen.allowed_depths.iter().filter(|d| d.depth == 24).flat_map(|d| d.visuals.iter().map(|v| (24u8, v))).find(|(_, v)| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xff0000 && v.blue_mask == 0xff);
    let (depth, vis) = vis.ok_or("cannot open a window: the display has no 24-bit colour")?;
    let dpi = db.as_ref().and_then(|d| d.get_value::<f32>("Xft.dpi", "").ok().flatten()).unwrap_or(96.);
    let scale = std::env::var("GRAVITON_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or((dpi / 96. * 4.).round() / 4.).clamp(0.5, 4.);
    let (sw, sh) = (screen.width_in_pixels as i32, screen.height_in_pixels as i32);
    // With several monitors the screen is all of them together.
    let main = conn.randr_get_monitors(screen.root, true).ok().and_then(|c| c.reply().ok()).and_then(|r| r.monitors.iter().max_by_key(|m| m.primary).map(|m| (m.width as i32, m.height as i32)));
    let main = main.filter(|m| m.0 > 0 && m.1 > 0).unwrap_or((sw, sh));
    let (w, h) = (((1400. * scale) as i32).min(sw), ((880. * scale) as i32).min(sh));
    let run = || -> Result<(u32, u32), x11rb::errors::ReplyOrIdError> {
        let map = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, map, screen.root, vis.visual_id)?;
        let win = conn.generate_id()?;
        let mask = EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::LEAVE_WINDOW | EventMask::FOCUS_CHANGE | EventMask::STRUCTURE_NOTIFY | EventMask::EXPOSURE | EventMask::PROPERTY_CHANGE | EventMask::VISIBILITY_CHANGE;
        let aux = CreateWindowAux::new().event_mask(mask).colormap(map).border_pixel(0).background_pixel(0x0a0d14).bit_gravity(Gravity::NORTH_WEST);
        conn.create_window(depth, win, screen.root, ((sw - w) / 2) as i16, ((sh - h) / 2) as i16, w as u16, h as u16, 0, WindowClass::INPUT_OUTPUT, vis.visual_id, &aux)?.check()?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0))?;
        conn.change_property32(PropMode::REPLACE, win, a.WM_PROTOCOLS, AtomEnum::ATOM, &[a.WM_DELETE_WINDOW, a._NET_WM_PING])?;
        conn.change_property32(PropMode::REPLACE, win, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[a._NET_WM_WINDOW_TYPE_NORMAL])?;
        conn.change_property32(PropMode::REPLACE, win, a._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()])?;
        // Files can be dropped here, by the fifth version of the rules for that.
        conn.change_property32(PropMode::REPLACE, win, a.XdndAware, AtomEnum::ATOM, &[5])?;
        // No title bar: the interface draws its own window controls.
        conn.change_property32(PropMode::REPLACE, win, a._MOTIF_WM_HINTS, a._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0])?;
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"graviton\0Graviton\0")?;
        let (minw, minh) = (((640. * scale) as i32).min(sw), ((420. * scale) as i32).min(sh));
        let hints = x11rb::properties::WmSizeHints { min_size: Some((minw, minh)), ..Default::default() };
        hints.set_normal_hints(&conn, win)?;
        conn.change_property32(PropMode::REPLACE, win, a._NET_WM_ICON, AtomEnum::CARDINAL, &[vec![64, 64], super::icon::icon(64)].concat())?;
        conn.map_window(win)?;
        conn.flush()?;
        Ok((win, gc))
    };
    let (win, gc) = run().map_err(|x| e(&x))?;
    let cursors = db.and_then(|d| Cursors::new(&conn, n, &d).ok()?.reply().ok());
    let shm = conn.shm_query_version().ok().and_then(|c| c.reply().ok()).is_some_and(|v| (v.major_version, v.minor_version) >= (1, 2));
    let s = Arc::new(Shared { root: screen.root, conn, win, a, time: AtomicU32::new(CURRENT_TIME), at: Mutex::new((0, 0)), clip: Mutex::default(), piece: Mutex::default(), anew: AtomicBool::new(false), guest: AtomicU32::new(0), locked: AtomicBool::new(false), lock_geo: Mutex::new(LockGeo::default()) });
    let t = s.clone();
    std::thread::Builder::new().name("x11".into()).stack_size(512 << 10).spawn(move || Reader::new(t, tx).run()).map_err(|x| e(&x))?;
    Ok((X11 { s, gc, depth, shm, buf: Buffer::None, cursors, loaded: HashMap::new(), shown: None }, (w, h), scale, main))
}

impl X11 {
    fn free(&mut self) {
        if let Buffer::Shared { seg, px, cap, .. } = std::mem::replace(&mut self.buf, Buffer::None) {
            let _ = self.s.conn.shm_detach(seg);
            // SAFETY: `px` was mapped with this length and no slice of it is alive.
            unsafe { munmap(px.cast(), cap) };
        }
    }
    /// Memory both this program and the server can see. Fails for remote displays.
    fn share(&self, w: i32, h: i32) -> Option<Buffer> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let cap = (w as usize * h as usize * 4).next_multiple_of(4096).max(4096);
        // SAFETY: plain system calls; every result is checked before it is used.
        let (fd, px) = unsafe {
            let fd = memfd_create(c"graviton".as_ptr(), 1);
            if fd < 0 {
                return None;
            }
            let fd = OwnedFd::from_raw_fd(fd);
            if ftruncate(fd.as_raw_fd(), cap as i64) != 0 {
                return None;
            }
            let p = mmap(std::ptr::null_mut(), cap, 3, 1, fd.as_raw_fd(), 0);
            if p as isize == -1 {
                return None;
            }
            (fd, p.cast::<u32>())
        };
        let c = &self.s.conn;
        let ok = c.generate_id().ok().filter(|&seg| c.shm_attach_fd(seg, fd, false).is_ok_and(|k| k.check().is_ok()));
        match ok {
            Some(seg) => Some(Buffer::Shared { seg, px, w, h, cap }),
            None => {
                // SAFETY: mapped above and not handed out.
                unsafe { munmap(px.cast(), cap) };
                None
            }
        }
    }
    fn message(&self, to: u32, ty: u32, data: [u32; 5]) {
        let m = ClientMessageEvent::new(32, self.s.win, ty, data);
        let _ = self.s.conn.send_event(false, to, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, m);
        let _ = self.s.conn.flush();
    }
    fn load(&mut self, names: &[&'static str]) -> u32 {
        for n in names {
            if let Some(c) = self.loaded.get(n) {
                return *c;
            }
            let c = self.cursors.as_ref().and_then(|h| h.load_cursor(&self.s.conn, n).ok()).unwrap_or(0);
            if c != 0 {
                self.loaded.insert(n, c);
                return c;
            }
        }
        // The theme has none of them, but every X server comes with a few shapes.
        let Some((n, i)) = names.iter().find_map(|n| CORE.iter().find(|c| c.0 == *n)) else { return 0 };
        let c = self.core(*i).unwrap_or(0);
        self.loaded.insert(n, c);
        c
    }
    fn core(&self, shape: u16) -> Option<u32> {
        let c = &self.s.conn;
        let (font, cur) = (c.generate_id().ok()?, c.generate_id().ok()?);
        c.open_font(font, b"cursor").ok()?;
        c.create_glyph_cursor(cur, font, font, shape, shape + 1, 0, 0, 0, !0, !0, !0).ok()?.check().ok()?;
        let _ = c.close_font(font);
        Some(cur)
    }
    fn invisible(&self) -> Option<u32> {
        let c = &self.s.conn;
        let (pm, cur) = (c.generate_id().ok()?, c.generate_id().ok()?);
        c.create_pixmap(1, pm, self.s.win, 1, 1).ok()?;
        let gc = c.generate_id().ok()?;
        c.create_gc(gc, pm, &CreateGCAux::new().foreground(0)).ok()?;
        c.poly_fill_rectangle(pm, gc, &[Rectangle { x: 0, y: 0, width: 1, height: 1 }]).ok()?;
        c.create_cursor(cur, pm, pm, 0, 0, 0, 0, 0, 0, 0, 0).ok()?;
        let _ = (c.free_gc(gc), c.free_pixmap(pm));
        Some(cur)
    }
}
/// Shapes of the X server's own cursor font.
const CORE: &[(&str, u16)] = &[
    ("hand2", 60), ("hand1", 58), ("xterm", 152), ("left_ptr", 68), ("fleur", 52), ("X_cursor", 0), ("watch", 150), ("cross", 30), ("question_arrow", 92), ("sb_h_double_arrow", 108), ("sb_v_double_arrow", 116),
    ("top_left_corner", 134), ("top_side", 138), ("top_right_corner", 136), ("right_side", 96), ("bottom_right_corner", 14), ("bottom_side", 16), ("bottom_left_corner", 12), ("left_side", 70),
];

impl Drop for X11 {
    fn drop(&mut self) {
        self.s.set_locked(false);
        self.free();
        let _ = self.s.conn.destroy_window(self.s.win);
        let _ = self.s.conn.flush();
    }
}

impl Window for X11 {
    fn name(&self) -> String {
        format!("x11:{:x}", self.s.win)
    }
    fn buffer(&mut self, nw: i32, nh: i32) -> &mut [u32] {
        let (nw, nh) = (nw.max(1), nh.max(1));
        let same = matches!(&self.buf, Buffer::Shared { w, h, .. } | Buffer::Own { w, h, .. } if (*w, *h) == (nw, nh));
        if !same {
            self.free();
            self.buf = Some(self.shm).filter(|s| *s).and_then(|_| self.share(nw, nh)).unwrap_or_else(|| {
                self.shm = false;
                Buffer::Own { px: vec![0; nw as usize * nh as usize], w: nw, h: nh }
            });
        }
        match &mut self.buf {
            // SAFETY: the mapping holds at least w * h pixels and lives until `free`, which needs
            // `&mut self`; the server only reads it, and `present` waits until it has.
            Buffer::Shared { px, w, h, .. } => unsafe { std::slice::from_raw_parts_mut(*px, *w as usize * *h as usize) },
            Buffer::Own { px, .. } => px,
            Buffer::None => &mut [],
        }
    }
    fn present(&mut self, parts: &[IRect]) {
        let c = &self.s.conn;
        for r in parts {
            let (x, y, pw, ph) = (r.x0, r.y0, r.w(), r.h());
            match &self.buf {
                Buffer::Shared { seg, w, h, .. } => {
                    let _ = shm::put_image(c, self.s.win, self.gc, *w as u16, *h as u16, x as u16, y as u16, pw as u16, ph as u16, x as i16, y as i16, self.depth, ImageFormat::Z_PIXMAP.into(), false, *seg, 0);
                }
                Buffer::Own { px, w, .. } => {
                    // In strips that fit into one request.
                    let max = (c.maximum_request_bytes().min(1 << 20) - 64) / 4;
                    let rows = (max / pw as usize).clamp(1, ph as usize) as i32;
                    let mut r = 0;
                    while r < ph {
                        let n = rows.min(ph - r);
                        let mut d = Vec::with_capacity((pw * n * 4) as usize);
                        for l in r..r + n {
                            let i = ((y + l) * w + x) as usize;
                            px[i..i + pw as usize].iter().for_each(|p| d.extend(p.to_ne_bytes()));
                        }
                        let _ = c.put_image(ImageFormat::Z_PIXMAP, self.s.win, self.gc, pw as u16, n as u16, x as i16, (y + r) as i16, 0, self.depth, &d);
                        r += n;
                    }
                }
                Buffer::None => {}
            }
        }
        // The server must be done reading before the next frame is written.
        if !parts.is_empty() {
            let _ = c.sync();
        }
    }
    fn title(&mut self, t: &str) {
        let s = &self.s;
        let _ = s.conn.change_property8(PropMode::REPLACE, s.win, s.a._NET_WM_NAME, s.a.UTF8_STRING, t.as_bytes());
        let _ = s.conn.change_property8(PropMode::REPLACE, s.win, AtomEnum::WM_NAME, s.a.UTF8_STRING, t.as_bytes());
        let _ = s.conn.flush();
    }
    fn cursor(&mut self, c: Cursor, edge: Option<Edge>) {
        let (c, edge) = if self.s.locked.load(Ordering::Relaxed) { (Cursor::None, None) } else { (c, edge) };
        if self.shown == Some((c, edge)) {
            return;
        }
        self.shown = Some((c, edge));
        let names: &[&str] = match (edge, c) {
            (Some(e), _) => [&["nw-resize", "top_left_corner"][..], &["n-resize", "top_side"], &["ne-resize", "top_right_corner"], &["e-resize", "right_side"], &["se-resize", "bottom_right_corner"], &["s-resize", "bottom_side"], &["sw-resize", "bottom_left_corner"], &["w-resize", "left_side"]][e as usize % 8],
            (_, Cursor::Pointer) => &["pointer", "pointing_hand", "hand2", "hand1", "hand"],
            (_, Cursor::Text) => &["text", "xterm", "ibeam"],
            (_, Cursor::Move) => &["move", "fleur", "all-scroll"],
            (_, Cursor::Grab) => &["grab", "openhand", "hand1"],
            (_, Cursor::Grabbing) => &["grabbing", "closedhand", "fleur"],
            (_, Cursor::NotAllowed) => &["not-allowed", "crossed_circle", "X_cursor"],
            (_, Cursor::ColResize) => &["col-resize", "sb_h_double_arrow"],
            (_, Cursor::RowResize) => &["row-resize", "sb_v_double_arrow"],
            (_, Cursor::Wait) => &["wait", "watch"],
            (_, Cursor::Crosshair) => &["crosshair", "cross"],
            (_, Cursor::Help) => &["help", "question_arrow"],
            _ => &["default", "left_ptr"],
        };
        let id = if c == Cursor::None && edge.is_none() {
            match self.loaded.get("none") {
                Some(c) => *c,
                None => {
                    let i = self.invisible().unwrap_or(0);
                    self.loaded.insert("none", i);
                    i
                }
            }
        } else {
            self.load(names)
        };
        let _ = self.s.conn.change_window_attributes(self.s.win, &ChangeWindowAttributesAux::new().cursor(id));
        let _ = self.s.conn.flush();
    }
    fn minimize(&mut self) {
        self.message(self.s.root, self.s.a.WM_CHANGE_STATE, [3, 0, 0, 0, 0]);
    }
    fn toggle_max(&mut self) {
        let a = &self.s.a;
        self.message(self.s.root, a._NET_WM_STATE, [2, a._NET_WM_STATE_MAXIMIZED_VERT, a._NET_WM_STATE_MAXIMIZED_HORZ, 1, 0]);
    }
    fn fullscreen(&mut self, on: bool) {
        let a = &self.s.a;
        self.message(self.s.root, a._NET_WM_STATE, [on as u32, a._NET_WM_STATE_FULLSCREEN, 0, 1, 0]);
    }
    fn mouse_lock(&mut self, on: bool) {
        self.s.set_locked(on);
        self.shown = None;
        if on {
            self.cursor(Cursor::None, None);
        } else {
            self.cursor(Cursor::Default, None);
        }
    }
    fn raise(&mut self) {
        let _ = self.s.conn.map_window(self.s.win);
        self.message(self.s.root, self.s.a._NET_ACTIVE_WINDOW, [1, self.s.time.load(Ordering::Relaxed), 0, 0, 0]);
    }
    fn grab(&mut self, e: Edge) {
        let at = *self.s.at.lock().unwrap();
        // The window manager cannot take the pointer while this window holds it.
        let _ = self.s.conn.ungrab_pointer(self.s.time.load(Ordering::Relaxed));
        self.message(self.s.root, self.s.a._NET_WM_MOVERESIZE, [at.0 as u32, at.1 as u32, e as u32, 1, 1]);
    }
    fn copy(&mut self, text: &str) {
        *self.s.clip.lock().unwrap() = text.into();
        let _ = self.s.conn.set_selection_owner(self.s.win, self.s.a.CLIPBOARD, self.s.time.load(Ordering::Relaxed));
        let _ = self.s.conn.flush();
    }
    fn paste(&mut self) {
        let a = &self.s.a;
        // Two at a time would get mixed up. The other program may have ended in the middle of it, though.
        let mut p = self.s.piece.lock().unwrap();
        if p.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        *p = Some(Instant::now());
        self.s.anew.store(true, Ordering::Relaxed);
        // First comes what there is.
        let _ = self.s.conn.convert_selection(self.s.win, a.CLIPBOARD, a.TARGETS, a.GRAVITON_CLIP, self.s.time.load(Ordering::Relaxed));
        let _ = self.s.conn.flush();
    }
    fn dragged(&mut self, ok: bool) {
        // 2 asks for every movement.
        self.s.tell_guest(self.s.a.XdndStatus, [self.s.win, 2 | ok as u32, 0, 0, if ok { self.s.a.XdndActionCopy } else { 0 }]);
    }
    fn dropped(&mut self, ok: bool) {
        self.s.tell_guest(self.s.a.XdndFinished, [self.s.win, ok as u32, if ok { self.s.a.XdndActionCopy } else { 0 }, 0, 0]);
    }
}

// ---------------------------------------------------------------- events

impl Shared {
    /// Grabs and confines the pointer and hides the cursor, or undoes that and puts the pointer back.
    fn set_locked(&self, on: bool) {
        let c = &self.conn;
        if on {
            if self.locked.swap(true, Ordering::SeqCst) {
                return;
            }
            let org = c.translate_coordinates(self.win, self.root, 0, 0).ok().and_then(|k| k.reply().ok()).map(|t| (t.dst_x as i32, t.dst_y as i32)).unwrap_or((0, 0));
            let size = c.get_geometry(self.win).ok().and_then(|k| k.reply().ok()).map(|g| (g.width as i32, g.height as i32)).unwrap_or((800, 600));
            let (cx_loc, cy_loc) = (size.0 as f32 / 2., size.1 as f32 / 2.);
            let (cx_root, cy_root) = (org.0 + size.0 / 2, org.1 + size.1 / 2);
            let pre = *self.at.lock().unwrap();
            let (px_root, py_root, ax_loc, ay_loc) = if pre.0 != 0 || pre.1 != 0 {
                (pre.0 as i32, pre.1 as i32, (pre.0 as i32 - org.0) as f32, (pre.1 as i32 - org.1) as f32)
            } else {
                (cx_root, cy_root, cx_loc, cy_loc)
            };
            *self.lock_geo.lock().unwrap() = LockGeo { px_root, py_root, cx_root, cy_root, cx_loc, cy_loc, ax_loc, ay_loc };
            if let Ok(k) = c.grab_pointer(false, self.win, EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION, GrabMode::ASYNC, GrabMode::ASYNC, self.win, 0u32, CURRENT_TIME) {
                let _ = k.reply();
            }
            let _ = c.warp_pointer(0u32, self.win, 0, 0, 0, 0, cx_loc as i16, cy_loc as i16);
            let _ = c.flush();
        } else {
            let was = self.locked.swap(false, Ordering::SeqCst);
            if !was {
                return;
            }
            let _ = c.ungrab_pointer(CURRENT_TIME);
            let g = *self.lock_geo.lock().unwrap();
            if g.ax_loc >= 0. {
                let _ = c.warp_pointer(0u32, self.win, 0, 0, 0, 0, g.ax_loc.round() as i16, g.ay_loc.round() as i16);
            }
            // Drop the invisible cursor override; the page picks its own cursor again.
            let _ = c.change_window_attributes(self.win, &ChangeWindowAttributesAux::new().cursor(0));
            let _ = c.flush();
        }
    }
    fn tell_guest(&self, ty: u32, data: [u32; 5]) {
        let to = self.guest.load(Ordering::Relaxed);
        if to != 0 {
            let _ = self.conn.send_event(false, to, EventMask::NO_EVENT, ClientMessageEvent::new(32, to, ty, data));
            let _ = self.conn.flush();
        }
    }
}

/// What the clipboard has, while it is fetched one form after the other.
#[derive(Default)]
struct Clip {
    todo: Vec<u32>,
    now: u32,
    text: String,
    uris: Vec<String>,
    png: Option<Vec<u8>>,
}
/// Files that another program drags across the window.
#[derive(Default)]
struct Dragging {
    /// Whether the list of them has been asked for, and the list.
    asked: bool,
    uris: Option<Vec<String>>,
    /// Where the pointer is on the screen.
    at: Option<(i16, i16)>,
    drop: bool,
}
/// The files of a `text/uri-list`.
fn files_in(b: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(b).lines().map(|l| l.trim_end_matches(['\r', '\0'])).filter(|l| l.starts_with("file://")).map(String::from).collect()
}

struct Reader {
    s: Arc<Shared>,
    tx: Sender<Ev>,
    /// Symbols per key, and the first key.
    syms: Vec<u32>,
    per: usize,
    first: u8,
    dead: Option<char>,
    held: Option<u8>,
    incoming: Option<Vec<u8>>,
    clip: Clip,
    drag: Option<Dragging>,
    /// Relative motion tracking while the pointer is locked.
    plock_init: bool,
    plock_root: (i32, i32),
    plock_virt: (f32, f32),
}

impl Reader {
    fn new(s: Arc<Shared>, tx: Sender<Ev>) -> Reader {
        let mut r = Reader { s, tx, syms: vec![], per: 1, first: 8, dead: None, held: None, incoming: None, clip: Clip::default(), drag: None, plock_init: false, plock_root: (0, 0), plock_virt: (0., 0.) };
        r.layout();
        r
    }
    fn layout(&mut self) {
        let (a, z) = (self.s.conn.setup().min_keycode, self.s.conn.setup().max_keycode);
        if let Some(m) = self.s.conn.get_keyboard_mapping(a, z - a + 1).ok().and_then(|c| c.reply().ok()) {
            (self.syms, self.per, self.first) = (m.keysyms, m.keysyms_per_keycode as usize, a);
        }
    }
    fn send(&self, e: WinEv) {
        let _ = self.tx.send(Ev::Win(e));
    }
    fn run(mut self) {
        let mut next = None;
        loop {
            let e = match next.take() {
                Some(e) => e,
                None => match self.s.conn.wait_for_event() {
                    Ok(e) => e,
                    // The display went away.
                    Err(_) => return self.send(WinEv::Close),
                },
            };
            // Holding a key arrives as pairs of release and press with the same time.
            if let Event::KeyRelease(r) = &e {
                next = self.s.conn.poll_for_event().ok().flatten();
                if matches!(&next, Some(Event::KeyPress(p)) if p.detail == r.detail && p.time == r.time) {
                    continue;
                }
            }
            self.event(e);
        }
    }

    fn seen(&self, time: u32, x: i16, y: i16) {
        self.s.time.store(time, Ordering::Relaxed);
        *self.s.at.lock().unwrap() = (x, y);
    }

    fn event(&mut self, e: Event) {
        let a = self.s.a;
        if matches!(&e, Event::PropertyNotify(_) | Event::SelectionNotify(_)) && self.s.anew.swap(false, Ordering::Relaxed) {
            (self.incoming, self.clip) = (None, Clip { now: a.TARGETS, ..Default::default() });
        }
        match e {
            Event::ClientMessage(e) if [a.XdndEnter, a.XdndPosition, a.XdndLeave, a.XdndDrop].contains(&e.type_) => self.dragged(e.type_, e.data.as_data32()),
            Event::SelectionNotify(e) if e.selection == a.XdndSelection => {
                let r = self.s.conn.get_property(true, self.s.win, a.GRAVITON_DRAG, AtomEnum::ANY, 0, 1 << 22).ok().and_then(|c| c.reply().ok());
                if let Some(d) = &mut self.drag {
                    d.uris = Some(r.filter(|r| e.property != 0 && r.type_ != a.INCR).map_or(vec![], |r| files_in(&r.value)));
                    self.drag_on();
                }
            }
            Event::Expose(e) if e.count == 0 => self.send(WinEv::Expose),
            Event::ConfigureNotify(e) => self.send(WinEv::Size(e.width as i32, e.height as i32)),
            Event::MapNotify(_) => self.send(WinEv::Hidden(false)),
            Event::UnmapNotify(_) => {
                if self.s.locked.load(Ordering::Relaxed) {
                    self.s.set_locked(false);
                }
                self.send(WinEv::Hidden(true))
            }
            Event::VisibilityNotify(e) => self.send(WinEv::Hidden(e.state == Visibility::FULLY_OBSCURED)),
            Event::FocusIn(e) if e.mode != NotifyMode::GRAB && e.detail != NotifyDetail::POINTER => self.send(WinEv::Focus(true)),
            Event::FocusOut(e) if e.mode != NotifyMode::GRAB && e.detail != NotifyDetail::POINTER => {
                // Whatever is released from now on, somebody else hears about it.
                self.held = None;
                if self.s.locked.load(Ordering::Relaxed) {
                    self.s.set_locked(false);
                }
                self.send(WinEv::Focus(false))
            }
            Event::MotionNotify(e) => {
                self.seen(e.time, e.root_x, e.root_y);
                if self.s.locked.load(Ordering::Relaxed) {
                    let g = *self.s.lock_geo.lock().unwrap();
                    if !self.plock_init {
                        self.plock_init = true;
                        self.plock_root = (g.px_root, g.py_root);
                        self.plock_virt = (g.ax_loc, g.ay_loc);
                    }
                    let (rx, ry) = (e.root_x as i32, e.root_y as i32);
                    // A motion at the exact warp target is our own recentering warp (or has zero
                    // remaining displacement once the pointer is there): never report it.
                    if (rx, ry) == (g.cx_root, g.cy_root) {
                        self.plock_root = (rx, ry);
                        return;
                    }
                    let (dx, dy) = (rx - self.plock_root.0, ry - self.plock_root.1);
                    self.plock_root = (rx, ry);
                    if dx != 0 || dy != 0 {
                        self.plock_virt.0 += dx as f32;
                        self.plock_virt.1 += dy as f32;
                        self.send(WinEv::Mouse { kind: MouseKind::Move, x: self.plock_virt.0, y: self.plock_virt.1, button: 0, mods: mods(e.state) });
                    }
                    // Keep the pointer in the middle so it can never reach an edge of the screen.
                    let _ = self.s.conn.warp_pointer(0u32, self.s.win, 0, 0, 0, 0, g.cx_loc as i16, g.cy_loc as i16);
                    let _ = self.s.conn.flush();
                    return;
                }
                self.plock_init = false;
                self.send(WinEv::Mouse { kind: MouseKind::Move, x: e.event_x as f32, y: e.event_y as f32, button: 0, mods: mods(e.state) });
            }
            Event::LeaveNotify(e) if e.mode == NotifyMode::NORMAL => self.send(WinEv::Mouse { kind: MouseKind::Leave, x: -1., y: -1., button: 0, mods: mods(e.state) }),
            Event::ButtonPress(e) => {
                self.seen(e.time, e.root_x, e.root_y);
                let (x, y, mods) = (e.event_x as f32, e.event_y as f32, mods(e.state));
                match e.detail {
                    4..=7 => {
                        let (dx, dy) = [(0., -100.), (0., 100.), (-100., 0.), (100., 0.)][e.detail as usize - 4];
                        self.send(WinEv::Wheel { x, y, dx, dy, mods });
                    }
                    b => self.send(WinEv::Mouse { kind: MouseKind::Down, x, y, button: button(b), mods }),
                }
            }
            Event::ButtonRelease(e) if !(4..=7).contains(&e.detail) => {
                self.seen(e.time, e.root_x, e.root_y);
                self.send(WinEv::Mouse { kind: MouseKind::Up, x: e.event_x as f32, y: e.event_y as f32, button: button(e.detail), mods: mods(e.state) });
            }
            Event::KeyPress(e) => {
                self.s.time.store(e.time, Ordering::Relaxed);
                let repeat = self.held.replace(e.detail) == Some(e.detail);
                self.key(e.detail, e.state.into(), true, repeat);
            }
            Event::KeyRelease(e) => {
                self.held = self.held.filter(|h| *h != e.detail);
                self.key(e.detail, e.state.into(), false, false);
            }
            Event::MappingNotify(_) => self.layout(),
            Event::ClientMessage(e) if e.type_ == a.WM_PROTOCOLS => {
                let d = e.data.as_data32();
                if d[0] == a.WM_DELETE_WINDOW {
                    self.send(WinEv::Close);
                } else if d[0] == a._NET_WM_PING {
                    let mut r = e;
                    r.window = self.s.root;
                    let _ = self.s.conn.send_event(false, self.s.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, r);
                    let _ = self.s.conn.flush();
                }
            }
            Event::PropertyNotify(e) if e.atom == a._NET_WM_STATE => {
                let v: Vec<u32> = self.s.conn.get_property(false, self.s.win, a._NET_WM_STATE, AtomEnum::ATOM, 0, 64).ok().and_then(|c| c.reply().ok()).and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default();
                self.send(WinEv::Maximized(v.contains(&a._NET_WM_STATE_MAXIMIZED_VERT) && v.contains(&a._NET_WM_STATE_MAXIMIZED_HORZ)));
                self.send(WinEv::Fullscreen(v.contains(&a._NET_WM_STATE_FULLSCREEN)));
                self.send(WinEv::Hidden(v.contains(&a._NET_WM_STATE_HIDDEN)));
            }
            Event::PropertyNotify(e) if e.atom == a.GRAVITON_CLIP && e.state == Property::NEW_VALUE && self.incoming.is_some() => {
                if !self.awaited() {
                    // Given up, or too late; this belongs to another one.
                    return;
                }
                // A large selection arrives in pieces; an empty one ends it.
                let (_, d) = self.take();
                *self.s.piece.lock().unwrap() = Some(Instant::now());
                if d.is_empty() {
                    let v = self.incoming.take().unwrap();
                    self.pasted(v);
                } else {
                    self.incoming.as_mut().unwrap().extend(d);
                }
            }
            Event::SelectionNotify(e) if e.property == 0 => {
                if self.awaited() {
                    self.pasted(vec![]);
                }
            }
            Event::SelectionNotify(e) if e.property == a.GRAVITON_CLIP => {
                let (ty, d) = self.take();
                if !self.awaited() {
                    return;
                }
                if ty == a.INCR {
                    self.incoming = Some(vec![]);
                    *self.s.piece.lock().unwrap() = Some(Instant::now());
                } else {
                    self.pasted(d);
                }
            }
            Event::SelectionRequest(e) => self.give(e),
            _ => {}
        }
    }

    /// Whether somebody still waits for what is on the clipboard. An answer that comes late is for nobody: it
    /// would go to the page that the user is in by now, which is not the one that was pasted into.
    fn awaited(&mut self) -> bool {
        let ok = self.s.piece.lock().unwrap().is_some_and(|t| t.elapsed() < LATE);
        if !ok {
            *self.s.piece.lock().unwrap() = None;
            (self.incoming, self.clip) = (None, Clip::default());
        }
        ok
    }
    fn take(&self) -> (u32, Vec<u8>) {
        let r = self.s.conn.get_property(true, self.s.win, self.s.a.GRAVITON_CLIP, AtomEnum::ANY, 0, 1 << 24).ok().and_then(|c| c.reply().ok());
        let _ = self.s.conn.flush();
        r.map_or((0, vec![]), |r| (r.type_, r.value))
    }
    /// One form of what is on the clipboard has come, or could not. Asks for the next, and hands over all in the end.
    fn pasted(&mut self, d: Vec<u8>) {
        let (a, c) = (self.s.a, &mut self.clip);
        match c.now {
            n if n == a.TARGETS => {
                let l: Vec<u32> = d.chunks_exact(4).map(|b| u32::from_ne_bytes(b.try_into().unwrap())).collect();
                // Not everybody has a list. Text is worth a try then.
                c.todo = [a.UTF8_STRING, a.PNG, a.URIS].into_iter().filter(|t| l.contains(t) || l.is_empty() && *t == a.UTF8_STRING).collect();
            }
            n if n == a.PNG => c.png = Some(d).filter(|d| d.starts_with(b"\x89PNG")),
            n if n == a.URIS => c.uris = files_in(&d),
            n if n == a.UTF8_STRING => c.text = String::from_utf8_lossy(&d).into_owned(),
            _ => return,
        }
        c.now = c.todo.pop().unwrap_or(0);
        if c.now != 0 {
            // The other program gets as long again for the next form.
            *self.s.piece.lock().unwrap() = Some(Instant::now());
            let _ = self.s.conn.convert_selection(self.s.win, a.CLIPBOARD, c.now, a.GRAVITON_CLIP, self.s.time.load(Ordering::Relaxed));
            let _ = self.s.conn.flush();
            return;
        }
        *self.s.piece.lock().unwrap() = None;
        let Clip { text, uris, png, .. } = std::mem::take(c);
        if !uris.is_empty() || png.is_some() {
            self.send(WinEv::Clip { text, uris, png });
        } else if !text.is_empty() {
            self.send(WinEv::Paste(text));
        }
    }

    // ---------------------------------------------------------------- files that others drag

    fn dragged(&mut self, ty: u32, d: [u32; 5]) {
        let a = self.s.a;
        if ty == a.XdndEnter {
            // There is only room for three types in here.
            let more = || self.s.conn.get_property(false, d[0], a.XdndTypeList, AtomEnum::ATOM, 0, 1024).ok()?.reply().ok()?.value32().map(|v| v.collect::<Vec<_>>());
            let l = if d[1] & 1 != 0 { more().unwrap_or_default() } else { d[2..].to_vec() };
            self.s.guest.store(d[0], Ordering::Relaxed);
            self.drag = Some(Dragging { asked: !l.contains(&a.URIS), uris: (!l.contains(&a.URIS)).then(Vec::new), ..Default::default() });
            return;
        }
        let Some(g) = self.drag.as_mut().filter(|_| self.s.guest.load(Ordering::Relaxed) == d[0]) else { return };
        if ty == a.XdndLeave {
            self.drag = None;
            return self.send(WinEv::Drag(Guest::Leave));
        }
        let time = if ty == a.XdndPosition { d[3] } else { d[2] };
        if ty == a.XdndPosition {
            g.at = Some(((d[2] >> 16) as i16, d[2] as i16));
        } else {
            g.drop = true;
        }
        if !std::mem::replace(&mut g.asked, true) {
            let _ = self.s.conn.convert_selection(self.s.win, a.XdndSelection, a.URIS, a.GRAVITON_DRAG, time);
            let _ = self.s.conn.flush();
        }
        self.drag_on();
    }
    /// Passes on what is known, once the list of files is there.
    fn drag_on(&mut self) {
        let Some(g) = self.drag.as_mut() else { return };
        let Some(uris) = &g.uris else { return };
        if let Some((x, y)) = g.at.take() {
            let p = self.s.conn.translate_coordinates(self.s.root, self.s.win, x, y).ok().and_then(|c| c.reply().ok());
            let (x, y) = p.map_or((-1., -1.), |p| (p.dst_x as f32, p.dst_y as f32));
            if uris.is_empty() {
                self.s.tell_guest(self.s.a.XdndStatus, [self.s.win, 0, 0, 0, 0]);
            } else {
                let _ = self.tx.send(Ev::Win(WinEv::Drag(Guest::Over { x, y, names: names(uris) })));
            }
        }
        if g.drop {
            let uris = self.drag.take().and_then(|g| g.uris).unwrap_or_default();
            self.send(WinEv::Drag(Guest::Drop { uris }));
        }
    }
    /// Answers another program that wants the clipboard.
    fn give(&self, e: SelectionRequestEvent) {
        let (c, a) = (&self.s.conn, &self.s.a);
        let prop = if e.property == 0 { e.target } else { e.property };
        let text = self.s.clip.lock().unwrap().clone();
        let string: u32 = AtomEnum::STRING.into();
        let ok = if e.target == a.TARGETS {
            c.change_property32(PropMode::REPLACE, e.requestor, prop, AtomEnum::ATOM, &[a.TARGETS, a.UTF8_STRING, string]).is_ok()
        } else if (e.target == a.UTF8_STRING || e.target == string) && text.len() + 64 < c.maximum_request_bytes() {
            c.change_property8(PropMode::REPLACE, e.requestor, prop, e.target, text.as_bytes()).is_ok()
        } else {
            false
        };
        let r = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: e.time, requestor: e.requestor, selection: e.selection, target: e.target, property: if ok { prop } else { 0 } };
        let _ = c.send_event(false, e.requestor, EventMask::NO_EVENT, r);
        let _ = c.flush();
    }

    // ---------------------------------------------------------------- keyboard

    fn sym(&self, code: u8, group: usize, level: usize) -> u32 {
        // Core order: two levels of two groups, then the AltGr levels.
        let i = [group * 2 + level, 4 + group * 2 + level - 2][(level > 1) as usize];
        let at = (code.saturating_sub(self.first)) as usize * self.per;
        self.syms.get(at..at + self.per).and_then(|s| s.get(i)).copied().unwrap_or(0)
    }
    fn lookup(&self, code: u8, state: u16) -> u32 {
        let (shift, lock, num, alt) = (state & 1 != 0, state & 2 != 0, state & 0x10 != 0, state & 0x80 != 0);
        let mut g = (state >> 13 & 3) as usize;
        if self.sym(code, g, 0) == 0 {
            g = 0;
        }
        if alt {
            let s = self.sym(code, g, 2 + shift as usize);
            if s != 0 {
                return s;
            }
        }
        let (lo, hi) = (self.sym(code, g, 0), self.sym(code, g, 1));
        if (0xff80..=0xffbd).contains(&hi) {
            // The keypad has digits with NumLock.
            return if num != shift { hi } else { lo };
        }
        let up = if hi == 0 { lo } else { hi };
        let letter = character(lo).is_some_and(char::is_alphabetic);
        if shift != (lock && letter) { up } else { lo }
    }

    fn key(&mut self, code: u8, state: u16, down: bool, repeat: bool) {
        let sym = self.lookup(code, state);
        let m = mods(state);
        let phys = physical(code);
        if let Some(n) = named(sym) {
            if down && !matches!(n, "Shift" | "AltGraph" | "CapsLock") {
                self.dead = None;
            }
            // The state of a modifier's own event does not include the modifier yet.
            let mut m = m;
            match n {
                "Shift" => m.shift = down,
                "Control" => m.ctrl = down,
                "Alt" => m.alt = down,
                "Meta" => m.meta = down,
                _ => {}
            }
            return self.send(WinEv::Key(Key { down, key: n.into(), code: phys.into(), mods: m, repeat }));
        }
        if let Some(d) = accent(sym) {
            self.send(WinEv::Key(Key { down, key: "Dead".into(), code: phys.into(), mods: m, repeat }));
            if down {
                // Twice the same accent types it.
                let twice = self.dead.replace(d) == Some(d);
                if twice {
                    self.dead = None;
                    self.send(WinEv::Key(Key { down, key: d.to_string(), code: phys.into(), mods: m, repeat }));
                }
            }
            return;
        }
        let Some(mut c) = character(sym) else { return };
        if (m.ctrl || m.alt) && !c.is_ascii() {
            // Shortcuts work the same with layouts that have no Latin letters.
            if let Some(l) = phys.strip_prefix("Key") {
                c = l.chars().next().unwrap().to_ascii_lowercase();
            }
        }
        if down && !m.ctrl {
            if let Some(d) = self.dead.take() {
                match compose(d, c) {
                    Some(x) => c = x,
                    None if c == ' ' => c = alone(d),
                    None => self.send(WinEv::Key(Key { down, key: alone(d).to_string(), code: String::new(), mods: m, repeat })),
                }
            }
        }
        self.send(WinEv::Key(Key { down, key: c.to_string(), code: phys.into(), mods: m, repeat }));
    }
}

fn button(b: u8) -> u8 {
    match b {
        1 => 0,
        2 => 1,
        3 => 2,
        8 => 3,
        9 => 4,
        n => n,
    }
}
fn mods(s: impl Into<u16>) -> Mods {
    let s = s.into();
    Mods { shift: s & 1 != 0, ctrl: s & 4 != 0, alt: s & 8 != 0, meta: s & 0x40 != 0 }
}

/// DOM names of keys that do not type a character.
fn named(s: u32) -> Option<&'static str> {
    Some(match s {
        0xff08 => "Backspace",
        0xff09 | 0xfe20 => "Tab",
        0xff0d | 0xff8d => "Enter",
        0xff13 => "Pause",
        0xff14 => "ScrollLock",
        0xff1b => "Escape",
        0xff50 | 0xff95 => "Home",
        0xff51 | 0xff96 => "ArrowLeft",
        0xff52 | 0xff97 => "ArrowUp",
        0xff53 | 0xff98 => "ArrowRight",
        0xff54 | 0xff99 => "ArrowDown",
        0xff55 | 0xff9a => "PageUp",
        0xff56 | 0xff9b => "PageDown",
        0xff57 | 0xff9c => "End",
        0xff9d => "Clear",
        0xff61 => "PrintScreen",
        0xff63 | 0xff9e => "Insert",
        0xff67 => "ContextMenu",
        0xff7f => "NumLock",
        0xffff | 0xff9f => "Delete",
        0xffbe..=0xffc9 => ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"][s as usize - 0xffbe],
        0xffe1 | 0xffe2 => "Shift",
        0xffe3 | 0xffe4 => "Control",
        0xffe5 => "CapsLock",
        0xffe7 | 0xffe8 | 0xffeb | 0xffec => "Meta",
        0xffe9 | 0xffea => "Alt",
        0xfe03 => "AltGraph",
        0x1008_ff26 => "BrowserBack",
        0x1008_ff27 => "BrowserForward",
        _ => return None,
    })
}

/// The character a key symbol types.
fn character(s: u32) -> Option<char> {
    // ISO 8859-2, 5 (in KOI8 order) and 7 have symbols of their own from the time before Unicode.
    const LATIN2: &str = "Ą˘Ł¤ĽŚ§¨ŠŞŤŹ\u{ad}ŽŻ°ą˛ł´ľśˇ¸šşťź˝žżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";
    const CYRILLIC: &str = "ђѓёєѕіїјљњћќґўџ№ЂЃЁЄЅІЇЈЉЊЋЌҐЎЏюабцдефгхийклмнопярстужвьызшэщчъЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";
    const GREEK: &str = "ΆΈΉΊΪ\0ΌΎΫ\0Ώ\0\0΅―\0άέήίϊΐόύϋΰώ\0\0\0\0\0ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣ\0ΤΥΦΧΨΩ\0\0\0\0\0\0\0αβγδεζηθικλμνξοπρσςτυφχψω";
    let old = |t: &str, i: u32| t.chars().nth(i as usize).filter(|c| *c != '\0');
    match s {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(s),
        0x0100_0100..=0x0110_ffff => char::from_u32(s - 0x0100_0000),
        0x1a1..=0x1ff => old(LATIN2, s - 0x1a1),
        0x6a1..=0x6ff => old(CYRILLIC, s - 0x6a1),
        0x7a1..=0x7f9 => old(GREEK, s - 0x7a1),
        0x13bc => Some('Œ'),
        0x13bd => Some('œ'),
        0x13be => Some('Ÿ'),
        0x20ac => Some('€'),
        0xaa9 => Some('—'),
        0xaaa => Some('–'),
        0xaae => Some('…'),
        0xad0 => Some('‘'),
        0xad1 => Some('’'),
        0xad2 => Some('“'),
        0xad3 => Some('”'),
        0xafe => Some('„'),
        0xffaa..=0xffaf => Some(['*', '+', ',', '-', '.', '/'][s as usize - 0xffaa]),
        0xffb0..=0xffb9 => char::from_digit(s - 0xffb0, 10),
        0xffbd => Some('='),
        0xff80 => Some(' '),
        _ => None,
    }
}

fn accent(s: u32) -> Option<char> {
    Some(match s {
        0xfe50 => '`',
        0xfe51 => '´',
        0xfe52 => '^',
        0xfe53 => '~',
        0xfe54 => '¯',
        0xfe55 => '˘',
        0xfe56 => '˙',
        0xfe57 => '¨',
        0xfe58 => '°',
        0xfe59 => '˝',
        0xfe5a => 'ˇ',
        0xfe5b => '¸',
        0xfe5c => '˛',
        _ => return None,
    })
}
/// What an accent types without a letter that it fits on: with these two, layouts write quotes.
fn alone(d: char) -> char {
    match d {
        '´' => '\'',
        '¨' => '"',
        d => d,
    }
}
fn compose(d: char, c: char) -> Option<char> {
    // Pairs of base letter and result.
    let t = match d {
        '`' => "aàeèiìoòuùnǹwẁyỳAÀEÈIÌOÒUÙNǸWẀYỲ",
        '´' => "aáeéiíoóuúyýcćlĺnńrŕsśzźgǵwẃAÁEÉIÍOÓUÚYÝCĆLĹNŃRŔSŚZŹGǴWẂ",
        '^' => "aâeêiîoôuûcĉgĝhĥjĵsŝwŵyŷAÂEÊIÎOÔUÛCĈGĜHĤJĴSŜWŴYŶ",
        '~' => "aãnñoõiĩuũyỹeẽAÃNÑOÕIĨUŨYỸEẼ",
        '¯' => "aāeēiīoōuūAĀEĒIĪOŌUŪ",
        '˘' => "aăeĕgğiĭoŏuŭAĂEĔGĞIĬOŎUŬ",
        '˙' => "cċeėgġzżiıCĊEĖGĠZŻIİ",
        '¨' => "aäeëiïoöuüyÿAÄEËIÏOÖUÜYŸ",
        '°' => "aåuůAÅUŮ",
        '˝' => "oőuűOŐUŰ",
        'ˇ' => "cčdďeělľnňrřsštťzžgǧCČDĎEĚLĽNŇRŘSŠTŤZŽGǦ",
        '¸' => "cçsşgģkķlļnņrŗtţCÇSŞGĢKĶLĻNŅRŖTŢ",
        '˛' => "aąeęiįuųoǫAĄEĘIĮUŲOǪ",
        _ => "",
    };
    let v: Vec<char> = t.chars().collect();
    v.chunks(2).find(|p| p[0] == c).map(|p| p[1])
}

/// DOM `code` of a key. Key codes are those of the kernel plus eight.
fn physical(code: u8) -> &'static str {
    const NAMES: &str = "Escape Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal Backspace Tab KeyQ KeyW KeyE KeyR KeyT KeyY KeyU KeyI KeyO KeyP BracketLeft BracketRight Enter ControlLeft KeyA KeyS KeyD KeyF KeyG KeyH KeyJ KeyK KeyL Semicolon Quote Backquote ShiftLeft Backslash KeyZ KeyX KeyC KeyV KeyB KeyN KeyM Comma Period Slash ShiftRight NumpadMultiply AltLeft Space CapsLock F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 NumLock ScrollLock Numpad7 Numpad8 Numpad9 NumpadSubtract Numpad4 Numpad5 Numpad6 NumpadAdd Numpad1 Numpad2 Numpad3 Numpad0 NumpadDecimal - - IntlBackslash F11 F12 IntlRo - - - - - - NumpadEnter ControlRight NumpadDivide PrintScreen AltRight - Home ArrowUp PageUp ArrowLeft ArrowRight End ArrowDown PageDown Insert Delete - AudioVolumeMute AudioVolumeDown AudioVolumeUp - NumpadEqual - Pause - - - - - MetaLeft MetaRight ContextMenu";
    NAMES.split(' ').nth((code as usize).wrapping_sub(9)).filter(|n| *n != "-").unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys() {
        assert_eq!((physical(9), physical(38), physical(36), physical(111), physical(119), physical(133)), ("Escape", "KeyA", "Enter", "ArrowUp", "Delete", "MetaLeft"));
        assert_eq!((character(0xe5), character(0x100_20ac), character(0x6c1), character(0x7e1), character(0x1b1)), (Some('å'), Some('€'), Some('а'), Some('α'), Some('ą')));
        assert_eq!((compose('¨', 'o'), compose('´', 'E'), compose('^', 'x')), (Some('ö'), Some('É'), None));
        assert_eq!((alone('´'), alone('^')), ('\'', '^'));
    }
}
