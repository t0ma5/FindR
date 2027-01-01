//! Turns what was typed into a set of items.
//!
//! Space = both, `|` = either (binds tighter), `!` = not, "..." = these words in this order, `*` and `?` = the whole
//! name, `a\b` = across folders, `ext:` `file:` `folder:`. A plain word also matches through the folders above an item.

use crate::index::{simplify, Bits, Index, Names};
use crate::pool::Pool;

const PART: usize = 1 << 15; // items per piece of work, a multiple of 64

#[derive(Clone, Copy, PartialEq, Debug)]
enum Class {
    Exact,
    /// a to z: also matches the capital
    Letter,
    /// a space in quotes: also matches - _ and .
    Gap,
}

fn class(b: u8) -> Class {
    match b {
        b'a'..=b'z' => Class::Letter,
        b' ' => Class::Gap,
        _ => Class::Exact,
    }
}

#[inline(always)]
fn same(want: u8, have: u8) -> bool {
    match class(want) {
        Class::Exact => want == have,
        Class::Letter => want == have | 0x20,
        Class::Gap => matches!(have, b' ' | b'-' | b'_' | b'.'),
    }
}

fn same_all(want: &[u8], have: &[u8]) -> bool {
    want.len() == have.len() && want.iter().zip(have).all(|(w, h)| same(*w, *h))
}

fn starts(name: &[u8], want: &[u8]) -> bool {
    name.len() >= want.len() && same_all(want, &name[..want.len()])
}

fn ends(name: &[u8], want: &[u8]) -> bool {
    name.len() >= want.len() && same_all(want, &name[name.len() - want.len()..])
}

/// Gives 16 places at a time where the first and the last letter of the word fit.
#[cfg(target_arch = "aarch64")]
mod vector {
    use super::{class, Class};
    use std::arch::aarch64::*;

    #[derive(Clone, Copy)]
    pub struct Test {
        kind: Class,
        want: uint8x16_t,
    }

    impl Test {
        pub fn new(b: u8) -> Test {
            Test { kind: class(b), want: unsafe { vdupq_n_u8(b) } }
        }
        #[inline(always)]
        unsafe fn hits(self, v: uint8x16_t) -> uint8x16_t {
            match self.kind {
                Class::Exact => vceqq_u8(v, self.want),
                Class::Letter => vceqq_u8(vorrq_u8(v, vdupq_n_u8(0x20)), self.want),
                Class::Gap => vorrq_u8(
                    vorrq_u8(vceqq_u8(v, vdupq_n_u8(b' ')), vceqq_u8(v, vdupq_n_u8(b'-'))),
                    vorrq_u8(vceqq_u8(v, vdupq_n_u8(b'_')), vceqq_u8(v, vdupq_n_u8(b'.'))),
                ),
            }
        }
    }

    /// Four bits per place.
    ///
    /// # Safety
    /// 16 bytes from `p` and from `p + gap` must be readable.
    #[inline(always)]
    pub unsafe fn places(p: *const u8, gap: usize, first: Test, last: Test) -> u64 {
        let m = vandq_u8(first.hits(vld1q_u8(p)), last.hits(vld1q_u8(p.add(gap))));
        vget_lane_u64::<0>(vreinterpret_u64_u8(vshrn_n_u16::<4>(vreinterpretq_u16_u8(m))))
    }
}

/// The same without vector code, for other processors.
#[cfg(not(target_arch = "aarch64"))]
mod vector {
    #[derive(Clone, Copy)]
    pub struct Test(u8);
    impl Test {
        pub fn new(b: u8) -> Test {
            Test(b)
        }
    }
    pub unsafe fn places(p: *const u8, gap: usize, first: Test, last: Test) -> u64 {
        let mut m = 0;
        for i in 0..16 {
            if super::same(first.0, *p.add(i)) && super::same(last.0, *p.add(i + gap)) {
                m |= 15 << (4 * i);
            }
        }
        m
    }
}

