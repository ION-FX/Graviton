//! What a page shows at the moment. The page's thread puts every frame here, and players put their
//! pictures into the last one by themselves: a video has to go on while scripts keep the page busy.
use super::{Frame, Out, Part, Sink};
use crate::gfx::list::{Kept, List, Scroll};
use crate::gfx::{damage::Item, Bitmap, IRect};
use crate::media::player::Shown;
use crate::util::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

/// What the last frame showed.
pub struct Drawn {
    pub view: IRect,
    /// Colour below everything.
    pub blank: u32,
    pub items: Vec<Item>,
    pub scrolls: Vec<Scroll>,
    /// The operations, as long as videos and pictures that move change some of them.
    pub list: Option<List>,
}

/// The number of a player, and its picture in the list.
pub type Pic = (u32, Arc<Bitmap>);

#[derive(Default)]
pub struct Set {
    pub drawn: Option<Drawn>,
    pub kept: Arc<Kept>,
    /// Fading groups of the last frame.
    pub fading: HashSet<u64>,
    pub films: Vec<Pic>,
    out: Option<Sink>,
    spare: Vec<Arc<Bitmap>>,
    /// How many pictures players have shown, and what that took.
    pub count: (u32, std::time::Duration),
    /// The same for frames of pictures that move.
    pub moves: (u32, std::time::Duration),
}
impl Set {
    /// Draws parts of a list.
    pub fn draw(&mut self, list: &mut List, areas: &[IRect]) -> Vec<Part> {
        if !areas.is_empty() {
            list.prepare(areas, &mut self.kept, &mut self.fading);
        }
        let out = list.draw(areas, &self.kept, &self.films, &mut self.spare);
        // While a video plays, bitmaps of the same size are needed again and again.
        let own = |b: &Arc<Bitmap>| b.px.len() > 60_000 && !self.films.iter().any(|f| Arc::ptr_eq(&f.1, b));
        self.spare.splice(0..0, out.iter().map(|p| p.1.clone()).filter(own));
        self.spare.truncate(if self.films.is_empty() { 0 } else { 3 });
        out.into_iter().map(|(r, bm)| Part { x: r.x0, y: r.y0, bm }).collect()
    }

    /// Puts a new picture of a player into the last frame, without looking at the rest of the page
    /// again. False if that is not possible.
    fn film(&mut self, no: u32, new: &Shown) -> bool {
        let t = Instant::now();
        let (Some(out), Some(mut d)) = (self.out.clone(), self.drawn.take()) else { return false };
        let i = self.films.iter().position(|f| f.0 == no && (f.1.w, f.1.h) == (new.bm.w, new.bm.h));
        let (Some(i), Some(mut list)) = (i, d.list.take()) else {
            self.drawn = Some(d);
            return false;
        };
        if !Arc::ptr_eq(&self.films[i].1, &new.bm) {
            let old = std::mem::replace(&mut self.films[i].1, new.bm.clone());
            self.change(&mut d, &mut list, &[(old, new.bm.clone())], &out, Some((new.pts, new.due)));
            self.count = (self.count.0 + 1, self.count.1 + t.elapsed());
        }
        d.list = Some(list);
        self.drawn = Some(d);
        true
    }
    /// Puts pictures in the place of others of the same size, and sends what that changes. Returns in
    /// how many places they were.
    fn change(&mut self, d: &mut Drawn, list: &mut List, new: &[(Arc<Bitmap>, Arc<Bitmap>)], out: &Sink, film: Option<(i64, Instant)>) -> usize {
        let n = list.swap(new);
        list.again(&self.kept);
        let areas: Vec<IRect> = crate::gfx::damage::compare(&d.items, &list.items).iter().map(|r| r.and(&d.view)).filter(|r| !r.is_empty()).collect();
        let parts = self.draw(list, &areas);
        d.items = std::mem::take(&mut list.items);
        if !parts.is_empty() {
            out(Out::Frame(Frame { size: (d.view.x1, d.view.y1), full: areas.first() == Some(&d.view), moved: None, parts, hole: None, over: vec![], dim: 0., film }));
        }
        n
    }
}

#[derive(Default)]
pub struct Stage(Mutex<Set>);
impl Stage {
    pub fn lock(&self) -> MutexGuard<'_, Set> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// From now on players may send frames. The page's own frames must be sent while this is locked.
    pub fn open(&self, out: Sink) {
        self.lock().out = Some(out);
    }
    /// The page is gone or cannot be seen.
    pub fn clear(&self) {
        let mut s = self.lock();
        (s.drawn, s.films, s.spare) = (None, vec![], vec![]);
    }
    pub fn close(&self) {
        *self.lock() = Set::default();
    }
    /// Shows a picture unless the page is painting, which must not hold up a player.
    pub fn show(&self, no: u32, new: &Shown) -> bool {
        match self.0.try_lock() {
            Ok(mut s) => s.film(no, new),
            Err(_) => false,
        }
    }
    /// Puts the next frames of pictures into the last frame of the page. Returns in how many places.
    pub fn swap(&self, new: &[(Arc<Bitmap>, Arc<Bitmap>)]) -> usize {
        let mut s = self.lock();
        let (t, out) = (Instant::now(), s.out.clone());
        let Some(mut d) = s.drawn.take() else { return 0 };
        let mut n = 0;
        if let (Some(out), Some(mut list)) = (out, d.list.take()) {
            n = s.change(&mut d, &mut list, new, &out, None);
            s.moves = (s.moves.0 + 1, s.moves.1 + t.elapsed());
            d.list = Some(list);
        }
        s.drawn = Some(d);
        n
    }
    /// The same for the page's thread.
    pub fn show_late(&self, no: u32, new: &Shown) -> bool {
        self.lock().film(no, new)
    }
}
