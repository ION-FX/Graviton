//! Encoded frames waiting to be played, by the rules of Media Source Extensions.
use super::*;
use std::collections::BTreeMap;

/// Frames in the order in which they are decoded. The number keeps those with the same time apart.
pub type Key = (Us, u32);

#[derive(Default)]
pub struct Buffer {
    list: BTreeMap<Key, Arc<Packet>>,
    bytes: usize,
    no: u32,
    /// Where they start and end, joined where they touch.
    ranges: Vec<(Us, Us)>,
    stale: bool,
    /// The largest distance between decoding and showing a frame.
    reorder: Us,
    /// What the frames added last belong to.
    last: Option<(Us, Us)>,
    high: Option<Us>,
    need_key: bool,
    /// They come from a file, where a hole is just a hole.
    pub file: bool,
}

/// Gaps of this size between frames do not count.
pub const GAP: Us = 120_000;

impl Buffer {
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    /// The time of what was added last, unless it has been cut off.
    pub fn at(&self) -> Option<Us> {
        self.last.map(|l| l.0)
    }
    /// What comes next starts anew.
    pub fn cut(&mut self) {
        (self.last, self.high, self.need_key) = (None, None, true);
    }

    pub fn ranges(&mut self) -> &[(Us, Us)] {
        if std::mem::take(&mut self.stale) {
            let mut v: Vec<(Us, Us)> = self.list.values().map(|p| (p.pts, p.pts + p.dur)).collect();
            v.sort_unstable();
            self.ranges.clear();
            for r in v {
                match self.ranges.last_mut() {
                    Some(l) if r.0 <= l.1 + GAP => l.1 = l.1.max(r.1),
                    _ => self.ranges.push(r),
                }
            }
        }
        &self.ranges
    }
    /// The end of what is there from `t` on without a gap.
    pub fn until(&mut self, t: Us) -> Option<Us> {
        self.ranges().iter().find(|r| (r.0 <= t + GAP || r.0 < SEC) && t < r.1).map(|r| r.1)
    }
    pub fn end(&mut self) -> Us {
        self.ranges().last().map_or(0, |r| r.1)
    }

    /// Whether there was something at `t` that had to make room for others.
    pub fn lost(&mut self, t: Us) -> bool {
        self.until(t).is_none() && t < self.end()
    }

    /// Adds a frame. `window` is what may be kept of it.
    pub fn add(&mut self, mut p: Packet, window: (Us, Us)) {
        p.dur = p.dur.clamp(1, 60 * SEC);
        if self.last.is_some_and(|(t, d)| p.dts < t || p.dts - t > (2 * d).max(GAP) && !self.file) {
            self.cut();
        }
        if p.pts < window.0 || p.pts + p.dur > window.1.saturating_add(1) {
            if p.pts + p.dur <= window.0 || p.pts >= window.1 || p.track.codec.video() {
                self.need_key = true;
                return;
            }
        }
        if self.need_key && !p.key {
            return;
        }
        self.need_key = false;
        let end = p.pts + p.dur;
        // Whatever was here before goes, and everything that cannot be shown without it.
        let from = match self.high {
            Some(h) if h <= p.pts + p.dur => Some(h.min(p.pts)),
            Some(_) => None,
            None => Some(p.pts),
        };
        let first = self.last.is_none();
        if let Some(a) = from {
            // Frames that follow each other must not remove one another by a rounding error.
            self.remove(a + 1000.min(p.dur / 4), end - 1000.min(p.dur / 4), first.then_some(p.dts), self.no);
        }
        if first {
            self.no += 1;
        }
        self.reorder = self.reorder.max((p.pts - p.dts).abs());
        self.high = Some(self.high.map_or(end, |h| h.max(end)));
        self.last = Some((p.dts, p.dur));
        self.bytes += p.size();
        self.stale = true;
        if let Some(old) = self.list.insert((p.dts, self.no), Arc::new(p)) {
            self.bytes -= old.size();
        }
    }