/// Calls `hit(item)` once for each name from `from` to `to` that contains `word`.
fn scan(names: &Names, from: usize, to: usize, word: &[u8], mut hit: impl FnMut(usize)) {
    if from >= to {
        return;
    }
    if word.is_empty() {
        (from..to).for_each(hit);
        return;
    }
    let text = &names.text[..];
    let off = &names.off[..];
    let end = off[to] as usize;
    let gap = word.len() - 1;
    let (first, last) = (vector::Test::new(word[0]), vector::Test::new(word[gap]));
    let mut item = from;
    let mut pos = off[from] as usize;
    // The last places may not have room for a vector load: those are done one by one below.
    let safe = end.min((text.len() + 1).saturating_sub(gap + 16));
    while pos < safe {
        // SAFETY: pos + gap + 16 <= text.len()
        let mut m = unsafe { vector::places(text.as_ptr().add(pos), gap, first, last) };
        let mut next = pos + 16;
        while m != 0 {
            let at = pos + (m.trailing_zeros() / 4) as usize;
            if at >= end {
                return;
            }
            if same_all(word, &text[at..at + word.len()]) {
                // which name is this? names are short, so look near first, then in growing steps
                let mut step = 8;
                while item + step < to && off[item + step] as usize <= at {
                    item += step;
                    step *= 2;
                }
                let top = (item + step).min(to);
                item += off[item + 1..top + 1].partition_point(|&o| o as usize <= at);
                hit(item);
                item += 1;
                next = off[item] as usize;
                break;
            }
            m &= !(15 << ((at - pos) * 4));
        }
        if item >= to {
            return;
        }
        pos = next;
    }
    while pos < end {
        if text.get(pos..pos + word.len()).is_some_and(|t| same_all(word, t)) {
            item += off[item + 1..to + 1].partition_point(|&o| o as usize <= pos);
            hit(item);
            item += 1;
            if item >= to {
                return;
            }
            pos = off[item] as usize;
        } else {
            pos += 1;
        }
    }
}

/// `*` and `?` against a whole name. `?` takes one letter, however many bytes it has.
fn glob(pat: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while n < name.len() {
        if pat.get(p) == Some(&b'*') {
            p += 1;
            back = Some((p, n));
        } else if pat.get(p) == Some(&b'?') {
            p += 1;
            n += 1;
            while n < name.len() && name[n] & 0xC0 == 0x80 {
                n += 1;
            }
        } else if p < pat.len() && same(pat[p], name[n]) {
            p += 1;
            n += 1;
        } else if let Some((bp, bn)) = back {
            p = bp;
            n = bn + 1;
            back = Some((bp, n));
        } else {
            return false;
        }
    }
    pat[p..].iter().all(|&b| b == b'*')
}

#[derive(Debug, PartialEq)]
enum Pattern {
    Word(Vec<u8>),
    /// The pattern, and its longest plain part to look for first.
    Glob(Vec<u8>, Vec<u8>),
    /// What stands between the backslashes.
    Path(Vec<Vec<u8>>),
    Ext(Vec<Vec<u8>>),
    Files,
    Folders,
}

#[derive(Debug, PartialEq)]
struct Atom {
    not: bool,
    what: Pattern,
}

/// All groups must match, and in each group one atom is enough.
#[derive(Debug, PartialEq, Default)]
pub struct Query {
    groups: Vec<Vec<Atom>>,
}

fn plain(s: &str) -> Vec<u8> {
    let (mut tmp, mut out) = (Vec::new(), Vec::new());
    simplify(&s.encode_utf16().collect::<Vec<_>>(), &mut tmp, &mut out);
    out
}

