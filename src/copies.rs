//! Files with the same content, for `copies:`.
//!
//! Only files of the same size can be copies. Of those the beginnings are compared, and only where these are the same the
//! whole files. The largest come first: there is most to win. What is compared are fingerprints (SHA-256) that the
//! reader makes, see `read::print`.

use crate::read::{Print, START};
use crate::store::{Id, Key, Sort, Store};
use std::collections::HashMap;

/// How much of a file is read.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Depth {
    Start,
    Whole,
}

/// So many files are sent at once, and the rest of those with the same size.
const AT_ONCE: usize = 5000;

struct Member {
    id: Id,
    /// As it was before its content was read.
    mtime: u32,
    /// See `Print::file`.
    file: (u32, u64),
}

pub struct Copies {
    /// Size, place and date, the largest first. Each size is there at least twice.
    todo: Vec<(u64, Id, u32)>,
    next: usize,
    sent: Vec<(u64, Id, u32)>,
    depth: Depth,
    /// Files of this round by their size and beginning, where that is not all of them.
    begin_alike: HashMap<(u64, [u8; 32]), Vec<Member>>,
    same: HashMap<(u64, [u8; 32]), Vec<Member>>,
    /// All that was sent before this round, and all that is known to come.
    pub before: usize,
    pub total: usize,
}

/// Adds a file, unless it is there already: under another name, on another way, or told twice because the reader had to
/// start again.
fn add(to: &mut Vec<Member>, m: Member) {
    let same = |o: &Member| {
        let unknown = o.file.1 == 0 && m.file.1 == 0;
        // Some network drives give no number. Two places on them can be two ways to one file, and whoever deletes a "copy"
        // there would lose the only one: so only what lies in the same place counts.
        o.id == m.id || if unknown { o.id.drive() != m.id.drive() } else { o.file == m.file }
    };
    if !to.iter().any(same) {
        to.push(m);
    }
}

impl Copies {
    /// Of `rows` those that could be copies of each other.
    pub fn new(store: &Store, rows: &[Id]) -> Copies {
        let mut all: Vec<(u64, u32, Id)> = rows
            .iter()
            .filter_map(|&id| {
                let (x, i) = (&store.drives[id.drive()], id.slot());
                let size = x.size(i);
                (!x.offline && !x.is_dir(i) && size > 0).then(|| (size, x.rec[i], id))
            })
            .collect();
        all.sort_unstable_by(|a, b| b.0.cmp(&a.0).then((a.2.drive(), a.1, a.2 .0).cmp(&(b.2.drive(), b.1, b.2 .0))));
        // several names of one file
        all.dedup_by(|a, b| (a.1, a.2.drive()) == (b.1, b.2.drive()));
        // The date is written down now, and not when the answer comes: a file that is written to after it was read
        // has another date by then, and what was read of it is no longer what it holds.
        let dated = |a: &(u64, u32, Id)| (a.0, a.2, store.drives[a.2.drive()].mtime[a.2.slot()]);
        let todo: Vec<(u64, Id, u32)> =
            all.chunk_by(|a, b| a.0 == b.0).filter(|c| c.len() > 1).flatten().map(dated).collect();
        let total = todo.len();
        Copies {
            todo,
            next: 0,
            sent: Vec::new(),
            depth: Depth::Start,
            begin_alike: HashMap::new(),
            same: HashMap::new(),
            before: 0,
            total,
        }
    }

