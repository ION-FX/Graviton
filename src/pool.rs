//! A few threads for work that need not hold up a page: decoding pictures and compiling scripts.
//! They go away when there is nothing to do.
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

struct Pool {
    /// Scripts, and everything else, which is over sooner.
    jobs: [VecDeque<Job>; 2],
    /// How many threads are busy with each.
    busy: [usize; 2],
    threads: usize,
    idle: usize,
}
static POOL: Mutex<Pool> = Mutex::new(Pool { jobs: [VecDeque::new(), VecDeque::new()], busy: [0; 2], threads: 0, idle: 0 });
static WAKE: Condvar = Condvar::new();

impl Pool {
    /// Pictures do not have to wait for all the scripts, nor scripts for all the pictures.
    fn next(&mut self) -> Option<(usize, Job)> {
        let k = if self.jobs[0].is_empty() || !self.jobs[1].is_empty() && self.busy[1] <= self.busy[0] { 1 } else { 0 };
        self.jobs[k].pop_front().map(|j| (k, j))
    }
}

/// Runs something that takes milliseconds.
pub fn run(j: impl FnOnce() + Send + 'static) {
    add(1, Box::new(j))
}
/// Runs something that may take much longer.
pub fn run_long(j: impl FnOnce() + Send + 'static) {
    add(0, Box::new(j))
}
fn add(k: usize, j: Job) {
    let mut p = POOL.lock().unwrap();
    p.jobs[k].push_back(j);
    if p.idle < p.jobs[0].len() + p.jobs[1].len() && p.threads < most() {
        p.threads += 1;
        // The stack has to do for parsing deeply nested scripts.
        if std::thread::Builder::new().name("worker".into()).stack_size(8 << 20).spawn(work).is_err() {
            p.threads -= 1;
        }
    }
    drop(p);
    WAKE.notify_one();
}

/// The page itself and the network need a core too; a third thread only slowed pages down on four.
fn most() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get() - 1).clamp(1, 2))
}

fn work() {
    let mut p = POOL.lock().unwrap();
    loop {
        if let Some((k, j)) = p.next() {
            p.busy[k] += 1;
            drop(p);
            let _ = catch_unwind(AssertUnwindSafe(j));
            p = POOL.lock().unwrap();
            p.busy[k] -= 1;
            continue;
        }
        p.idle += 1;
        let (g, t) = WAKE.wait_timeout(p, Duration::from_secs(5)).unwrap();
        p = g;
        p.idle -= 1;
        if t.timed_out() && p.jobs.iter().all(|j| j.is_empty()) {
            p.threads -= 1;
            return;
        }
    }
}
