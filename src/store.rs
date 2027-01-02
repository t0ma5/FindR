//! All drives together: searching, sorting, and keeping the order right while files change.

use crate::index::{Bits, Index};
use crate::places::Listing;
use crate::pool::Pool;
use crate::search::{search, Query};
use crate::typo;
use crate::words;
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

/// As the search sees it: small letters without accents.
fn simple(word: &str) -> String {
    let (mut tmp, mut out) = (Vec::new(), Vec::new());
    crate::index::simplify(&word.encode_utf16().collect::<Vec<u16>>(), &mut tmp, &mut out);
    String::from_utf8_lossy(&out).into_owned()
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
/// Each new thing comes with its key, and `against` says where something in the list stands to a key.
pub fn merge_in<T: Copy, K: Ord>(
    list: &[T],
    mut more: Vec<(K, T)>,
    down: bool,
    against: impl Fn(T, &K) -> Ordering,
) -> Vec<T> {
    more.sort_by(|a: &(K, T), b: &(K, T)| if down { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) });
    let mut out = Vec::with_capacity(list.len() + more.len());
    let mut rest = list;
    for (k, t) in more {
        let after = if down { Ordering::Less } else { Ordering::Greater };
        let n = rest.partition_point(|&x: &T| against(x, &k) != after);
        out.extend_from_slice(&rest[..n]);
        out.push(t);
        rest = &rest[n..];
    }
    out.extend_from_slice(rest);
    out
}

/// Where something stands in one of the four orders, for things that are not in the index: what was found in an
/// archive. What an order doesn't look at stays 0 or empty. The texts are in small letters, the name without accents.
#[derive(PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Key {
    pub drive: usize,
    pub number: u64,
    pub folder: Vec<u8>,
    pub name: Vec<u8>,
}

impl Key {
    /// `drive`: the number of the drive it lies on. `folder` and `name` as they are written.
    pub fn new(sort: Sort, drive: usize, folder: &[u8], name: &str, size: u64, mtime: u32) -> Key {
        let (mut tmp, mut plain) = (Vec::new(), Vec::new());
        crate::index::simplify(&name.encode_utf16().collect::<Vec<u16>>(), &mut tmp, &mut plain);
        let number = match sort {
            Sort::Size => size,
            Sort::Date => mtime as u64,
            _ => 0,
        };
        match sort {
            Sort::Path => Key { drive, number, folder: folder.to_ascii_lowercase(), name: plain },
            _ => Key { number, name: plain, ..Default::default() },
        }
    }
}

