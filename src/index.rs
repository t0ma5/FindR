//! The index of one drive: flat arrays that only grow at the end, and take changes while the app runs.
//!
//! A "slot" is one name of one file. Parents are stored as file record numbers, not as slots, so renaming or moving a
//! folder touches only the folder itself. A renamed file gets a new slot and the old one is marked dead; `compact`
//! clears them away. All slots of one file lie next to each other.

use crate::ntfs::{RawVolume, CLOSED, DIR, LIVE, NONE, ROOT};
use crate::places::Entry;
use crate::sys;
use crate::wire::State;

const BIG: u32 = u32::MAX;
/// Records below this belong to the file system itself ($MFT and so on), except the root.
const FIRST_USER: u32 = 24;
const PAD: usize = 64;

/// Adds to a big vector without doubling it: at most 3% stays unused.
fn push<T>(v: &mut Vec<T>, x: T) {
    room(v, 1);
    v.push(x);
}
fn room<T>(v: &mut Vec<T>, n: usize) {
    if v.capacity() - v.len() < n {
        v.reserve_exact(n + v.len() / 32 + 256);
    }
}

#[derive(Default, Clone)]
pub struct Bits(pub Vec<u64>);

impl Bits {
    pub fn new(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }
    #[inline(always)]
    pub fn has(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 != 0)
    }
    pub fn add(&mut self, i: usize) {
        if i / 64 >= self.0.len() {
            self.0.resize(i / 64 + 1, 0);
        }
        self.0[i / 64] |= 1 << (i % 64);
    }
    pub fn remove(&mut self, i: usize) {
        if let Some(w) = self.0.get_mut(i / 64) {
            *w &= !(1 << (i % 64));
        }
    }
    pub fn count(&self) -> usize {
        self.0.iter().map(|b| b.count_ones() as usize).sum()
    }
}

/// Names one after another, each followed by a zero byte, with 64 zero bytes at the end for the vector code.
pub struct Names {
    pub text: Vec<u8>,
    /// Where each name starts, and one more entry for the end.
    pub off: Vec<u32>,
}

impl Names {
    fn with_capacity(bytes: usize, n: usize) -> Names {
        let mut text = Vec::with_capacity(bytes + PAD);
        text.resize(PAD, 0);
        let mut off = Vec::with_capacity(n + 1);
        off.push(0);
        Names { text, off }
    }
    fn push(&mut self, name: &[u8]) {
        room(&mut self.text, name.len() + 1);
        self.text.truncate(self.text.len() - PAD);
        self.text.extend_from_slice(name);
        self.text.push(0);
        push(&mut self.off, self.text.len() as u32);
        self.text.resize(self.text.len() + PAD, 0);
    }
    pub fn len(&self) -> usize {
        self.off.len() - 1
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn get(&self, i: usize) -> &[u8] {
        &self.text[self.off[i] as usize..self.off[i + 1] as usize - 1]
    }
}

pub struct Index {
    /// What paths begin with: "C:" or "\\\\server\\share".
    pub drive: String,
    /// Where this comes from: a drive, a folder or a file list.
    pub source: String,
    /// From a file list: the files themselves may be out of reach.
    pub offline: bool,
    pub names: Names,
    /// Plain copies of the names that have letters outside ASCII, and which slots they belong to.
    pub plain: Names,
    pub plain_slot: Vec<u32>,
    /// Record number of the folder a slot is in.
    pub parent: Vec<u32>,
    size: Vec<u32>,
    /// Sizes of 4 GB and more.
    big: std::collections::HashMap<u32, u64>,
    pub mtime: Vec<u32>,
    pub rec: Vec<u32>,
    /// First slot of each file.
    pub by_rec: Vec<u32>,
    dirs: Bits,
    dead: Bits,
    dead_count: usize,
    /// Slots that are alive and whose folders lead up to the root.
    pub visible: Bits,
    /// Folder slots, each after the folder it is in.
    pub dir_order: Vec<u32>,
    /// Records of the folders in `dir_order`.
    reached: Bits,
    stale: bool,
    /// Since then only these folder slots came and only these folder records went, unless `whole` says that more
    /// happened to the folders: then the folder order is made anew from everything.
    new_dirs: Vec<u32>,
    gone_dirs: Vec<u32>,
    whole: bool,
    /// Records of folders the user doesn't want, and the folders in them.
    excluded: Bits,
    /// Records of files and folders that hold something which is not known here: links, folders that can't be read,
    /// and those with something left out in them. Once in it, a record stays until the file is gone: better to miss an
    /// empty folder than to call one empty that isn't.
    closed: Bits,
    /// The ones among them that the user named.
    named: Vec<u32>,
    /// Their paths below the drive, in small letters. A folder that is made again gets another record number, and is
    /// known again by its path.
    paths: Vec<String>,
    /// Folders with these names are left out wherever they lie. In small letters.
    skip: Vec<String>,
    /// Names that were here before have another path now, or came into reach: a folder got another name or place, or
    /// came after what it holds. Then the order by path no longer fits.
    moved: bool,
    /// How many slots there were when the folder order was last brought up to date.
    seen: usize,
    /// Record numbers that `forget` gave back, for places that count their own.
    free: Vec<u32>,
    /// The sizes of folders don't fit the files in them any more.
    sums_old: bool,
    /// Sizes that a file list gives for its folders, by record. A list need not hold all the files of a folder.
    given: std::collections::HashMap<u32, u64>,
    /// A folder came out of an excluded one: what is in it is not known.
    pub read_again: bool,
}

/// Lower case, without accents. Both names and search words go through this.
pub fn simplify(name: &[u16], tmp: &mut Vec<u16>, out: &mut Vec<u8>) {
    sys::decompose(name, tmp);
    for c in char::decode_utf16(tmp.iter().copied()) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        let whole = match c {
            '\u{300}'..='\u{36F}' => continue,
            'ø' | 'Ø' => "o",
            'ł' | 'Ł' => "l",
            'đ' | 'Đ' => "d",
            'ı' => "i",
            'ß' | 'ẞ' => "ss",
            'æ' | 'Æ' => "ae",
            'œ' | 'Œ' => "oe",
            _ => {
                for l in c.to_lowercase() {
                    let mut b = [0u8; 4];
                    out.extend_from_slice(l.encode_utf8(&mut b).as_bytes());
                }
                continue;
            }
        };
        out.extend_from_slice(whole.as_bytes());
    }
}

/// UTF-8 back to UTF-16, with the broken surrogates that `ntfs::push_utf8` kept.
pub fn to_utf16(name: &[u8]) -> Vec<u16> {
    if let Ok(s) = std::str::from_utf8(name) {
        return s.encode_utf16().collect();
    }
    let mut out = Vec::with_capacity(name.len());
    let mut rest = name;
    while !rest.is_empty() {
        let good = match std::str::from_utf8(rest) {
            Ok(_) => rest.len(),
            Err(e) => e.valid_up_to(),
        };
        out.extend(std::str::from_utf8(&rest[..good]).unwrap_or_default().encode_utf16());
        rest = &rest[good..];
        if let [a, b, c, ..] = *rest {
            out.push((a as u16 & 15) << 12 | (b as u16 & 63) << 6 | c as u16 & 63);
            rest = &rest[3..];
        } else {
            break;
        }
    }
    out
}

/// An entry of the left out folders that stands for each folder with this name, and not for one path.
pub fn is_name(entry: &str) -> bool {
    // written by hand it may end like a path does
    let entry = entry.trim_end_matches('\\');
    !entry.is_empty() && !entry.contains(['\\', '/', ':'])
}

/// `small`: in small letters.
pub fn is_one_of(name: &[u8], small: &[String]) -> bool {
    !small.is_empty() && {
        let name = String::from_utf8_lossy(name).to_lowercase();
        small.contains(&name)
    }
}

