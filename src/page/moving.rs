//! Pictures that move, on a page: which frame they show and until when. The same picture in several
//! places runs in step and is decoded once, one frame ahead. Those that nobody sees stand still.
use super::images::{Images, Img, State};
use super::Msg;
use crate::gfx::moving::{Plan, Reel};
use crate::dom::NodeId;
use crate::gfx::Bitmap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// They start at a multiple of this, so that many change at the same moment.
const GRID: Duration = Duration::from_millis(50);
/// What is due so soon comes along.
const JOIN: Duration = Duration::from_millis(8);
const GAP: Duration = Duration::from_millis(14);
/// Who is this late looks for the frame that belongs to the time.
const LATE: Duration = Duration::from_millis(250);
/// So many pixels may be read for that, or if there is nothing to show meanwhile. If it takes more,
/// it goes on from where it was, or starts again.
const FAR: usize = 16 << 20;
const NEAR: usize = 3 << 20;
/// Fewer pixels are not worth another thread.
const FEW: usize = 40_000;

#[derive(Clone, Copy, PartialEq)]
enum Run {
    /// It has not been seen yet.
    Idle,
    Until(Instant),
    Over,
}
/// A frame, the number of the round, when it comes, and what follows.
#[derive(Clone, Copy)]
struct Turn {
    frame: usize,
    round: u32,
    from: Instant,
    run: Run,
}
pub struct Motion {
    no: u32,
    plan: Arc<Plan>,
    /// Not here while a thread works with it.
    reel: Option<Reel>,
    busy: bool,
    /// What comes back from there is not wanted any more.
    void: bool,
    now: usize,
    round: u32,
    run: Run,
    /// The current frame in all sizes.
    shown: Vec<Arc<Bitmap>>,
    /// It is an older one.
    stale: bool,
    next: Option<(Turn, Vec<Arc<Bitmap>>)>,
    /// Where it goes instead, as it has not been in sight for a while.
    jump: Option<Turn>,
    /// Sizes that are needed, and when they were drawn last.
    want: Vec<((i32, i32), u64)>,
    pub used: u64,
    /// In how many places it was in that frame.
    places: usize,
}
struct Job {
    no: u32,
    reel: Reel,
    turn: Turn,
    sizes: Vec<(i32, i32)>,
}
/// A drawing that moves. It is drawn anew for each moment, where it is needed.
pub(super) struct Play {
    since: Instant,
    next: Instant,
    used: u64,
    places: usize,
}
/// What a job has made.
pub struct Done {
    no: u32,
    reel: Reel,
    turn: Turn,
    pics: Vec<Arc<Bitmap>>,
}

