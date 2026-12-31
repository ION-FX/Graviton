//! Values of sound nodes that change over time (`AudioParam`).
use super::Q;
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum What {
    Set,
    Lin,
    Exp,
    /// Comes closer and closer to the value, with this time constant.
    Target(f64),
    /// Goes through these values in so many seconds.
    Curve(f64, Arc<[f32]>),
}
#[derive(Clone, Debug)]
pub struct Ev {
    pub t: f64,
    pub v: f64,
    pub what: What,
}
impl Ev {
    fn end(&self) -> f64 {
        if let What::Curve(d, _) = &self.what { self.t + d } else { self.t }
    }
    fn curve(&self) -> bool {
        matches!(self.what, What::Curve(..))
    }
}

/// So many changes are kept at most.
const MANY: usize = 1 << 17;

#[derive(Clone)]
pub struct Param {
    def: f64,
    min: f64,
    max: f64,
    base: f64,
    /// What script reads.
    now: f64,
    /// The last change whose time has come, and the value just before that.
    past: Option<(Ev, f64)>,
    next: VecDeque<Ev>,
    /// One value counts for all of a block.
    pub slow: bool,
}
impl Param {
    pub fn new(v: f64, def: f64, min: f64, max: f64, slow: bool) -> Param {
        Param { def, min, max, base: v, now: v, past: None, next: VecDeque::new(), slow }
    }
    /// The value at `t`, up to which `go` has gone.
    fn at(&self, t: f64) -> f64 {
        let Some((p, before)) = &self.past else {
            return self.base;
        };
        let held = |t: f64| match &p.what {
            What::Set | What::Lin | What::Exp => p.v,
            What::Target(tau) if *tau <= 0. => p.v,
            What::Target(tau) => p.v + (before - p.v) * (-(t - p.t) / tau).exp(),
            What::Curve(d, l) => {
                let x = (l.len() - 1) as f64 * ((t - p.t) / d).clamp(0., 1.);
                let i = x.floor() as usize;
                let (a, b) = (l[i] as f64, l[(i + 1).min(l.len() - 1)] as f64);
                a + (b - a) * (x - i as f64)
            }
        };
        let Some(n) = self.next.front().filter(|n| matches!(n.what, What::Lin | What::Exp) && t >= p.end()) else {
            return held(t);
        };
        // A ramp begins with what was there before one that only comes closer, which it takes the place of.
        let (from, a) = (p.end(), if matches!(p.what, What::Target(_)) { *before } else { held(p.end()) });
        let x = if n.t > from { ((t - from) / (n.t - from)).clamp(0., 1.) } else { 1. };
        match n.what {
            // Those that add up the same way get the same.
            What::Lin => a + ((n.v - a) * x) as f32 as f64,
            _ if a * n.v > 0. => a * (n.v / a).powf(x),
            _ => a,
        }
    }
    /// Every change up to `t` has happened.
    fn go(&mut self, t: f64) {
        while self.next.front().is_some_and(|e| e.t <= t) {
            let to = self.next[0].t;
            let before = if self.past.as_ref().is_some_and(|p| p.0.t > to) { self.at(self.past.as_ref().unwrap().0.t) } else { self.at(to) };
            self.past = self.next.pop_front().map(|e| (e, before));
        }
        // What has arrived stays there.
        if let Some((p, before)) = &self.past {
            let there = match &p.what {
                What::Target(tau) => *tau <= 0. || self.next.is_empty() && (t - p.t) / tau > 60. && *before != p.v,
                What::Curve(d, _) => t >= p.t + d,
                _ => false,
            };
            if there {
                let v = if let What::Curve(_, l) = &p.what { l[l.len() - 1] as f64 } else { p.v };
                let keep = matches!(p.what, What::Target(_)) && self.next.front().is_some_and(|n| matches!(n.what, What::Lin | What::Exp));
                if !keep {
                    self.past = Some((Ev { t: p.end(), v, what: What::Set }, *before));
                }
            }
        }
    }
    /// Within what is allowed. Nothing else must get into the filters.
    fn fit(&self, v: f64) -> f64 {
        if v.is_nan() { self.def } else { v.clamp(self.min, self.max) }
    }
    /// The values for a block that begins with this frame. Says whether all of them are the same.
    pub fn fill(&mut self, frame: u64, hz: f64, plus: Option<&[f32; Q]>, out: &mut [f32; Q]) -> bool {
        let time = |i: usize| (frame + i as u64) as f64 / hz;
        self.go(time(0));
        self.now = self.at(time(0));
        let still = self.next.is_empty() && self.past.as_ref().is_none_or(|p| matches!(p.0.what, What::Set | What::Lin | What::Exp));
        if self.slow || still && plus.is_none() {
            out.fill(self.fit(self.now + plus.map_or(0., |p| p[0] as f64)) as f32);
            return true;
        }
        for (i, o) in out.iter_mut().enumerate() {
            if !still {
                self.go(time(i));
            }
            *o = self.fit(self.at(time(i)) + plus.map_or(0., |p| p[i] as f64)) as f32;
        }
        false
    }
    /// What script reads: the value as the last block began, or what it has set since.
    pub fn get(&self) -> f32 {
        self.fit(self.now) as f32
    }
    /// Script gives it another value.
    pub fn set(&mut self, v: f64, now: f64) -> bool {
        let ok = self.add(Ev { t: now, v, what: What::Set }, now);
        if ok {
            self.now = v;
        }
        ok
    }
    /// Says no if something else goes through values of its own at that time, or if there is too much.
    pub fn add(&mut self, mut e: Ev, now: f64) -> bool {
        e.t = e.t.max(now);
        self.go(now);
        let end = e.end();
        let clash = |x: &Ev| x.curve() && e.t >= x.t && e.t < x.end() || e.curve() && x.t > e.t && x.t < end;
        if self.next.len() >= MANY || self.next.iter().any(clash) || self.past.as_ref().is_some_and(|p| clash(&p.0)) {
            return false;
        }
        if matches!(e.what, What::Lin | What::Exp) {
            // A ramp begins now if nothing has been before.
            let first = self.next.front().is_none_or(|n| n.t > e.t);
            if first && self.past.as_ref().is_none_or(|p| matches!(p.0.what, What::Target(_)) && p.0.t < now) {
                let v = self.at(now);
                self.past = Some((Ev { t: now, v, what: What::Set }, v));
            }
        }
        let i = self.next.partition_point(|x| x.t <= e.t);
        self.next.insert(i, e);
        true
    }
    /// Nothing that was to happen from `t` on will.
    pub fn cancel(&mut self, t: f64, now: f64) {
        let t = t.max(now);
        self.go(now);
        self.next.retain(|e| e.t < t && !(e.curve() && e.end() > t));
        if let Some((p, before)) = self.past.as_ref().filter(|p| p.0.curve() && p.0.end() > t || p.0.t >= t) {
            let v = *before;
            self.past = Some((Ev { t: p.t.min(now), v, what: What::Set }, v));
        }
    }
    /// The same, but it stays at what it is at `t`.
    pub fn hold(&mut self, t: f64, now: f64) {
        let t = t.max(now);
        self.go(now);
        let mut p = self.clone();
        p.go(t);
        let v = p.at(t) as f32 as f64;
        let i = self.next.partition_point(|x| x.t <= t);
        let ramp = self.next.get(i).map(|e| e.what.clone()).filter(|w| matches!(w, What::Lin | What::Exp));
        self.next.truncate(i);
        // One that would begin just now does not.
        self.next.pop_back_if(|e| e.t == t && matches!(e.what, What::Curve(..)));
        let moves = self.next.len().checked_sub(1).map_or(self.past.as_ref().map(|p| &p.0), |i| self.next.get(i)).is_some_and(|e| matches!(e.what, What::Target(_) | What::Curve(..)));
        if let Some(what) = ramp {
            self.next.push_back(Ev { t, v, what });
        } else if moves {
            self.next.push_back(Ev { t, v, what: What::Set });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: f64 = 8.;
    fn run(p: &mut Param, blocks: u64) -> Vec<f32> {
        (0..blocks).flat_map(|b| {
            let mut o = [0.; Q];
            p.fill(b * Q as u64, HZ, None, &mut o);
            o
        }).collect()
    }
    fn get(p: &mut Param, t: f64) -> f64 {
        p.go(t);
        p.fit(p.at(t))
    }
    fn close(a: f32, b: f64) -> bool {
        (a as f64 - b).abs() < 1e-5
    }
    fn ev(t: f64, v: f64, what: What) -> Ev {
        Ev { t, v, what }
    }

    #[test]
    fn every_way_to_get_there() {
        let mut p = Param::new(1., 1., -10., 10., false);
        assert!(p.add(ev(1., 2., What::Set), 0.) && p.add(ev(2., 4., What::Lin), 0.) && p.add(ev(3., 1., What::Exp), 0.));
        assert!(p.add(ev(4., 0., What::Target(0.5)), 0.) && p.add(ev(6., 0., What::Curve(2., [1., 3., -1.].into())), 0.) && p.add(ev(9., 99., What::Set), 0.));
        let l = run(&mut p, 1);
        let at = |t: f64| l[(t * HZ) as usize];
        assert!(close(at(0.), 1.) && close(at(0.875), 1.) && close(at(1.), 2.));
        assert!(close(at(1.5), 3.) && close(at(2.), 4.) && close(at(2.5), 2.) && close(at(3.), 1.) && close(at(3.5), 1.));
        assert!(close(at(5.), (-2f64).exp()), "{}", at(5.));
        assert!(close(at(6.), 1.) && close(at(6.5), 2.) && close(at(7.), 3.) && close(at(7.5), 1.) && close(at(8.), -1.) && close(at(8.5), -1.));
        // Not more than is allowed.
        assert!(close(at(9.), 10.) && close(get(&mut p, 20.) as f32, 10.));
        // While it goes through values, nothing else can change it.
        let mut p = Param::new(1., 1., -10., 10., false);
        assert!(p.add(ev(1., 0., What::Curve(1., [1., 2.].into())), 0.));
        assert!(!p.add(ev(1.5, 1., What::Set), 0.) && !p.add(ev(0.5, 0., What::Curve(1., [1., 2.].into())), 0.) && p.add(ev(2., 1., What::Set), 0.));
    }

    #[test]
    fn a_ramp_begins_with_what_is_there() {
        let mut p = Param::new(2., 1., -10., 10., false);
        assert!(p.add(ev(3., 4., What::Lin), 1.));
        let mut o = [0.; Q];
        p.fill(8, HZ, None, &mut o);
        assert!(close(o[0], 2.) && close(o[8], 3.) && close(o[16], 4.) && close(o[40], 4.));
        // From something that only comes closer.
        let mut p = Param::new(1., 1., -10., 10., false);
        assert!(p.add(ev(0., 0., What::Target(1.)), 0.));
        let v = get(&mut p, 1.);
        assert!((v - (-1f64).exp()).abs() < 1e-9 && p.add(ev(2., 5., What::Lin), 1.));
        assert!((get(&mut p, 1.5) - (v + 5.) / 2.).abs() < 1e-6);
        // From what script has set.
        let mut p = Param::new(9., 1., -10., 10., false);
        assert!(p.set(2., 1.) && p.get() == 2. && p.add(ev(3., 4., What::Lin), 2.));
        assert!((get(&mut p, 2.) - 3.).abs() < 1e-9);
        // Over 0 there is no way for this one.
        let mut p = Param::new(-1., 1., -10., 10., false);
        assert!(p.add(ev(1., 5., What::Exp), 0.));
        assert!(get(&mut p, 0.5) == -1. && get(&mut p, 1.) == 5.);
    }

    #[test]
    fn what_was_to_come_does_not() {
        let mut p = Param::new(1., 1., -10., 10., false);
        assert!(p.add(ev(0., 0., What::Set), 0.) && p.add(ev(4., 4., What::Lin), 0.) && p.add(ev(5., 9., What::Set), 0.));
        let mut q = p.clone();
        p.hold(2., 0.);
        assert!((get(&mut p, 1.) - 1.).abs() < 1e-9 && get(&mut p, 2.) == 2. && get(&mut p, 9.) == 2.);
        q.cancel(4.5, 0.);
        assert!(get(&mut q, 4.) == 4. && get(&mut q, 9.) == 4.);
        q.cancel(0., 9.);
        assert!(get(&mut q, 10.) == 4.);
        let mut p = Param::new(1., 1., -10., 10., false);
        assert!(p.add(ev(1., 0., What::Curve(4., [0., 4.].into())), 0.));
        let mut q = p.clone();
        p.hold(3., 0.);
        assert!((get(&mut p, 2.) - 1.).abs() < 1e-9 && get(&mut p, 3.) == 2. && get(&mut p, 9.) == 2.);
        assert!((get(&mut q, 2.) - 1.).abs() < 1e-9);
        q.cancel(3., 2.);
        assert!(get(&mut q, 3.) == 1.);
        // It is told not to just as it would begin.
        let mut p = Param::new(1., 1., -10., 10., false);
        assert!(p.add(ev(3., 0., What::Curve(4., [-5., 4.].into())), 0.));
        p.hold(3., 0.);
        assert!(get(&mut p, 3.) == 1. && get(&mut p, 5.) == 1.);
    }

    #[test]
    fn others_add_to_it() {
        let mut p = Param::new(1., 1., 0., 2., false);
        let (mut plus, mut o) = ([0.5; Q], [0.; Q]);
        (plus[1], plus[2]) = (f32::NAN, 7.);
        assert!(!p.fill(0, HZ, Some(&plus), &mut o));
        assert_eq!(o[..4], [1.5, 1., 2., 1.5]);
        p.slow = true;
        assert!(p.fill(0, HZ, Some(&plus), &mut o) && o == [1.5; Q]);
    }
}
