//! The nodes of one context and what goes between them.
use super::bus::MOST;
use super::nodes::{self, Kind, Vals};
use super::param::Param;
use super::{Bus, Q};
use std::collections::{BTreeSet, HashMap};

/// The one that all of it goes to, and the ears in the room. Both are there from the beginning.
pub const DEST: u32 = 1;
pub const EARS: u32 = 2;
/// So many nodes are the most, and so many connections.
const MANY: usize = 1 << 17;
const TIES: usize = 1 << 19;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum To {
    In(u32),
    Param(u32),
}
/// From where it goes to where. They are in the order in which they are added up, so that this is always the same.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Tie {
    dst: u32,
    to: To,
    src: u32,
    out: u32,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Max,
    Clamped,
    Explicit,
}
/// The place of a node, and which of its outputs.
type From = (usize, usize);

pub struct Node {
    pub id: u32,
    pub kind: Kind,
    pub params: Vec<Param>,
    pub count: usize,
    pub mode: Mode,
    pub speakers: bool,
    /// Script cannot reach it any more.
    pub alone: bool,
    /// Some of its sound comes back to it, and nothing on the way is late.
    stuck: bool,
    ins: Vec<Vec<From>>,
    adds: Vec<Vec<From>>,
    outs: Vec<Bus>,
}
impl Node {
    pub fn new(id: u32, kind: Kind, params: Vec<Param>, ins: usize, outs: usize) -> Node {
        let adds = params.iter().map(|_| vec![]).collect();
        Node { id, kind, params, count: 2, mode: Mode::Max, speakers: true, alone: false, stuck: false, ins: vec![vec![]; ins], adds, outs: vec![Bus::new(); outs] }
    }
    fn done(&self) -> Option<bool> {
        match &self.kind {
            Kind::Sound(s) => Some(s.when.done),
            Kind::Tone(s) => Some(s.when.done),
            Kind::Steady(w) => Some(w.done),
            _ => None,
        }
    }
    /// It has nothing left of what has come in, nor sound of its own.
    fn rests(&self) -> bool {
        match &self.kind {
            Kind::Late(l) => l.rests(),
            Kind::Squeeze(s) => s.rests(),
            Kind::Convolve(Some(c)) => c.rests(),
            Kind::Bend(b) => b.rests(),
            Kind::Hear(h) => h.over(),
            _ => true,
        }
    }
    fn waits(&self) -> bool {
        match &self.kind {
            Kind::Sound(s) => s.when.start.is_none(),
            Kind::Tone(s) => s.when.start.is_none(),
            Kind::Steady(w) => w.start.is_none(),
            _ => false,
        }
    }
}

/// A node that is late takes what comes in after it has given what goes out, if that comes back to it.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    All,
    Take,
    Give,
}

pub struct Graph {
    pub hz: f64,
    /// So many frames have been worked out.
    pub frame: u64,
    nodes: Vec<Option<Box<Node>>>,
    free: Vec<usize>,
    ids: HashMap<u32, usize>,
    next: u32,
    ties: BTreeSet<Tie>,
    order: Vec<(usize, Part)>,
    /// How many frames those that are late keep.
    held: usize,
    /// There is something new between them.
    stale: bool,
    /// Something may be of no use any more.
    sweep: bool,
    /// What has ended since the last time somebody asked.
    pub ended: Vec<u32>,
    ears: Vec<Vals>,
    ins: Vec<Bus>,
    vals: Vec<Vals>,
}

/// All that depends on each other in a circle is together, and after what it needs.
fn circles(needs: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = needs.len();
    let (mut no, mut low, mut on) = (vec![0usize; n], vec![0usize; n], vec![false; n]);
    let (mut next, mut open, mut all) = (1, vec![], vec![]);
    for first in 0..n {
        if no[first] != 0 {
            continue;
        }
        let mut way = vec![(first, 0)];
        while let Some(&mut (v, ref mut k)) = way.last_mut() {
            if *k == 0 {
                (no[v], low[v], on[v]) = (next, next, true);
                next += 1;
                open.push(v);
            }
            if let Some(&w) = needs[v].get(*k) {
                *k += 1;
                if no[w] == 0 {
                    way.push((w, 0));
                } else if on[w] {
                    low[v] = low[v].min(no[w]);
                }
                continue;
            }
            way.pop();
            if let Some(&(up, _)) = way.last() {
                low[up] = low[up].min(low[v]);
            }
            if low[v] == no[v] {
                let at = open.iter().rposition(|w| *w == v).unwrap();
                let c: Vec<usize> = open.drain(at..).collect();
                c.iter().for_each(|w| on[*w] = false);
                all.push(c);
            }
        }
    }
    all
}