fn atom(text: &str, quoted: bool) -> Option<Atom> {
    let (not, text) = match text.strip_prefix('!') {
        Some(t) if !quoted => (true, t),
        _ => (false, text),
    };
    if text.is_empty() {
        return None;
    }
    let what = if quoted {
        Pattern::Word(plain(text))
    } else if text == "file:" {
        Pattern::Files
    } else if text == "folder:" {
        Pattern::Folders
    } else if let Some(list) = text.strip_prefix("ext:") {
        let list: Vec<_> = list.split(';').filter(|e| !e.is_empty()).map(plain).collect();
        if list.is_empty() {
            return None;
        }
        Pattern::Ext(list)
    } else if text.contains(['*', '?']) {
        let pat = plain(text);
        let longest = pat.split(|b| matches!(b, b'*' | b'?')).max_by_key(|p| p.len()).unwrap_or(&[]);
        Pattern::Glob(pat.clone(), longest.to_vec())
    } else if text.contains('\\') {
        Pattern::Path(text.split('\\').map(plain).collect())
    } else {
        Pattern::Word(plain(text))
    };
    Some(Atom { not, what })
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
    pub fn parse(text: &str) -> Query {
        let mut q = Query::default();
        let mut group = Vec::new();
        let mut word = String::new();
        let (mut quoted, mut in_quotes) = (false, false);
        for c in text.chars().chain([' ']) {
            match c {
                '"' => {
                    in_quotes = !in_quotes;
                    quoted = true;
                }
                '|' | ' ' if !in_quotes => {
                    group.extend(atom(&word, quoted));
                    word.clear();
                    quoted = false;
                    if c == ' ' && !group.is_empty() {
                        q.groups.push(std::mem::take(&mut group));
                    }
                }
                c => word.push(c),
            }
        }
        // a quote that isn't closed yet: the user is still typing
        if in_quotes {
            group.extend(atom(word.trim_end(), true));
        }
        if !group.is_empty() {
            q.groups.push(group);
        }
        q
    }
}

struct Shared(*mut u64);
unsafe impl Sync for Shared {}
impl Shared {
    /// # Safety
    /// No other thread may touch this word at the same time.
    #[inline(always)]
    unsafe fn or(&self, i: usize, on: bool) {
        *self.0.add(i / 64) |= (on as u64) << (i % 64);
    }
}

/// Names that contain `word` and pass `keep`.
fn by_name(x: &Index, pool: &mut Pool, word: &[u8], keep: &(dyn Fn(usize) -> bool + Sync)) -> Bits {
    let mut set = Bits::new(x.len());
    let out = Shared(set.0.as_mut_ptr());
    let out = &out;
    pool.run(x.len().div_ceil(PART), &|p| {
        let (from, to) = (p * PART, ((p + 1) * PART).min(x.len()));
        // SAFETY: parts start at multiples of 64, so each word belongs to one thread
        scan(&x.names, from, to, word, |i| unsafe { out.or(i, keep(i)) });
    });
    scan(&x.plain, 0, x.plain.len(), word, |k| {
        let i = x.plain_slot[k] as usize;
        if keep(i) {
            set.add(i);
        }
    });
    set
}

/// Adds everything below the folders that are in the set.
fn with_contents(x: &Index, pool: &mut Pool, set: &mut Bits) {
    // by record number, because that is how slots name their folder
    let mut below = Bits::new(x.by_rec.len());
    let mut any = false;
    for &d in &x.dir_order {
        let d = d as usize;
        if set.has(d) || below.has(x.parent[d] as usize) {
            below.add(x.rec[d] as usize);
            any = true;
        }
    }
    if !any {
        return;
    }
    let out = Shared(set.0.as_mut_ptr());
    let (out, below) = (&out, &below);
    pool.run(x.len().div_ceil(PART), &|p| {
        for i in p * PART..((p + 1) * PART).min(x.len()) {
            // SAFETY: parts start at multiples of 64, so each word belongs to one thread
            unsafe { out.or(i, below.has(x.parent[i] as usize)) };
        }
    });
}

/// Bits past the last slot get set too; `search` clears them with the visible ones.
fn invert(b: &mut Bits) {
    b.0.iter_mut().for_each(|w| *w = !*w);
}

