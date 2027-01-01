//! All drives together: searching, sorting, and keeping the order right while files change.

use crate::index::{Bits, Index};
use crate::places::Listing;
use crate::pool::Pool;
use crate::search::{search, Query};
use crate::wire::State;
use std::cmp::Ordering;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Name,
    Path,
    Size,
    Date,
}

/// One slot of one drive in four bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Id(pub u32);

const SLOT: u32 = 28;
pub const MOST_DRIVES: usize = 15;
/// Not a drive: the slot is a place in a list of things found in archives.
const IN_ARCHIVE: usize = 15;

impl Id {
    fn new(drive: usize, slot: usize) -> Id {
        Id((drive as u32) << SLOT | slot as u32)
    }
    pub fn in_archive(place: usize) -> Id {
        Id::new(IN_ARCHIVE, place)
    }
    pub fn is_in_archive(self) -> bool {
        self.drive() == IN_ARCHIVE
    }
    pub fn drive(self) -> usize {
        (self.0 >> SLOT) as usize
    }
    pub fn slot(self) -> usize {
        (self.0 & ((1 << SLOT) - 1)) as usize
    }
}

pub struct Store {
    pub drives: Vec<Index>,
    pool: Pool,
    sort: Sort,
    /// Everything in ascending order. Dead slots may stay in it: a search never finds them.
    order: Vec<Id>,
    ready: bool,
    touched: Vec<Id>,
}

fn by_name(a: &[u8], b: &[u8]) -> Ordering {
    a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase))
}

fn first_letters(name: &[u8]) -> u64 {
    let mut k = [0u8; 8];
    for (k, b) in k.iter_mut().zip(name) {
        *k = b.to_ascii_lowercase();
    }
    u64::from_be_bytes(k)
}

/// Sorts on all threads: pieces first, then merged two by two.
fn sort_all<T: Copy + Send + Sync>(pool: &mut Pool, v: &mut Vec<T>, cmp: &(dyn Fn(&T, &T) -> Ordering + Sync)) {
    let size = (v.len() / 8 + 1).max(4096);
    {
        let parts: Vec<Mutex<&mut [T]>> = v.chunks_mut(size).map(Mutex::new).collect();
        pool.run(parts.len(), &|i| parts[i].lock().unwrap().sort_unstable_by(cmp));
    }
    let mut runs: Vec<Vec<T>> = v.chunks(size).map(<[T]>::to_vec).collect();
    if runs.len() < 2 {
        return;
    }
    v.clear();
    while runs.len() > 1 {
        let pairs: Vec<Mutex<(Vec<T>, Vec<T>)>> = {
            let mut it = std::mem::take(&mut runs).into_iter();
            std::iter::from_fn(|| it.next().map(|a| Mutex::new((a, it.next().unwrap_or_default())))).collect()
        };
        pool.run(pairs.len(), &|i| {
            let mut p = pairs[i].lock().unwrap();
            if !p.1.is_empty() {
                p.0 = merge(&p.0, &p.1, cmp);
                p.1 = Vec::new();
            }
        });
        runs = pairs.into_iter().map(|p| p.into_inner().unwrap().0).collect();
    }
    *v = runs.pop().unwrap_or_default();
}

fn merge<T: Copy>(a: &[T], b: &[T], cmp: &(dyn Fn(&T, &T) -> Ordering + Sync)) -> Vec<T> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut k) = (0, 0);
    while i < a.len() && k < b.len() {
        if cmp(&b[k], &a[i]) == Ordering::Less {
            out.push(b[k]);
            k += 1;
        } else {
            out.push(a[i]);
            i += 1;
        }
    }
    out.extend_from_slice(&a[i..]);
    out.extend_from_slice(&b[k..]);
    out
}

/// Puts more things into a list that is in order already, without looking at all of it. `down`: the largest first.
pub fn merge_in<T: Copy, K: Ord>(list: &[T], more: Vec<T>, down: bool, key: impl Fn(T) -> K) -> Vec<T> {
    let mut more: Vec<(K, T)> = more.into_iter().map(|t| (key(t), t)).collect();
    more.sort_by(|a, b| if down { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) });
    let mut out = Vec::with_capacity(list.len() + more.len());
    let mut rest = list;
    for (k, t) in more {
        let n = rest.partition_point(|&x| if down { key(x) >= k } else { key(x) <= k });
        out.extend_from_slice(&rest[..n]);
        out.push(t);
        rest = &rest[n..];
    }
    out.extend_from_slice(rest);
    out
}