impl Graph {
    pub fn new(hz: f64, channels: usize) -> Graph {
        let ears = [0., 0., 0., 0., 0., -1., 0., 1., 0.].map(|v| Param::new(v, v, f32::MIN as f64, f32::MAX as f64, false));
        let mut dest = Node::new(DEST, Kind::Dest, vec![], 1, 1);
        (dest.count, dest.mode) = (channels, Mode::Explicit);
        let mut g = Graph {
            hz, frame: 0, nodes: vec![], free: vec![], ids: HashMap::new(), next: 1, ties: BTreeSet::new(), order: vec![], held: 0, stale: true, sweep: false, ended: vec![],
            ears: vec![Vals([0.; Q], true); 9], ins: vec![], vals: vec![],
        };
        g.put(dest);
        g.put(Node::new(EARS, Kind::Listener, ears.into(), 0, 0));
        g
    }
    fn put(&mut self, n: Node) {
        let at = self.free.pop().unwrap_or(self.nodes.len());
        self.ids.insert(n.id, at);
        self.next = n.id + 1;
        let n = Some(Box::new(n));
        if at == self.nodes.len() { self.nodes.push(n) } else { self.nodes[at] = n }
        self.stale = true;
    }
    /// Its number, or 0 if there are too many.
    pub fn add(&mut self, kind: Kind, params: Vec<Param>, ins: usize, outs: usize) -> u32 {
        if self.ids.len() >= MANY || self.next == u32::MAX {
            return 0;
        }
        let id = self.next;
        self.held += if let Kind::Late(l) = &kind { l.len() } else { 0 };
        self.put(Node::new(id, kind, params, ins.min(MOST), outs.min(MOST)));
        id
    }
    pub fn node(&mut self, id: u32) -> Option<&mut Node> {
        let at = *self.ids.get(&id)?;
        self.nodes[at].as_deref_mut()
    }
    pub fn now(&self) -> f64 {
        self.frame as f64 / self.hz
    }
    pub fn tie(&mut self, src: u32, out: u32, dst: u32, to: To) -> bool {
        let there = self.node(src).is_some_and(|n| (out as usize) < n.outs.len())
            && self.node(dst).is_some_and(|n| match to {
                To::In(i) => (i as usize) < n.ins.len(),
                To::Param(i) => (i as usize) < n.params.len(),
            });
        if !there || self.ties.len() >= TIES {
            return false;
        }
        self.stale |= self.ties.insert(Tie { dst, to, src, out });
        true
    }
    /// Takes away all connections that are like this. Says whether there was one.
    pub fn untie(&mut self, src: u32, out: Option<u32>, dst: Option<u32>, to: Option<To>) -> bool {
        let n = self.ties.len();
        self.ties.retain(|t| !(t.src == src && out.is_none_or(|o| o == t.out) && dst.is_none_or(|d| d == t.dst) && to.is_none_or(|x| x == t.to)));
        let some = self.ties.len() != n;
        self.stale |= some;
        self.sweep |= some;
        some
    }
    /// Script has let go of it.
    pub fn leave(&mut self, id: u32) {
        if let Some(n) = self.node(id) {
            n.alone = true;
            self.sweep = true;
        }
    }
    /// Whether there may be one more that keeps so many frames.
    pub fn room(&self, frames: usize) -> bool {
        self.held + frames < 1 << 28
    }

