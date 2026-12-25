//! The allocator of the program. Blocks come from the same kind of heap that the scripts of a page
//! have (`quickjs-heap.h`), of which all threads share one. In front of it every thread keeps a
//! few free blocks of each size, so that most calls need no lock.
//!
//! Compared with the C library: blocks have no header and are rounded to 8 instead of 16 bytes,
//! large ones do not leave holes, and all that is free can be returned to the system.
//! `GRAVITON_LOG=malloc` uses the C library instead, for tools that watch its calls.
use rquickjs::qjs;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

const SIZES: [u16; 44] = [
    8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 96, 104, 112, 120, 128, 144, 160, 176, 192, 208, 224, 240, 256, 288, 320, 352, 384, 416, 448, 480, 512, 640, 768, 896, 1024, 1280, 1536, 1792, 2048,
    2560, 3072, 3584, 4096,
];
const N: usize = SIZES.len();
const LARGEST: usize = SIZES[N - 1] as usize;

/// Free blocks of one size, each with the address of the next one.
#[derive(Clone, Copy)]
struct List {
    first: *mut u8,
    n: u32,
    /// More are returned. 0 if there is no list (yet).
    most: u32,
}
struct Cache {
    lists: UnsafeCell<[List; N]>,
    state: Cell<State>,
}
#[derive(Clone, Copy, PartialEq)]
enum State {
    New,
    On,
    /// The thread is about to end, or the C library does the work.
    Off,
}
thread_local! {
    static CACHE: Cache = const { Cache { lists: UnsafeCell::new([List { first: null_mut(), n: 0, most: 0 }; N]), state: Cell::new(State::New) } };
    static END: End = const { End };
}
struct End;
impl Drop for End {
    fn drop(&mut self) {
        CACHE.with(|c| {
            c.state.set(State::Off);
            empty(c, true);
        });
    }
}

/// Whether the C library is used: 0 unknown, 1 no, 2 yes.
static PLAIN: AtomicU8 = AtomicU8::new(0);

fn plain() -> bool {
    match PLAIN.load(Relaxed) {
        0 => {
            // Must not allocate.
            let v = unsafe { getenv(c"GRAVITON_LOG".as_ptr()) };
            let on = unsafe { qjs::JS_HostIsPlain() } || !v.is_null() && unsafe { std::ffi::CStr::from_ptr(v) }.to_bytes() == b"malloc";
            PLAIN.store(1 + on as u8, Relaxed);
            on
        }
        n => n == 2,
    }
}
extern "C" {
    fn getenv(name: *const std::ffi::c_char) -> *const std::ffi::c_char;
}

/// The place in `SIZES` for a block, or `N` if it is too large.
#[inline(always)]
fn class(l: Layout) -> usize {
    let (size, align) = (l.size(), l.align());
    let size = if align > 8 { (size + align - 1) & !(align - 1) } else { size };
    if size > LARGEST || align > LARGEST {
        return N;
    }
    let s = size.max(1) - 1;
    let mut i = match s {
        0..128 => s / 8,
        128..256 => s / 16 + 8,
        256..512 => s / 32 + 16,
        512..1024 => s / 128 + 28,
        1024..2048 => s / 256 + 32,
        _ => s / 512 + 36,
    };
    if align > 16 {
        while SIZES[i] as usize % align != 0 {
            i += 1;
        }
    }
    i
}

