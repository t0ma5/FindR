//! Threads that wait for work, so a key press doesn't pay for starting them.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone, Copy)]
struct Job {
    f: *const (dyn Fn(usize) + Sync),
    next: *const AtomicUsize,
    n: usize,
}
unsafe impl Send for Job {}

struct State {
    job: Option<Job>,
    round: u64,
    busy: usize,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    start: Condvar,
    done: Condvar,
}

pub struct Pool {
    shared: Arc<Shared>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

fn work(job: Job) {
    // SAFETY: `run` keeps both alive until every worker has reported back.
    let (f, next) = unsafe { (&*job.f, &*job.next) };
    loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= job.n {
            return;
        }
        f(i);
    }
}

impl Pool {
    pub fn new(threads: usize) -> Pool {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { job: None, round: 0, busy: 0, stop: false }),
            start: Condvar::new(),
            done: Condvar::new(),
        });
        let threads = (1..threads.max(1))
            .map(|_| {
                let s = shared.clone();
                std::thread::Builder::new()
                    .stack_size(256 << 10)
                    .spawn(move || {
                        let mut seen = 0;
                        loop {
                            let mut st = s.state.lock().unwrap();
                            while st.round == seen && !st.stop {
                                st = s.start.wait(st).unwrap();
                            }
                            if st.stop {
                                return;
                            }
                            seen = st.round;
                            let job = st.job.unwrap();
                            drop(st);
                            work(job);
                            let mut st = s.state.lock().unwrap();
                            st.busy -= 1;
                            if st.busy == 0 {
                                s.done.notify_one();
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        Pool { shared, threads }
    }

    /// Calls `f(0)` to `f(n - 1)`, spread over the threads, and returns when all are done.
    pub fn run(&mut self, n: usize, f: &(dyn Fn(usize) + Sync)) {
        let next = AtomicUsize::new(0);
        // SAFETY: only the lifetime changes; see `work`.
        let f: &'static (dyn Fn(usize) + Sync) = unsafe { std::mem::transmute(f) };
        let job = Job { f, next: &next, n };
        {
            let mut st = self.shared.state.lock().unwrap();
            st.job = Some(job);
            st.round += 1;
            st.busy = self.threads.len();
            self.shared.start.notify_all();
        }
        work(job);
        let mut st = self.shared.state.lock().unwrap();
        while st.busy > 0 {
            st = self.shared.done.wait(st).unwrap();
        }
        st.job = None;
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().stop = true;
        self.shared.start.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}
