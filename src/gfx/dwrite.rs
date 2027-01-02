//! Letters drawn by DirectWrite, which fits them to the pixels of the screen the way other programs on Windows have
//! them. Only fonts of the system go through it: those of pages are not to reach more code than they need to.
use super::IRect;
use crate::media::av::{functions, Dl};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use ttf_parser::Tag;

type P = *mut c_void;
type Hr = i32;
#[repr(C)]
pub struct Guid(u32, u16, u16, [u8; 8]);
/// `IDWriteFactory5`, which Windows has had since 2017.
const FACTORY: Guid = Guid(0x958d_b99a, 0xbe2a, 0x4f09, [0xaf, 0x7d, 0x65, 0x18, 0x98, 0x03, 0xd1, 0xd3]);

functions!(Api {
    DWriteCreateFactory: fn(u32, *const Guid, *mut P) -> Hr;
});
#[link(name = "user32")]
extern "system" {
    fn SystemParametersInfoW(what: u32, n: u32, v: *mut c_void, how: u32) -> i32;
}

/// A counted reference to an object of Windows.
struct Com(P);
// SAFETY: the objects of DirectWrite may be used by all threads at once.
unsafe impl Send for Com {}
// SAFETY: as above.
unsafe impl Sync for Com {}
/// Calls the function at this place in an object's table. The numbers and types are those of the
/// headers of Windows, which never change them.
macro_rules! call {
    ($o:expr, $n:literal $(, $v:expr => $t:ty)*) => {{
        let p: P = $o.0;
        let f: unsafe extern "system" fn(P $(, $t)*) -> Hr = std::mem::transmute(*(*p.cast::<*const P>()).add($n));
        f(p $(, $v)*)
    }};
}
impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: never null, and this reference is given back once.
        unsafe { call!(self, 2) };
    }
}
impl Com {
    /// What `f` puts there, if it worked.
    fn made(f: impl FnOnce(*mut P) -> Hr) -> Option<Com> {
        let mut p = null_mut();
        let r = f(&mut p);
        (!p.is_null()).then(|| Com(p)).filter(|_| r >= 0)
    }
}

/// Makes all other objects, and hands them fonts that are in memory.
struct Lib {
    factory: Com,
    loader: Com,
}
fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| {
        crate::util::timed("loading DirectWrite", || {
            let f = Api::load(&[Dl::system("dwrite.dll")?])?;
            const ISOLATED: u32 = 1;
            // SAFETY: the signatures are those of the headers, and all that is made stays for good.
            unsafe {
                let factory = Com::made(|p| (f.DWriteCreateFactory)(ISOLATED, &FACTORY, p))?;
                let loader = Com::made(|p| call!(factory, 44, p => *mut P))?;
                (call!(factory, 13, loader.0 => P) >= 0).then_some(Lib { factory, loader })
            }
        })
    })
    .as_ref()
}

/// Whether the user lets letters have edges in colours, which makes them sharper on screens with red, green and blue
/// next to each other in this order.
pub fn striped() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let ask = |what| {
            let mut v = 0u32;
            // SAFETY: writes one number.
            (unsafe { SystemParametersInfoW(what, 0, (&mut v as *mut u32).cast(), 0) } != 0).then_some(v)
        };
        let (smooth, kind, order) = (ask(0x4a), ask(0x200a), ask(0x2012));
        smooth == Some(1) && kind == Some(2) && order == Some(1)
    })
}

#[repr(C)]
struct Run {
    face: P,
    size: f32,
    n: u32,
    ids: *const u16,
    advances: *const f32,
    offsets: *const c_void,
    sideways: i32,
    level: u32,
}

/// A font that DirectWrite draws.
pub struct Face {
    face: Com,
    /// Up to which sizes its makers want which kind of smoothing, and whether also from above to below.
    gasp: Vec<(u16, bool)>,
    hinted: bool,
}