impl Index {
    fn empty(drive: &str, records: usize, n: usize, bytes: usize) -> Index {
        Index {
            drive: drive.to_string(),
            source: drive.to_string(),
            offline: false,
            names: Names::with_capacity(bytes, n),
            plain: Names::with_capacity(0, 0),
            plain_slot: Vec::new(),
            parent: Vec::with_capacity(n),
            size: Vec::with_capacity(n),
            big: Default::default(),
            mtime: Vec::with_capacity(n),
            rec: Vec::with_capacity(n),
            by_rec: vec![NONE; records],
            dirs: Bits::new(n),
            dead: Bits::new(n),
            dead_count: 0,
            visible: Bits::default(),
            dir_order: Vec::new(),
            reached: Bits::default(),
            stale: true,
            new_dirs: Vec::new(),
            gone_dirs: Vec::new(),
            whole: true,
            excluded: Bits::default(),
            closed: Bits::default(),
            named: Vec::new(),
            paths: Vec::new(),
            skip: Vec::new(),
            moved: false,
            seen: 0,
            free: Vec::new(),
            sums_old: true,
            given: Default::default(),
            read_again: false,
        }
    }

    /// `exclude` holds full folder paths, and names of folders that are left out wherever they lie. Both with all they
    /// contain.
    pub fn build(raw: RawVolume, drive: &str, exclude: &[String]) -> Index {
        let records = raw.flags.len();
        let text_of = |n: &crate::ntfs::RawName| &raw.text[n.off as usize..n.off as usize + n.len as usize];
        let flags = |r: u32| raw.flags.get(r as usize).copied().unwrap_or(0);
        let wanted = |r: u32| flags(r) & LIVE != 0 && (r >= FIRST_USER || r == ROOT);

        let mut excluded = Bits::default();
        let mut named = Vec::new();
        let mut closed = Bits::default();
        raw.flags.iter().enumerate().filter(|f| f.1 & CLOSED != 0).for_each(|(r, _)| closed.add(r));
        let here: Vec<_> = exclude
            .iter()
            .filter_map(|p| p.trim_end_matches('\\').split_once('\\'))
            .filter(|(d, _)| d.eq_ignore_ascii_case(drive))
            .collect();
        let paths: Vec<String> = here.iter().map(|(_, path): &(&str, &str)| path.to_lowercase()).collect();
        let skip: Vec<String> = exclude.iter().filter(|p| is_name(p)).map(|p| p.trim_end_matches('\\').to_lowercase()).collect();
        if !here.is_empty() || !skip.is_empty() {
            let mut up = vec![NONE; records];
            let mut dirs = Vec::new();
            for n in raw.names.iter().filter(|n| wanted(n.rec) && flags(n.rec) & DIR != 0 && n.rec != ROOT) {
                up[n.rec as usize] = n.parent;
                dirs.push(n);
            }
            for (_, path) in here {
                let end = path.split('\\').try_fold(ROOT, |at, part| {
                    let part = part.to_lowercase();
                    let same = |n: &&&crate::ntfs::RawName| {
                        n.parent == at && String::from_utf8_lossy(text_of(n)).to_lowercase() == part
                    };
                    dirs.iter().find(same).map(|n| n.rec)
                });
                if let Some(r) = end {
                    excluded.add(r as usize);
                    named.push(r);
                }
            }
            if !skip.is_empty() {
                let hit = dirs.iter().filter(|n| is_one_of(text_of(n), &skip));
                hit.for_each(|n| excluded.add(n.rec as usize));
            }
            for n in &dirs {
                let mut way = vec![n.rec as usize];
                while let Some(&p) = up.get(*way.last().unwrap()) {
                    if excluded.has(*way.last().unwrap()) {
                        way.iter().for_each(|&r| excluded.add(r));
                        break;
                    }
                    if p == NONE || way.len() > 4096 {
                        break;
                    }
                    way.push(p as usize);
                }
            }
            dirs.iter().filter(|n| excluded.has(n.rec as usize)).for_each(|n| closed.add(n.parent as usize));
        }

        let mut order: Vec<u32> = (0..raw.names.len() as u32)
            .filter(|&i| {
                let n = &raw.names[i as usize];
                wanted(n.rec) && !excluded.has(n.rec as usize) && !excluded.has(n.parent as usize)
            })
            .collect();
        order.sort_by_key(|&i| raw.names[i as usize].rec);
        let bytes = order.iter().map(|&i| raw.names[i as usize].len as usize + 1).sum();
        let mut x = Index::empty(drive, records, order.len(), bytes);
        x.excluded = excluded;
        x.closed = closed;
        x.named = named;
        x.paths = paths;
        x.skip = skip;
        let mut tmp = (Vec::new(), Vec::new());
        for &i in &order {
            let n = &raw.names[i as usize];
            let r = n.rec as usize;
            x.append(n.rec, n.parent, text_of(n), raw.flags[r] & DIR != 0, if raw.flags[r] & DIR != 0 { 0 } else { raw.size[r] }, raw.mtime[r], &mut tmp);
        }
        x.refresh();
        x.add_up(&mut Vec::new());
        x
    }

    #[allow(clippy::too_many_arguments)]
    fn append(&mut self, rec: u32, parent: u32, name: &[u8], dir: bool, size: u64, mtime: u32, tmp: &mut (Vec<u16>, Vec<u8>)) {
        let slot = self.parent.len() as u32;
        let drive;
        let name = if rec == ROOT {
            drive = self.drive.clone();
            drive.as_bytes()
        } else {
            name
        };
        self.names.push(name);
        if !name.is_ascii() {
            tmp.1.clear();
            simplify(&to_utf16(name), &mut tmp.0, &mut tmp.1);
            self.plain.push(&tmp.1);
            push(&mut self.plain_slot, slot);
        }
        push(&mut self.parent, parent);
        push(&mut self.size, 0);
        self.set_size(slot, size);
        push(&mut self.mtime, mtime);
        push(&mut self.rec, rec);
        if rec as usize >= self.by_rec.len() {
            let n = rec as usize + 1 - self.by_rec.len();
            room(&mut self.by_rec, n);
            self.by_rec.resize(rec as usize + 1, NONE);
        }
        if self.by_rec[rec as usize] == NONE {
            self.by_rec[rec as usize] = slot;
        }
        if dir {
            self.dirs.add(slot as usize);
            self.stale = true;
            if !self.whole {
                self.new_dirs.push(slot);
            }
        } else if self.reached.has(parent as usize) {
            self.visible.add(slot as usize);
        }
    }

    fn set_size(&mut self, slot: u32, size: u64) {
        self.size[slot as usize] = if size >= BIG as u64 {
            self.big.insert(slot, size);
            BIG
        } else {
            if self.size[slot as usize] == BIG {
                self.big.remove(&slot);
            }
            size as u32
        };
    }

    /// All slots of a file.
    fn slots(&self, rec: u32) -> std::ops::Range<usize> {
        match self.by_rec.get(rec as usize) {
            Some(&first) if first != NONE => {
                let first = first as usize;
                first..first + self.rec[first..].iter().take_while(|&&r| r == rec).count()
            }
            _ => 0..0,
        }
    }