/// Gets blocks from the shared heap: returns one and keeps the others.
#[cold]
#[inline(never)]
fn refill(c: &Cache, i: usize, align: usize) -> *mut u8 {
    if plain() {
        // The whole size, as `realloc` counts on it.
        return unsafe { System.alloc(Layout::from_size_align_unchecked(SIZES[i] as usize, align)) };
    }
    if c.state.get() == State::New {
        c.state.set(State::On);
        let l = unsafe { &mut *c.lists.get() };
        for (l, size) in l.iter_mut().zip(SIZES) {
            l.most = 2 * batch(size);
        }
        // This may allocate, and find that there are lists now.
        let _ = END.try_with(|_| ());
        let l = unsafe { &mut (*c.lists.get())[i] };
        if !l.first.is_null() {
            return pop(l);
        }
    }
    unsafe {
        if c.state.get() == State::Off {
            let mut one = null_mut();
            qjs::JS_HostTake(i as u32, 1, &mut one);
            return one;
        }
        let l = &mut (*c.lists.get())[i];
        l.n = qjs::JS_HostTake(i as u32, batch(SIZES[i]), &mut l.first);
        if l.n == 0 { null_mut() } else { pop(l) }
    }
}

/// How many blocks change hands at once.
const fn batch(size: u16) -> u32 {
    let n = 2048 / size as u32;
    if n > 32 { 32 } else if n < 2 { 2 } else { n }
}

#[inline(always)]
fn pop(l: &mut List) -> *mut u8 {
    let p = l.first;
    l.first = unsafe { *(p as *mut *mut u8) };
    l.n -= 1;
    p
}

/// A block for which there is no room in the list.
#[cold]
#[inline(never)]
unsafe fn give(c: &Cache, i: usize, p: *mut u8) {
    if plain() {
        return System.dealloc(p, Layout::from_size_align_unchecked(SIZES[i] as usize, 16));
    }
    let l = &mut (*c.lists.get())[i];
    if l.most == 0 {
        *(p as *mut *mut u8) = null_mut();
        return qjs::JS_HostGive(p, 1);
    }
    // The older half goes.
    let mut last = p;
    *(p as *mut *mut u8) = l.first;
    for _ in 0..l.most / 2 {
        last = *(last as *mut *mut u8);
    }
    let old = std::mem::replace(&mut *(last as *mut *mut u8), null_mut());
    l.first = p;
    let n = l.n - l.most / 2;
    l.n = l.most / 2 + 1;
    qjs::JS_HostGive(old, n);
}

/// Returns the blocks that this thread keeps to the shared heap.
fn empty(c: &Cache, end: bool) {
    let l = unsafe { &mut *c.lists.get() };
    for l in l {
        let (first, n) = (std::mem::replace(&mut l.first, null_mut()), std::mem::take(&mut l.n));
        if end {
            l.most = 0;
        }
        if n > 0 {
            unsafe { qjs::JS_HostGive(first, n) }
        }
    }
}

/// Returns the free memory of this heap to the system.
pub fn trim() {
    CACHE.with(|c| empty(c, false));
    unsafe { qjs::JS_HostTrim() }
}

pub struct Heap;

unsafe impl GlobalAlloc for Heap {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let i = class(l);
        if i == N {
            return large(l, false);
        }
        CACHE.with(|c| {
            let list = &mut (*c.lists.get())[i];
            if list.first.is_null() { refill(c, i, l.align()) } else { pop(list) }
        })
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let i = class(l);
        if i == N {
            return free_large(p, l);
        }
        CACHE.with(|c| {
            let l = &mut (*c.lists.get())[i];
            if l.n >= l.most {
                return give(c, i, p);
            }
            *(p as *mut *mut u8) = l.first;
            l.first = p;
            l.n += 1;
        })
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if class(l) == N {
            return large(l, true);
        }
        let p = self.alloc(l);
        if !p.is_null() {
            p.write_bytes(0, l.size());
        }
        p
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let new = Layout::from_size_align_unchecked(size, l.align());
        let (i, j) = (class(l), class(new));
        if i == j && i < N {
            return p;
        }
        if i == j {
            if plain() || l.align() > LARGEST {
                return System.realloc(p, l, size);
            }
            return qjs::JS_HostResize(p, size);
        }
        let q = self.alloc(new);
        if !q.is_null() {
            q.copy_from_nonoverlapping(p, l.size().min(size));
            self.dealloc(p, l);
        }
        q
    }
}

