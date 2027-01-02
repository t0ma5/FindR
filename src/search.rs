//! Turns what was typed into a set of items.
//!
//! Space = both, `|` = either (binds tighter), `!` = not, "..." = these words in this order, `*` and `?` = the whole
//! name, `a\b` = across folders, `ext:` `file:` `folder:` `size:` `dm:`, `a near:6 b` = at most 6 words apart, `case:`
//! and `accents:` in front of a word = exact. A plain word also matches through the folders above an item, but one of
//! the words must be in its own name: else a word like "photo" finds all that lies in any folder with photos.
//! Words about what is in a file (`artist:` and others) only narrow by kind here; `meta` holds the rest.

use crate::index::{simplify, to_utf16, Bits, Index, Names};
use crate::pool::Pool;
use crate::sys;
use crate::words::{self, MetaTest};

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
    /// Files of no bytes, and folders with nothing in them.
    Empty,
    /// From, and up to but without.
    Size(u64, u64),
    Date(u64, u64),
    /// Words, each at most so many words away from the one before.
    Near(Vec<(Vec<u8>, usize)>),
    /// Upper and lower case, or accents, count.
    Exact { loose: Vec<u8>, want: Vec<u8>, case: bool, accents: bool },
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
    pub meta: Vec<MetaTest>,
    /// Only files that are there more than once.
    pub copies: bool,
    /// The words may all be in the folders above: for a search in files, where they say where to look.
    pub anywhere: bool,
}

fn plain(s: &str) -> Vec<u8> {
    let (mut tmp, mut out) = (Vec::new(), Vec::new());
    simplify(&s.encode_utf16().collect::<Vec<_>>(), &mut tmp, &mut out);
    out
}

/// Like `simplify`, but upper and lower case or accents can stay.
fn exact(name: &[u16], case: bool, accents: bool) -> Vec<u8> {
    let mut tmp = Vec::new();
    sys::decompose(name, &mut tmp);
    let mut out = Vec::with_capacity(tmp.len());
    for c in char::decode_utf16(tmp.iter().copied()) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        let mut b = [0u8; 4];
        if !accents && matches!(c, '\u{300}'..='\u{36F}') {
            continue;
        } else if case {
            out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
        } else {
            c.to_lowercase().for_each(|l| out.extend_from_slice(l.encode_utf8(&mut b).as_bytes()));
        }
    }
    out
}

/// Whole letters only: an "e" is not found where an accent follows it.
fn has(text: &[u8], word: &[u8]) -> bool {
    let fits = |o: usize| {
        let same = |w: u8, h: u8| w == h || w == b' ' && matches!(h, b'-' | b'_' | b'.');
        let end = o + word.len();
        end <= text.len()
            && word.iter().zip(&text[o..end]).all(|(w, h)| same(*w, *h))
            // 0xCC and 0xCD 0x80 to 0xAF: the accents after a letter
            && !matches!(text[end..], [0xCC, ..] | [0xCD, 0x80..=0xAF, ..])
    };
    (0..=text.len()).any(fits)
}

/// Whether the words stand close enough, in any order. `text` is simplified.
fn near(words: &[(Vec<u8>, usize)], text: &[u8]) -> bool {
    // the number of the word that each byte belongs to
    let mut number = Vec::with_capacity(text.len());
    let (mut n, mut inside) = (0usize, false);
    for &b in text {
        let letter = b.is_ascii_alphanumeric() || b >= 0x80;
        n += (letter && !inside) as usize;
        inside = letter;
        number.push(n);
    }
    let places = |w: &[u8]| -> Vec<(usize, usize)> {
        let all = (0..text.len()).filter(|&o| !w.is_empty() && starts(&text[o..], w));
        all.map(|o| (number[o], number[o + w.len() - 1])).collect()
    };
    let mut reached = places(&words[0].0);
    for (w, most) in &words[1..] {
        let mut next = places(w);
        next.retain(|b| reached.iter().any(|a| (b.0.abs_diff(a.1)).min(a.0.abs_diff(b.1)) <= *most && a != b));
        reached = next;
    }
    !reached.is_empty()
}

const MOST_APART: usize = 100;

/// `near:6`, or `near:` while the number is still being typed.
fn near_word(text: &str) -> Option<usize> {
    let n = text.strip_prefix("near:")?;
    if n.is_empty() { Some(6) } else { n.parse().ok().map(|n: usize| n.min(MOST_APART)) }
}