    /// A folder with this name in the folder `parent` is one of the paths that are left out.
    fn is_left_out(&self, parent: u32, name: &[u8]) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        let name = String::from_utf8_lossy(name).to_lowercase();
        self.paths.iter().any(|p: &String| {
            let (above, last) = p.rsplit_once('\\').unwrap_or(("", p));
            if last != name {
                return false;
            }
            let Some(&slot) = self.by_rec.get(parent as usize).filter(|&&s| s != NONE) else { return false };
            // "C:\\a\\b" without the drive
            let full = self.path(slot as usize);
            let rest = String::from_utf8_lossy(full.get(self.drive.len()..).unwrap_or_default()).to_lowercase();
            rest.trim_start_matches('\\') == above
        })
    }

    /// Since the last call, names that were here before have got another path. See `moved`.
    pub fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// Takes over how a file looks now. Slots whose size or date changed, and new ones, go to `touched`.
    pub fn apply(&mut self, s: &State, touched: &mut Vec<u32>) {
        let rec = s.rec;
        if rec < FIRST_USER && rec != ROOT {
            return;
        }
        let old = self.slots(rec);
        if rec == ROOT {
            if let (Some(slot), false) = (old.clone().next(), s.names.is_empty()) {
                self.mtime[slot] = s.mtime;
                touched.push(slot as u32);
            }
            return;
        }
        let was_excluded = self.excluded.has(rec as usize);
        let out = |p: u32, n: &[u8]| s.dir && (is_one_of(n, &self.skip) || self.is_left_out(p, n));
        let keep: Vec<_> = s.names.iter().filter(|(p, n)| !self.excluded.has(*p as usize) && !out(*p, n)).collect();
        let hides = if keep.len() < s.names.len() { s.names.iter().filter(|(p, n)| out(*p, n)).map(|n| n.0).collect() } else { Vec::new() };
        hides.into_iter().for_each(|p: u32| self.closed.add(p as usize));
        if s.closed {
            self.closed.add(rec as usize);
        } else if s.names.is_empty() {
            self.closed.remove(rec as usize);
        }
        if s.names.is_empty() || !s.dir {
            self.excluded.remove(rec as usize);
        } else if keep.is_empty() {
            self.excluded.add(rec as usize);
        } else if was_excluded {
            // it came out of a folder that is left out, or has another name now: what it holds is new to us
            self.read_again = true;
            // and until all is read again, it is missing in the folder it is in now
            let into: Vec<u32> = keep.iter().map(|n: &&(u32, Vec<u8>)| n.0).collect();
            into.into_iter().for_each(|p: u32| self.closed.add(p as usize));
            return;
        }

        // nothing of it was here, and nothing comes: a file in a folder that is left out
        if old.is_empty() && keep.is_empty() {
            return;
        }
        let same = old.len() == keep.len()
            && !old.is_empty()
            && self.dirs.has(old.start) == s.dir
            && old.clone().zip(&keep).all(|(i, (p, n))| self.parent[i] == *p && self.names.get(i) == &n[..]);
        // The sizes of the folders fit now, so they can follow this change alone. Not where a list gave sizes: there
        // a folder is not simply the sum of its files.
        let exact = !self.sums_old && self.given.is_empty();
        if same {
            if !s.dir {
                self.add_above(old.clone(), s.size.wrapping_sub(self.size(old.start)), touched);
            }
            for i in old {
                // that of a folder is added up from the files in it
                let size = if s.dir { self.size(i) } else { s.size };
                if self.size(i) != size || self.mtime[i] != s.mtime {
                    self.set_size(i as u32, size);
                    self.mtime[i] = s.mtime;
                    touched.push(i as u32);
                }
            }
            return;
        }
        let was_dir = !old.is_empty() && self.dirs.has(old.start);
        if !s.dir && !was_dir {
            // a file goes from the folders it was in, and comes to its new ones further down
            if !old.is_empty() {
                self.add_above(old.clone(), self.size(old.start).wrapping_neg(), touched);
            }
        } else if old.is_empty() || was_dir && keep.is_empty() && self.size(old.start) == 0 {
            // A folder that is new, or gone with nothing in it, changes no size. Whether it took something out of
            // reach, or brought something into it, shows in `refresh`.
        } else {
            self.sums_old = true;
        }
        // a folder with a new name or place: what it holds came along
        let size = if !s.dir { s.size } else if old.is_empty() { 0 } else { self.size(old.start) };
        if !old.is_empty() {
            self.stale |= self.dirs.has(old.start);
            self.moved |= self.dirs.has(old.start) && !keep.is_empty();
            if self.dirs.has(old.start) && keep.is_empty() {
                self.gone_dirs.push(rec);
            } else {
                // a folder with another name or place takes along all that is in it
                self.whole |= self.dirs.has(old.start);
            }
            self.by_rec[rec as usize] = NONE;
            for i in old {
                self.dead.add(i);
                self.visible.remove(i);
                self.dead_count += 1;
            }
        }
        let mut tmp = (Vec::new(), Vec::new());
        let first = self.len();
        for (p, n) in keep {
            touched.push(self.len() as u32);
            self.append(rec, *p, n, s.dir, size, s.mtime, &mut tmp);
        }
        if !s.dir && !was_dir {
            self.add_above(first..self.len(), size, touched);
        }
        self.sums_old |= !exact;
    }

    /// Adds `n` to the size of each folder above a file, so that a full `add_up` isn't needed. A file with several
    /// names counts once in a folder that lies above more than one of them. The changed folders go to `touched`.
    fn add_above(&mut self, names: std::ops::Range<usize>, n: u64, touched: &mut Vec<u32>) {
        if n == 0 || self.sums_old || !self.given.is_empty() {
            self.sums_old |= n != 0;
            return;
        }
        let mut folders: Vec<u32> = Vec::new();
        for i in names.filter(|&i: &usize| self.visible.has(i)) {
            let mut at = i;
            while let Some(up) = self.above(at).filter(|&up: &usize| !folders.contains(&(up as u32))) {
                folders.push(up as u32);
                at = up;
            }
            // deeper than any path can be: something is wrong, and the full way sets it right
            if folders.len() > 1 << 16 {
                self.sums_old = true;
                return;
            }
        }
        for f in folders {
            self.set_size(f, self.size(f as usize).wrapping_add(n));
            touched.push(f);
        }
    }

    /// Takes over what a folder holds now. For places without file record numbers of their own.
    /// `more`: it also holds something that is not among `entries`, see `closed`.
    pub fn apply_folder(&mut self, below: &[Vec<u8>], entries: &[Entry], more: bool, touched: &mut Vec<u32>) {
        let mut at = ROOT;
        for name in below {
            let hit = (0..self.len()).find(|&i| {
                self.parent[i] == at && self.dirs.has(i) && !self.dead.has(i) && self.names.get(i) == &name[..]
            });
            let Some(i) = hit else { return };
            at = self.rec[i];
        }
        if more {
            self.closed.add(at as usize);
        }
        let mut old: std::collections::HashMap<Vec<u8>, (u32, bool)> = (0..self.len())
            .filter(|&i| self.parent[i] == at && self.rec[i] != ROOT && !self.dead.has(i))
            .map(|i| (self.names.get(i).to_vec(), (self.rec[i], self.dirs.has(i))))
            .collect();
        for e in entries {
            let rec = match old.remove(&e.name) {
                Some((rec, dir)) if dir == e.dir => rec,
                Some((rec, _)) => {
                    self.forget(vec![rec], touched);
                    self.new_record()
                }
                None => self.new_record(),
            };
            let names = vec![(at, e.name.clone())];
            self.apply(&State { rec, dir: e.dir, closed: e.closed, size: e.size, mtime: e.mtime, names }, touched);
        }
        self.forget(old.into_values().map(|o: (u32, bool)| o.0).collect(), touched);
    }

    /// A record number for something new in a place that counts its own. Those that were given back come first, so
    /// the lists by record don't grow with every file that ever was.
    fn new_record(&mut self) -> u32 {
        self.free.pop().unwrap_or(self.by_rec.len() as u32)
    }

    /// Takes away files, and folders with all they hold.
    fn forget(&mut self, mut gone: Vec<u32>, touched: &mut Vec<u32>) {
        let is_dir = |x: &Index, r: u32| x.slots(r).next().is_some_and(|i| x.dirs.has(i));
        // What lies below, one level with each pass over all names: so a large tree costs as many passes as it is
        // deep, and not one for each folder in it.
        let mut below = Bits::default();
        let mut from = 0;
        while gone[from..].iter().any(|&r: &u32| is_dir(self, r)) {
            gone[from..].iter().for_each(|&r: &u32| below.add(r as usize));
            from = gone.len();
            for i in 0..self.len() {
                let r = self.rec[i];
                // (all names of a file lie next to each other)
                if below.has(self.parent[i] as usize) && !self.dead.has(i) && !below.has(r as usize) && gone.last() != Some(&r) {
                    gone.push(r);
                }
            }
        }
        for r in gone {
            self.apply(&State { rec: r, ..Default::default() }, touched);
            self.free.push(r);
        }
    }

    /// Brings the folder order up to date. Cheap when no folder has changed; call it before a search.
    /// True when folders did change.
    pub fn refresh(&mut self) -> bool {
        if !std::mem::take(&mut self.stale) {
            self.seen = self.len();
            return false;
        }
        let few = !self.whole && self.refresh_few();
        self.whole = false;
        self.new_dirs.clear();
        self.gone_dirs.clear();
        if few {
            self.seen = self.len();
            return true;
        }
        const UNKNOWN: u16 = u16::MAX;
        const LOST: u16 = u16::MAX - 1;
        let records = self.by_rec.len();
        let mut depth = vec![UNKNOWN; records];
        if self.by_rec.get(ROOT as usize).is_some_and(|&s| s != NONE) {
            depth[ROOT as usize] = 0;
        }
        let dirs: Vec<u32> = (0..self.len()).filter(|&i| self.dirs.has(i) && !self.dead.has(i)).map(|i| i as u32).collect();
        let mut way = Vec::new();
        for &slot in &dirs {
            let mut at = self.rec[slot as usize] as usize;
            way.clear();
            let mut d = loop {
                if depth[at] != UNKNOWN {
                    break depth[at];
                }
                way.push(at);
                let s = self.by_rec[at];
                if s == NONE || !self.dirs.has(s as usize) || way.len() > 4096 {
                    break LOST;
                }
                at = self.parent[s as usize] as usize;
                if at >= records {
                    break LOST;
                }
            };
            for &w in way.iter().rev() {
                d = if d >= LOST - 1 { LOST } else { d + 1 };
                depth[w] = d;
            }
        }
        // counting sort by depth
        let deepest = dirs.iter().map(|&s| depth[self.rec[s as usize] as usize]).filter(|&d| d < LOST).max().unwrap_or(0);
        let mut place = vec![0usize; deepest as usize + 2];
        let depth_of = |s: u32| depth[self.rec[s as usize] as usize];
        for &s in dirs.iter().filter(|&&s| depth_of(s) < LOST) {
            place[depth_of(s) as usize + 1] += 1;
        }
        for i in 1..place.len() {
            place[i] += place[i - 1];
        }
        let mut order = vec![0; *place.last().unwrap()];
        let mut reached = Bits::new(records);
        for &s in dirs.iter().filter(|&&s| depth_of(s) < LOST) {
            let p = &mut place[depth_of(s) as usize];
            order[*p] = s;
            *p += 1;
            reached.add(self.rec[s as usize] as usize);
        }
        let mut visible = Bits::new(self.len());
        for (w, chunk) in self.parent.chunks(64).enumerate() {
            let mut b = 0u64;
            for (k, &p) in chunk.iter().enumerate() {
                b |= (reached.has(p as usize) as u64) << k;
            }
            let live = !self.dead.0.get(w).copied().unwrap_or(0);
            visible.0[w] = b & live;
            // Something that was here before is in reach now and was not, or the other way round. New slots don't
            // count: they find their place in the order one by one.
            if w * 64 < self.seen && !self.moved {
                let before = if (w + 1) * 64 <= self.seen { u64::MAX } else { (1 << (self.seen % 64)) - 1 };
                let was = self.visible.0.get(w).copied().unwrap_or(0);
                self.moved = (was ^ visible.0[w]) & live & before != 0;
            }
        }
        self.seen = self.len();
        self.dir_order = order;
        self.reached = reached;
        self.visible = visible;
        // folders came, went or moved, and with them what is in reach: the sizes are added up anew
        self.sums_old = true;
        true
    }

    /// The short way for `refresh`, when folders only came, or went with nothing left in them: these alone are put
    /// into the folder order or taken out of it. False when it is not that simple; what was done here until then
    /// doesn't count, because the long way makes all of it anew.
    fn refresh_few(&mut self) -> bool {
        let mut changed = Bits::default();
        self.gone_dirs.iter().for_each(|&r: &u32| changed.add(r as usize));
        for &s in self.new_dirs.iter().filter(|&&s: &&u32| !self.dead.has(s as usize)) {
            changed.add(self.rec[s as usize] as usize);
        }
        // Something that was here before lies in one of them: a folder went and left it behind, or came after it. Then
        // it goes out of reach or comes into it, with all that is below.
        if (0..self.seen).any(|i: usize| changed.has(self.parent[i] as usize) && !self.dead.has(i)) {
            return false;
        }
        for k in 0..self.gone_dirs.len() {
            self.reached.remove(self.gone_dirs[k] as usize);
        }
        if !self.gone_dirs.is_empty() {
            let dead = &self.dead;
            self.dir_order.retain(|&s: &u32| !dead.has(s as usize));
        }
        for k in 0..self.new_dirs.len() {
            let s = self.new_dirs[k] as usize;
            if self.dead.has(s) {
                continue;
            }
            // the folder it is in is not known, or comes later in the list
            if !self.reached.has(self.parent[s] as usize) {
                return false;
            }
            self.reached.add(self.rec[s] as usize);
            push(&mut self.dir_order, s as u32);
        }
        // what came since the last time may lie in one of the new folders
        for i in self.seen..self.len() {
            let now = self.reached.has(self.parent[i] as usize) && !self.dead.has(i);
            if now != self.visible.has(i) {
                if now {
                    self.visible.add(i);
                } else {
                    self.visible.remove(i);
                }
                // a file whose folder was not in reach when it came is not in the sizes of the folders above
                self.sums_old |= !self.dirs.has(i);
            }
        }
        true
    }

    /// The sizes of folders may not fit any more. Sure only after `refresh`.
    pub fn sums_are_old(&self) -> bool {
        self.sums_old || self.stale
    }

    /// Gives each folder the size of all files in it, also deeper ones. The folder order must be up to date. Folders
    /// whose size changed go to `touched`.
    pub fn add_up(&mut self, touched: &mut Vec<u32>) {
        self.sums_old = false;
        // by record number, as the parents are; the meeting points below can make them less than nothing for a while
        let mut sums = vec![0u64; self.by_rec.len()];
        let add = |sums: &mut Vec<u64>, at: u32, n: u64| sums[at as usize] = sums[at as usize].wrapping_add(n);
        // folders above the file `of`, for a file with several names
        let (mut seen, mut of): (Vec<u32>, u32) = (Vec::new(), NONE);
        for i in 0..self.len() {
            if self.dirs.has(i) || !self.visible.has(i) {
                continue;
            }
            let size = self.size(i);
            add(&mut sums, self.parent[i], size);
            // A file with several names lies in several folders, but counts only once in a folder above them all: there,
            // where its ways up meet, it is taken away once.
            let rec = self.rec[i];
            let several = i > 0 && self.rec[i - 1] == rec || self.rec.get(i + 1) == Some(&rec);
            if !several {
                continue;
            }
            if of != rec {
                of = rec;
                seen.clear();
            }
            let mut at = self.parent[i];
            loop {
                if seen.contains(&at) {
                    add(&mut sums, at, size.wrapping_neg());
                    break;
                }
                seen.push(at);
                let up = self.parent[self.by_rec[at as usize] as usize];
                if at == ROOT || up == at {
                    break;
                }
                at = up;
            }
        }
        for k in (0..self.dir_order.len()).rev() {
            let slot = self.dir_order[k];
            let rec = self.rec[slot as usize];
            // The larger one counts, and goes on to the folders above in place of the other: so they are never smaller
            // than what they hold, and nothing is counted twice.
            let sum = sums[rec as usize].max(self.given.get(&rec).copied().unwrap_or(0));
            if rec != ROOT {
                add(&mut sums, self.parent[slot as usize], sum);
            }
            if self.size(slot as usize) != sum {
                self.set_size(slot, sum);
                touched.push(slot);
            }
        }
    }

    /// Takes the sizes that a file list gives for its folders. Each one stands unless the files add up to more.
    pub fn give_sizes(&mut self, given: std::collections::HashMap<u32, u64>) {
        self.given = given;
        self.add_up(&mut Vec::new());
    }

    /// Worth it when a good part of the slots is dead.
    pub fn wants_compact(&self) -> bool {
        self.dead_count > 20_000.max(self.len() / 8)
    }

    /// Builds the arrays anew without the dead slots. Slot numbers change.
    pub fn compact(&mut self) {
        let keep = |x: &Index| (0..x.len()).filter(|&i| !x.dead.has(i)).collect::<Vec<_>>();
        let keep = keep(self);
        let bytes = keep.iter().map(|&i| self.names.get(i).len() + 1).sum();
        let mut x = Index::empty(&self.drive, self.by_rec.len(), keep.len(), bytes);
        let mut tmp = (Vec::new(), Vec::new());
        for i in keep {
            x.append(self.rec[i], self.parent[i], self.names.get(i), self.dirs.has(i), self.size(i), self.mtime[i], &mut tmp);
        }
        x.excluded = std::mem::take(&mut self.excluded);
        x.closed = std::mem::take(&mut self.closed);
        x.named = std::mem::take(&mut self.named);
        x.paths = std::mem::take(&mut self.paths);
        x.skip = std::mem::take(&mut self.skip);
        x.free = std::mem::take(&mut self.free);
        x.sums_old = self.sums_old;
        x.given = std::mem::take(&mut self.given);
        x.read_again = self.read_again;
        x.source = std::mem::take(&mut self.source);
        x.offline = self.offline;
        x.refresh();
        *self = x;
    }

    pub fn len(&self) -> usize {
        self.parent.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn is_dir(&self, i: usize) -> bool {
        self.dirs.has(i)
    }
    pub fn is_dead(&self, i: usize) -> bool {
        self.dead.has(i)
    }
    pub fn dir_bits(&self) -> &Bits {
        &self.dirs
    }

    /// Records of the folders that hold something, also something that can't be reached.
    pub fn holders(&self) -> Bits {
        let mut b = Bits::new(self.by_rec.len());
        for (i, &p) in self.parent.iter().enumerate() {
            // a number beyond all records is no folder here, and must not make the list that long
            if p != self.rec[i] && !self.dead.has(i) && (p as usize) < self.by_rec.len() {
                b.add(p as usize);
            }
        }
        b
    }

    /// A file of no bytes, or a folder with nothing in it. `holders`: see there. Never something from a file list: what
    /// the list doesn't say is not known.
    pub fn is_bare(&self, i: usize, holders: &Bits) -> bool {
        let rec = self.rec[i];
        let nothing = if self.dirs.has(i) { !holders.has(rec as usize) } else { self.size[i] == 0 };
        nothing && rec != ROOT && !self.offline && !self.closed.has(rec as usize)
    }

    pub fn size(&self, i: usize) -> u64 {
        match self.size[i] {
            BIG => self.big.get(&(i as u32)).copied().unwrap_or(BIG as u64),
            s => s as u64,
        }
    }

    /// The slot of the folder a slot is in.
    pub fn above(&self, i: usize) -> Option<usize> {
        let s = *self.by_rec.get(self.parent[i] as usize)?;
        (s != NONE && s as usize != i).then_some(s as usize)
    }

    /// The name as the search sees it: the plain copy if there is one.
    pub fn search_name(&self, i: usize) -> &[u8] {
        let name = self.names.get(i);
        if name.is_ascii() {
            return name;
        }
        self.plain_slot.binary_search(&(i as u32)).map_or(name, |k| self.plain.get(k))
    }

    /// The folder a slot is in, as a path: "C:\Users". Empty for the drive itself.
    pub fn folder(&self, i: usize) -> Vec<u8> {
        let mut chain = Vec::new();
        let mut at = i;
        while let Some(up) = self.above(at) {
            chain.push(up);
            at = up;
            if chain.len() > 4096 {
                break;
            }
        }
        let mut out = Vec::new();
        for (k, &c) in chain.iter().rev().enumerate() {
            if k > 0 {
                out.push(b'\\');
            }
            out.extend_from_slice(self.names.get(c));
        }
        out
    }

    pub fn path(&self, i: usize) -> Vec<u8> {
        let mut p = self.folder(i);
        if !p.is_empty() {
            p.push(b'\\');
        }
        p.extend_from_slice(self.names.get(i));
        p
    }

    pub fn bytes(&self) -> usize {
        let v = |v: &Vec<u32>| v.capacity() * 4;
        let b = |b: &Bits| b.0.capacity() * 8;
        self.names.text.capacity()
            + v(&self.names.off)
            + self.plain.text.capacity()
            + v(&self.plain.off)
            + [&self.plain_slot, &self.parent, &self.size, &self.mtime, &self.rec, &self.by_rec, &self.dir_order]
                .into_iter()
                .map(v)
                .sum::<usize>()
            + [&self.dirs, &self.dead, &self.visible, &self.reached, &self.excluded, &self.closed]
                .into_iter()
                .map(b)
                .sum::<usize>()
    }
}

