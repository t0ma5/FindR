//! `copies:`: the reader compares files, and those with the same content are shown next to each other.

use super::*;
use findr_core::copies::Copies;
use findr_core::reader::{Job, Progress, PROBLEMS};
use std::time::Duration;

#[derive(Default)]
pub struct Same {
    /// None when `copies:` isn't typed.
    now: RefCell<Option<Copies>>,
    /// What is sent when nothing was typed for a moment.
    rows: RefCell<Vec<Id>>,
    /// Which copy a row is, and of how many.
    numbers: RefCell<HashMap<Id, (u32, u32)>>,
    /// Of the rounds before this one.
    problems: Cell<[u32; PROBLEMS]>,
    /// When the rows were last put together, and how long that took.
    shown: Cell<Option<(Instant, Duration)>>,
    /// Copies were found since then that the rows don't show yet.
    unshown: Cell<bool>,
}

impl App {
    /// `rows`: what the other words have found.
    pub fn prepare_copies(&self, rows: Vec<Id>) {
        *self.same.rows.borrow_mut() = rows;
    }

    pub fn forget_copies(&self) {
        let s = &self.same;
        s.now.borrow_mut().take();
        *s.rows.borrow_mut() = Vec::new();
        *s.numbers.borrow_mut() = HashMap::new();
        s.problems.set([0; PROBLEMS]);
        s.shown.set(None);
        s.unshown.set(false);
    }

    pub fn start_copies(&self) -> bool {
        if !self.query.borrow().copies {
            return false;
        }
        let rows = self.same.rows.take();
        *self.same.now.borrow_mut() = Some(Copies::new(&self.store.borrow(), &rows));
        drop(rows);
        self.next_round();
        true
    }

    /// Sends the next files, or ends.
    fn next_round(&self) {
        let round = self.same.now.borrow_mut().as_mut().and_then(Copies::round);
        let (before, total) = self.same.now.borrow().as_ref().map_or((0, 0), |c| (c.before, c.total));
        let Some((depth, ids)) = round else {
            self.inside.show_state(false, before, total, self.same.problems.get());
            self.show_copies();
            return;
        };
        let files = {
            let store = self.store.borrow();
            ids.iter().map(|id| String::from_utf8_lossy(&store.path(*id)).into_owned()).collect()
        };
        self.inside.show_state(true, before, total, self.same.problems.get());
        self.send_job(Job { prints: Some(depth), files, ..Default::default() });
        unsafe { InvalidateRect(self.window.get(), null(), 0) };
    }

    /// What the reader says while it makes fingerprints. False when that isn't what it does.
    pub fn take_prints(&self, news: &[Progress]) -> bool {
        if self.same.now.borrow().is_none() {
            return false;
        }
        for p in news {
            let mut new = false;
            let mut problems = self.same.problems.get();
            {
                let store = self.store.borrow();
                let mut now = self.same.now.borrow_mut();
                let c = now.as_mut().unwrap();
                for h in &p.hits {
                    new |= h.print.as_ref().is_some_and(|print| c.take(&store, h.file as usize, print));
                }
                problems.iter_mut().zip(p.problems).for_each(|(a, b)| *a += b);
                self.inside.show_state(true, c.before + p.done, c.total, problems);
            }
            // it may have come too early to be shown, and then nothing new comes for a long time
            self.same.unshown.set(self.same.unshown.get() || new);
            if p.over {
                self.same.problems.set(problems);
                self.next_round();
                return true;
            }
            // The more there is to show, the longer it takes: at most a tenth of the time goes into that.
            let late = self.same.shown.get().is_none_or(|(at, took)| at.elapsed() > took * 10);
            if self.same.unshown.get() && late {
                self.show_copies();
            }
        }
        // the middle of the window says if it is still looking
        if self.rows.borrow().is_empty() {
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
        } else {
            self.redraw_status();
        }
        true
    }

    /// The rows again, in the order of the columns, without what is gone. False when there are no copies to show.
    pub fn show_copies(&self) -> bool {
        let t = Instant::now();
        let (sort, down) = self.sort.get();
        let rows = match &*self.same.now.borrow() {
            Some(c) => c.rows(&self.store.borrow(), sort, down),
            // still waiting for a moment without typing
            None => return self.query.borrow().copies,
        };
        self.same.unshown.set(false);
        *self.same.numbers.borrow_mut() = rows.iter().map(|r| (r.0, (r.1, r.2))).collect();
        let first = self.nobody_moved();
        self.show_rows(Query::parse(&self.typed()), rows.into_iter().map(|r| r.0).collect(), !first);
        self.same.shown.set(Some((Instant::now(), t.elapsed())));
        true
    }

    pub fn stop_copies(&self) {
        if let Some(c) = self.same.now.borrow_mut().as_mut() {
            c.stop();
        }
    }

    /// Stands in front of the path. Empty for all other rows.
    pub fn copy_number(&self, id: Id) -> String {
        self.same.numbers.borrow().get(&id).map_or(String::new(), |&(k, of)| text::copy_of(k as usize, of as usize))
    }
}