/// Which paths have a name of each length.
fn by_length(paths: &[&str]) -> Vec<Vec<usize>> {
    let mut by_len: Vec<Vec<usize>> = Vec::new();
    for (k, p) in paths.iter().enumerate() {
        let n = p.len() - p.rfind('\\').map_or(0, |i| i + 1);
        by_len.resize_with(by_len.len().max(n + 1), Vec::new);
        by_len[n].push(k);
    }
    by_len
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

    /// Returns what is new or has another size or date now.
    pub fn apply(&mut self, source: &str, states: &[State]) -> Vec<Id> {
        self.change(source, |x, slots| states.iter().for_each(|s| x.apply(s, slots)))
    }

    /// Returns what is new or has another size or date now.
    pub fn apply_folders(&mut self, source: &str, folders: &[Listing]) -> Vec<Id> {
        self.change(source, |x, slots| folders.iter().for_each(|(below, e, more)| x.apply_folder(below, e, *more, slots)))
    }

    fn change(&mut self, source: &str, f: impl FnOnce(&mut Index, &mut Vec<u32>)) -> Vec<Id> {
        let Some(d) = self.drives.iter().position(|x| x.source == source) else { return Vec::new() };
        let mut slots = Vec::new();
        f(&mut self.drives[d], &mut slots);
        // a folder is named once for each file that changed below it
        slots.sort_unstable();
        slots.dedup();
        let ids: Vec<Id> = slots.into_iter().map(|s| Id::new(d, s as usize)).collect();
        if self.ready {
            self.touched.extend_from_slice(&ids);
            if self.touched.len() > 100_000 {
                self.ready = false; // sorting everything again is cheaper now
            }
        }
        if !self.ready {
            self.touched = Vec::new();
        }
        ids
    }

    /// Brings the sizes of folders up to date. True when one changed.
    pub fn add_up(&mut self) -> bool {
        let mut any = false;
        for (d, x) in self.drives.iter_mut().enumerate().filter(|d| d.1.sums_are_old()) {
            x.refresh();
            // mostly they followed each change by themselves, and only the folders had to be looked at
            if !x.sums_are_old() {
                continue;
            }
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

    /// The same search with words from the names on the drives in the place of those that are in no name. Each as the
    /// new words alone, and as the whole text. Only such that find something, the best first.
    pub fn suggest(&mut self, typed: &str, sort: Sort) -> Vec<(String, String)> {
        const MOST: usize = 3;
        let places = words::of_letters(typed, typo::SHORTEST);
        // a whole text, and not a search: every word more costs time
        if places.len() > 8 {
            return Vec::new();
        }
        self.arrange(sort);
        // (where, what could stand there)
        let mut wrong: Vec<(std::ops::Range<usize>, Vec<String>)> = Vec::new();
        for at in places {
            let (drives, pool) = (&self.drives, &mut self.pool);
            let q = Query::parse(&format!("\"{}\"", &typed[at.clone()]));
            if drives.iter().any(|x| search(x, pool, &q).is_some_and(|s| s.count() > 0)) {
                continue;
            }
            let like = typo::alike(drives, pool, &simple(&typed[at.clone()]), 2 * MOST);
            if like.is_empty() || wrong.len() == MOST {
                return Vec::new();
            }
            wrong.push((at, like));
        }
        // with several wrong words only the best for each: nobody reads through all pairs of them
        let several = wrong.len() > 1;
        let tries = match &wrong[..] {
            [] => 0,
            [one] => one.1.len(),
            _ => 1,
        };
        let mut out = Vec::new();
        for k in 0..tries {
            let mut text = typed.to_string();
            for (at, like) in wrong.iter().rev() {
                text.replace_range(at.clone(), &like[k]);
            }
            if !self.find(&Query::parse(&text), sort).is_empty() {
                out.push((if several { text.trim().to_string() } else { wrong[0].1[k].clone() }, text));
            }
            if out.len() == MOST {
                break;
            }
        }
        out
    }

    /// This path is still at this place.
    pub fn is_at(&self, id: Id, path: &str) -> bool {
        let Some(x) = self.drives.get(id.drive()) else { return false };
        let i = id.slot();
        i < x.len() && !x.is_dead(i) && path.as_bytes().ends_with(x.names.get(i)) && x.path(i) == path.as_bytes()
    }

    /// Its folders lead up to the drive. Not so for a moment when a folder has gone and what was in it is still there:
    /// then the path is only the end of one.
    pub fn is_whole(&self, id: Id) -> bool {
        let x = &self.drives[id.drive()];
        let mut at = id.slot();
        for _ in 0..4097 {
            match x.above(at) {
                Some(up) => at = up,
                None => break,
            }
        }
        // the drive itself is its own parent
        x.by_rec.get(x.parent[at] as usize) == Some(&(at as u32))
    }

    /// Where something stands to a key that was made for this order. The same order as `compare`.
    pub fn against(&self, id: Id, k: &Key, sort: Sort) -> Ordering {
        let (x, i) = (&self.drives[id.drive()], id.slot());
        let first = match sort {
            Sort::Name => Ordering::Equal,
            Sort::Size => x.size(i).cmp(&k.number),
            Sort::Date => (x.mtime[i] as u64).cmp(&k.number),
            Sort::Path => id.drive().cmp(&k.drive).then_with(|| by_name(&x.folder(i), &k.folder)),
        };
        first.then_with(|| by_name(x.search_name(i), &k.name))
    }

    /// The key of something in the index.
    pub fn key(&self, id: Id, sort: Sort) -> Key {
        let (x, i) = (&self.drives[id.drive()], id.slot());
        let name = x.search_name(i).to_ascii_lowercase();
        match sort {
            Sort::Name => Key { name, ..Default::default() },
            Sort::Size => Key { number: x.size(i), name, ..Default::default() },
            Sort::Date => Key { number: x.mtime[i] as u64, name, ..Default::default() },
            Sort::Path => Key { drive: id.drive(), number: 0, folder: x.folder(i).to_ascii_lowercase(), name },
        }
    }

    /// Where these paths are. One pass over the lengths of all names: only a name as long as one that is looked for
    /// is read at all.
    pub fn find_paths(&self, paths: &[&str]) -> Vec<Option<Id>> {
        let by_len = by_length(paths);
        let mut out = vec![None; paths.len()];
        // file lists last: what is really there counts more
        for offline in [false, true] {
            for (d, x) in self.drives.iter().enumerate().filter(|d: &(usize, &Index)| d.1.offline == offline) {
                for (i, w) in x.names.off.windows(2).enumerate() {
                    let n = (w[1] - w[0]) as usize - 1;
                    if by_len.get(n).is_some_and(|l: &Vec<usize>| !l.is_empty()) {
                        self.fits(Id::new(d, i), paths, &by_len[n], &mut out);
                    }
                }
            }
        }
        out
    }

    /// The same, but only among these: what has just changed.
    pub fn find_paths_among(&self, paths: &[&str], ids: &[Id]) -> Vec<Option<Id>> {
        let by_len = by_length(paths);
        let mut out = vec![None; paths.len()];
        for &id in ids {
            let Some(x) = self.drives.get(id.drive()).filter(|x: &&Index| id.slot() < x.len()) else { continue };
            if let Some(l) = by_len.get(x.names.get(id.slot()).len()) {
                self.fits(id, paths, l, &mut out);
            }
        }
        out
    }

    fn fits(&self, id: Id, paths: &[&str], maybe: &[usize], out: &mut [Option<Id>]) {
        let name = self.drives[id.drive()].names.get(id.slot());
        for &k in maybe {
            if out[k].is_none() && paths[k].as_bytes().ends_with(name) && self.is_at(id, paths[k]) {
                out[k] = Some(id);
            }
        }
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
        let keyed = |v: &[i32]| v.iter().map(|&x| (x, x)).collect::<Vec<(i32, i32)>>();
        let against = |x: i32, k: &i32| x.cmp(k);
        assert_eq!(merge_in(&[1, 3, 5], keyed(&[4, 0, 9, 3]), false, against), [0, 1, 3, 3, 4, 5, 9]);
        assert_eq!(merge_in(&[5, 3, 1], keyed(&[4, 0, 9]), true, against), [9, 5, 4, 3, 1, 0]);
        assert_eq!(merge_in(&[], keyed(&[2, 1]), false, against), [1, 2]);
        assert_eq!(merge_in(&[2, 1], keyed(&[]), true, against), [2, 1]);
    }

    #[test]
    fn suggests_what_finds_something() {
        let names = ["Receipt 2026.pdf", "recipe.txt", "recipes", "holiday photo.jpg", "holiday.txt"];
        let items: Vec<_> = names.iter().enumerate().map(|(k, n)| (30 + k as u32, 5, n.to_string(), false)).collect();
        let mut s = Store::new();
        s.put("C:", vec![Index::build(fake::volume(&items), "C:", &[])]);
        let mut show = |t: &str| s.suggest(t, Sort::Name).into_iter().map(|p| format!("{} > {}", p.0, p.1)).collect::<Vec<_>>();
        assert_eq!(show("recipt"), ["receipt > receipt", "recipe > recipe"]);
        // only the one that fits the rest
        assert_eq!(show("Recipt 2026 ext:pdf"), ["receipt > receipt 2026 ext:pdf"]);
        assert_eq!(show("holyday \"fotos\" recipe"), [""; 0]);
        assert_eq!(show("holyday !x poto "), ["holiday !x photo > holiday !x photo "]);
        // all words are there, only not together; or nothing is like it
        assert_eq!(show("recipe holiday"), [""; 0]);
        assert_eq!(show("xylophone"), [""; 0]);
    }

    fn small() -> Store {
        let it = |rec: u32, parent: u32, name: &str, dir: bool| (rec, parent, name.to_string(), dir);
        let items = [
            it(30, 5, "a", true),
            it(31, 30, "b", true),
            it(32, 31, "c.txt", false),
            it(33, 30, "z.txt", false),
            it(34, 5, "readme", true),
            it(35, 5, "readme.txt", false),
            it(36, 5, "Readme 2.txt", false),
            it(37, 34, "Émile.txt", false),
            it(38, 31, "eagle.txt", false),
        ];
        let mut s = Store::new();
        s.put("C:", vec![Index::build(fake::volume(&items), "C:", &[])]);
        s
    }

    /// What is found in archives is put into the rows by its key: the rows must be in the order of the keys.
    #[test]
    fn keys_give_the_order_of_the_rows() {
        let mut s = small();
        s.put("D:", vec![Index::build(fake::random(3000, 5), "D:", &[])]);
        for sort in [Sort::Name, Sort::Path, Sort::Size, Sort::Date] {
            let rows = s.find(&Query::parse("*"), sort);
            assert_eq!(rows.len(), s.len());
            for w in rows.windows(2) {
                let (a, b) = (s.key(w[0], sort), s.key(w[1], sort));
                // two folders with the same path may come in any order
                if sort == Sort::Path && a.folder == b.folder && s.drives[w[0].drive()].parent[w[0].slot()] != s.drives[w[1].drive()].parent[w[1].slot()] {
                    continue;
                }
                assert_ne!(s.against(w[0], &b, sort), Ordering::Greater, "{sort:?}");
                assert_ne!(a.cmp(&b), Ordering::Greater, "{sort:?}");
            }
            for &id in rows.iter().step_by(97) {
                assert_eq!(s.against(id, &s.key(id, sort), sort), Ordering::Equal);
            }
        }
    }

    #[test]
    fn found_in_an_archive_goes_to_its_place() {
        let mut s = small();
        let path = |s: &Store, id: Id| String::from_utf8(s.path(id)).unwrap();
        for down in [false, true] {
            let mut rows = s.find(&Query::parse("*"), Sort::Path);
            if down {
                rows.reverse();
            }
            // as if it lay in C:\a\b\arch.zip
            let k = Key::new(Sort::Path, 0, b"C:\\a\\B\\arch.zip", "Inner.txt", 0, 0);
            let new = Id::in_archive(0);
            let all = merge_in(&rows, vec![(k, new)], down, |id: Id, k: &Key| s.against(id, k, Sort::Path));
            let at = all.iter().position(|&id| id == new).unwrap();
            let (before, after) = if down { (at + 1, at - 1) } else { (at - 1, at + 1) };
            assert_eq!(path(&s, all[before]), "C:\\a\\b\\eagle.txt");
            assert_eq!(path(&s, all[after]), "C:\\readme\\Émile.txt");
        }
        // by name: without accents, and a name that is the beginning of another comes first
        let rows = s.find(&Query::parse("*"), Sort::Name);
        let keys = ["eagle", "Emile.zip", "readme.md"].map(|n| Key::new(Sort::Name, 0, b"", n, 0, 0));
        let new: Vec<(Key, Id)> = keys.into_iter().enumerate().map(|(i, k)| (k, Id::in_archive(i))).collect();
        let all = merge_in(&rows, new, false, |id: Id, k: &Key| s.against(id, k, Sort::Name));
        let names: Vec<String> = all
            .iter()
            .map(|&id| if id.is_in_archive() { format!("<{}>", id.slot()) } else { path(&s, id) })
            .map(|p| p.rsplit('\\').next().unwrap().to_string())
            .collect();
        let at = |n: &str| names.iter().position(|x| x == n).unwrap();
        assert!(at("<0>") < at("eagle.txt") && at("Émile.txt") < at("<1>") && at("<1>") < at("readme"));
        assert!(at("Readme 2.txt") < at("<2>") && at("<2>") < at("readme.txt"), "{names:?}");
        // the same date: then by name
        let z = s.find(&Query::parse("z.txt"), Sort::Date)[0].slot();
        let date = s.drives[0].mtime[z];
        let rows = s.find(&Query::parse("*"), Sort::Date);
        let k = |n: &str| Key::new(Sort::Date, 0, b"", n, 0, date);
        let all = merge_in(&rows, vec![(k("zz"), Id::in_archive(1)), (k("y"), Id::in_archive(0))], false, |id: Id, k: &Key| {
            s.against(id, k, Sort::Date)
        });
        let z = all.iter().position(|&id| !id.is_in_archive() && path(&s, id).ends_with("z.txt")).unwrap();
        assert_eq!((all[z - 1], all[z + 1]), (Id::in_archive(0), Id::in_archive(1)));
    }

    #[test]
    fn paths_are_found_again() {
        let mut s = small();
        let paths = ["C:\\a\\b\\c.txt", "C:\\a\\c.txt", "C:\\readme", "C:", "C:\\gone\\readme.txt", "C:\\a\\b\\new.txt"];
        let found = s.find_paths(&paths);
        let there: Vec<bool> = found.iter().map(Option::is_some).collect();
        assert_eq!(there, [true, false, true, true, false, false]);
        for (p, id) in paths.iter().zip(&found) {
            assert!(id.is_none_or(|id| s.is_at(id, p)));
        }
        // saved anew: another record takes the place of the old one, and a new file comes
        let state = |rec: u32, name: &str| State { rec, dir: false, closed: false, size: 1, mtime: 1, names: vec![(31, name.as_bytes().to_vec())] };
        let old = found[0].unwrap();
        let mut new = s.apply("C:", &[State { rec: 32, ..Default::default() }]);
        new.extend(s.apply("C:", &[state(50, "c.txt"), state(51, "new.txt")]));
        assert!(!s.is_at(old, paths[0]));
        let again = s.find_paths_among(&paths, &new);
        assert!(again[0].is_some_and(|id| id != old && s.is_at(id, paths[0])) && again[5].is_some());
        // the drive is among what changed, too: it has another size now
        assert!(again[3].is_some() && again.iter().flatten().count() == 3);
        assert_eq!(s.find_paths(&paths)[0], again[0]);
        assert!(s.find_paths_among(&paths, &[Id::new(9, 1), Id::new(0, 1 << 20)]).iter().all(Option::is_none));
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
                        dir: false, closed: false,
                        size: r.next() >> 30,
                        mtime: r.next() as u32,
                        names: if k % 3 == 0 { vec![] } else { vec![(5, fake::name(&mut r, false).into_bytes())] },
                    })
                    .collect();
                s.apply("D:", &states);
            }
        }
    }

    /// Folders change their size with the files below them, at once or when all is added up: either way each one
    /// must get to its new place in the order by size.
    #[test]
    fn order_by_size_holds_while_folders_grow() {
        let mut r = fake::Rng(5);
        let mut items: Vec<(u32, u32, String, bool)> = Vec::new();
        for d in 24..124u32 {
            let up = if d == 24 { 5 } else { 24 + r.below(d as usize - 24) as u32 };
            items.push((d, up, format!("d{d}"), true));
        }
        items.extend((200..2200u32).map(|f: u32| (f, 24 + r.below(100) as u32, format!("f{f}"), false)));
        let mut s = Store::new();
        s.put("C:", vec![Index::build(fake::volume(&items), "C:", &[])]);
        let q = Query::parse("*");
        for round in 0..150u32 {
            let rows = s.find(&q, if round % 10 == 9 { Sort::Date } else { Sort::Size });
            assert_eq!(rows.len(), s.len());
            if round % 10 != 9 {
                let ordered = rows.windows(2).all(|w: &[Id]| compare(&s.drives, Sort::Size, w[0], w[1]) == Ordering::Less);
                assert!(ordered, "round {round}");
            }
            let mut states: Vec<State> = (0..20)
                .map(|_| {
                    let f = 200 + r.below(2100) as u32;
                    let size = if r.below(8) == 0 { 5_000_000_000 } else { r.below(1_000_000) as u64 };
                    let names = if r.below(5) == 0 { vec![] } else { vec![(24 + r.below(100) as u32, format!("f{f}").into_bytes())] };
                    State { rec: f, dir: false, closed: false, size, mtime: 1, names }
                })
                .collect();
            // a new folder with a file in it, or a folder that moves
            match r.below(4) {
                0 => {
                    states.push(State { rec: 3000 + round, dir: true, closed: false, size: 0, mtime: 1, names: vec![(24 + r.below(100) as u32, b"new".to_vec())] });
                    states.push(State { rec: 4000 + round, dir: false, closed: false, size: 77, mtime: 1, names: vec![(3000 + round, b"in it".to_vec())] });
                }
                1 => states.push(State { rec: 25 + r.below(99) as u32, dir: true, closed: false, size: 0, mtime: 1, names: vec![(24, format!("m{round}").into_bytes())] }),
                _ => {}
            }
            s.apply("C:", &states);
            if r.below(3) > 0 {
                s.add_up();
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
        let one = |rec: u32, parent: u32, name: &str, dir: bool| State { rec, dir, closed: false, size: 1, mtime: 1, names: vec![(parent, name.into())] };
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