    /// Takes away what nobody can hear or reach any more.
    fn clean(&mut self) {
        self.sweep = false;
        loop {
            let (mut fed, mut heard) = (vec![false; self.nodes.len()], vec![false; self.nodes.len()]);
            for t in &self.ties {
                (fed[self.ids[&t.dst]], heard[self.ids[&t.src]]) = (true, true);
            }
            let gone: Vec<u32> = self.nodes.iter().enumerate().filter_map(|(i, n)| {
                let n = n.as_deref().filter(|n| n.alone && n.id > EARS)?;
                let end = match n.done() {
                    Some(done) => done || n.waits(),
                    None => !heard[i] || !fed[i] && n.rests() && n.outs.iter().all(|o| o.quiet),
                };
                end.then_some(n.id)
            }).collect();
            if gone.is_empty() {
                return;
            }
            for id in &gone {
                let at = self.ids.remove(id).unwrap();
                if let Some(Kind::Late(l)) = self.nodes[at].take().map(|n| n.kind) {
                    self.held -= l.len();
                }
                self.free.push(at);
            }
            let ids = &self.ids;
            self.ties.retain(|t| ids.contains_key(&t.src) && ids.contains_key(&t.dst));
            self.stale = true;
        }
    }

    /// Who comes before whom.
    fn plan(&mut self) {
        self.stale = false;
        let n = self.nodes.len();
        for x in self.nodes.iter_mut().flatten() {
            x.ins.iter_mut().chain(&mut x.adds).for_each(Vec::clear);
            x.stuck = false;
        }
        let mut needs = vec![vec![]; n];
        for t in &self.ties {
            let (from, at) = (self.ids[&t.src], self.ids[&t.dst]);
            needs[at].push(from);
            let x = self.nodes[at].as_deref_mut().unwrap();
            let l = match t.to {
                To::In(i) => &mut x.ins[i as usize],
                To::Param(i) => &mut x.adds[i as usize],
            };
            l.push((from, t.out as usize));
        }
        let ears = self.ids[&EARS];
        for (i, x) in self.nodes.iter().enumerate() {
            if matches!(x.as_deref(), Some(Node { kind: Kind::Space(_), .. })) {
                needs[i].push(ears);
            }
        }
        // What is late in a circle is two: what goes out needs nothing, and nothing needs what comes in.
        let mut round = vec![false; n];
        for c in circles(&needs) {
            if c.len() > 1 || needs[c[0]].contains(&c[0]) {
                c.iter().for_each(|i| round[*i] = true);
            }
        }
        for (i, x) in self.nodes.iter_mut().enumerate() {
            if let Some(Kind::Late(l)) = x.as_deref_mut().map(|x| &mut x.kind) {
                l.round = round[i];
                if round[i] {
                    // Its delay has to be there before it gives.
                    let x = x.as_deref().unwrap();
                    let time: Vec<usize> = x.adds.iter().flatten().map(|f| f.0).collect();
                    let all = std::mem::replace(&mut needs[i], time);
                    needs.push(all);
                } else {
                    needs.push(vec![]);
                }
            } else {
                needs.push(vec![]);
            }
        }
        self.order.clear();
        for c in circles(&needs) {
            let stuck = c.len() > 1 || needs[c[0]].contains(&c[0]);
            for i in c {
                let Some(x) = self.nodes[i % n].as_deref_mut() else { continue };
                let late = matches!(&x.kind, Kind::Late(l) if l.round);
                if i >= n && !late {
                    continue;
                }
                x.stuck |= stuck;
                self.order.push((i % n, if i >= n { Part::Take } else if late { Part::Give } else { Part::All }));
            }
        }
    }

    /// Adds up what comes in, with as many channels as the node wants.
    fn gather(&self, x: &Node, from: &[From], to: &mut Bus) {
        let all = || from.iter().filter_map(|&(i, o)| Some(&self.nodes[i].as_deref()?.outs[o]));
        let most = all().map(|b| b.n).max().unwrap_or(1);
        let n = match x.mode {
            Mode::Max => most,
            Mode::Clamped => most.min(x.count),
            Mode::Explicit => x.count,
        }.clamp(1, MOST);
        if all().all(|b| b.quiet) {
            return to.hush();
        }
        to.clear(n);
        all().for_each(|b| to.add(b, x.speakers));
    }