/// `quote`: where the quotes began. What stands before them can still be `!`, `case:` and the like.
/// `all`: with the words that make sense for files only, not for text.
/// `strict`: case and accents count for every plain word.
fn atom(text: &str, quote: Option<usize>, all: bool, strict: (bool, bool)) -> Option<Atom> {
    let mut rest = text;
    let mut plain_from = quote.unwrap_or(usize::MAX);
    let (mut not, mut case, mut accents) = (false, false, false);
    while plain_from > 0 {
        let (cut, flag) = if let Some(r) = rest.strip_prefix('!') {
            (r, &mut not)
        } else if let Some(r) = rest.strip_prefix("case:") {
            (r, &mut case)
        } else if let Some(r) = rest.strip_prefix("accents:") {
            (r, &mut accents)
        } else {
            break;
        };
        *flag = true;
        plain_from = plain_from.saturating_sub(rest.len() - cut.len());
        rest = cut;
    }
    let text = rest;
    if text.is_empty() {
        return None;
    }
    let word = |case: bool, accents: bool| {
        if !case && !accents {
            return Pattern::Word(plain(text));
        }
        let want = exact(&text.encode_utf16().collect::<Vec<_>>(), case, accents);
        Pattern::Exact { loose: plain(text), want, case, accents }
    };
    let (to_case, to_accents) = (case || strict.0, accents || strict.1);
    let what = if case || accents || quote.is_some() || !all {
        word(to_case, to_accents)
    } else if text == "file:" {
        Pattern::Files
    } else if text == "folder:" {
        Pattern::Folders
    } else if text == "empty:" {
        Pattern::Empty
    } else if let Some(list) = text.strip_prefix("ext:") {
        let list: Vec<_> = list.split(';').filter(|e| !e.is_empty()).map(plain).collect();
        if list.is_empty() {
            return None;
        }
        Pattern::Ext(list)
    } else if let Some(t) = text.strip_prefix("type:") {
        Pattern::Ext(words::kind(t)?.iter().map(|e| e.as_bytes().to_vec()).collect())
    } else if let Some(t) = text.strip_prefix("size:") {
        let (from, to) = words::size(t)?;
        Pattern::Size(from, to)
    } else if let Some(t) = text.strip_prefix("dm:") {
        let (from, to) = words::date(t)?;
        Pattern::Date(from, to)
    } else if text.contains(['*', '?']) {
        let pat = plain(text);
        let longest = pat.split(|b| matches!(b, b'*' | b'?')).max_by_key(|p| p.len()).unwrap_or(&[]);
        Pattern::Glob(pat.clone(), longest.to_vec())
    } else if text.contains('\\') {
        Pattern::Path(text.split('\\').map(plain).collect())
    } else {
        word(to_case, to_accents)
    };
    Some(Atom { not, what })
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn parse(text: &str) -> Query {
        Query::read(text, true)
    }

    /// What is typed into "Text inside": words, "quotes", `|`, `!`, `near:`, `case:` and `accents:`.
    pub fn parse_text(text: &str) -> Query {
        Query::read(text, false)
    }

    fn read(text: &str, all: bool) -> Query {
        let mut q = Query::default();
        // alone, they are about all words
        let strict = (words::has_word(text, "case:"), words::has_word(text, "accents:"));
        let mut group = Vec::new();
        let mut word = String::new();
        let mut apart = None;
        let (mut quote, mut in_quotes) = (None, false);
        for c in text.chars().chain([' ']) {
            match c {
                '"' => {
                    in_quotes = !in_quotes;
                    quote = quote.or(Some(word.len()));
                }
                '|' | ' ' if !in_quotes => {
                    if quote.is_none() && near_word(&word).is_some() {
                        apart = near_word(&word);
                    } else {
                        q.take(&word, quote, all, strict, &mut group);
                    }
                    word.clear();
                    quote = None;
                    if c == ' ' && !group.is_empty() {
                        q.close(&mut group, &mut apart);
                    }
                }
                c => word.push(c),
            }
        }
        // a quote that isn't closed yet: the user is still typing
        if in_quotes {
            q.take(word.trim_end(), quote, all, strict, &mut group);
        }
        if !group.is_empty() {
            q.close(&mut group, &mut apart);
        }
        q.anywhere = !q.meta.is_empty();
        q
    }

    fn take(
        &mut self,
        word: &str,
        quote: Option<usize>,
        all: bool,
        strict: (bool, bool),
        group: &mut Vec<Atom>,
    ) {
        if all {
            // also `artist:"two words"`
            let (not, w) = word.strip_prefix('!').map_or((false, word), |w| (true, w));
            if quote != Some(0) {
                if w == "copies:" {
                    // the other way round nobody needs: nearly all files are there once
                    if !not {
                        self.copies = true;
                        self.groups.push(vec![Atom { not: false, what: Pattern::Files }]);
                    }
                    return;
                }
                match words::meta(w, not) {
                    words::Found::Test(test, kinds) => {
                        self.meta.push(test);
                        let list = kinds.iter().map(|k| k.as_bytes().to_vec()).collect();
                        self.groups.push(vec![Atom { not: false, what: Pattern::Ext(list) }]);
                        return;
                    }
                    words::Found::Unfinished => return,
                    words::Found::No => {}
                }
            }
        }
        group.extend(atom(word, quote, all, strict));
    }

    /// A finished group. After `near:` its word joins the one before.
    fn close(&mut self, group: &mut Vec<Atom>, apart: &mut Option<usize>) {
        let mut g = std::mem::take(group);
        let most = apart.take();
        if let (Some(most), [Atom { not: false, what: Pattern::Word(w) }]) = (most, &mut g[..]) {
            if let Some([Atom { not: false, what }]) = self.groups.last_mut().map(|g| &mut g[..]) {
                match what {
                    Pattern::Word(first) => {
                        *what = Pattern::Near(vec![(std::mem::take(first), 0), (std::mem::take(w), most)]);
                        return;
                    }
                    Pattern::Near(words) => {
                        words.push((std::mem::take(w), most));
                        return;
                    }
                    _ => {}
                }
            }
        }
        // exact words stay what they are, and how close they stand is one more test
        let loose = |g: &[Atom]| match g {
            [Atom { not: false, what: Pattern::Word(w) | Pattern::Exact { loose: w, .. } }] => Some(w.clone()),
            [Atom { not: false, what: Pattern::Near(w) }] => w.last().map(|w| w.0.clone()),
            _ => None,
        };
        if let (Some(most), Some(b), Some(a)) = (most, loose(&g), self.groups.last().and_then(|g| loose(g))) {
            let at = self.groups.len() - 1;
            self.groups.insert(at, vec![Atom { not: false, what: Pattern::Near(vec![(a, 0), (b, most)]) }]);
        }
        self.groups.push(g);
    }

    /// At least one word is about this thing, not only about where it lies.
    pub fn touches(&self, it: &Item) -> bool {
        self.groups.iter().flatten().any(|a| !a.not && a.fits(it))
    }

    /// The same rules for one thing that is in no index, such as a file in an archive.
    pub fn fits(&self, it: &Item) -> bool {
        self.groups.iter().all(|g| g.iter().any(|a| a.fits(it))) && (self.anywhere || self.named(it))
    }

    /// One of the words is in its own name. Words that it doesn't need, because of the other side of a `|`, don't count.
    fn named(&self, it: &Item) -> bool {
        let mut with_words = self.groups.iter().filter(|g| g.iter().any(Atom::is_word));
        self.groups.iter().flatten().any(|a| a.is_own(it))
            || with_words.all(|g| g.iter().any(|a| !a.is_word() && a.fits(it)))
    }
}