/// Compares two items in full.
fn compare(drives: &[Index], sort: Sort, a: Id, b: Id) -> Ordering {
    let (x, y) = (&drives[a.drive()], &drives[b.drive()]);
    let (i, k) = (a.slot(), b.slot());
    let name = || by_name(x.search_name(i), y.search_name(k));
    let first = match sort {
        Sort::Name => name(),
        Sort::Size => x.size(i).cmp(&y.size(k)).then_with(name),
        Sort::Date => x.mtime[i].cmp(&y.mtime[k]).then_with(name),
        // (the drive itself is its own parent)
        Sort::Path if a.drive() == b.drive() && x.parent[i] == y.parent[k] && x.above(i) == y.above(k) => name(),
        Sort::Path if a.drive() != b.drive() => a.drive().cmp(&b.drive()),
        Sort::Path => by_name(&x.folder(i), &y.folder(k)).then_with(name),
    };
    first.then(a.0.cmp(&b.0))
}

impl Store {
    pub fn new() -> Store {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        Store {
            drives: Vec::new(),
            pool: Pool::new(threads),
            sort: Sort::Date,
            order: Vec::new(),
            ready: false,
            touched: Vec::new(),
        }
    }

    /// Takes what was freshly read from a place, in the place of what was known of it. Ids from before mean nothing
    /// afterwards. False when there are too many places.
    pub fn put(&mut self, source: &str, new: Vec<Index>) -> bool {
        self.remove(source);
        for x in new {
            if self.drives.len() == MOST_DRIVES {
                return false;
            }
            // in the order of their letters, as the order by path needs it
            let at = self.drives.partition_point(|d| (&d.drive, &d.source) < (&x.drive, &x.source));
            self.drives.insert(at, x);
        }
        true
    }

    /// Ids from before mean nothing afterwards.
    pub fn remove(&mut self, source: &str) {
        self.ready = false;
        self.touched = Vec::new();
        self.drives.retain(|d| d.source != source);
    }

    pub fn apply(&mut self, source: &str, states: &[State]) {
        self.change(source, |x, slots| states.iter().for_each(|s| x.apply(s, slots)));
    }

    pub fn apply_folders(&mut self, source: &str, folders: &[Listing]) {
        self.change(source, |x, slots| folders.iter().for_each(|(below, e)| x.apply_folder(below, e, slots)));
    }

    fn change(&mut self, source: &str, f: impl FnOnce(&mut Index, &mut Vec<u32>)) {
        let Some(d) = self.drives.iter().position(|x| x.source == source) else { return };
        let mut slots = Vec::new();
        f(&mut self.drives[d], &mut slots);
        if self.ready {
            self.touched.extend(slots.into_iter().map(|s| Id::new(d, s as usize)));
            if self.touched.len() > 100_000 {
                self.ready = false; // sorting everything again is cheaper now
            }
        }
        if !self.ready {
            self.touched = Vec::new();
        }
    }

    /// Brings the sizes of folders up to date. True when one changed.
    pub fn add_up(&mut self) -> bool {
        let mut any = false;
        for (d, x) in self.drives.iter_mut().enumerate().filter(|d| d.1.sums_are_old()) {
            x.refresh();
            let mut slots = Vec::new();
            x.add_up(&mut slots);
            any |= !slots.is_empty();
            if self.ready && self.sort == Sort::Size {
                self.touched.extend(slots.into_iter().map(|s| Id::new(d, s as usize)));
            }
        }
        if !self.ready {
            self.touched = Vec::new();
        }
        any
    }

    pub fn sums_are_old(&self) -> bool {
        self.drives.iter().any(Index::sums_are_old)
    }

    /// How many names a place has.
    pub fn count(&self, source: &str) -> Option<usize> {
        let mut of: Vec<_> = self.drives.iter().filter(|d| d.source == source).map(|d| d.visible.count()).collect();
        of.pop().map(|n| n + of.iter().sum::<usize>())
    }