    /// Works out the next piece.
    pub fn turn(&mut self) {
        if self.sweep || self.frame.is_multiple_of(Q as u64 * 256) {
            self.clean();
        }
        if self.stale {
            self.plan();
        }
        let (mut ins, mut vals) = (std::mem::take(&mut self.ins), std::mem::take(&mut self.vals));
        let order = std::mem::take(&mut self.order);
        for &(at, part) in &order {
            self.one(at, part, &mut ins, &mut vals);
        }
        (self.ins, self.vals, self.order) = (ins, vals, order);
        self.frame += Q as u64;
    }
    fn one(&mut self, at: usize, part: Part, ins: &mut Vec<Bus>, vals: &mut Vec<Vals>) {
        let (frame, hz) = (self.frame, self.hz);
        let x = self.nodes[at].as_deref().unwrap();
        if x.stuck {
            return self.nodes[at].as_deref_mut().unwrap().outs.iter_mut().for_each(Bus::hush);
        }
        if ins.len() < x.ins.len() {
            ins.resize_with(x.ins.len(), Bus::new);
        }
        if vals.len() < x.params.len() {
            vals.resize(x.params.len(), Vals([0.; Q], true));
        }
        if part != Part::Give {
            x.ins.iter().zip(&mut *ins).for_each(|(l, to)| self.gather(x, l, to));
        }
        // What others add to its values. Of all their channels one is made.
        let mut adds: Vec<Option<[f32; Q]>> = vec![];
        if x.adds.iter().any(|l| !l.is_empty()) {
            adds = x.adds.iter().map(|l| {
                let all = || l.iter().filter_map(|&(i, o)| Some(&self.nodes[i].as_deref()?.outs[o]));
                let mut b = Bus::new();
                b.clear(1);
                (!l.is_empty()).then(|| {
                    all().for_each(|v| b.add(v, true));
                    b.ch[0]
                })
            }).collect();
        }
        let x = self.nodes[at].as_deref_mut().unwrap();
        if part != Part::Take {
            for (k, p) in x.params.iter_mut().enumerate() {
                vals[k].1 = p.fill(frame, hz, adds.get(k).and_then(Option::as_ref), &mut vals[k].0);
            }
        }
        let was = x.done() == Some(true);
        let from = ins.first();
        match (&mut x.kind, from, x.outs.first_mut()) {
            (Kind::Listener, ..) => self.ears.clone_from_slice(&vals[..9]),
            (Kind::Split, Some(from), _) => {
                for (i, to) in x.outs.iter_mut().enumerate() {
                    if from.quiet || i >= from.n {
                        to.hush();
                    } else {
                        to.shape(1);
                        to.ch[0] = from.ch[i];
                    }
                }
            }
            (Kind::Merge, _, Some(to)) => {
                let l = &ins[..x.ins.len()];
                if l.iter().all(|b| b.quiet) {
                    to.hush();
                } else {
                    to.shape(l.len());
                    to.ch.iter_mut().zip(l).for_each(|(o, b)| *o = b.ch[0]);
                }
            }
            (Kind::Sound(s), _, Some(to)) => s.run(frame, hz, vals, to),
            (Kind::Tone(t), _, Some(to)) => t.run(frame, hz, vals, to),
            (Kind::Steady(w), _, Some(to)) => nodes::steady(w, frame, hz, &vals[0], to),
            (Kind::Hear(h), _, Some(to)) => h.run(hz, to),
            (Kind::Tell(t), Some(from), _) => t.run(hz, from),
            (Kind::Late(l), from, Some(to)) => {
                if let Some(from) = from.filter(|_| part != Part::Give) {
                    l.write(frame, from);
                }
                if part != Part::Take {
                    l.read(frame, hz, &vals[0], to);
                }
            }
            (kind, Some(from), Some(to)) => match kind {
                Kind::Dest => to.copy(from),
                Kind::Gain => {
                    if from.quiet {
                        to.hush();
                    } else {
                        to.copy(from);
                        for c in &mut to.ch[..from.n] {
                            c.iter_mut().zip(&vals[0].0).for_each(|(o, v)| *o *= v);
                        }
                    }
                }
                Kind::Pan => nodes::pan(from, &vals[0], to),
                Kind::Space(s) => s.run(from, &vals[..6], &self.ears, to),
                Kind::Biquad(b) => b.run(hz, from, &vals[..4], to),
                Kind::Iir(b) => b.run(from, to),
                Kind::Squeeze(s) => s.run(hz as f32, std::array::from_fn(|i| vals[i].0[0]), from, to),
                Kind::Look(l) => l.run(from, to),
                Kind::Convolve(Some(c)) => c.run(from, to),
                Kind::Convolve(None) => to.hush(),
                Kind::Bend(b) => b.run(from, to),
                _ => {}
            },
            _ => {}
        }
        if !was && x.done() == Some(true) {
            self.ended.push(x.id);
            self.sweep |= x.alone;
        }
    }
    /// What has come to the end.
    pub fn out(&self) -> &Bus {
        &self.nodes[self.ids[&DEST]].as_deref().unwrap().outs[0]
    }
}