/// Something with the folders above it.
pub struct Item {
    /// Simplified, the thing itself first, then what it lies in.
    names: Vec<Vec<u8>>,
    raw: Vec<Vec<u16>>,
    dir: bool,
    size: u64,
    mtime: u32,
    /// For `empty:`. Whether a folder in an archive holds something is not known.
    bare: bool,
}

impl Item {
    /// `path`: with backslashes, from the drive on.
    pub fn new(path: &str, dir: bool, size: u64, mtime: u32) -> Item {
        let raw: Vec<Vec<u16>> = path.rsplit('\\').map(|n| n.encode_utf16().collect()).collect();
        let names = path.rsplit('\\').map(plain).collect();
        Item { names, raw, dir, size, mtime, bare: !dir && size == 0 }
    }
}

impl Atom {
    /// A word to look for, and not a drive: "c:" says where.
    fn is_word(&self) -> bool {
        match &self.what {
            Pattern::Word(w) => !self.not && !matches!(w[..], [b'a'..=b'z', b':']),
            Pattern::Exact { .. } => !self.not,
            _ => false,
        }
    }

    /// It fits the name of the thing itself, not only a folder above it. Kinds, sizes and dates say nothing about that.
    fn is_own(&self, it: &Item) -> bool {
        let own = || Item { names: it.names[..1].to_vec(), raw: it.raw[..1].to_vec(), ..*it };
        match &self.what {
            Pattern::Word(_) | Pattern::Exact { .. } => self.is_word() && self.fits(&own()),
            Pattern::Glob(..) | Pattern::Near(_) => !self.not && self.fits(it),
            Pattern::Path(p) => {
                let last = p.last().unwrap();
                !self.not && !last.is_empty() && path_ends(&it.names, p)
            }
            _ => false,
        }
    }

    fn fits(&self, it: &Item) -> bool {
        let inside = |name: &[u8], w: &[u8]| (0..=name.len()).any(|o| starts(&name[o..], w));
        let yes = match &self.what {
            Pattern::Word(w) => it.names.iter().any(|n| inside(n, w)),
            Pattern::Glob(p, _) => glob(p, &it.names[0]),
            Pattern::Ext(l) => !it.dir && l.iter().any(|e| ends(&it.names[0], &[b".", &e[..]].concat())),
            Pattern::Path(p) => (0..it.names.len()).any(|s| path_ends(&it.names[s..], p)),
            Pattern::Files => !it.dir,
            Pattern::Folders => it.dir,
            Pattern::Empty => it.bare,
            Pattern::Size(from, to) => !it.dir && (*from..*to).contains(&it.size),
            Pattern::Date(from, to) => (*from..*to).contains(&(it.mtime as u64)),
            Pattern::Near(words) => near(words, &it.names[0]),
            Pattern::Exact { want, case, accents, .. } => it.raw.iter().any(|n| has(&exact(n, *case, *accents), want)),
        };
        yes != self.not
    }
}

/// `names`: the thing itself first, then what it lies in. `parts`: what stands between the backslashes.
fn path_ends(names: &[Vec<u8>], parts: &[Vec<u8>]) -> bool {
    parts.iter().rev().enumerate().all(|(k, part)| {
        let Some(n) = names.get(k) else { return k == parts.len() - 1 && part.is_empty() };
        if k == 0 {
            starts(n, part)
        } else if k == parts.len() - 1 {
            ends(n, part)
        } else {
            same_all(part, n)
        }
    })
}

/// Looks for the words of a query in a text that comes in pieces.
pub struct TextSearch<'a> {
    q: &'a Query,
    found: Vec<Vec<bool>>,
    text: String,
    /// The best place so far to show: how many of the words are in it, and the text.
    shown: (usize, String),
    exact: bool,
    /// How much of the end stays for the next round, so that nothing is missed between two.
    keep: usize,
}

const ROUND: usize = 1 << 18;