    /// Clears away dead slots where it pays off. True when ids have changed.
    pub fn tidy(&mut self) -> bool {
        let mut any = false;
        for d in &mut self.drives {
            if d.wants_compact() {
                d.compact();
                any = true;
            }
        }
        if any {
            self.ready = false;
            self.touched = Vec::new();
        }
        any
    }

    fn arrange(&mut self, sort: Sort) {
        let mut moved = false;
        for d in &mut self.drives {
            d.refresh();
            moved |= d.take_moved();
        }
        // A folder that moved takes all it holds to another place in the order by path. New folders and folders that
        // went away don't: they find their place like files do.
        if sort != self.sort || sort == Sort::Path && moved {
            self.ready = false;
            self.touched = Vec::new();
        }
        self.sort = sort;
        let drives = &self.drives;
        if self.ready {
            if self.touched.is_empty() {
                return;
            }
            let mut moved: Vec<Bits> = drives.iter().map(|d| Bits::new(d.len())).collect();
            let mut some = Vec::new();
            for id in std::mem::take(&mut self.touched) {
                if !moved[id.drive()].has(id.slot()) {
                    moved[id.drive()].add(id.slot());
                    if !drives[id.drive()].is_dead(id.slot()) {
                        some.push(id);
                    }
                }
            }
            some.sort_unstable_by(|a, b| compare(drives, sort, *a, *b));
            self.order.retain(|id| !moved[id.drive()].has(id.slot()) && !drives[id.drive()].is_dead(id.slot()));
            // few into many: find each place, then shift once from the back
            let places: Vec<usize> = some
                .iter()
                .map(|n| self.order.partition_point(|o| compare(drives, sort, *o, *n) == Ordering::Less))
                .collect();
            let old = self.order.len();
            self.order.reserve_exact(some.len());
            self.order.resize(old + some.len(), Id(0));
            let mut end = old;
            for (k, (&id, &at)) in some.iter().zip(&places).enumerate().rev() {
                self.order.copy_within(at..end, at + k + 1);
                self.order[at + k] = id;
                end = at;
            }
            return;
        }

        self.order = Vec::new();
        let total = drives.iter().map(Index::len).sum();
        let mut keyed: Vec<(u64, Id)> = Vec::with_capacity(total);
        for (d, x) in drives.iter().enumerate() {
            let live = (0..x.len()).filter(|&i| !x.is_dead(i));
            match sort {
                Sort::Date => keyed.extend(live.map(|i| (x.mtime[i] as u64, Id::new(d, i)))),
                Sort::Size => keyed.extend(live.map(|i| (x.size(i), Id::new(d, i)))),
                Sort::Name => keyed.extend(live.map(|i| (first_letters(x.search_name(i)), Id::new(d, i)))),
                Sort::Path => {
                    // folders get a number by their path, and files sort by the number of their folder
                    let mut paths: Vec<(Vec<u8>, u32)> = x
                        .dir_order
                        .iter()
                        .map(|&s| (x.path(s as usize).to_ascii_lowercase(), x.rec[s as usize]))
                        .collect();
                    paths.sort_unstable();
                    let mut rank = vec![0u32; x.by_rec.len()];
                    for (k, (_, rec)) in paths.iter().enumerate() {
                        rank[*rec as usize] = k as u32 + 1;
                    }
                    drop(paths);
                    keyed.extend(live.map(|i| {
                        let up = rank.get(x.parent[i] as usize).copied().unwrap_or(0);
                        // the drive itself has no folder and comes first
                        let up = if x.above(i).is_none() { 0 } else { up };
                        ((d as u64) << 60 | (up as u64) << 32 | first_letters(x.search_name(i)) >> 32, Id::new(d, i))
                    }));
                }
            }
        }
        sort_all(&mut self.pool, &mut keyed, &|a, b| {
            a.0.cmp(&b.0).then_with(|| {
                let (x, y) = (&drives[a.1.drive()], &drives[b.1.drive()]);
                by_name(x.search_name(a.1.slot()), y.search_name(b.1.slot())).then(a.1 .0.cmp(&b.1 .0))
            })
        });
        self.order = keyed.iter().map(|k| k.1).collect();
        self.ready = true;
    }