#[cfg(test)]
mod tests {
    use super::super::nodes::*;
    use super::*;

    /// What nobody has any more is still heard to its end.
    #[test]
    fn the_last_of_it_is_heard() {
        let mut g = Graph::new(1000., 1);
        let (s, d) = (one(&mut g, 1.), late(&mut g, 700.));
        assert!(g.tie(s, 0, d, To::In(0)) && g.tie(d, 0, DEST, To::In(0)));
        if let Kind::Steady(w) = &mut g.node(s).unwrap().kind {
            w.stop = 0.01;
        }
        g.leave(s);
        g.leave(d);
        let l = run(&mut g, 8);
        assert!((0..1024).all(|i| l[i] == if (700..710).contains(&i) { 1. } else { 0. }) && g.ids.len() == 3);
        run(&mut g, 256);
        assert_eq!(g.ids.len(), 2);
        // Some make something of nothing.
        let mut bend = Box::new(Bend::default());
        bend.curve = Some([0.5, 0.5].into());
        let b = g.add(Kind::Bend(bend), vec![], 1, 1);
        g.tie(b, 0, DEST, To::In(0));
        g.leave(b);
        assert!(run(&mut g, 600).iter().all(|v| *v == 0.5));
    }

    fn p(v: f64) -> Param {
        Param::new(v, v, f32::MIN as f64, f32::MAX as f64, false)
    }
    fn one(g: &mut Graph, v: f64) -> u32 {
        g.add(Kind::Steady(When { start: Some(0.), ..Default::default() }), vec![p(v)], 0, 1)
    }
    fn gain(g: &mut Graph, v: f64) -> u32 {
        g.add(Kind::Gain, vec![p(v)], 1, 1)
    }
    fn late(g: &mut Graph, frames: f64) -> u32 {
        g.add(Kind::Late(Box::new(Late::new(2000.))), vec![p(frames / 1000.)], 1, 1)
    }
    fn run(g: &mut Graph, n: usize) -> Vec<f32> {
        (0..n).flat_map(|_| {
            g.turn();
            *g.out().ch(0)
        }).collect()
    }

    #[test]
    fn what_goes_where() {
        let mut g = Graph::new(1000., 1);
        let (a, b, c) = (one(&mut g, 2.), one(&mut g, 3.), gain(&mut g, 10.));
        assert!(g.tie(a, 0, c, To::In(0)) && g.tie(b, 0, c, To::In(0)) && g.tie(b, 0, c, To::In(0)) && g.tie(c, 0, DEST, To::In(0)));
        assert!(!g.tie(a, 1, c, To::In(0)) && !g.tie(a, 0, c, To::In(1)) && !g.tie(a, 0, c, To::Param(1)) && !g.tie(99, 0, c, To::In(0)) && !g.tie(DEST, 1, c, To::In(0)));
        assert_eq!(run(&mut g, 1), [50.; Q]);
        // One of them changes how loud it is as well.
        assert!(g.tie(a, 0, c, To::Param(0)));
        assert_eq!(run(&mut g, 1), [60.; Q]);
        assert!(g.untie(a, None, Some(c), Some(To::In(0))) && !g.untie(a, None, Some(c), Some(To::In(0))));
        assert_eq!(run(&mut g, 1), [36.; Q]);
        assert!(g.untie(a, None, None, None) && g.untie(b, Some(0), None, None) && !g.untie(b, None, None, None));
        assert_eq!(run(&mut g, 1), [0.; Q]);
        assert_eq!(g.frame, 4 * Q as u64);
    }