    /// What to read next, when all that was sent before is done. None: that was all.
    pub fn round(&mut self) -> Option<(Depth, Vec<Id>)> {
        self.before += self.sent.len();
        self.sent.clear();
        // a round has all files of a size, so nothing more comes to those that are alone
        self.same.retain(|_, m: &mut Vec<Member>| m.len() > 1);
        for ((size, _), m) in std::mem::take(&mut self.begin_alike) {
            if m.len() > 1 {
                self.sent.extend(m.iter().map(|m| (size, m.id, m.mtime)));
            }
        }
        if !self.sent.is_empty() {
            self.sent.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1 .0.cmp(&b.1 .0)));
            self.total += self.sent.len();
            self.depth = Depth::Whole;
        } else {
            let mut end = (self.next + AT_ONCE).min(self.todo.len());
            while end > self.next && end < self.todo.len() && self.todo[end].0 == self.todo[end - 1].0 {
                end += 1;
            }
            self.sent.extend_from_slice(&self.todo[self.next..end]);
            self.next = end;
            self.depth = Depth::Start;
        }
        (!self.sent.is_empty()).then(|| (self.depth, self.sent.iter().map(|s| s.1).collect()))
    }

    /// Nothing more is read. What was found stays.
    pub fn stop(&mut self) {
        self.todo = Vec::new();
        self.next = 0;
        self.sent = Vec::new();
        self.begin_alike = HashMap::new();
    }

    /// `file`: its place in the round. True when there is something new to show.
    pub fn take(&mut self, store: &Store, file: usize, p: &Print) -> bool {
        let Some(&(size, id, mtime)) = self.sent.get(file) else { return false };
        // it has changed since its size and date were written down
        if p.size != size || store.drives[id.drive()].mtime[id.slot()] != mtime {
            return false;
        }
        let m = Member { id, mtime, file: p.file };
        if self.depth == Depth::Start && size > START {
            add(self.begin_alike.entry((size, p.digest)).or_default(), m);
            return false;
        }
        let same = self.same.entry((size, p.digest)).or_default();
        add(same, m);
        same.len() > 1
    }

    /// The copies that are still there and as they were, next to each other, in this order. Each with its number among
    /// its copies, and how many these are.
    pub fn rows(&self, store: &Store, sort: Sort, down: bool) -> Vec<(Id, u32, u32)> {
        let order = |a: &Key, b: &Key| if down { b.cmp(a) } else { a.cmp(b) };
        let mut groups: Vec<Vec<(Key, Id)>> = Vec::new();
        for ((size, _), m) in &self.same {
            let there = |m: &&Member| {
                let (x, i) = (&store.drives[m.id.drive()], m.id.slot());
                x.visible.has(i) && x.size(i) == *size && x.mtime[i] == m.mtime
            };
            if m.len() < 2 || m.iter().filter(there).count() < 2 {
                continue;
            }
            let mut g: Vec<(Key, Id)> = m.iter().filter(there).map(|m| (store.key(m.id, sort), m.id)).collect();
            g.sort_by(|a, b| order(&a.0, &b.0).then(a.1 .0.cmp(&b.1 .0)));
            groups.push(g);
        }
        groups.sort_by(|a, b| order(&a[0].0, &b[0].0).then(a[0].1 .0.cmp(&b[0].1 .0)));
        let number = |g: Vec<(Key, Id)>| {
            let n = g.len() as u32;
            g.into_iter().enumerate().map(move |(k, m)| (m.1, k as u32 + 1, n))
        };
        groups.into_iter().flat_map(number).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{fake, Index};
    use crate::search::Query;
    use crate::wire::State;

    fn store(files: &[(u32, &str, u64)]) -> Store {
        let items: Vec<_> = files.iter().map(|f| (f.0, 5, f.1.to_string(), false)).collect();
        let mut raw = fake::volume(&items);
        files.iter().for_each(|f| raw.size[f.0 as usize] = f.2);
        let mut s = Store::new();
        s.put("C:", vec![Index::build(raw, "C:", &[])]);
        s
    }

    fn name(s: &Store, id: Id) -> String {
        String::from_utf8_lossy(s.drives[0].names.get(id.slot())).into_owned()
    }

    /// Goes through all rounds. `content` gives a number for how a file begins and one for all of it.
    fn run(s: &Store, c: &mut Copies, content: &dyn Fn(&str) -> (u8, u8)) -> Vec<(Depth, usize)> {
        let mut rounds = Vec::new();
        while let Some((depth, ids)) = c.round() {
            rounds.push((depth, ids.len()));
            for (k, &id) in ids.iter().enumerate() {
                let (start, whole) = content(&name(s, id));
                let n = if depth == Depth::Start { start } else { whole };
                let x = &s.drives[0];
                let file = (1, x.rec[id.slot()] as u64);
                c.take(s, k, &Print { digest: [n; 32], size: x.size(id.slot()), file });
            }
        }
        rounds
    }

    #[test]
    fn same_size_then_start_then_all() {
        let big = START + 1;
        let mut s = store(&[
            (30, "a1", big), (31, "a2", big), (32, "a3 other start", big), (33, "a4 other end", big),
            (34, "s1", 10), (35, "s2", 10), (36, "s2 again", 10), (36, "s2 link", 10),
            (37, "alone", 11), (38, "zero", 0), (39, "zero too", 0),
        ]);
        let q = Query::parse("copies:");
        assert!(q.copies && !q.is_empty());
        let rows = s.find(&q, Sort::Name);
        assert_eq!(rows.len(), 11);
        let mut c = Copies::new(&s, &rows);
        let content = |n: &str| match n {
            "a1" | "a2" => (1, 1),
            "a3 other start" => (2, 2),
            "a4 other end" => (1, 3),
            _ => (7, 7),
        };
        // the second name of a file is no copy of it, and small files are known after their start
        assert_eq!(run(&s, &mut c, &content), [(Depth::Start, 7), (Depth::Whole, 3)]);
        assert_eq!((c.before, c.total), (10, 10));
        let show = |s: &Store, c: &Copies, sort, down| -> Vec<(String, u32, u32)> {
            c.rows(s, sort, down).into_iter().map(|r| (name(s, r.0), r.1, r.2)).collect()
        };
        let row = |n: &str, k, of| (n.to_string(), k, of);
        let by_size = show(&s, &c, Sort::Size, true);
        assert_eq!(by_size[..2], [row("a2", 1, 2), row("a1", 2, 2)]);
        assert_eq!(by_size.len(), 5);
        let by_name = show(&s, &c, Sort::Name, false);
        assert_eq!(by_name[..3], [row("a1", 1, 2), row("a2", 2, 2), row("s1", 1, 3)]);

        // one goes, one gets another date: no longer copies
        s.apply("C:", &[State { rec: 30, ..Default::default() }]);
        let s2 = State { rec: 35, size: 10, mtime: 99, names: vec![(5, b"s2".to_vec())], ..Default::default() };
        s.apply("C:", &[s2]);
        s.find(&q, Sort::Name);
        assert_eq!(show(&s, &c, Sort::Name, false), [row("s1", 1, 2), row("s2 again", 2, 2)]);
    }

    #[test]
    fn rounds_end_between_two_sizes() {
        let names: Vec<String> = (0..12_000).map(|k| format!("f{k}")).collect();
        // the same size for 4,000 files at a time
        let files: Vec<_> = names.iter().enumerate().map(|(k, n)| (30 + k as u32, n.as_str(), 1 + k as u64 / 4000)).collect();
        let mut s = store(&files);
        let rows = s.find(&Query::parse("copies:"), Sort::Date);
        let mut c = Copies::new(&s, &rows);
        assert_eq!(run(&s, &mut c, &|_| (1, 1)), [(Depth::Start, 8000), (Depth::Start, 4000)]);
        assert_eq!(c.rows(&s, Sort::Name, false).len(), 12_000);
        c.stop();
        assert!(c.round().is_none() && c.rows(&s, Sort::Name, false).len() == 12_000);
    }

    /// Written to after it was sent to be read: what was read of it may be what it held before.
    #[test]
    fn changed_while_it_was_read_is_no_copy() {
        let mut s = store(&[(30, "a", 5), (31, "b", 5)]);
        let q = Query::parse("copies:");
        let rows = s.find(&q, Sort::Name);
        let mut c = Copies::new(&s, &rows);
        c.round();
        let new = State { rec: 31, size: 5, mtime: 99, names: vec![(5, b"b".to_vec())], ..Default::default() };
        s.apply("C:", &[new]);
        s.find(&q, Sort::Name);
        for k in [0, 1] {
            c.take(&s, k, &Print { digest: [1; 32], size: 5, file: (1, 30 + k as u64) });
        }
        assert!(c.rows(&s, Sort::Name, false).is_empty());
    }

    /// Two network places that don't tell which file is which: it could be the same one.
    #[test]
    fn unknown_files_of_two_places_are_no_copies() {
        let mut s = store(&[(30, "a", 5), (31, "b", 5)]);
        let other = fake::volume(&[(30, 5, "a".to_string(), false)]);
        let mut x = Index::build(other, "N:", &[]);
        x.source = "N:".to_string();
        s.put("N:", vec![x]);
        let rows = s.find(&Query::parse("copies:"), Sort::Name);
        let (here, there): (Vec<Id>, Vec<Id>) = rows.iter().partition(|id| id.drive() == 0);
        let member = |id: Id, number: u64| Member { id, mtime: 0, file: (1, number) };
        let count = |all: [Member; 2]| {
            let mut to = Vec::new();
            all.into_iter().for_each(|m| add(&mut to, m));
            to.len()
        };
        assert_eq!(count([member(here[0], 0), member(there[0], 0)]), 1);
        assert_eq!(count([member(here[0], 0), member(here[1], 0)]), 2);
        assert_eq!(count([member(here[0], 7), member(there[0], 0)]), 2);
        assert_eq!(count([member(here[0], 7), member(there[0], 7)]), 1);
    }

    /// The same file on two ways, for example through a drive letter that stands for a folder.
    #[test]
    fn one_file_is_no_copy_of_itself() {
        let mut s = store(&[(30, "a", 5), (31, "b", 5)]);
        let rows = s.find(&Query::parse("copies:"), Sort::Name);
        for (file, want) in [((1, 77), 0), ((0, 0), 2)] {
            let mut c = Copies::new(&s, &rows);
            c.round();
            // the first one is told twice
            for k in [0, 0, 1] {
                c.take(&s, k, &Print { digest: [1; 32], size: 5, file });
            }
            assert_eq!(c.rows(&s, Sort::Name, false).len(), want);
        }
    }
}