fn find(x: &Index, pool: &mut Pool, a: &Atom) -> Bits {
    let all = &|_| true;
    let mut set = match &a.what {
        Pattern::Word(w) => {
            let mut s = by_name(x, pool, w, all);
            with_contents(x, pool, &mut s);
            s
        }
        Pattern::Glob(pat, part) => by_name(x, pool, part, &|i| glob(pat, x.search_name(i))),
        Pattern::Ext(list) => {
            let mut s = Bits::new(x.len());
            for e in list {
                let want = [b".", &e[..]].concat();
                let one = by_name(x, pool, &want, &|i| !x.is_dir(i) && ends(x.search_name(i), &want));
                s.0.iter_mut().zip(&one.0).for_each(|(a, b)| *a |= b);
            }
            s
        }
        Pattern::Path(parts) => {
            let (last, above) = parts.split_last().unwrap();
            let mut s = by_name(x, pool, last, &|i| {
                if !starts(x.search_name(i), last) {
                    return false;
                }
                let mut at = i;
                for (k, part) in above.iter().enumerate().rev() {
                    // above the drive there is nothing: only "\x" fits
                    let Some(up) = x.above(at) else { return k == 0 && part.is_empty() };
                    at = up;
                    let name = x.search_name(at);
                    if !(if k == 0 { ends(name, part) } else { same_all(part, name) }) {
                        return false;
                    }
                }
                true
            });
            with_contents(x, pool, &mut s);
            s
        }
        Pattern::Files => {
            let mut s = Bits(x.dir_bits().0.clone());
            s.0.resize(x.len().div_ceil(64), 0);
            invert(&mut s);
            s
        }
        Pattern::Folders => {
            let mut s = Bits(x.dir_bits().0.clone());
            s.0.resize(x.len().div_ceil(64), 0);
            s
        }
    };
    if a.not {
        invert(&mut set);
    }
    set
}

/// None when nothing was typed: an empty search shows nothing. `x` must be refreshed.
pub fn search(x: &Index, pool: &mut Pool, q: &Query) -> Option<Bits> {
    let mut all: Option<Bits> = None;
    for g in &q.groups {
        let mut any: Option<Bits> = None;
        for a in g {
            let s = find(x, pool, a);
            match &mut any {
                Some(t) => t.0.iter_mut().zip(&s.0).for_each(|(a, b)| *a |= b),
                None => any = Some(s),
            }
        }
        let any = any?;
        match &mut all {
            Some(t) => t.0.iter_mut().zip(&any.0).for_each(|(a, b)| *a &= b),
            None => all = Some(any),
        }
    }
    let mut all = all?;
    for (w, b) in all.0.iter_mut().enumerate() {
        *b &= x.visible.0.get(w).copied().unwrap_or(0);
    }
    Some(all)
}