    /// Removes frames that show between `a` and `b`, and those that depend on them; not the ones
    /// with the number `not`. Frames decoded after `dts` cannot stay if they show before `a`.
    fn remove(&mut self, a: Us, b: Us, dts: Option<Us>, not: u32) {
        let fresh = dts.is_some();
        let keep = |k: &Key| !fresh && k.1 == not;
        let hits: Vec<Key> = self
            .list
            .range((a.saturating_sub(self.reorder + 60 * SEC), 0)..=(b.saturating_add(self.reorder), u32::MAX))
            .filter(|(k, p)| !keep(k) && (p.pts < b && p.pts + p.dur > a && p.pts >= a - p.dur / 2 || dts.is_some_and(|d| k.0 >= d && p.pts < b)))
            .map(|(k, _)| *k)
            .collect();
        for k in hits {
            if !self.list.contains_key(&k) {
                continue;
            }
            // Up to the next frame that needs no others.
            let rest: Vec<Key> = self.list.range(k..).filter(|(q, _)| !keep(q)).enumerate().take_while(|(i, (_, p))| *i == 0 || !p.key).map(|(_, (k, _))| *k).collect();
            rest.iter().for_each(|k| self.drop(k));
        }
    }
    fn drop(&mut self, k: &Key) {
        if let Some(p) = self.list.remove(k) {
            self.bytes -= p.size();
            self.stale = true;
            // Without the frame that was added last, those that follow it cannot be decoded.
            if self.last.is_some_and(|l| (l.0, self.no) == *k) {
                self.cut();
            }
        }
    }

    /// `SourceBuffer.remove`.
    pub fn erase(&mut self, a: Us, b: Us) {
        // Sound may begin a moment before 0.
        let hits: Vec<Key> = self.list.iter().filter(|(_, p)| p.pts.max(0) >= a && p.pts < b).map(|(k, _)| *k).collect();
        for k in hits {
            if self.list.contains_key(&k) {
                let rest: Vec<Key> = self.list.range(k..).enumerate().take_while(|(i, (_, p))| *i == 0 || !p.key).map(|(_, (k, _))| *k).collect();
                rest.iter().for_each(|k| self.drop(k));
            }
        }
    }

    /// Makes room until no more than `max` bytes are left: first what lies behind `now`, then
    /// what is not connected to it. Returns whether that was enough.
    pub fn evict(&mut self, now: Us, max: usize) -> bool {
        // Where playing could start again without what goes.
        let keep = self.list.range(..=(now, u32::MAX)).rev().find(|(_, p)| p.key && p.pts <= now - 2 * SEC).map(|(k, _)| *k);
        while self.bytes > max {
            match self.list.first_key_value().map(|(k, _)| *k).filter(|k| keep.is_some_and(|q| *k < q)) {
                Some(k) => self.drop(&k),
                None => break,
            }
        }
        let end = self.until(now).unwrap_or(now) + 30 * SEC;
        while self.bytes > max {
            match self.list.last_key_value().filter(|(_, p)| p.pts > end).map(|(k, _)| *k) {
                Some(k) => self.drop(&k),
                None => break,
            }
        }
        // They must start with a frame that needs no others.
        while let Some((k, _)) = self.list.first_key_value().filter(|(_, p)| !p.key) {
            let k = *k;
            self.drop(&k);
        }
        self.bytes <= max
    }

    /// The frame to start decoding with in order to show `t`.
    pub fn start(&self, t: Us) -> Option<Key> {
        let hit = self.list.range(..=(t.saturating_add(GAP), u32::MAX)).rev().find(|(_, p)| p.key && p.pts <= t).map(|(k, _)| *k);
        // It may begin a little later. At the start, many streams do.
        hit.or_else(|| self.first().filter(|(_, at)| *at <= t + GAP || *at < SEC).map(|(k, _)| k))
    }
    /// The first frame that needs no others, and its time.
    pub fn first(&self) -> Option<(Key, Us)> {
        self.list.iter().find(|(_, p)| p.key).map(|(k, p)| (*k, p.pts))
    }
    pub fn get(&self, k: &Key) -> Option<Arc<Packet>> {
        self.list.get(k).cloned()
    }
    /// The frame after `k`, even if that one is gone or has been replaced.
    pub fn after(&self, k: &Key) -> Option<(Key, Arc<Packet>)> {
        self.list.range((k.0 + 1, 0)..).next().map(|(k, p)| (*k, p.clone()))
    }
    /// The last frame up to `t` from which decoding can start, if it comes after `k`.
    pub fn skip_to(&self, k: &Key, t: Us) -> Option<Key> {
        self.start(t).filter(|n| n > k)
    }
}