impl<'a> TextSearch<'a> {
    pub fn new(q: &'a Query) -> TextSearch<'a> {
        let atoms = || q.groups.iter().flatten();
        let near = atoms().any(|a| matches!(a.what, Pattern::Near(_)));
        TextSearch {
            q,
            found: q.groups.iter().map(|g| vec![false; g.len()]).collect(),
            text: String::new(),
            shown: (0, String::new()),
            exact: atoms().any(|a| matches!(a.what, Pattern::Exact { .. })),
            keep: if near { 16 << 10 } else { 2 << 10 },
        }
    }

    /// True when the answer is known to be yes already.
    pub fn feed(&mut self, piece: &str) -> bool {
        // line breaks and wide gaps count as one space
        for w in piece.split_whitespace() {
            self.text.push_str(w);
            self.text.push(' ');
        }
        if self.text.len() < ROUND {
            return false;
        }
        self.look();
        let mut from = self.text.len() - self.keep;
        while !self.text.is_char_boundary(from) {
            from += 1;
        }
        self.text.drain(..from);
        let sure = |(g, f): (&Vec<Atom>, &Vec<bool>)| g.iter().zip(f).any(|(a, f)| *f && !a.not);
        self.q.groups.iter().zip(&self.found).all(sure)
    }

    fn look(&mut self) {
        let raw: Vec<u16> = if self.exact { self.text.encode_utf16().collect() } else { Vec::new() };
        let simple = if self.text.is_ascii() { self.text.to_ascii_lowercase().into_bytes() } else { plain(&self.text) };
        let mut new = false;
        for (g, f) in self.q.groups.iter().zip(&mut self.found) {
            for (a, f) in g.iter().zip(f).filter(|(_, f)| !**f) {
                *f = match &a.what {
                    Pattern::Word(w) => contains(&simple, w),
                    Pattern::Near(words) => words.iter().all(|w| contains(&simple, &w.0)) && near(words, &simple),
                    Pattern::Exact { loose, want, case, accents } => {
                        contains(&simple, loose) && has(&exact(&raw, *case, *accents), want)
                    }
                    _ => true,
                };
                new |= *f && !a.not;
            }
        }
        if new {
            self.pick(&simple);
        }
    }

    /// Looks for the place in this round that shows most of the words. `simple`: `self.text` in its simple form.
    fn pick(&mut self, simple: &[u8]) {
        /// Words this close to each other are shown together.
        const WIDE: usize = 120;
        /// A word can be there very often. So many places of each are enough to choose from.
        const PLACES: usize = 2000;
        let mut words: Vec<(&[u8], Option<&Pattern>)> = Vec::new();
        for (g, f) in self.q.groups.iter().zip(&self.found) {
            for (a, _) in g.iter().zip(f).filter(|(a, f)| **f && !a.not) {
                match &a.what {
                    Pattern::Word(w) => words.push((w, None)),
                    Pattern::Exact { loose, .. } => words.push((loose, Some(&a.what))),
                    Pattern::Near(all) => words.extend(all.iter().map(|w| (&w.0[..], None))),
                    _ => {}
                }
            }
        }
        words.retain(|w: &(&[u8], _)| !w.0.is_empty());
        let places = |w: &[u8]| (0..simple.len()).filter(|&o| starts(&simple[o..], w)).take(PLACES).collect::<Vec<_>>();
        // (where, which word)
        let mut all: Vec<(usize, usize)> = Vec::new();
        for (k, w) in words.iter().enumerate() {
            all.extend(places(w.0).into_iter().map(|o| (o, k)));
        }
        all.sort_unstable();
        // how many different words begin in the stretch that begins here
        let mut count = vec![0usize; words.len()];
        let (mut end, mut different) = (0, 0);
        let mut by_worth: Vec<(usize, usize, usize)> = Vec::with_capacity(all.len());
        for &(o, k) in &all {
            while let Some(&(_, other)) = all.get(end).filter(|e| e.0 < o + WIDE) {
                different += (count[other] == 0) as usize;
                count[other] += 1;
                end += 1;
            }
            by_worth.push((different, o, k));
            count[k] -= 1;
            different -= (count[k] == 0) as usize;
        }
        // most words first, and of these the first place
        by_worth.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        if by_worth.first().is_none_or(|b| b.0 <= self.shown.0) {
            return;
        }
        let begins = self.beginnings(simple.len());
        for (worth, o, k) in by_worth {
            if worth <= self.shown.0 {
                return;
            }
            let Some(t) = self.around(&begins, o) else { continue };
            // the place was found without looking at capitals or accents
            if let Some(Pattern::Exact { want, case, accents, .. }) = words[k].1 {
                if !has(&exact(&t.encode_utf16().collect::<Vec<_>>(), *case, *accents), want) {
                    continue;
                }
            }
            self.shown = (worth, t);
            return;
        }
    }

    /// Where each word begins: in the simple form, and in the text. In simple texts both are the same, and there is
    /// nothing to write down. `len`: of the simple form.
    fn beginnings(&self, len: usize) -> Option<Vec<(usize, usize)>> {
        if self.text.is_ascii() {
            return None;
        }
        let (mut tmp, mut out) = (Vec::new(), Vec::new());
        let (mut simple, mut at) = (0, 0);
        let mut all = Vec::new();
        for w in self.text.split_inclusive(' ') {
            all.push((simple, at));
            at += w.len();
            simple += if w.is_ascii() {
                w.len()
            } else {
                out.clear();
                simplify(&w.encode_utf16().collect::<Vec<_>>(), &mut tmp, &mut out);
                out.len()
            };
        }
        // word by word it must come to the same as all at once; if it ever doesn't, no place is sure
        if simple != len {
            all.clear();
        }
        Some(all)
    }

    /// The text around a place in the simple form, from a few words before it.
    fn around(&self, begins: &Option<Vec<(usize, usize)>>, place: usize) -> Option<String> {
        const BEFORE: usize = 40;
        const LENGTH: usize = 240;
        let at = match begins {
            None => place,
            // in a word with other letters the place is not exact, but never outside of it
            Some(all) => {
                let k = all.partition_point(|b| b.0 <= place).checked_sub(1)?;
                let end = all.get(k + 1).map_or(self.text.len(), |n| n.1);
                (all[k].1 + place - all[k].0).min(end.saturating_sub(1))
            }
        };
        let letter = |mut i: usize| {
            while !self.text.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        let at = letter(at.min(self.text.len()));
        let low = letter(at.saturating_sub(BEFORE));
        let from = match self.text[low..at].find(' ') {
            _ if low == 0 => 0,
            Some(gap) => low + gap + 1,
            None => low,
        };
        let to = letter((from + LENGTH).min(self.text.len()));
        let mut out = String::with_capacity(to - from + 4);
        if from > 0 {
            out.push('…');
        }
        out.extend(self.text[from..to].chars().map(|c| if c.is_control() { ' ' } else { c }));
        out.truncate(out.trim_end().len());
        if to < self.text.trim_end().len() {
            out.push('…');
        }
        Some(out)
    }

    /// The text around what was found, in one line. Empty when there is nothing to show, for example for `!word`.
    pub fn shown(&mut self) -> String {
        std::mem::take(&mut self.shown.1)
    }

    pub fn end(&mut self) -> bool {
        self.look();
        self.q.groups.iter().zip(&self.found).all(|(g, f)| g.iter().zip(f).any(|(a, f)| *f != a.not))
    }
}

fn contains(text: &[u8], word: &[u8]) -> bool {
    let Some(&first) = word.first() else { return true };
    // only a gap can look like something else
    if first == b' ' {
        return (0..text.len()).any(|o| starts(&text[o..], word));
    }
    let mut from = 0;
    while let Some(o) = text[from..].iter().position(|b| *b == first) {
        if starts(&text[from + o..], word) {
            return true;
        }
        from += o + 1;
    }
    false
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

/// Everything that passes `keep`.
fn by_test(x: &Index, pool: &mut Pool, keep: &(dyn Fn(usize) -> bool + Sync)) -> Bits {
    let mut set = Bits::new(x.len());
    let out = Shared(set.0.as_mut_ptr());
    let out = &out;
    pool.run(x.len().div_ceil(PART), &|p| {
        for i in p * PART..((p + 1) * PART).min(x.len()) {
            // SAFETY: parts start at multiples of 64, so each word belongs to one thread
            unsafe { out.or(i, keep(i)) };
        }
    });
    set
}

/// Names that contain `word` and pass `keep`.
fn by_name(x: &Index, pool: &mut Pool, word: &[u8], keep: &(dyn Fn(usize) -> bool + Sync)) -> Bits {
    let mut set = Bits::new(x.len());
    let out = Shared(set.0.as_mut_ptr());
    let out = &out;
    // The plain copies of names with other letters are looked through by the same threads. Their slots lie all
    // over the set, so what is found there is noted and set at the end.
    let names = x.len().div_ceil(PART);
    let plain: std::sync::Mutex<Vec<u32>> = Default::default();
    pool.run(names + x.plain.len().div_ceil(PART), &|p: usize| {
        if p < names {
            let (from, to) = (p * PART, ((p + 1) * PART).min(x.len()));
            // SAFETY: parts start at multiples of 64, so each word belongs to one thread
            scan(&x.names, from, to, word, |i| unsafe { out.or(i, keep(i)) });
            return;
        }
        let (from, to) = ((p - names) * PART, ((p - names + 1) * PART).min(x.plain.len()));
        let mut found = Vec::new();
        scan(&x.plain, from, to, word, |k| {
            if keep(x.plain_slot[k] as usize) {
                found.push(x.plain_slot[k]);
            }
        });
        if !found.is_empty() {
            plain.lock().unwrap().append(&mut found);
        }
    });
    plain.into_inner().unwrap().into_iter().for_each(|i: u32| set.add(i as usize));
    set
}

/// What passes `keep`, which is asked only where the name ends like one of `wants`. Each has a dot and some letters.
fn by_ending(x: &Index, pool: &mut Pool, wants: &[Vec<u8>], keep: &(dyn Fn(usize) -> bool + Sync)) -> Bits {
    const MOST: usize = 8;
    if wants.iter().any(|w: &Vec<u8>| w.len() > MOST || !w.is_ascii()) {
        return by_test(x, pool, keep);
    }
    // The last eight letters of a name are looked at as one number. This bit makes small letters of capitals. It
    // also changes a few other signs, but then `keep` says no.
    const SMALL: u64 = 0x2020_2020_2020_2020;
    // for each length the endings as numbers, and by how much the letters before them are shifted out
    let mut by_length: Vec<(u32, Vec<u64>)> = Vec::new();
    for w in wants {
        let mut b = [0u8; MOST];
        b[MOST - w.len()..].copy_from_slice(w);
        let shift = 8 * (MOST - w.len()) as u32;
        let n = (u64::from_le_bytes(b) | SMALL) >> shift;
        match by_length.iter_mut().find(|l| l.0 == shift) {
            Some(l) => l.1.push(n),
            None => by_length.push((shift, vec![n])),
        }
    }
    let fits = |name_end: usize| {
        let Some(b) = name_end.checked_sub(MOST).and_then(|from| x.names.text.get(from..name_end)) else { return true };
        let last = u64::from_le_bytes(b.try_into().unwrap()) | SMALL;
        by_length.iter().any(|(shift, all)| all.iter().fold(false, |yes, n| yes | (last >> shift == *n)))
    };
    let mut set = Bits::new(x.len());
    let out = Shared(set.0.as_mut_ptr());
    let (out, fits) = (&out, &fits);
    pool.run(x.len().div_ceil(PART), &|p: usize| {
        let (from, to) = (p * PART, ((p + 1) * PART).min(x.len()));
        for (k, end) in x.names.off[from + 1..=to].iter().enumerate() {
            if fits(*end as usize - 1) && keep(from + k) {
                // SAFETY: parts start at multiples of 64, so each word belongs to one thread
                unsafe { out.or(from + k, true) };
            }
        }
    });
    // names with other letters can end differently from how they are searched, like ".jpég"
    x.plain_slot.iter().map(|i: &u32| *i as usize).filter(|i: &usize| keep(*i)).for_each(|i: usize| set.add(i));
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

/// `own`: gets what fits by its own name, see `Atom::is_own`. None when nobody asks.
/// `deep`: words also bring what lies in a folder with that name.
fn find(x: &Index, pool: &mut Pool, a: &Atom, own: Option<&mut Bits>, deep: bool) -> Bits {
    let all = &|_| true;
    let note = |s: &Bits| {
        if let Some(own) = own {
            join(own, s);
        }
    };
    let mut set = match &a.what {
        Pattern::Word(w) => {
            let mut s = by_name(x, pool, w, all);
            if a.is_word() {
                note(&s);
            }
            if deep || !a.is_word() {
                with_contents(x, pool, &mut s);
            }
            s
        }
        Pattern::Glob(pat, part) => {
            // "*word*" asks no more than that the word is in the name, and that is what `by_name` looks for
            let inner = pat.strip_prefix(b"*").and_then(|p| p.strip_suffix(b"*"));
            let s = if inner == Some(&part[..]) {
                by_name(x, pool, part, all)
            } else {
                by_name(x, pool, part, &|i| glob(pat, x.search_name(i)))
            };
            if !a.not {
                note(&s);
            }
            s
        }
        Pattern::Ext(list) => {
            let wants: Vec<Vec<u8>> = list.iter().map(|e: &Vec<u8>| [b".", &e[..]].concat()).collect();
            by_ending(x, pool, &wants, &|i: usize| {
                let name = x.search_name(i);
                !x.is_dir(i) && wants.iter().any(|w: &Vec<u8>| ends(name, w))
            })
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
            if !a.not && !last.is_empty() {
                note(&s);
            }
            with_contents(x, pool, &mut s);
            s
        }
        Pattern::Empty => {
            let holders = x.holders();
            by_test(x, pool, &|i| x.is_bare(i, &holders))
        }
        Pattern::Size(from, to) => by_test(x, pool, &|i| !x.is_dir(i) && (*from..*to).contains(&x.size(i))),
        Pattern::Date(from, to) => by_test(x, pool, &|i| (*from..*to).contains(&(x.mtime[i] as u64))),
        Pattern::Near(words) => {
            let s = by_name(x, pool, &words[0].0, &|i| near(words, x.search_name(i)));
            if !a.not {
                note(&s);
            }
            s
        }
        Pattern::Exact { loose, want, case, accents } => {
            let mut s =
                by_name(x, pool, loose, &|i| has(&exact(&to_utf16(x.names.get(i)), *case, *accents), want));
            if a.is_word() {
                note(&s);
            }
            if deep || !a.is_word() {
                with_contents(x, pool, &mut s);
            }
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


fn join(a: &mut Bits, b: &Bits) {
    a.0.iter_mut().zip(&b.0).for_each(|(a, b)| *a |= b);
}

fn cut(a: &mut Bits, b: &Bits) {
    a.0.iter_mut().zip(&b.0).for_each(|(a, b)| *a &= b);
}

/// None when nothing was typed: an empty search shows nothing. `x` must be refreshed.
pub fn search(x: &Index, pool: &mut Pool, q: &Query) -> Option<Bits> {
    let mut all: Option<Bits> = None;
    // the same as `Query::named`, for all names at once
    let asks = !q.anywhere && q.groups.iter().flatten().any(Atom::is_word);
    let mut own = Bits::new(if asks { x.len() } else { 0 });
    // without a second group each word would have to be in the name anyway
    let deep = q.anywhere || q.groups.len() > 1;
    // what needs none of the words. None: nothing looked at yet
    let mut without: Option<Bits> = None;
    for g in &q.groups {
        let words = asks && g.iter().any(Atom::is_word);
        let mut any: Option<Bits> = None;
        let mut others = Bits::new(if words { x.len() } else { 0 });
        for a in g {
            let s = find(x, pool, a, asks.then_some(&mut own), deep);
            if words && !a.is_word() {
                join(&mut others, &s);
            }
            match &mut any {
                Some(t) => join(t, &s),
                None => any = Some(s),
            }
        }
        if words {
            match &mut without {
                Some(t) => cut(t, &others),
                None => without = Some(others),
            }
        }
        let any = any?;
        match &mut all {
            Some(t) => cut(t, &any),
            None => all = Some(any),
        }
    }
    let mut all = all?;
    if let Some(w) = without {
        join(&mut own, &w);
        cut(&mut all, &own);
    }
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
            Pattern::Near(words) => words.iter().for_each(|w| mark(&w.0)),
            Pattern::Exact { loose, .. } => mark(loose),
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
        let path = String::from_utf8_lossy(&x.path(i)).into_owned();
        let mut it = Item::new(&path, x.is_dir(i), x.size(i), x.mtime[i]);
        if it.dir {
            it.bare = x.rec[i] != crate::ntfs::ROOT && !(0..x.len()).any(|k| x.parent[k] == x.rec[i] && !x.is_dead(k));
        }
        q.fits(&it)
    }

    #[test]
    fn empty_files_and_folders() {
        let it = |rec: u32, parent: u32, name: &str, dir: bool| (rec, parent, name.to_string(), dir);
        let items = [
            it(30, 5, "full", true),
            it(31, 30, "inner", true),
            it(32, 5, "node_modules", true),
            it(33, 32, "x", false),
            it(34, 31, "bare", true),
            it(35, 5, "project", true),
            it(36, 35, "node_modules", true),
            it(37, 5, "link", true),
            it(38, 5, "zero.txt", false),
        ];
        let mut raw = fake::volume(&items);
        raw.flags[37] |= crate::ntfs::CLOSED;
        raw.size[38] = 0;
        let mut x = Index::build(raw, "C:", &["node_modules".to_string()]);
        let mut pool = Pool::new(2);
        let mut hits = |x: &mut Index, t: &str| -> Vec<String> {
            x.refresh();
            let set = search(x, &mut pool, &Query::parse(t)).unwrap();
            (0..x.len()).filter(|&i| set.has(i)).map(|i| String::from_utf8_lossy(x.names.get(i)).into_owned()).collect()
        };
        // "project" holds something that is left out, and nobody knows what is behind "link"
        assert_eq!(hits(&mut x, "empty:"), ["bare", "zero.txt"]);
        assert_eq!(hits(&mut x, "empty: folder:"), ["bare"]);
        assert_eq!(hits(&mut x, "!empty: bare|zero"), [""; 0]);
        // what was in "inner" goes, and something comes into "full" that is left out
        let gone = crate::wire::State { rec: 34, ..Default::default() };
        x.apply(&gone, &mut Vec::new());
        assert_eq!(hits(&mut x, "empty: folder:"), ["inner"]);
        let new = |rec: u32, parent: u32, name: &str| crate::wire::State {
            rec,
            dir: true,
            names: vec![(parent, name.into())],
            ..Default::default()
        };
        x.apply(&new(40, 31, "node_modules"), &mut Vec::new());
        x.apply(&new(41, 5, "new"), &mut Vec::new());
        assert_eq!(hits(&mut x, "empty: folder:"), ["new"]);
        x.compact();
        assert_eq!(hits(&mut x, "empty: folder:"), ["new"]);
        x.offline = true;
        assert_eq!(hits(&mut x, "empty:"), [""; 0]);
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
                let new = crate::wire::State { rec: 24 + r.below(n) as u32, dir, closed: false, size: 1, mtime: 1, names: vec![(5, name)] };
                x.apply(&new, &mut Vec::new());
            }
            x.refresh();
            for text in [
                "e", "cat", "CAFÉ", "cafe", "saa", "sää", "привет", "\"cute cat\"", "\"read me", "cute cat",
                "cat|report !pdf", "*.pdf", "*a*", "?at*", "ка*", "ext:jpg;txt", "file: lib", "folder: lib",
                "report\\img", "c:\\re", "\\lib", "lib\\", "!e", "zzzz", "c:", "img_1", "a|b|c|zz", "*", "?",
                "xreportcutecatcafephotoimgindexmodule", "case:CAT", "case:cat", "accents:cafe", "accents:CAFÉ",
                "case:accents:\"Cute Cat\"", "size:>1kb", "!size:<1gb", "dm:<2020", "cute near:3 cat", "cat near:1 photo",
                "lib cat", "lib *.pdf", "lib ext:jpg", "lib|ext:jpg cat", "cat|!lib", "c: cat", "!lib cat", "lib\\ cat",
                "report\\img lib", "lib cute near:3 cat", "case:lib cat", "lib *", "lib|cat photo|ext:pdf",
                "ext:jpg", "ext:txt;json;rs;Pdf", "ext:x", "ext:longerthaneight;jpg", "ext:jpég;jpg", "*cat*", "*e", "**a**", "*?*",
                "empty:", "!empty:", "empty: folder:", "lib empty:", "empty:|cat",
                "*CAFÉ*", "*", "**", "!*cat*", "type:picture", "!type:document", "type:music report",
            ] {
                for anywhere in [false, true] {
                    let q = Query { anywhere, ..Query::parse(text) };
                    let got = search(&x, &mut pool, &q).unwrap();
                    for i in 0..x.len() {
                        let want = x.visible.has(i) && slow(&x, &q, i);
                        let name = String::from_utf8_lossy(&x.path(i)).into_owned();
                        assert_eq!(got.has(i), want, "{text:?} {anywhere} on {name}");
                    }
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
    fn exact_words() {
        let yes = |q: &str, name: &str| Query::parse(q).fits(&Item::new(name, false, 5_000_000, 1_700_000_000));
        assert!(yes("case:Cat", "a Cat") && !yes("case:Cat", "a cat") && yes("case:Uber", "Über"));
        assert!(yes("accents:uber", "UBER") && !yes("accents:uber", "über") && yes("accents:über", "ÜBER"));
        assert!(!yes("accents:cafe", "café") && yes("accents:caf", "café"));
        assert!(yes("case:\"Cute Cat\"", "x Cute-Cat") && !yes("case:\"Cute Cat\"", "x cute-cat"));
        assert!(yes("!case:cat", "CAT") && yes("!\"cute dog\"", "cute cat") && !yes("!\"cute cat\"", "cute_cat"));
        assert!(yes("size:>4mb size:<=5mb", "x") && yes("size:5mb", "x") && !yes("size:>5mb", "x"));
        assert!(yes("size:1mb..5mb dm:2023 dm:2023-11 !dm:2024", "x") && !yes("dm:>2023", "x"));
        assert!(yes("size: dm:> cat", "cat")); // still typing
        // alone: for all words
        assert!(yes("case: Cat Dog", "Cat Dog") && !yes("case: Cat Dog", "Cat dog") && !yes("Cat case:", "cat"));
        assert!(yes("case: Cat near:1 Dog", "Cat Dog") && !yes("case: Cat near:1 Dog", "Cat x Dog"));
        assert!(!yes("case: Cat near:1 Dog", "cat Dog") && yes("case: size:5mb ext:JPG", "x.jpg"));
        assert!(yes("type:pictures", "x.JPG") && !yes("type:music", "x.jpg"));
    }

    /// Short names, capitals, letters outside ASCII, and signs that look like a dot or a letter with one bit more.
    #[test]
    fn endings() {
        let names = [".a", "a.JPG", "x.jpg", "jpg", "b.Jp\u{e9}G", "Caf\u{e9}.jpg", "c\u{e}jpg", "d.jpg.txt", "long name here.jpeg", "e.jpg "];
        let items: Vec<_> = names.iter().enumerate().map(|(k, n)| (30 + k as u32, 5, n.to_string(), false)).collect();
        let x = Index::build(fake::volume(&items), "C:", &[]);
        let mut pool = Pool::new(2);
        for text in ["ext:jpg", "ext:jpeg", "ext:a", "ext:jpg;jpeg;a;txt"] {
            let q = Query::parse(text);
            let set = search(&x, &mut pool, &q).unwrap();
            (0..x.len()).for_each(|i: usize| assert_eq!(set.has(i), slow(&x, &q, i), "{text} on {i}"));
            assert!(set.count() > 0, "{text}");
        }
    }

    #[test]
    fn one_word_in_the_name_itself() {
        let yes = |q: &str, path: &str| Query::parse(q).fits(&Item::new(path, false, 0, 0));
        let photo = "C:\\Lisbon trip\\IMG_1.jpg";
        assert!(!yes("lisbon", photo) && !yes("case:Lisbon", photo) && yes("lisbon", "C:\\Lisbon trip"));
        assert!(yes("lisbon img", photo) && yes("img lisbon", photo) && yes("lisbon *.jpg", photo));
        // choosing a kind never brings more
        assert!(!yes("lisbon type:picture", photo) && !yes("lisbon ext:jpg", photo) && !yes("lisbon file:", photo));
        // a backslash, or a drive, says where to look
        assert!(yes("trip\\", photo) && yes("trip\\ type:picture", photo) && yes("c:", photo) && yes("c: img", photo));
        assert!(yes("trip\\img", photo) && yes("trip\\ img", photo) && !yes("c: lisbon", photo));
        assert!(yes("lisbon|ext:jpg", photo) && yes("!paris", photo) && !yes("lisbon !paris", photo));
        // a search in files looks in the folder
        assert!(Query { anywhere: true, ..Query::parse("lisbon") }.fits(&Item::new(photo, false, 0, 0)));
        assert!(yes("lisbon camera:x", photo));
    }

    #[test]
    fn near_words() {
        let yes = |q: &str, name: &str| Query::parse(q).fits(&Item::new(name, false, 0, 0));
        assert!(yes("cute near:2 cat", "cute little cat") && yes("cat near:2 cute", "cute little cat"));
        assert!(!yes("cute near:1 cat", "cute little cat") && yes("cute near: cat", "cute little cat"));
        assert!(yes("a1 near:1 b2 near:1 c3", "a1-b2-c3") && !yes("a1 near:1 b2 near:1 c3", "a1-b2-x-c3"));
        assert!(!yes("cat near:3 cat", "one cat") && yes("cat near:3 cat", "cat cat"));
    }

    #[test]
    fn text_in_pieces() {
        let look = |q: &str, pieces: &[&str]| {
            let q = Query::parse_text(q);
            let mut t = TextSearch::new(&q);
            pieces.iter().any(|p| t.feed(p)) || t.end()
        };
        let shown = |q: &str, pieces: &[&str]| {
            let q = Query::parse_text(q);
            let mut t = TextSearch::new(&q);
            assert!(pieces.iter().any(|p| t.feed(p)) || t.end());
            t.shown()
        };
        assert_eq!(shown("zebra", &["A zebra\n\n crossing."]), "A zebra crossing.");
        assert_eq!(shown("!horse", &["A zebra"]), "");
        // the place with most of the words, not the first one
        let far = "Nothing to see here. ".repeat(20);
        let s = shown("quiet zebra", &[&format!("quiet. {far}"), &format!("A quiet, old zebra. {far}")]);
        assert!(s.starts_with('…') && s.contains("A quiet, old zebra. Nothing") && s.ends_with('…'), "{s}");
        // letters that take more or less room in the simple form than in the text
        let odd = "Großer Ärger ﬁndet Ǆ İstanbul 😀 e\u{301}a \u{FFFD} ".repeat(9);
        let s = shown("cafe", &[&format!("{odd}Das Café an der Ecke")]);
        assert!(s.contains("Das Café an der Ecke"), "{s}");
        assert!(shown("case:Cat", &[&format!("a cat {far}and a Cat {far}")]).contains("and a Cat"));
        assert!(shown("fox near:2 dog", &[&format!("fox {far} dog {far} the fox and dog")]).contains("the fox and dog"));
        // over the edge between two rounds, and in the middle of letters of several bytes
        let wide = "ж".repeat(300);
        assert!(shown("zebra", &[&wide, "zebra", &wide]).contains("zebra"));
        let full = "жж ".repeat(ROUND / 5);
        assert!(shown("zebra quiet", &[&full, "a zebra", &full, "quiet"]).contains("zebra"));
        let text = ["The quiet", "zebra\n  crossing", "Übergang *.pdf"];
        for q in ["zebra", "\"quiet zebra crossing\"", "ubergang", "quiet near:2 crossing", "x|zebra", "!horse", "*.pdf"] {
            assert!(look(q, &text), "{q}");
        }
        for q in ["horse", "\"zebra quiet\"", "!zebra", "the near:2 crossing", "case:zebrA"] {
            assert!(!look(q, &text), "{q}");
        }
        // over the edge between two rounds
        let long = "word ".repeat(ROUND / 5 - 1);
        assert!(look("\"quiet zebra\" !horse", &[&long, "quiet", "zebra", &long, &long]));
        assert!(!look("zebra !quiet", &[&long, "quiet", &long, "zebra"]));
    }

    #[test]
    fn empty_search_is_nothing() {
        for t in ["", "  ", "|", "!", "\"", "ext:", "size:", "size:>", "dm:", "near:5", "case:", "artist:", "!copies:"] {
            assert_eq!(Query::parse(t), Query::default(), "{t:?}");
        }
        assert!(!Query::parse("\"copies:\"").copies && !Query::parse_text("copies:").copies);
    }
}