/// Made-up drives for the tests.
#[doc(hidden)]
pub mod fake {
    use crate::ntfs::{RawName, RawVolume, DIR, LIVE, ROOT};

    pub struct Rng(pub u64);
    impl Rng {
        pub fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        pub fn below(&mut self, n: usize) -> usize {
            (self.next() >> 20) as usize % n
        }
    }

    pub fn date(rec: u32) -> u32 {
        1_600_000_000 + (rec.wrapping_mul(2_654_435_761) >> 4)
    }

    /// Entries of (record, parent record, name, folder?). Record 5 is the root.
    pub fn volume(items: &[(u32, u32, String, bool)]) -> RawVolume {
        let records = items.iter().map(|i| i.0).max().unwrap_or(0).max(ROOT) as usize + 1;
        let mut v = RawVolume {
            size: vec![0; records],
            mtime: vec![0; records],
            flags: vec![0; records],
            ..Default::default()
        };
        let mut add = |rec: u32, parent: u32, name: &str, dir: bool| {
            v.flags[rec as usize] = LIVE | if dir { DIR } else { 0 };
            v.size[rec as usize] = rec as u64 * 1000;
            v.mtime[rec as usize] = date(rec);
            v.names.push(RawName { rec, parent, off: v.text.len() as u32, len: name.len() as u16 });
            v.text.extend_from_slice(name.as_bytes());
        };
        add(ROOT, ROOT, ".", true);
        for (rec, parent, name, dir) in items {
            add(*rec, *parent, name, *dir);
        }
        v
    }