impl Motion {
    fn new(b: &Arc<Vec<u8>>) -> Option<Motion> {
        static NO: AtomicU32 = AtomicU32::new(0);
        let plan = Arc::new(Plan::new(b)?);
        Some(Motion { no: NO.fetch_add(1, Ordering::Relaxed), plan, reel: None, busy: false, void: false, now: 0, round: 0, run: Run::Idle, shown: vec![], stale: false, next: None, jump: None, want: vec![], used: 0, places: 0 })
    }
    /// The frame for a moment after the current one was over.
    fn aim(&self, t: Instant) -> Turn {
        let mut o = Turn { frame: self.now, round: self.round, from: t, run: self.run };
        let Run::Until(due) = self.run else { return o };
        if t < due {
            return o;
        }
        let (p, mut late) = (&*self.plan, t - due);
        let left = if p.plays == 0 { u32::MAX } else { p.plays.saturating_sub(self.round + 1) };
        let rounds = (late.as_millis() as u64 / p.total).min(left as u64) as u32;
        late = late.saturating_sub(Duration::from_millis(p.total * rounds as u64));
        o.round = o.round.wrapping_add(rounds);
        loop {
            if !self.step(&mut o) {
                return o;
            }
            let all = p.time(o.frame);
            if late < all {
                o.run = Run::Until(t + all - late);
                return o;
            }
            late -= all;
        }
    }
    /// The frame after that, unless it was the last one.
    fn step(&self, o: &mut Turn) -> bool {
        if o.frame + 1 < self.plan.len() {
            o.frame += 1;
        } else if self.plan.plays == 0 || o.round.saturating_add(1) < self.plan.plays {
            (o.frame, o.round) = (0, o.round.wrapping_add(1));
        } else {
            o.run = Run::Over;
            return false;
        }
        true
    }
    fn after(&self, from: Instant) -> Turn {
        let mut o = Turn { frame: self.now, round: self.round, from, run: Run::Over };
        if self.step(&mut o) {
            o.run = Run::Until(from + self.plan.time(o.frame));
        }
        o
    }
    fn work(&self, goal: usize) -> usize {
        self.reel.as_ref().map_or_else(|| Reel::new(&self.plan).work(goal), |r| r.work(goal))
    }
    /// Shows a frame. The last one of all stays.
    fn turn(&mut self, o: &Turn, pics: Vec<Arc<Bitmap>>) {
        (self.now, self.round, self.run, self.shown, self.stale) = (o.frame, o.round, o.run, pics, false);
        if self.run != Run::Over && self.after(o.from).run == Run::Over {
            self.run = Run::Over;
        }
        if self.run == Run::Over {
            (self.reel, self.next) = (None, None);
        }
    }
    /// Lets go of all pictures.
    pub fn drop_pixels(&mut self) {
        (self.shown, self.next, self.jump, self.reel, self.void) = (vec![], None, None, None, self.busy);
        self.want.clear();
    }
    fn start_over(&mut self) {
        (self.now, self.round, self.run) = (0, 0, Run::Idle);
        (self.next, self.jump, self.stale, self.void) = (None, None, true, self.busy);
    }
    fn missing(&self) -> bool {
        self.stale || self.want.iter().any(|w| !self.shown.iter().any(|b| (b.w, b.h) == w.0))
    }
    /// What has to be decoded now.
    fn job(&mut self, tick: u64) -> Option<Job> {
        self.want.retain(|w| w.1 + 2 >= tick);
        if self.busy || self.want.is_empty() {
            return None;
        }
        let t = Instant::now();
        let turn = match self.run {
            // The next frame will have the right size, and the old one can be stretched until then.
            Run::Until(due) if !self.missing() || !self.shown.is_empty() && !self.stale => {
                if self.next.is_some() {
                    return None;
                }
                self.jump.take().unwrap_or_else(|| self.after(due))
            }
            _ if self.missing() => {
                let mut o = self.aim(t);
                if o.run != Run::Over && self.work(o.frame) > NEAR {
                    o.frame = self.plan.key(o.frame);
                    o.run = Run::Until(t + self.plan.time(o.frame));
                }
                (self.now, self.round, self.run) = (o.frame, o.round, o.run);
                (self.next, self.jump) = (None, None);
                o
            }
            _ => return None,
        };
        self.busy = true;
        Some(Job { no: self.no, reel: self.reel.take().unwrap_or_else(|| Reel::new(&self.plan)), turn, sizes: self.want.iter().map(|w| w.0).collect() })
    }
    /// Takes in what a job has made. Returns whether the page has to be painted.
    fn take(&mut self, reel: Reel, turn: Turn, pics: Vec<Arc<Bitmap>>) -> bool {
        self.busy = false;
        if std::mem::take(&mut self.void) {
            return false;
        }
        self.reel = Some(reel);
        if (turn.frame, turn.round) != (self.now, self.round) {
            self.next = Some((turn, pics));
            return false;
        }
        let mut o = turn;
        if o.run == Run::Idle {
            // Now it begins.
            static START: OnceLock<Instant> = OnceLock::new();
            let (t, zero) = (Instant::now(), *START.get_or_init(Instant::now));
            let end = (t + self.plan.time(0) - zero).as_nanos() as u64;
            o.run = Run::Until(zero + Duration::from_nanos(end.next_multiple_of(GRID.as_nanos() as u64)));
        }
        self.turn(&o, pics);
        true
    }
    /// All pictures that are held here, each once.
    pub fn bytes(&self) -> usize {
        let mut v: Vec<&Arc<Bitmap>> = self.shown.iter().chain(self.next.iter().flat_map(|n| &n.1)).chain(self.reel.iter().flat_map(|r| r.pictures())).collect();
        v.sort_by_key(|b| Arc::as_ptr(b));
        v.dedup_by_key(|b| Arc::as_ptr(b));
        v.iter().map(|b| b.px.len() * 4).sum::<usize>() + self.plan.bytes() + self.reel.as_ref().map_or(0, |r| r.bytes())
    }
}