    /// Sorts ahead of time, so the first key press doesn't have to wait for it.
    pub fn warm(&mut self, sort: Sort) {
        self.arrange(sort);
    }

    /// How many changes still have to find their place in the order.
    pub fn backlog(&self) -> usize {
        self.touched.len()
    }

    /// Everything that matches, in ascending order.
    pub fn find(&mut self, q: &Query, sort: Sort) -> Vec<Id> {
        if q.is_empty() {
            return Vec::new();
        }
        self.arrange(sort);
        let pool = &mut self.pool;
        let sets: Vec<Bits> = self.drives.iter().map(|x| search(x, pool, q).unwrap_or_default()).collect();
        let hit = |id: &Id| sets[id.drive()].has(id.slot());
        let mut out = Vec::with_capacity(sets.iter().map(Bits::count).sum());
        // the order is long, and mostly little of it is found: each thread looks through a part of it
        const PART: usize = 64 << 10;
        if self.order.len() < 2 * PART {
            out.extend(self.order.iter().copied().filter(hit));
            return out;
        }
        let order = &self.order;
        let found: Vec<Mutex<Vec<Id>>> = order.chunks(PART).map(|_| Mutex::default()).collect();
        pool.run(found.len(), &|p: usize| {
            let part = &order[p * PART..((p + 1) * PART).min(order.len())];
            *found[p].lock().unwrap() = part.iter().copied().filter(hit).collect();
        });
        found.into_iter().for_each(|f| out.append(&mut f.into_inner().unwrap()));
        out
    }

    /// This path is still at this place.
    pub fn is_at(&self, id: Id, path: &str) -> bool {
        let Some(x) = self.drives.get(id.drive()) else { return false };
        let i = id.slot();
        i < x.len() && !x.is_dead(i) && path.as_bytes().ends_with(x.names.get(i)) && x.path(i) == path.as_bytes()
    }

    /// Where these paths are. One pass over all names, and most are ruled out by their length.
    pub fn find_paths(&self, paths: &[&str]) -> Vec<Option<Id>> {
        let mut by_len: Vec<Vec<usize>> = Vec::new();
        for (k, p) in paths.iter().enumerate() {
            let n = p.len() - p.rfind('\\').map_or(0, |i| i + 1);
            by_len.resize_with(by_len.len().max(n + 1), Vec::new);
            by_len[n].push(k);
        }
        let mut out = vec![None; paths.len()];
        // file lists last: what is really there counts more
        for offline in [false, true] {
            for (d, x) in self.drives.iter().enumerate().filter(|d| d.1.offline == offline) {
                for i in 0..x.len() {
                    let name = x.names.get(i);
                    for &k in by_len.get(name.len()).into_iter().flatten() {
                        let id = Id::new(d, i);
                        if out[k].is_none() && paths[k].as_bytes().ends_with(name) && self.is_at(id, paths[k]) {
                            out[k] = Some(id);
                        }
                    }
                }
            }
        }
        out
    }

    pub fn path(&self, id: Id) -> Vec<u8> {
        self.drives[id.drive()].path(id.slot())
    }

    pub fn len(&self) -> usize {
        self.drives.iter().map(|d| d.visible.count()).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.drives.is_empty()
    }
    pub fn bytes(&self) -> usize {
        self.drives.iter().map(Index::bytes).sum::<usize>() + self.order.capacity() * 4
    }
}