    pub fn name(r: &mut Rng, dir: bool) -> String {
        const WORDS: [&str; 24] = [
            "report", "Cute", "cat", "Café", "photo", "IMG", "index", "module", "test", "Sää", "config", "data",
            "Kesä", "lib", "node", "read", "me", "final", "Привет", "draft", "x", "2026", "Ångström", "build",
        ];
        const GAPS: [&str; 5] = ["-", "_", " ", ".", ""];
        const EXT: [&str; 8] = [".txt", ".pdf", ".JPG", ".rs", ".dll", ".mp3", "", ".json"];
        let mut name = String::new();
        for w in 0..1 + r.below(4) {
            if w > 0 {
                name.push_str(GAPS[r.below(5)]);
            }
            name.push_str(WORDS[r.below(24)]);
        }
        if r.below(3) == 0 {
            name.push_str(&r.below(100_000).to_string());
        }
        if !dir {
            name.push_str(EXT[r.below(8)]);
        }
        name
    }

    pub fn items(n: usize, seed: u64) -> Vec<(u32, u32, String, bool)> {
        let mut r = Rng(seed | 1);
        let mut items = Vec::with_capacity(n);
        let mut folders = vec![ROOT];
        for k in 0..n {
            let rec = 24 + k as u32;
            let dir = r.below(8) == 0;
            let name = name(&mut r, dir);
            // mostly recent folders, so the tree gets deep
            let from = folders.len().saturating_sub(400);
            let parent = folders[from + r.below(folders.len() - from)];
            if dir {
                folders.push(rec);
            }
            items.push((rec, parent, name, dir));
        }
        items
    }