impl Job {
    fn work(&self) -> usize {
        self.reel.work(self.turn.frame) + self.sizes.iter().map(|s| s.0 as usize * s.1 as usize).sum::<usize>()
    }
    fn run(mut self) -> Done {
        let pics = self.reel.show(self.turn.frame, &self.sizes);
        Done { no: self.no, reel: self.reel, turn: self.turn, pics }
    }
}

impl Img {
    /// The current frame of a picture that moves. Nothing if it does not.
    pub(super) fn frame(&mut self, (w, h): (i32, i32), tick: u64, all: &mut Vec<Rc<RefCell<Motion>>>) -> Option<Option<Arc<Bitmap>>> {
        let State::Ready(b, (nw, nh)) = &self.state else { return None };
        if self.motion.is_none() && !self.still {
            self.motion = Motion::new(b).map(|m| Rc::new(RefCell::new(m)));
            self.still = self.motion.is_none();
            all.extend(self.motion.clone());
        }
        let m = &mut *self.motion.as_ref()?.borrow_mut();
        if m.used != tick {
            (m.used, m.places) = (tick, 0);
        }
        match m.want.iter_mut().find(|x| x.0 == (w, h)) {
            Some(x) => x.1 = tick,
            None => m.want.push(((w, h), tick)),
        }
        let has = |m: &Motion| m.shown.iter().find(|b| (b.w, b.h) == (w, h)).filter(|_| !m.stale).cloned();
        let mut p = has(m);
        if p.is_none() && (b.len() < 3000 || nw * nh < 5000.) {
            if let Some(j) = m.job(tick) {
                let Done { reel, turn, pics, .. } = j.run();
                m.take(reel, turn, pics);
                p = has(m);
            }
        }
        // Meanwhile whatever size is around.
        let p = p.or_else(|| m.shown.iter().max_by_key(|b| b.w).cloned());
        m.places += p.is_some() as usize;
        Some(p)
    }
}

impl Img {
    /// Notes that it is being drawn, if it is a drawing that moves.
    pub(super) fn seen(&mut self, u: &Rc<str>, tick: u64, all: &mut Vec<Rc<str>>) {
        let State::Svg(s) = &self.state else { return };
        if self.play.is_none() && !self.still {
            let now = Instant::now();
            self.play = s.moves().map(|_| Play { since: now, next: now + Duration::from_millis(16), used: tick, places: 0 });
            self.still = self.play.is_none();
            if self.play.is_some() && !all.contains(u) {
                all.push(u.clone());
            }
        }
        if let Some(p) = &mut self.play {
            p.places = if p.used == tick { p.places + 1 } else { 1 };
            p.used = tick;
        }
    }
}

