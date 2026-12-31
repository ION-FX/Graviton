//! Channels whose ends are in different processes. Either process knows its way to the other one by a key, and here is
//! where that leads. Nobody can use a way that it has not been given.
use super::{Bytes, Hub};
use crate::serve::talk::Tell;
use std::collections::HashMap;
use std::sync::Arc;

/// So many can start at one process, and come with one message.
const EACH: usize = 10_000;
const MOST: usize = 1000;

/// A process, and a key of it.
type Way = (u32, u32);
#[derive(Default)]
pub struct Ways {
    last: u32,
    to: HashMap<Way, Way>,
}
impl Ways {
    fn open(&mut self, from: u32, to: u32) -> Option<u32> {
        let many = |p: u32| self.to.keys().filter(|w| w.0 == p).count() >= EACH;
        if many(from) || many(to) {
            return None;
        }
        // Not one that is still in use, when the numbers come again.
        while {
            self.last = self.last.wrapping_add(1).max(1);
            [from, to].iter().any(|p| self.to.contains_key(&(*p, self.last)))
        } {}
        let key = self.last;
        self.to.insert((from, key), (to, key));
        self.to.insert((to, key), (from, key));
        Some(key)
    }
    /// A process has given away both ends of what goes through it. What is still on its way there can go on.
    pub fn join(&mut self, peer: u32, a: u32, b: u32) {
        if let (Some(&x), Some(&y)) = (self.to.get(&(peer, a)), self.to.get(&(peer, b))) {
            if self.to.get(&x) == Some(&(peer, a)) && self.to.get(&y) == Some(&(peer, b)) && a != b {
                self.to.insert(x, y);
                self.to.insert(y, x);
            }
        }
    }
    pub fn leave(&mut self, peer: u32) {
        self.to.retain(|w, _| w.0 != peer);
    }
}
impl Hub {
    /// The ends with these tickets go from one process to another with a message that comes right after this.
    pub(super) fn hand(&mut self, from: u32, to: u32, tickets: Vec<f64>) {
        if from == to {
            return;
        }
        for ticket in tickets.into_iter().take(MOST) {
            let Some(key) = self.ways.open(from, to) else { return };
            self.tell((to, 0), Tell::PortNew { ticket, key }, None);
            self.tell((from, 0), Tell::PortFar { ticket, key }, None);
        }
    }
    pub(super) fn port(&mut self, peer: u32, key: u32, tickets: Vec<f64>, data: Vec<u8>) {
        let Some(&(to, there)) = self.ways.to.get(&(peer, key)) else { return };
        self.hand(peer, to, tickets);
        let data: Bytes = Arc::new(data);
        self.tell((to, 0), Tell::Port(there), Some(data));
    }
    pub(super) fn port_end(&mut self, peer: u32, key: u32) {
        let Some(w) = self.ways.to.remove(&(peer, key)) else { return };
        // It may lead somewhere else by now.
        if self.ways.to.get(&w) == Some(&(peer, key)) {
            self.ways.to.remove(&w);
            self.tell((w.0, 0), Tell::PortEnd(w.1), None);
        }
    }
}