    #[test]
    fn circles_need_something_late() {
        let mut g = Graph::new(1000., 1);
        let (a, b, c) = (one(&mut g, 1.), gain(&mut g, 0.5), gain(&mut g, 1.));
        for (x, y) in [(a, b), (b, c), (c, b), (c, DEST), (a, DEST)] {
            assert!(g.tie(x, 0, y, To::In(0)));
        }
        // It cannot be known what comes first, so there is nothing.
        assert_eq!(run(&mut g, 1), [1.; Q]);
        assert!(g.untie(c, None, Some(b), None));
        let d = late(&mut g, 200.);
        assert!(g.tie(c, 0, d, To::In(0)) && g.tie(d, 0, b, To::In(0)) && g.tie(c, 0, c, To::Param(0)));
        assert_eq!(run(&mut g, 1), [1.; Q]);
        assert!(g.untie(c, None, None, Some(To::Param(0))));
        let l = run(&mut g, 5);
        // Half of it, and half of that again after 200 frames.
        assert!((0..640).all(|i| l[i] == 1. + [0.5, 0.75, 0.875, 0.9375][i / 200]), "{l:?}");
        // One that is late by less than a piece is not in a circle, and one that is, is.
        let mut g = Graph::new(1000., 1);
        let (a, d) = (one(&mut g, 1.), late(&mut g, 3.));
        assert!(g.tie(a, 0, d, To::In(0)) && g.tie(d, 0, DEST, To::In(0)));
        assert_eq!(run(&mut g, 1)[..5], [0., 0., 0., 1., 1.]);
        assert!(g.tie(d, 0, d, To::In(0)));
        let l = run(&mut g, 2);
        assert!(l[..Q] == [1.; Q] && l[Q..] == [2.; Q], "{l:?}");
    }

    #[test]
    fn what_nobody_hears_goes_away() {
        let mut g = Graph::new(1000., 2);
        for _ in 0..50 {
            let s = g.add(Kind::Steady(When { start: Some(g.now()), stop: g.now() + 0.05, done: false }), vec![p(1.)], 0, 1);
            let (v, d) = (gain(&mut g, 0.5), late(&mut g, 300.));
            assert!(g.tie(s, 0, v, To::In(0)) && g.tie(v, 0, d, To::In(0)) && g.tie(d, 0, DEST, To::In(0)));
            [s, v, d].iter().for_each(|n| g.leave(*n));
            run(&mut g, 1);
            assert_eq!(g.ended, [s]);
            g.ended.clear();
            // What is late is still to be heard.
            assert!(g.ids.len() > 2 && run(&mut g, 4).iter().any(|v| *v == 0.5));
        }
        run(&mut g, 300);
        assert_eq!((g.ids.len(), g.ties.len()), (2, 0));
        assert!(g.nodes.len() < 200);
        // What script still has stays, with what comes to it.
        let (s, v) = (one(&mut g, 1.), gain(&mut g, 1.));
        assert!(g.tie(s, 0, v, To::In(0)) && g.tie(v, 0, DEST, To::In(0)));
        g.leave(v);
        assert!(run(&mut g, 300)[..] == [1.; 300 * Q] && g.ids.len() == 4);
        // And what does not go anywhere is of no use, if it was not a source that is still to end.
        assert!(g.untie(v, None, None, None));
        run(&mut g, 2);
        assert_eq!(g.ids.len(), 3);
        // A long chain is not too much.
        let mut last = s;
        for _ in 0..50_000 {
            let n = gain(&mut g, 1.);
            assert!(g.tie(last, 0, n, To::In(0)));
            last = n;
        }
        assert!(g.tie(last, 0, DEST, To::In(0)));
        assert_eq!(run(&mut g, 1), [1.; Q]);
    }

    #[test]
    fn channels_apart_and_together() {
        let mut g = Graph::new(1000., 2);
        let (a, b) = (one(&mut g, 1.), one(&mut g, 2.));
        let (m, s) = (g.add(Kind::Merge, vec![], 3, 1), g.add(Kind::Split, vec![], 1, 4));
        let n = g.node(m).unwrap();
        (n.count, n.mode) = (1, Mode::Explicit);
        let n = g.node(s).unwrap();
        (n.count, n.mode, n.speakers) = (4, Mode::Explicit, false);
        assert!(g.tie(a, 0, m, To::In(0)) && g.tie(b, 0, m, To::In(2)) && g.tie(m, 0, s, To::In(0)));
        g.node(DEST).unwrap().speakers = false;
        let m2 = g.add(Kind::Merge, vec![], 2, 1);
        assert!(g.tie(s, 2, m2, To::In(0)) && g.tie(s, 0, m2, To::In(1)) && g.tie(m2, 0, DEST, To::In(0)));
        g.turn();
        assert_eq!((g.out().n, g.out().ch(0)[5], g.out().ch(1)[5]), (2, 2., 1.));
    }
}