/// What both have.
pub fn common(a: &[(Us, Us)], b: &[(Us, Us)]) -> Vec<(Us, Us)> {
    a.iter().flat_map(|x| b.iter().map(move |y| (x.0.max(y.0), x.1.min(y.1)))).filter(|r| r.0 < r.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn track(codec: Codec) -> Arc<Track> {
        Arc::new(Track { id: 1, codec, extra: vec![], size: (0, 0), pixel: (1, 1), turn: 0, rate: 0, channels: 0 })
    }
    /// Frames of 40 ms, every tenth of which starts a group.
    fn fill(b: &mut Buffer, t: &Arc<Track>, a: i64, n: i64, size: usize) {
        for i in a..a + n {
            b.add(Packet { track: t.clone(), pts: i * 40_000, dts: i * 40_000, dur: 40_000, key: i % 10 == 0, data: vec![a as u8; size].into(), veil: None }, (0, i64::MAX / 2));
        }
    }
    #[test]
    fn overlapping_frames_replace_others() {
        let t = track(Codec::H264);
        let mut b = Buffer::default();
        fill(&mut b, &t, 0, 50, 10);
        assert_eq!(b.ranges(), [(0, 2 * SEC)]);
        b.cut();
        fill(&mut b, &t, 20, 20, 10);
        assert_eq!((b.ranges().to_vec(), b.list.len()), (vec![(0, 2 * SEC)], 50));
        assert!(b.list.values().filter(|p| p.data[0] == 20).count() == 20);
        // In the middle of a group: what depends on the replaced frames goes too.
        b.cut();
        for i in 10..15 {
            b.add(Packet { track: t.clone(), pts: i * 40_000, dts: i * 40_000, dur: 40_000, key: i == 10, data: vec![1].into(), veil: None }, (0, i64::MAX / 2));
        }
        assert_eq!(b.ranges(), [(0, 600_000), (800_000, 2 * SEC)]);
    }
    #[test]
    fn frames_without_their_group_are_left_out() {
        let t = track(Codec::Vp9);
        let mut b = Buffer::default();
        b.cut();
        fill(&mut b, &t, 5, 10, 10);
        assert_eq!(b.ranges(), [(400_000, 600_000)]);
        assert_eq!([500_000, 700_000].map(|t| b.lost(t)), [false, false]);
        // A gap larger than a frame needs a new start.
        fill(&mut b, &t, 25, 10, 10);
        assert_eq!(b.ranges(), [(400_000, 600_000), (1_200_000, 1_400_000)]);
        b.erase(0, 500_000);
        assert_eq!(b.ranges(), [(1_200_000, 1_400_000)]);
        assert_eq!([100_000, 1_100_000].map(|t| b.lost(t)), [true, false]);
        // A group goes on after something else has been removed, but not without its beginning.
        fill(&mut b, &t, 35, 7, 10);
        b.erase(0, 1_300_000);
        fill(&mut b, &t, 42, 6, 10);
        assert_eq!(b.ranges(), [(1_600_000, 1_920_000)]);
        b.erase(1_600_000, 1_700_000);
        fill(&mut b, &t, 48, 6, 10);
        assert_eq!(b.ranges(), [(2_000_000, 2_160_000)]);
    }
    #[test]
    fn reordered_frames_stay_together() {
        // I P B B in decoding order, as H.264 has it.
        let t = track(Codec::H264);
        let mut b = Buffer::default();
        for (i, p) in [2, 5, 3, 4, 8, 6, 7].into_iter().enumerate() {
            b.add(Packet { track: t.clone(), pts: p * 40_000, dts: i as i64 * 40_000, dur: 40_000, key: i == 0, data: vec![0].into(), veil: None }, (0, i64::MAX / 2));
        }
        assert_eq!((b.ranges().to_vec(), b.list.len()), (vec![(80_000, 360_000)], 7));
        assert_eq!(b.start(120_000), Some((0, 1)));
    }
    #[test]
    fn makes_room_behind_first() {
        let t = track(Codec::H264);
        let mut b = Buffer::default();
        fill(&mut b, &t, 0, 1000, 1000);
        let all = b.bytes();
        assert!(b.evict(20 * SEC, all * 3 / 4));
        assert!(b.start(20 * SEC).is_some() && b.ranges()[0].0 > 8 * SEC && b.end() == 40 * SEC);
        // What is needed next stays.
        assert!(!b.evict(20 * SEC, 1000));
        assert!(b.until(20 * SEC) == Some(40 * SEC));
        b.erase(0, i64::MAX);
        assert_eq!((b.bytes(), b.is_empty()), (0, true));
    }
}