/// Which bytes of `name` to show as found. For the names on the screen only.
pub fn marks(q: &Query, name: &str) -> Vec<bool> {
    let mut simple = Vec::new();
    let mut from = Vec::new(); // where in `name` each simplified byte comes from
    let mut tmp = Vec::new();
    for (at, c) in name.char_indices() {
        let mut u = [0u16; 2];
        simplify(c.encode_utf16(&mut u), &mut tmp, &mut simple);
        from.resize(simple.len(), (at, at + c.len_utf8()));
    }
    let mut out = vec![false; name.len()];
    let mut mark = |word: &[u8]| {
        if word.is_empty() {
            return;
        }
        let mut o = 0;
        while o + word.len() <= simple.len() {
            if starts(&simple[o..], word) {
                out[from[o].0..from[o + word.len() - 1].1].fill(true);
                o += word.len();
            } else {
                o += 1;
            }
        }
    };
    for a in q.groups.iter().flatten().filter(|a| !a.not) {
        match &a.what {
            Pattern::Word(w) => mark(w),
            Pattern::Glob(p, _) => p.split(|b| matches!(b, b'*' | b'?')).for_each(&mut mark),
            Pattern::Path(parts) => parts.iter().for_each(|p| mark(p)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::fake;

    /// The same rules, written the slow and obvious way.
    fn slow(x: &Index, q: &Query, i: usize) -> bool {
        let has = |name: &[u8], w: &[u8]| (0..=name.len()).any(|o| starts(&name[o..], w));
        let up = |i: usize| {
            let mut v = vec![i];
            while let Some(up) = x.above(*v.last().unwrap()) {
                v.push(up);
            }
            v
        };
        q.groups.iter().all(|g| {
            g.iter().any(|a| {
                let yes = match &a.what {
                    Pattern::Word(w) => up(i).iter().any(|&d| has(x.search_name(d), w)),
                    Pattern::Glob(p, _) => glob(p, x.search_name(i)),
                    Pattern::Ext(l) => {
                        !x.is_dir(i) && l.iter().any(|e| ends(x.search_name(i), &[b".", &e[..]].concat()))
                    }
                    Pattern::Path(p) => {
                        let chain = up(i);
                        (0..chain.len()).any(|s| {
                            p.iter().rev().enumerate().all(|(k, part)| {
                                let Some(&d) = chain.get(s + k) else {
                                    return k == p.len() - 1 && part.is_empty();
                                };
                                let n = x.search_name(d);
                                if k == 0 {
                                    starts(n, part)
                                } else if k == p.len() - 1 {
                                    ends(n, part)
                                } else {
                                    same_all(part, n)
                                }
                            })
                        })
                    }
                    Pattern::Files => !x.is_dir(i),
                    Pattern::Folders => x.is_dir(i),
                };
                yes != a.not
            })
        })
    }

    #[test]
    fn fast_search_equals_slow_search() {
        let mut pool = Pool::new(4);
        for (n, seed) in [(1, 1), (63, 2), (500, 3), (70_000, 4)] {
            let mut x = Index::build(fake::random(n, seed), "C:", &[]);
            // some live changes, so there are dead slots and folders behind their contents
            let mut r = fake::Rng(seed);
            for k in 0..n / 10 {
                let gone = crate::wire::State { rec: 24 + r.below(n) as u32, ..Default::default() };
                x.apply(&gone, &mut Vec::new());
                let dir = k % 5 == 0;
                let name = fake::name(&mut r, dir).into_bytes();
                let new = crate::wire::State { rec: 24 + r.below(n) as u32, dir, size: 1, mtime: 1, names: vec![(5, name)] };
                x.apply(&new, &mut Vec::new());
            }
            x.refresh();
            for text in [
                "e", "cat", "CAFÉ", "cafe", "saa", "sää", "привет", "\"cute cat\"", "\"read me", "cute cat",
                "cat|report !pdf", "*.pdf", "*a*", "?at*", "ка*", "ext:jpg;txt", "file: lib", "folder: lib",
                "report\\img", "c:\\re", "\\lib", "lib\\", "!e", "zzzz", "c:", "img_1", "a|b|c|zz", "*", "?",
                "xreportcutecatcafephotoimgindexmodule",
            ] {
                let q = Query::parse(text);
                let got = search(&x, &mut pool, &q).unwrap();
                for i in 0..x.len() {
                    let want = x.visible.has(i) && slow(&x, &q, i);
                    let name = String::from_utf8_lossy(&x.path(i)).into_owned();
                    assert_eq!(got.has(i), want, "{text:?} on {name}");
                }
            }
        }
    }

    #[test]
    fn marks_what_was_found() {
        let show = |q: &str, name: &str| {
            let m = marks(&Query::parse(q), name);
            name.char_indices().map(|(i, c)| if m[i] { c } else { '.' }).collect::<String>()
        };
        assert_eq!(show("cafe", "Best cafés"), ".....café.");
        assert_eq!(show("\"cute cat\" !x", "xcute-cat"), ".cute-cat");
        assert_eq!(show("*.pdf", "a.b.pdf"), "...\u{2e}pdf");
        assert_eq!(show("strasse", "Große Straße"), "......Straße");
    }

    #[test]
    fn loose_matching() {
        let names = ["cute-cat.jpg", "cute_cat.png", "The best cafés in Braga.pdf", "cutecat", "Sää.txt", "a.b"];
        let items: Vec<_> =
            names.iter().enumerate().map(|(k, n)| (30 + k as u32, 5, n.to_string(), false)).collect();
        let x = Index::build(fake::volume(&items), "C:", &[]);
        let mut pool = Pool::new(2);
        let mut hits = |t: &str| -> Vec<usize> {
            let set = search(&x, &mut pool, &Query::parse(t)).unwrap();
            (1..x.len()).filter(|&i| set.has(i)).map(|i| i - 1).collect()
        };
        assert_eq!(hits("\"cute cat\""), [0, 1]);
        assert_eq!(hits("cute cat"), [0, 1, 3]);
        assert_eq!(hits("cafe"), [2]);
        assert_eq!(hits("CAFÉS"), [2]);
        assert_eq!(hits("saa"), [4]);
        assert_eq!(hits("a-b"), [0usize; 0]); // a typed "-" is only a "-"
    }

    #[test]
    fn empty_search_is_nothing() {
        for t in ["", "  ", "|", "!", "\"", "ext:"] {
            assert_eq!(Query::parse(t), Query::default(), "{t:?}");
        }
    }
}