    pub fn random(n: usize, seed: u64) -> RawVolume {
        volume(&items(n, seed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn it(rec: u32, parent: u32, name: &str, dir: bool) -> (u32, u32, String, bool) {
        (rec, parent, name.to_string(), dir)
    }

    fn paths(x: &Index) -> Vec<String> {
        let mut p: Vec<_> =
            (0..x.len()).filter(|&i| x.visible.has(i)).map(|i| String::from_utf8(x.path(i)).unwrap()).collect();
        p.sort();
        p
    }

    fn state(rec: u32, dir: bool, names: &[(u32, &str)]) -> State {
        let names = names.iter().map(|(p, n)| (*p, n.as_bytes().to_vec())).collect();
        State { rec, dir, closed: false, size: 1, mtime: 2, names }
    }

    #[test]
    fn builds_paths_hard_links_and_exclusions() {
        let raw = fake::volume(&[
            it(30, 31, "deep.txt", false), // child before its folder
            it(31, 32, "Inner", true),
            it(32, 5, "Outer", true),
            it(30, 5, "link.txt", false),
            it(40, 5, "Windows", true),
            it(41, 40, "gone.dll", false),
            it(42, 40, "Deep", true),
            it(43, 42, "gone.sys", false),
            it(50, 999, "orphan", false),
            it(11, 5, "$Extend", true),
            it(60, 11, "$UsnJrnl", false),
        ]);
        let mut x = Index::build(raw, "C:", &["C:\\windows\\".into(), "D:\\Outer".into()]);
        let want = ["C:", "C:\\Outer", "C:\\Outer\\Inner", "C:\\Outer\\Inner\\deep.txt", "C:\\link.txt"];
        assert_eq!(paths(&x), want);
        // new things in an excluded folder stay out, also below new folders
        let mut t = Vec::new();
        x.apply(&state(70, true, &[(42, "New")]), &mut t);
        x.apply(&state(71, false, &[(70, "still gone.txt")]), &mut t);
        x.refresh();
        assert_eq!(paths(&x), want);
        assert!(t.is_empty());
        x.apply(&state(40, true, &[(5, "Windows")]), &mut t);
        assert!(!x.read_again);
        x.apply(&state(42, true, &[(5, "Deep")]), &mut t);
        assert!(x.read_again);
    }

    #[test]
    fn leaves_out_names_everywhere() {
        let raw = fake::volume(&[
            it(30, 5, "app", true),
            it(31, 30, "Node_Modules", true),
            it(32, 31, "lib", true),
            it(33, 32, "a.js", false),
            it(34, 30, "node_modules", false), // a file with this name stays
            it(35, 5, "node_modules", true),
            it(36, 35, "b.js", false),
        ]);
        assert!(is_name("a b") && is_name("a\\") && !is_name("C:\\a") && !is_name("C:\\") && !is_name("\\") && !is_name("a/b"));
        let mut x = Index::build(raw, "C:", &["node_modules\\".into()]);
        let want = ["C:", "C:\\app", "C:\\app\\node_modules"];
        assert_eq!(paths(&x), want);
        let mut t = Vec::new();
        // a new one, and what comes into it
        x.apply(&state(40, true, &[(30, "node_modules")]), &mut t);
        x.apply(&state(41, true, &[(40, "deep")]), &mut t);
        x.apply(&state(42, false, &[(41, "c.js")]), &mut t);
        x.apply(&state(40, true, &[(30, "node_modules")]), &mut t);
        x.refresh();
        assert_eq!(paths(&x), want);
        assert!(!x.read_again);
        // one that is renamed away takes its contents along
        let mut y = Index::build(fake::volume(&[it(30, 5, "app", true), it(31, 30, "f", false)]), "C:", &["Skip".into()]);
        y.apply(&state(30, true, &[(5, "skip")]), &mut t);
        y.refresh();
        assert_eq!(paths(&y), ["C:"]);
        // and one that gets another name has to be read
        y.apply(&state(30, true, &[(5, "app")]), &mut t);
        assert!(y.read_again);
    }

    #[test]
    fn a_left_out_folder_that_is_made_again_stays_out() {
        let raw = fake::volume(&[
            it(30, 5, "Work", true),
            it(31, 30, "Cache", true),
            it(32, 31, "old.tmp", false),
            it(33, 30, "keep.txt", false),
        ]);
        let mut x = Index::build(raw, "C:", &["C:\\work\\cache".into()]);
        let want = ["C:", "C:\\Work", "C:\\Work\\keep.txt"];
        assert_eq!(paths(&x), want);
        let mut t = Vec::new();
        // deleted, and made again: now it has another record number
        x.apply(&State { rec: 32, ..Default::default() }, &mut t);
        x.apply(&State { rec: 31, ..Default::default() }, &mut t);
        x.apply(&state(40, true, &[(30, "CACHE")]), &mut t);
        x.apply(&state(41, false, &[(40, "new.tmp")]), &mut t);
        x.refresh();
        assert_eq!(paths(&x), want);
        assert!(!x.read_again);
        // a folder with things in it takes this name
        x.apply(&State { rec: 40, ..Default::default() }, &mut t);
        x.apply(&state(50, true, &[(30, "Other")]), &mut t);
        x.apply(&state(51, false, &[(50, "f")]), &mut t);
        x.apply(&state(50, true, &[(30, "cache")]), &mut t);
        x.refresh();
        assert_eq!(paths(&x), want);
        assert!(!x.read_again);
        // with another name it is wanted again, and what it holds has to be read
        x.apply(&state(50, true, &[(30, "Cache2")]), &mut t);
        assert!(x.read_again);
    }

    #[test]
    fn tells_when_old_names_get_other_paths() {
        let mut x = Index::build(fake::volume(&[it(30, 5, "A", true), it(31, 30, "f", false)]), "C:", &[]);
        x.take_moved();
        let mut t = Vec::new();
        // new folders and files, and ones that go away, leave the others where they are
        x.apply(&state(40, true, &[(5, "New")]), &mut t);
        x.apply(&state(41, false, &[(40, "g")]), &mut t);
        x.apply(&State { rec: 31, ..Default::default() }, &mut t);
        x.refresh();
        assert!(!x.take_moved());
        x.apply(&State { rec: 41, ..Default::default() }, &mut t);
        x.apply(&State { rec: 40, ..Default::default() }, &mut t);
        x.refresh();
        assert!(!x.take_moved());
        // another name for a folder
        x.apply(&state(30, true, &[(5, "B")]), &mut t);
        x.refresh();
        assert!(x.take_moved());
        // a folder that comes after what it holds
        x.apply(&state(51, false, &[(50, "early")]), &mut t);
        x.refresh();
        assert!(!x.take_moved());
        x.apply(&state(50, true, &[(5, "Late")]), &mut t);
        x.refresh();
        assert!(x.take_moved());
    }

    #[test]
    fn a_folder_of_a_place_with_something_left_out_is_not_bare() {
        let e = |name: &str| Entry { name: name.as_bytes().to_vec(), dir: true, ..Default::default() };
        let mut x = Index::build(fake::volume(&[it(30, 5, "seed", false)]), "E:", &[]);
        let mut t = Vec::new();
        x.apply_folder(&[], &[e("a"), e("b")], false, &mut t);
        // "a" was there with nothing in it, and gets a folder that the user leaves out
        x.apply_folder(&[b"a".to_vec()], &[], true, &mut t);
        x.refresh();
        let h = x.holders();
        let bare: Vec<Vec<u8>> =
            (0..x.len()).filter(|&i| x.visible.has(i) && x.is_bare(i, &h)).map(|i| x.names.get(i).to_vec()).collect();
        assert_eq!(bare, [b"b".to_vec()]);
    }

    #[test]
    fn places_forget_whole_trees_and_use_their_numbers_again() {
        let e = |name: &str, dir: bool| Entry { name: name.as_bytes().to_vec(), dir, closed: false, size: 1, mtime: 1 };
        let below = |p: &[&str]| p.iter().map(|n: &&str| n.as_bytes().to_vec()).collect::<Vec<_>>();
        let mut x = Index::build(fake::volume(&[it(30, 5, "seed", false)]), "E:", &[]);
        let mut t = Vec::new();
        x.apply_folder(&[], &[e("a", true), e("z.txt", false)], false, &mut t);
        x.apply_folder(&below(&["a"]), &[e("b", true), e("f", false)], false, &mut t);
        x.apply_folder(&below(&["a", "b"]), &[e("c", true), e("g", false)], false, &mut t);
        x.apply_folder(&below(&["a", "b", "c"]), &[e("h", false)], false, &mut t);
        x.refresh();
        assert_eq!(paths(&x).len(), 8);
        let records = x.by_rec.len();
        x.apply_folder(&[], &[e("z.txt", false)], false, &mut t);
        x.refresh();
        assert_eq!(paths(&x), ["E:", "E:\\z.txt"]);
        x.apply_folder(&[], &[e("z.txt", false), e("new", true), e("n.txt", false)], false, &mut t);
        x.apply_folder(&below(&["new"]), &[e("i", false)], false, &mut t);
        x.refresh();
        assert_eq!(paths(&x), ["E:", "E:\\n.txt", "E:\\new", "E:\\new\\i", "E:\\z.txt"]);
        assert_eq!(x.by_rec.len(), records);
        x.compact();
        assert_eq!(paths(&x), ["E:", "E:\\n.txt", "E:\\new", "E:\\new\\i", "E:\\z.txt"]);
    }

    #[test]
    fn folders_add_up() {
        // 30 has three names: twice below A, once below Z
        let mut x = Index::build(
            fake::volume(&[
                it(30, 42, "one", false),
                it(30, 43, "two", false),
                it(30, 50, "three", false),
                it(31, 43, "alone", false),
                it(32, 5, "top", false),
                it(41, 5, "A", true),
                it(42, 41, "B", true),
                it(43, 41, "C", true),
                it(50, 5, "Z", true),
                it(51, 5, "empty", true),
            ]),
            "C:",
            &[],
        );
        let sizes = |x: &Index| {
            let dirs = (0..x.len()).filter(|&i| x.is_dir(i) && x.visible.has(i));
            let mut v: Vec<_> = dirs.map(|i| (String::from_utf8(x.path(i)).unwrap(), x.size(i) / 1000)).collect();
            v.sort();
            v.into_iter().map(|s| s.1).collect::<Vec<_>>()
        };
        // C:, A, B, C, Z, empty
        assert_eq!(sizes(&x), [30 + 31 + 32, 30 + 31, 30, 30 + 31, 30, 0]);
        let mut t = Vec::new();
        assert!(!x.sums_are_old());
        x.apply(&State { rec: 31, ..Default::default() }, &mut t);
        x.apply(&State { rec: 32, size: 6_000_000_000, mtime: 1, names: vec![(50, b"big".to_vec())], dir: false, closed: false }, &mut t);
        // files that come and go take the folders above along: C: and Z, each told twice
        assert!(!x.sums_are_old());
        assert_eq!(sizes(&x), [30 + 6_000_000, 30, 30, 30, 30 + 6_000_000, 0]);
        let folders = t.iter().filter(|&&i: &&u32| x.is_dir(i as usize)).count();
        assert_eq!((t.len(), folders), (7, 6));
        // a folder that moves doesn't: C goes into Z, which holds the other name of 30 already
        x.apply(&state(43, true, &[(50, "C")]), &mut t);
        assert!(x.sums_are_old());
        x.refresh();
        x.add_up(&mut t);
        // C:, A, B, Z, C, empty
        assert_eq!(sizes(&x), [30 + 6_000_000, 30, 30, 30 + 6_000_000, 30, 0]);
        x.apply(&State { rec: 32, ..Default::default() }, &mut t);
        assert!(!x.sums_are_old());
        assert_eq!(sizes(&x), [30, 30, 30, 30, 30, 0]);
    }

    /// Brings folders and sizes up to date the way the store does. True when all sizes had to be added up anew.
    fn settle(x: &mut Index, touched: &mut Vec<u32>) -> bool {
        x.refresh();
        let all = x.sums_are_old();
        if all {
            x.add_up(touched);
        }
        all
    }

    /// Sizes of the folders in reach, by record.
    fn folder_sizes(x: &Index) -> BTreeMap<u32, u64> {
        (0..x.len()).filter(|&i: &usize| x.visible.has(i) && x.is_dir(i)).map(|i: usize| (x.rec[i], x.size(i))).collect()
    }

    /// An index that took changes one by one is like one that was read anew: the same names in reach with the same
    /// sizes and dates, the same folders in the folder order, each after the one it is in. And each folder that has
    /// another size than `before` was told.
    fn like_fresh(x: &Index, fresh: &Index, before: &BTreeMap<u32, u64>, touched: &[u32], what: &str) {
        let list = |x: &Index| {
            let mut v: Vec<_> = (0..x.len())
                .filter(|&i: &usize| x.visible.has(i))
                .map(|i: usize| (x.path(i), x.size(i), x.mtime[i], x.is_dir(i), x.search_name(i).to_vec()))
                .collect();
            v.sort();
            v
        };
        assert_eq!(list(x), list(fresh), "{what}");
        let order = |x: &Index| {
            for (k, &d) in x.dir_order.iter().enumerate() {
                let up = x.above(d as usize);
                assert!(x.visible.has(d as usize) && up.is_none_or(|u: usize| x.dir_order[..k].contains(&(u as u32))), "{what}");
            }
            let mut v: Vec<Vec<u8>> = x.dir_order.iter().map(|&d: &u32| x.path(d as usize)).collect();
            v.sort();
            v
        };
        assert_eq!(order(x), order(fresh), "{what}");
        for i in (0..x.len()).filter(|&i: &usize| x.visible.has(i) && x.is_dir(i)) {
            let told = before.get(&x.rec[i]) == Some(&x.size(i)) || touched.contains(&(i as u32));
            assert!(told, "{what}: not told {}", String::from_utf8_lossy(&x.path(i)));
        }
    }

    /// Files with up to four names come, go, grow and change folders: each counts once in every folder above it, and
    /// the folders follow without all sizes being added up anew.
    #[test]
    fn several_names_add_up_once() {
        use std::collections::BTreeSet;
        let mut r = fake::Rng(3);
        let up = |d: u32, r: &mut fake::Rng| if d < 27 { ROOT } else { 24 + r.below(d as usize - 24) as u32 };
        let folders: Vec<_> = (24..64u32).map(|d: u32| it(d, up(d, &mut r), &format!("d{d}"), true)).collect();
        let mut x = Index::build(fake::volume(&folders), "C:", &[]);
        // size and names of each file
        let mut truth: BTreeMap<u32, (u64, Vec<(u32, String)>)> = BTreeMap::new();
        let mut t = Vec::new();
        let mut anew = 0;
        for round in 0..60 {
            let before = folder_sizes(&x);
            for _ in 0..40 {
                let rec = 100 + r.below(300) as u32;
                // now and then only the size changes
                let names: Vec<(u32, String)> = match truth.get(&rec) {
                    Some(old) if r.below(3) == 0 => old.1.clone(),
                    _ => (0..r.below(5)).map(|k: usize| (24 + r.below(40) as u32, format!("f{rec}_{k}"))).collect(),
                };
                let size = if r.below(20) == 0 { 5_000_000_000 } else { r.below(100_000) as u64 };
                let s = state(rec, false, &names.iter().map(|n: &(u32, String)| (n.0, n.1.as_str())).collect::<Vec<_>>());
                x.apply(&State { size, mtime: fake::date(rec), ..s }, &mut t);
                truth.insert(rec, (size, names));
            }
            anew += settle(&mut x, &mut t) as usize;
            // by hand: the files below each folder, each once
            let mut below: BTreeMap<usize, BTreeSet<u32>> = BTreeMap::new();
            for i in (0..x.len()).filter(|&i: &usize| x.visible.has(i) && !x.is_dir(i)) {
                let mut at = i;
                while let Some(dir) = x.above(at) {
                    below.entry(dir).or_default().insert(x.rec[i]);
                    at = dir;
                }
            }
            for i in (0..x.len()).filter(|&i: &usize| x.visible.has(i) && x.is_dir(i)) {
                let sum: u64 = below.get(&i).map_or(0, |b: &BTreeSet<u32>| b.iter().map(|f: &u32| truth[f].0).sum());
                assert_eq!(x.size(i), sum, "round {round}, {}", String::from_utf8_lossy(&x.path(i)));
            }
            // and as a fresh one has them
            let files = truth.iter().flat_map(|(f, t): (&u32, &(u64, Vec<(u32, String)>))| {
                t.1.iter().map(|n: &(u32, String)| it(*f, n.0, &n.1, false))
            });
            let all: Vec<_> = folders.iter().cloned().chain(files).collect();
            let mut raw = fake::volume(&all);
            for (f, t) in &truth {
                if let Some(s) = raw.size.get_mut(*f as usize) {
                    *s = t.0;
                }
            }
            like_fresh(&x, &Index::build(raw, "C:", &[]), &before, &t, &format!("round {round}"));
            t.clear();
            if round % 9 == 8 {
                x.compact();
            }
        }
        // no folder changed: only after each `compact` everything was added up anew
        assert_eq!(anew, 6);
    }

    #[test]
    fn folder_moves_take_everything_along() {
        let mut x = Index::build(
            fake::volume(&[it(30, 5, "A", true), it(31, 30, "B", true), it(32, 31, "f", false), it(33, 5, "Z", true)]),
            "C:",
            &[],
        );
        let mut t = Vec::new();
        x.apply(&state(30, true, &[(33, "A2")]), &mut t);
        x.refresh();
        assert_eq!(paths(&x), ["C:", "C:\\Z", "C:\\Z\\A2", "C:\\Z\\A2\\B", "C:\\Z\\A2\\B\\f"]);
        // a file whose folder isn't known yet shows up when the folder does
        x.apply(&state(41, false, &[(40, "early")]), &mut t);
        x.refresh();
        assert!(!paths(&x).iter().any(|p| p.contains("early")));
        x.apply(&state(40, true, &[(5, "Late")]), &mut t);
        x.refresh();
        assert!(paths(&x).contains(&"C:\\Late\\early".to_string()));
    }

    #[test]
    fn big_sizes_survive() {
        let mut raw = fake::volume(&[it(30, 5, "a", false), it(31, 5, "b", false)]);
        raw.size[30] = 5_000_000_000;
        raw.size[31] = u32::MAX as u64;
        let mut x = Index::build(raw, "C:", &[]);
        assert_eq!((x.size(1), x.size(2)), (5_000_000_000, u32::MAX as u64));
        x.compact();
        assert_eq!((x.size(1), x.size(2)), (5_000_000_000, u32::MAX as u64));
    }

    /// Thousands of random changes must end with the same index as a fresh one. In every other round no folder gets
    /// another name or place; folders only come, and empty ones go.
    #[test]
    fn changes_equal_a_fresh_build() {
        let mut r = fake::Rng(99);
        // parent, name, folder?, size
        type Truth = BTreeMap<u32, (u32, String, bool, u64)>;
        let mut truth: Truth = fake::items(3000, 5).into_iter().map(|(r, p, n, d)| (r, (p, n, d, r as u64 * 1000))).collect();
        let mut x = Index::build(fake::random(3000, 5), "C:", &[]);
        let fresh = |t: &Truth| {
            let items: Vec<_> = t.iter().map(|(r, t): (&u32, &(u32, String, bool, u64))| (*r, t.0, t.1.clone(), t.2)).collect();
            let mut raw = fake::volume(&items);
            for (r, t) in t {
                raw.size[*r as usize] = t.3;
            }
            Index::build(raw, "C:", &[])
        };
        let mut touched = Vec::new();
        let mut anew = 0;
        for round in 0..40 {
            let before = folder_sizes(&x);
            let calm = round % 2 == 1;
            for _ in 0..200 {
                let rec = 24 + r.below(5000) as u32;
                let parent = 24 + r.below(5000) as u32;
                let known = truth.get(&rec).map(|t: &(u32, String, bool, u64)| t.2);
                let is_dir = known.unwrap_or(r.below(4) == 0);
                let empty = !is_dir || !truth.values().any(|t: &(u32, String, bool, u64)| t.0 == rec);
                if r.below(3) == 0 && known.is_some() && empty {
                    truth.remove(&rec);
                    x.apply(&State { rec, ..Default::default() }, &mut touched);
                    continue;
                }
                if calm && known == Some(true) {
                    continue;
                }
                // a folder can't go into itself
                let mut at = parent;
                let ok = loop {
                    match truth.get(&at) {
                        Some((up, _, true, _)) if at != rec => at = *up,
                        // now and then a file comes before the folder it is in
                        None if !is_dir && at == parent && r.below(2) == 0 => break true,
                        _ => break at == ROOT,
                    }
                };
                if !ok {
                    continue;
                }
                let name = fake::name(&mut r, is_dir);
                let size = match r.below(30) {
                    _ if is_dir => 0,
                    0 => 6_000_000_000,
                    _ => r.below(1 << 20) as u64,
                };
                let names = vec![(parent, name.clone().into_bytes())];
                x.apply(&State { rec, dir: is_dir, closed: false, size, mtime: fake::date(rec), names }, &mut touched);
                truth.insert(rec, (parent, name, is_dir, size));
            }
            anew += settle(&mut x, &mut touched) as usize;
            like_fresh(&x, &fresh(&truth), &before, &touched, &format!("round {round}"));
            touched.clear();
            if round % 7 == 6 {
                let before = folder_sizes(&x);
                x.compact();
                assert_eq!(x.dead_count, 0);
                like_fresh(&x, &fresh(&truth), &before, &[], &format!("after compact, round {round}"));
            }
        }
        // a calm round mostly needs no adding up; not so when a file came into a folder of the same round
        assert!(anew > 20 && anew < 36, "{anew}");
    }

    #[test]
    fn simplifies() {
        let s = |t: &str| {
            let (mut tmp, mut out) = (Vec::new(), Vec::new());
            simplify(&t.encode_utf16().collect::<Vec<_>>(), &mut tmp, &mut out);
            String::from_utf8(out).unwrap()
        };
        assert_eq!(s("The best CAFÉS"), "the best cafes");
        assert_eq!(s("cafe\u{301}"), "cafe");
        assert_eq!(s("SÄÄ Øl Straße İ"), "saa ol strasse i");
        assert_eq!(s("ПРИВЕТ"), "привет");
    }

    #[test]
    fn broken_names_come_back() {
        let units = [b'a' as u16, 0xD800, b'b' as u16, 0xE4];
        let mut b = Vec::new();
        crate::ntfs::push_utf8(units.into_iter(), &mut b);
        assert_eq!(to_utf16(&b), units);
    }
}