impl Default for Store {
    fn default() -> Store {
        Store::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::fake;

    #[test]
    fn merges_in_order() {
        assert_eq!(merge_in(&[1, 3, 5], vec![4, 0, 9, 3], false, |x| x), [0, 1, 3, 3, 4, 5, 9]);
        assert_eq!(merge_in(&[5, 3, 1], vec![4, 0, 9], true, |x| x), [9, 5, 4, 3, 1, 0]);
        assert_eq!(merge_in(&[], vec![2, 1], false, |x| x), [1, 2]);
        assert_eq!(merge_in(&[2, 1], vec![], true, |x| x), [2, 1]);
    }

    #[test]
    fn order_stays_right_while_files_change() {
        let mut s = Store::new();
        s.put("C:", vec![Index::build(fake::random(20_000, 3), "C:", &[])]);
        s.put("D:", vec![Index::build(fake::random(9_000, 4), "D:", &[])]);
        let mut r = fake::Rng(7);
        let q = Query::parse("*");
        for round in 0..12 {
            let sort = [Sort::Date, Sort::Name, Sort::Size, Sort::Path][round % 4];
            for _ in 0..3 {
                let got = s.find(&q, sort);
                assert_eq!(got.len(), s.len());
                for w in got.windows(2) {
                    let o = compare(&s.drives, sort, w[0], w[1]);
                    // two folders with the same path in other letters may come in any order
                    assert!(o == Ordering::Less || sort == Sort::Path && same_folder(&s, w), "{sort:?} {} | {}", String::from_utf8_lossy(&s.path(w[0])), String::from_utf8_lossy(&s.path(w[1])));
                }
                let states: Vec<State> = (0..300)
                    .map(|k| State {
                        rec: 24 + r.below(9000) as u32,
                        dir: false,
                        size: r.next() >> 30,
                        mtime: r.next() as u32,
                        names: if k % 3 == 0 { vec![] } else { vec![(5, fake::name(&mut r, false).into_bytes())] },
                    })
                    .collect();
                s.apply("D:", &states);
            }
        }
    }

    fn same_folder(s: &Store, w: &[Id]) -> bool {
        let f = |id: Id| s.drives[id.drive()].folder(id.slot()).to_ascii_lowercase();
        f(w[0]) == f(w[1])
    }

    /// New folders and folders that go away are put in place one by one; a folder that moves makes everything sort
    /// again. Either way the order by path must hold.
    #[test]
    fn path_order_holds_when_folders_come_go_and_move() {
        let items = fake::items(5_000, 3);
        let mut s = Store::new();
        s.put("C:", vec![Index::build(fake::volume(&items), "C:", &[])]);
        let q = Query::parse("*");
        let sorted = |s: &mut Store, what: &str| {
            let got = s.find(&q, Sort::Path);
            assert_eq!(got.len(), s.len(), "{what}");
            for w in got.windows(2) {
                let o = compare(&s.drives, Sort::Path, w[0], w[1]);
                let (a, b) = (s.path(w[0]), s.path(w[1]));
                assert!(o == Ordering::Less || same_folder(s, w), "{what}: {} | {}", String::from_utf8_lossy(&a), String::from_utf8_lossy(&b));
            }
        };
        let one = |rec: u32, parent: u32, name: &str, dir: bool| State { rec, dir, size: 1, mtime: 1, names: vec![(parent, name.into())] };
        let gone = |rec: u32| State { rec, ..Default::default() };
        sorted(&mut s, "at first");
        s.apply("C:", &[one(9000, 5, "Mmm new", true), one(9001, 9000, "inner", true), one(9002, 9001, "a.txt", false), one(9003, 9000, "b.txt", false)]);
        sorted(&mut s, "new folders");
        s.apply("C:", &[gone(9002), gone(9001)]);
        sorted(&mut s, "a folder went away");
        // a folder that has something in it
        let full = items.iter().find(|i| i.3 && items.iter().any(|k| k.1 == i.0)).unwrap();
        s.apply("C:", &[one(full.0, full.1, "Aaa other name", true)]);
        sorted(&mut s, "another name");
        s.apply("C:", &[one(full.0, 9000, "Zzz moved", true)]);
        sorted(&mut s, "moved");
        s.apply("C:", &[one(9100, 9200, "early.txt", false)]);
        sorted(&mut s, "a file without its folder");
        s.apply("C:", &[one(9200, 5, "Late", true)]);
        sorted(&mut s, "the folder came");
    }

    #[test]
    fn nothing_typed_finds_nothing() {
        let mut s = Store::new();
        s.put("C:", vec![Index::build(fake::random(100, 3), "C:", &[])]);
        assert!(s.find(&Query::parse(" "), Sort::Date).is_empty());
    }
}