/// Blocks with pages of their own.
#[cold]
unsafe fn large(l: Layout, zero: bool) -> *mut u8 {
    if plain() || l.align() > LARGEST {
        return if zero { System.alloc_zeroed(l) } else { System.alloc(l) };
    }
    qjs::JS_HostLarge(l.size(), zero)
}

#[cold]
unsafe fn free_large(p: *mut u8, l: Layout) {
    if plain() || l.align() > LARGEST {
        return System.dealloc(p, l);
    }
    qjs::JS_HostFreeLarge(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match() {
        for (i, s) in SIZES.iter().enumerate() {
            assert_eq!(unsafe { qjs::JS_HostSize(i as u32) }, *s as usize);
        }
        for a in [1usize, 2, 4, 8, 16, 32, 64, 256, 4096] {
            for size in 1..5000 {
                let i = class(Layout::from_size_align(size, a).unwrap());
                assert!(i == N && size.next_multiple_of(a) > LARGEST || SIZES[i] as usize >= size && SIZES[i] as usize % a.min(8) == 0 && (a <= 8 || SIZES[i] as usize % a == 0), "{size} {a} {i}");
            }
        }
    }

    #[test]
    fn blocks_are_kept_apart() {
        let work = |seed: u32| {
            move || {
                let mut r = seed;
                let mut rnd = move |n: usize| {
                    r ^= r << 13;
                    r ^= r >> 17;
                    r ^= r << 5;
                    r as usize % n
                };
                let mut l: Vec<(*mut u8, Layout, u8)> = vec![];
                let check = |b: &(*mut u8, Layout, u8), n: usize| assert!(unsafe { std::slice::from_raw_parts(b.0, n) }.iter().all(|x| *x == b.2));
                for k in 0..60_000 {
                    if l.len() < 300 || rnd(2) == 0 && l.len() < 3000 {
                        let size = match rnd(100) { 0..80 => rnd(200), 80..97 => rnd(5000), 97..99 => rnd(100_000), _ => rnd(1_500_000) }.max(1);
                        let a = Layout::from_size_align(size, 1 << if rnd(4) == 0 { rnd(8) } else { rnd(4) }).unwrap();
                        let (p, zero) = unsafe { if k % 5 == 0 { (std::alloc::alloc_zeroed(a), true) } else { (std::alloc::alloc(a), false) } };
                        assert!(!p.is_null() && p as usize % a.align() == 0);
                        if zero {
                            check(&(p, a, 0), size);
                        }
                        unsafe { p.write_bytes(k as u8, size) };
                        l.push((p, a, k as u8));
                    } else {
                        let i = rnd(l.len());
                        let b = l.swap_remove(i);
                        check(&b, b.1.size());
                        if rnd(4) == 0 {
                            let n = (rnd(3 * b.1.size()) + 1).min(2_000_000);
                            let p = unsafe { std::alloc::realloc(b.0, b.1, n) };
                            let c = (p, Layout::from_size_align(n, b.1.align()).unwrap(), b.2);
                            assert!(p as usize % b.1.align() == 0);
                            check(&c, n.min(b.1.size()));
                            unsafe { p.write_bytes(b.2, n) };
                            l.push(c);
                        } else {
                            unsafe { std::alloc::dealloc(b.0, b.1) };
                        }
                    }
                    if k % 20_000 == 0 {
                        trim();
                    }
                }
                // Another thread frees the rest.
                l.into_iter().map(|b| (b.0 as usize, b.1, b.2)).collect::<Vec<_>>()
            }
        };
        let t: Vec<_> = (1..5).map(|i| std::thread::spawn(work(i * 7919))).collect();
        for t in t {
            for (p, l, x) in t.join().unwrap() {
                assert!(unsafe { std::slice::from_raw_parts(p as *const u8, l.size()) }.iter().all(|b| *b == x));
                unsafe { std::alloc::dealloc(p as *mut u8, l) };
            }
        }
    }
}