impl Face {
    pub fn new(data: &'static [u8], index: u32, f: &ttf_parser::Face) -> Option<Face> {
        let l = lib()?;
        // SAFETY: as above. The bytes stay for good, so nothing has to be told when they are no longer used; whoever is
        // named as their owner only is counted.
        let face = unsafe {
            let file = Com::made(|p| call!(l.loader, 4, l.factory.0 => P, data.as_ptr() => *const u8, data.len() as u32 => u32, l.loader.0 => P, p => *mut P))?;
            let (mut ok, mut file_kind, mut kind, mut n) = (0i32, 0u32, 0u32, 0u32);
            let r = call!(file, 5, &mut ok => *mut i32, &mut file_kind => *mut u32, &mut kind => *mut u32, &mut n => *mut u32);
            if r < 0 || ok == 0 || index >= n {
                return None;
            }
            Com::made(|p| call!(l.factory, 9, kind => u32, 1 => u32, &file.0 => *const P, index => u32, 0 => u32, p => *mut P))?
        };
        let table = |t| f.raw_face().table(Tag::from_bytes(t));
        let two = |t: &[u8], at: usize| t.get(at..at + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
        // Only the second version of this table knows about smoothing in both directions.
        let gasp = table(b"gasp").filter(|t| two(t, 0) == 1).map_or(vec![], |t| (0..two(t, 2) as usize).map(|i| (two(t, 4 + i * 4), two(t, 6 + i * 4) & 8 != 0)).collect());
        Some(Face { face, gasp, hinted: table(b"fpgm").or(table(b"prep")).is_some() })
    }

    /// How much of each pixel a letter covers, or of the red, green and blue third of each one if `striped`. `sub` is how
    /// far it is to the right.
    pub fn draw(&self, id: u16, size: f32, sub: f32, striped: bool) -> Option<(IRect, Vec<u8>)> {
        let l = lib()?;
        let run = Run { face: self.face.0, size, n: 1, ids: &id, advances: &0., offsets: null(), sideways: 0, level: 0 };
        let both = match self.gasp.iter().find(|g| size.round() <= g.0 as f32) {
            Some(g) => g.1,
            None => size > 20. || !self.hinted,
        };
        let (mode, smooth, kind) = (4 + both as u32, !striped as u32, striped as u32);
        const FITTED: u32 = 2;
        // SAFETY: as above. What the run points to lives until the end of this function, and it is not kept.
        unsafe {
            let a = Com::made(|p| call!(l.factory, 30, &run => *const Run, null() => *const c_void, mode => u32, 0 => u32, FITTED => u32, smooth => u32, sub => f32, 0. => f32, p => *mut P))?;
            let mut r = [0i32; 4];
            if call!(a, 3, kind => u32, &mut r => *mut [i32; 4]) < 0 {
                return None;
            }
            let r = IRect { x0: r[0], y0: r[1], x1: r[2], y1: r[3] };
            if r.is_empty() {
                return Some((IRect::default(), vec![]));
            }
            if r.w().max(r.h()) > 4000 {
                return None;
            }
            let mut v = vec![0u8; (r.w() * r.h()) as usize * if striped { 3 } else { 1 }];
            (call!(a, 4, kind => u32, &[r.x0, r.y0, r.x1, r.y1] => *const [i32; 4], v.as_mut_ptr() => *mut u8, v.len() as u32 => u32) >= 0).then_some((r, v))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn draws_letters() {
        let data: &'static [u8] = Box::leak(std::fs::read("C:/Windows/Fonts/arial.ttf").unwrap().into());
        let f = ttf_parser::Face::parse(data, 0).unwrap();
        let (face, h) = (Face::new(data, 0, &f).unwrap(), f.glyph_index('H').unwrap().0);
        let (r, v) = face.draw(h, 16., 0., false).unwrap();
        // The crossbar fills whole rows of pixels.
        let rows: Vec<&[u8]> = v.chunks(r.w() as usize).collect();
        assert!(r.y1 == 0 && r.h() == rows.len() as i32 && rows.iter().any(|l| l[2..l.len() - 2].iter().all(|a| *a > 200)), "{r:?}");
        let (q, w) = face.draw(h, 16., 0.5, true).unwrap();
        assert!(w.len() == (q.w() * q.h() * 3) as usize && q.h() == r.h());
        assert!(face.draw(f.glyph_index(' ').unwrap().0, 16., 0., true).unwrap().1.is_empty());
        assert!(Face::new(&data[..2000], 0, &f).is_none() && Face::new(data, 7, &f).is_none());
    }
}