impl Images {
    /// A picture that moves starts anew: for an element that is given its address, even if it is the one
    /// that it has, unless another element shows it as well. Returns whether it does.
    pub fn start_over(&mut self, n: NodeId, u: &Rc<str>) -> bool {
        let Some(m) = self.map.get(u).and_then(|i| i.motion.as_ref()) else { return false };
        let alone = !self.of.iter().any(|(k, o)| *k != n && o.0 == *u);
        if alone {
            m.borrow_mut().start_over();
        }
        alone
    }
    /// Whether the frame that is being painted has pictures that move.
    pub fn moves(&self) -> bool {
        self.moving.iter().map(|m| m.borrow()).any(|m| m.used == self.tick && matches!(m.run, Run::Until(_))) || self.plays(self.tick).next().is_some()
    }
    /// The drawings that move and were drawn in that frame.
    fn plays(&self, tick: u64) -> impl Iterator<Item = &Play> {
        self.playing.iter().filter_map(|u| self.map.get(u)?.play.as_ref()).filter(move |p| p.used == tick)
    }
    /// When the next picture in sight changes.
    pub fn next_move(&self) -> Option<Instant> {
        let drawings = self.tick.checked_sub(1).and_then(|k| self.plays(k).map(|p| p.next).min());
        let t = self.moving.iter().map(|m| m.borrow()).filter(|m| m.used + 1 == self.tick).filter_map(|m| m.next.as_ref().map(|n| n.0.from)).chain(drawings).min()?;
        Some(self.moved.map_or(t, |l| t.max(l + GAP)))
    }
    /// Goes on to the frames whose time has come: what takes the place of what, and in how many
    /// places of the last frame, if that is known.
    pub fn advance(&mut self) -> (Vec<(Arc<Bitmap>, Arc<Bitmap>)>, Option<usize>) {
        let t = Instant::now();
        let (mut out, mut places) = (vec![], Some(0));
        for mut m in self.moving.iter().map(|m| m.borrow_mut()).filter(|m| m.used + 1 == self.tick) {
            let Some((mut o, pics)) = m.next.take_if(|n| n.0.from <= t + JOIN) else { continue };
            if t > o.from + LATE {
                let to = m.aim(t);
                if to.frame == o.frame {
                    o = to;
                } else if m.work(to.frame) <= FAR {
                    // It comes as soon as it is there.
                    m.next = None;
                    m.jump = Some(to);
                    continue;
                } else {
                    o.from = t;
                    o.run = Run::Until(t + m.plan.time(o.frame));
                }
            }
            let old = std::mem::take(&mut m.shown);
            if pics.iter().any(|b| !old.iter().any(|a| (a.w, a.h) == (b.w, b.h))) {
                // Until now another size stood in for it.
                places = None;
            }
            for a in &old {
                match pics.iter().find(|b| (a.w, a.h) == (b.w, b.h)) {
                    Some(b) => out.push((a.clone(), b.clone())),
                    None => places = None,
                }
            }
            places = places.map(|p| p + m.places);
            m.turn(&o, pics);
        }
        self.play_on(t, &mut out, &mut places);
        if !out.is_empty() {
            self.moved = Some(t);
        }
        (out, places)
    }
    /// Draws the drawings that move as they are now.
    fn play_on(&mut self, t: Instant, out: &mut Vec<(Arc<Bitmap>, Arc<Bitmap>)>, places: &mut Option<usize>) {
        let Images { playing, map, fonts, tick, .. } = self;
        playing.retain(|u| {
            let Some(i) = map.get_mut(u) else { return false };
            let (State::Svg(s), Some(p)) = (&mut i.state, &mut i.play) else { return false };
            if p.used + 1 != *tick || p.next > t + JOIN {
                return true;
            }
            s.go_to((t - p.since).as_secs_f64());
            i.sizes.retain(|z| z.used + 1 == *tick);
            let mut any = false;
            for z in &mut i.sizes {
                let bm = s.render(z.w, z.h, fonts);
                if bm.px != z.bm.px {
                    let bm = Arc::new(bm);
                    out.push((std::mem::replace(&mut z.bm, bm.clone()), bm));
                    any = true;
                }
            }
            if any {
                *places = places.map(|n| n + p.places);
            }
            let Some(wait) = s.moves() else {
                // From now on it is a picture like any other.
                (i.play, i.still) = (None, true);
                return false;
            };
            // A drawing with a lot in it gets a part of the time, not all.
            p.next = (t + Duration::from_secs_f64(wait)).max(Instant::now() + t.elapsed() * 2);
            true
        });
    }
    /// Decodes what comes next for the pictures in sight.
    /// Returns whether the page has to be painted for them.
    pub fn look_ahead(&mut self) -> bool {
        let tick = self.tick;
        let jobs: Vec<Job> = self.moving.iter().map(|m| m.borrow_mut()).filter(|m| m.used + 1 == tick).filter_map(|mut m| m.job(tick)).collect();
        if jobs.iter().map(|j| j.work()).sum::<usize>() < FEW {
            let done = jobs.into_iter().map(|j| j.run()).collect();
            return self.came(done);
        }
        let (tx, gen) = (self.tx.clone(), self.gen);
        crate::pool::run(move || {
            let done = jobs.into_iter().map(|j| j.run()).collect();
            let _ = tx.send(Msg::Moved { gen, done });
        });
        false
    }
    /// Takes in frames. Returns whether the page has to be painted for them.
    pub fn came(&mut self, done: Vec<Done>) -> bool {
        let mut any = false;
        for Done { no, reel, turn, pics } in done {
            if let Some(m) = self.moving.iter().find(|m| m.borrow().no == no) {
                any |= m.borrow_mut().take(reel, turn, pics);
            }
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::moving::tests::make_gif;
    use crate::paint::Pics;
    const DOT: (u8, u8, u8, u8) = (0, 0, 1, 1);
    const COLOURS: [u32; 3] = [0xffff_0000, 0xff00_ff00, 0xff00_00ff];

    #[test]
    fn the_frame_for_a_time() {
        let g = |plays| make_gif(1, 1, plays, &[(DOT, &[1], 0, 10), (DOT, &[2], 0, 20), (DOT, &[3], 0, 30)]);
        let ms = Duration::from_millis;
        let t = Instant::now();
        let at = |m: &Motion, late: u64| {
            let o = m.aim(t + ms(late));
            (o.frame, o.round, if let Run::Until(e) = o.run { (e - t).as_millis() } else { 0 })
        };
        let mut m = Motion::new(&g(Some(0))).unwrap();
        m.run = Run::Until(t + ms(100));
        // 100, 300, 600, and again from there.
        assert_eq!([at(&m, 50), at(&m, 100), at(&m, 299), at(&m, 301), at(&m, 650), at(&m, 600_750)], [(0, 0, 100), (1, 0, 300), (1, 0, 300), (2, 0, 600), (0, 1, 700), (1, 1001, 600_900)]);
        // Three times: the last frame stays.
        m = Motion::new(&g(Some(2))).unwrap();
        m.run = Run::Until(t + ms(100));
        assert_eq!([at(&m, 1250), at(&m, 1790), at(&m, 1800), at(&m, 9_000_000)], [(0, 2, 1300), (2, 2, 1800), (2, 2, 0), (2, 2, 0)]);
    }

    fn images(plays: Option<u8>) -> (Images, Rc<str>) {
        let mut im = Images::new(crate::net::url::Url::parse("http://a.test/").unwrap(), std::sync::mpsc::channel().0, 1);
        let u: Rc<str> = "http://a.test/a.gif".into();
        im.begin(u.clone());
        im.loaded(&u, Some(make_gif(1, 1, plays, &[(DOT, &[1], 0, 2), (DOT, &[2], 0, 2), (DOT, &[3], 0, 2)])));
        (im, u)
    }
    /// A size that is new gets its own pixels with the next frame, and so a new list.
    #[test]
    fn another_size() {
        let (mut im, u) = images(Some(0));
        im.url(&u, 1, 1).unwrap();
        im.end_frame();
        assert_eq!([im.url(&u, 1, 1), im.url(&u, 2, 2)].map(|b| b.unwrap().w), [1, 1]);
        im.end_frame();
        let mut next = || {
            std::thread::sleep(im.next_move().unwrap().saturating_duration_since(Instant::now()));
            let (new, places) = im.advance();
            im.look_ahead();
            (new.len(), places)
        };
        assert_eq!([next(), next(), next()], [(1, Some(2)), (1, None), (2, Some(2))]);
        assert_eq!([im.url(&u, 1, 1), im.url(&u, 2, 2)].map(|b| b.unwrap().w), [1, 2]);
    }

    #[test]
    fn only_what_is_seen_moves() {
        let (mut im, u) = images(None);
        let draw = |im: &mut Images| {
            let v = [im.url(&u, 1, 1).unwrap(), im.url(&u, 1, 1).unwrap()];
            let moves = im.moves();
            im.end_frame();
            assert!(Arc::ptr_eq(&v[0], &v[1]));
            (v[0].px[0], moves)
        };
        assert_eq!(draw(&mut im), (COLOURS[0], true));
        assert!(im.advance().0.is_empty());
        std::thread::sleep(im.next_move().unwrap().saturating_duration_since(Instant::now()));
        // Both places at once.
        let (new, places) = im.advance();
        assert_eq!((new.len(), new[0].0.px[0], new[0].1.px[0], places), (1, COLOURS[0], COLOURS[1], Some(2)));
        assert!(!im.look_ahead());
        // Out of sight.
        im.end_frame();
        std::thread::sleep(Duration::from_millis(60));
        assert!(im.next_move().is_none() && im.advance().0.is_empty());
        // What is shown for a moment is the old one, or nothing if that is gone; then what the time asks for.
        assert_eq!(draw(&mut im).0, COLOURS[1]);
        im.advance();
        assert_eq!(draw(&mut im), (COLOURS[2], false));
        im.drop_pixels();
        assert_eq!(im.bytes().1, im.moving[0].borrow().plan.bytes());
        assert_eq!(draw(&mut im), (COLOURS[2], false));
        assert!(im.next_move().is_none());
        // For script it is the first one.
        im.of.insert(7, (u.clone(), 1.));
        assert_eq!(im.full(7).unwrap().px[0], COLOURS[0]);
        // Somebody else shows it.
        assert!(!im.start_over(8, &u) && im.start_over(7, &u));
        assert_eq!(draw(&mut im), (COLOURS[0], true));
        im.map.clear();
        im.end_frame();
        assert!(im.moving.is_empty());
    }
}
