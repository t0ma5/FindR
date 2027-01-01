//! PDF files: the objects in them, and the text on the pages.

use super::font::Font;
use super::{inflate, plain, Meta, Out, Why, MOST};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Obj {
    Null,
    Num(f64),
    Name(Vec<u8>),
    Str(Vec<u8>),
    List(Rc<Vec<Obj>>),
    Dict(Rc<Dict>),
    Stream(Rc<Stream>),
    Ref(u32),
}

pub type Dict = HashMap<Vec<u8>, Obj>;

#[derive(Debug)]
pub struct Stream {
    pub dict: Rc<Dict>,
    /// Where its bytes start in the file.
    at: usize,
}

impl Obj {
    pub fn num(&self) -> Option<f64> {
        if let Obj::Num(n) = self { Some(*n) } else { None }
    }

    pub fn name(&self) -> Option<&[u8]> {
        if let Obj::Name(n) = self { Some(n) } else { None }
    }

    pub fn list(&self) -> Option<&[Obj]> {
        if let Obj::List(l) = self { Some(l) } else { None }
    }

    pub fn dict(&self) -> Option<Rc<Dict>> {
        match self {
            Obj::Dict(d) => Some(d.clone()),
            Obj::Stream(s) => Some(s.dict.clone()),
            _ => None,
        }
    }

    fn index(&self) -> Option<usize> {
        self.num().filter(|n| (0.0..1e15).contains(n)).map(|n| n as usize)
    }
}

pub enum Tok<'a> {
    Is(Obj),
    Word(&'a [u8]),
    ListEnd,
    DictEnd,
    End,
}

fn blank(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}

fn sign(c: u8) -> bool {
    matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Cuts PDF code into words, numbers and whole objects.
pub struct Lex<'a> {
    s: &'a [u8],
    at: usize,
    /// "1 0 R" points to an object. Not in the code of a page.
    refs: bool,
    /// How many objects may still be made, as each takes more memory than in the file.
    room: usize,
}

const ROOM: usize = 1_000_000;

impl<'a> Lex<'a> {
    pub fn new(s: &'a [u8], at: usize, refs: bool) -> Lex<'a> {
        Lex { s, at: at.min(s.len()), refs, room: ROOM }
    }

    pub fn next(&mut self) -> Tok<'a> {
        self.deep(0)
    }

    fn object(&mut self) -> Obj {
        if let Tok::Is(o) = self.next() { o } else { Obj::Null }
    }

    fn space(&mut self) {
        while let Some(&c) = self.s.get(self.at) {
            if c == b'%' {
                self.at += self.s[self.at..].iter().take_while(|&&c| c != 10 && c != 13).count();
            } else if blank(c) {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn word(&mut self) -> &'a [u8] {
        let from = self.at;
        self.at += self.s[from..].iter().take_while(|&&c| !blank(c) && !sign(c)).count();
        &self.s[from..self.at]
    }

    fn deep(&mut self, depth: usize) -> Tok<'a> {
        self.space();
        let Some(&c) = self.s.get(self.at) else { return Tok::End };
        if self.room == 0 {
            return Tok::End;
        }
        self.room -= 1;
        let second = self.s.get(self.at + 1).copied();
        match c {
            b'/' => {
                self.at += 1;
                Tok::Is(Obj::Name(name(self.word())))
            }
            b'(' => Tok::Is(Obj::Str(self.string())),
            b'<' if second == Some(b'<') => {
                self.at += 2;
                let mut d = Dict::new();
                while depth < 64 {
                    match self.deep(depth + 1) {
                        Tok::Is(Obj::Name(k)) => match self.deep(depth + 1) {
                            Tok::Is(v) => drop(d.entry(k).or_insert(v)),
                            Tok::Word(_) | Tok::ListEnd => {}
                            Tok::DictEnd | Tok::End => break,
                        },
                        Tok::DictEnd | Tok::End => break,
                        // the end is missing
                        Tok::Word(b"endobj" | b"stream") => break,
                        _ => {}
                    }
                }
                Tok::Is(Obj::Dict(Rc::new(d)))
            }
            b'<' => {
                self.at += 1;
                let rest = &self.s[self.at..];
                let end = rest.iter().position(|&c| c == b'>').unwrap_or(rest.len());
                self.at = (self.at + end + 1).min(self.s.len());
                Tok::Is(Obj::Str(hex(&rest[..end])))
            }
            b'[' => {
                self.at += 1;
                let mut l = Vec::new();
                while depth < 64 {
                    match self.deep(depth + 1) {
                        Tok::Is(o) => l.push(o),
                        Tok::ListEnd | Tok::End | Tok::Word(b"endobj") => break,
                        _ => {}
                    }
                }
                Tok::Is(Obj::List(Rc::new(l)))
            }
            b']' => {
                self.at += 1;
                Tok::ListEnd
            }
            b'>' => {
                self.at += 1 + (second == Some(b'>')) as usize;
                Tok::DictEnd
            }
            b')' | b'{' | b'}' => {
                self.at += 1;
                Tok::Word(&self.s[self.at - 1..self.at])
            }
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                let n = number(self.word());
                if self.refs && c.is_ascii_digit() {
                    if let Some(at) = self.reference() {
                        self.at = at;
                        return Tok::Is(Obj::Ref(n as u32));
                    }
                }
                Tok::Is(Obj::Num(n))
            }
            _ => match self.word() {
                b"null" | b"true" | b"false" => Tok::Is(Obj::Null),
                w => Tok::Word(w),
            },
        }
    }

    /// The end of " 0 R", if that follows.
    fn reference(&self) -> Option<usize> {
        let rest = &self.s[self.at..];
        let a = rest.iter().take(20).take_while(|&&c| blank(c)).count();
        let n = rest[a..].iter().take(6).take_while(|c| c.is_ascii_digit()).count();
        let b = rest[a + n..].iter().take(20).take_while(|&&c| blank(c)).count();
        let end = a + n + b;
        let after = rest.get(end + 1).is_none_or(|&c| blank(c) || sign(c));
        (a > 0 && n > 0 && b > 0 && rest.get(end) == Some(&b'R') && after).then_some(self.at + end + 1)
    }

    fn string(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut depth = 0;
        while let Some(&c) = self.s.get(self.at) {
            self.at += 1;
            match c {
                b'(' => {
                    depth += 1;
                    if depth == 1 {
                        continue;
                    }
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                b'\\' => {
                    let Some(&c) = self.s.get(self.at) else { break };
                    self.at += 1;
                    match c {
                        b'n' => out.push(10),
                        b'r' => out.push(13),
                        b't' => out.push(9),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut v = (c - b'0') as u32;
                            for _ in 0..2 {
                                if let Some(&d @ b'0'..=b'7') = self.s.get(self.at) {
                                    v = v * 8 + (d - b'0') as u32;
                                    self.at += 1;
                                }
                            }
                            out.push(v as u8);
                        }
                        // a line that goes on
                        b'\r' => self.at += (self.s.get(self.at) == Some(&b'\n')) as usize,
                        b'\n' => {}
                        c => out.push(c),
                    }
                    continue;
                }
                _ => {}
            }
            out.push(c);
        }
        out
    }
}

fn hex(s: &[u8]) -> Vec<u8> {
    let d: Vec<u8> = s.iter().filter_map(|&c| (c as char).to_digit(16)).map(|d| d as u8).collect();
    d.chunks(2).map(|c| c[0] << 4 | c.get(1).unwrap_or(&0)).collect()
}

/// A name, where #20 stands for a byte.
fn name(w: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(w.len());
    let mut i = 0;
    while i < w.len() {
        let code = w.get(i + 1..i + 3).filter(|h| w[i] == b'#' && h.iter().all(u8::is_ascii_hexdigit)).map(hex);
        out.push(code.as_ref().map_or(w[i], |h| h[0]));
        i += if code.is_some() { 3 } else { 1 };
    }
    out
}

fn number(w: &[u8]) -> f64 {
    let (mut v, mut part, mut minus) = (0.0, 0.0, false);
    for &c in w {
        match c {
            b'-' if v == 0.0 => minus = true,
            b'+' if v == 0.0 => {}
            b'.' if part == 0.0 => part = 1.0,
            b'0'..=b'9' => {
                v = v * 10.0 + (c - b'0') as f64;
                part *= 10.0;
            }
            _ => break,
        }
    }
    let v = if part > 1.0 { v / part } else { v };
    if !v.is_finite() { 0.0 } else if minus { -v } else { v }
}

fn find(s: &[u8], what: &[u8]) -> Option<usize> {
    let mut at = 0;
    loop {
        at += s.get(at..)?.iter().position(|&c| c == what[0])?;
        if s[at..].starts_with(what) {
            return Some(at);
        }
        at += 1;
    }
}

#[derive(Clone, Copy)]
enum Place {
    At(usize),
    /// In a stream of objects, with its number there.
    In(u32, usize),
}

struct Pack {
    b: Vec<u8>,
    at: Vec<(u32, usize)>,
}

pub struct Pdf<'a> {
    s: &'a [u8],
    places: HashMap<u32, Place>,
    trailer: Dict,
    packs: RefCell<HashMap<u32, Option<Rc<Pack>>>>,
    /// Bytes that may still be unpacked, and looked at. Files can point to the same part again and again.
    left: Cell<usize>,
    work: Cell<usize>,
    large: Cell<bool>,
    /// How many packs of objects are being opened inside each other.
    deep: Cell<u32>,
}

impl<'a> Pdf<'a> {
    pub fn open(s: &'a [u8]) -> Result<Pdf<'a>, Why> {
        // places count from here
        let front = find(&s[..s.len().min(1024)], b"%PDF-").unwrap_or(0);
        let s = &s[front..];
        let mut p = Pdf {
            s,
            places: HashMap::new(),
            trailer: Dict::new(),
            packs: RefCell::new(HashMap::new()),
            left: Cell::new(MOST),
            work: Cell::new(s.len().saturating_mul(4).saturating_add(4 * MOST)),
            large: Cell::new(false),
            deep: Cell::new(0),
        };
        p.follow();
        if !p.sound() {
            p.search();
        }
        if p.trailer.contains_key(&b"Encrypt"[..]) {
            return Err(Why::Password);
        }
        if p.large.get() {
            return Err(Why::TooLarge);
        }
        Ok(p)
    }

    /// Counts work. False when it was too much.
    fn spend(&self, n: usize) -> bool {
        match self.work.get().checked_sub(n) {
            Some(w) => self.work.set(w),
            None => {
                self.work.set(0);
                self.large.set(true);
            }
        }
        !self.large.get()
    }

    /// Reads the lists of objects, the newest first.
    fn follow(&mut self) {
        let from = self.s.len().saturating_sub(4096);
        let tail = &self.s[from..];
        let Some(at) = (0..tail.len()).rev().find(|&i| tail[i..].starts_with(b"startxref")) else { return };
        let mut todo: Vec<usize> = Lex::new(tail, at + 9, false).object().index().into_iter().collect();
        let mut seen = HashSet::new();
        while let Some(at) = todo.pop() {
            if at >= self.s.len() || !seen.insert(at) {
                continue;
            }
            let Some(d) = self.section(at) else { continue };
            for k in [&b"Prev"[..], b"XRefStm"] {
                todo.extend(d.get(k).and_then(Obj::index));
            }
            for (k, v) in d.iter() {
                self.trailer.entry(k.clone()).or_insert(v.clone());
            }
        }
    }

    fn section(&mut self, at: usize) -> Option<Rc<Dict>> {
        let mut l = Lex::new(self.s, at, false);
        match l.next() {
            Tok::Word(b"xref") => {}
            Tok::Is(Obj::Num(_)) => return self.packed_section(at),
            _ => return None,
        }
        let mut done = at;
        loop {
            let first = match l.next() {
                Tok::Is(o) => o.index()?,
                Tok::Word(b"trailer") => break,
                _ => return None,
            };
            let count = l.object().index()?;
            for i in 0..count {
                l.room = ROOM;
                let before = l.at;
                let entry = (l.next(), l.next(), l.next());
                let (Tok::Is(Obj::Num(at)), Tok::Is(Obj::Num(_)), Tok::Word(kind)) = entry else {
                    l.at = before;
                    break;
                };
                if kind == b"n" {
                    if let Ok(n) = u32::try_from(first + i) {
                        self.places.entry(n).or_insert(Place::At(at as usize));
                    }
                }
            }
            if !self.spend(l.at - done) {
                return None;
            }
            done = l.at;
        }
        l.refs = true;
        l.object().dict()
    }

    /// The same as a stream, since PDF 1.5.
    fn packed_section(&mut self, at: usize) -> Option<Rc<Dict>> {
        let Obj::Stream(s) = self.parse(at, None) else { return None };
        let b = self.data(&s);
        let list = |k: &[u8]| -> Option<Vec<usize>> { self.get(&s.dict, k).list()?.iter().map(Obj::index).collect() };
        let w = list(b"W").filter(|w| w.len() >= 3 && w.iter().all(|&w| w <= 8))?;
        let index = list(b"Index").unwrap_or(vec![0, usize::MAX]);
        let mut entries = b.chunks_exact(w.iter().sum::<usize>().max(1));
        for part in index.chunks_exact(2) {
            for i in 0..part[1] {
                let Some(e) = entries.next() else { break };
                let n = |from: usize, len: usize| {
                    e.get(from..from + len).unwrap_or_default().iter().fold(0u64, |v, &b| v << 8 | b as u64)
                };
                let kind = if w[0] == 0 { 1 } else { n(0, w[0]) };
                let (a, b) = (n(w[0], w[1]), n(w[0] + w[1], w[2]));
                let place = match kind {
                    1 => Place::At(a as usize),
                    2 => Place::In(a as u32, b as usize),
                    _ => continue,
                };
                if let Ok(n) = u32::try_from(part[0].saturating_add(i)) {
                    self.places.entry(n).or_insert(place);
                }
            }
        }
        Some(s.dict.clone())
    }

    /// If all objects are where the lists say.
    fn sound(&self) -> bool {
        let there = |(&n, p): (&u32, &Place)| match p {
            Place::At(at) => matches!(Lex::new(self.s, *at, false).next(), Tok::Is(Obj::Num(k)) if k == n as f64),
            Place::In(..) => true,
        };
        let root = self.trailer.get(&b"Root"[..]).and_then(|r| self.solve(r).dict());
        root.is_some_and(|r| self.get(&r, b"Pages").dict().is_some()) && self.places.iter().all(there)
    }

    /// Goes through a file with broken lists and looks for objects.
    fn search(&mut self) {
        self.packs.borrow_mut().clear();
        let s = self.s;
        let mut packs = Vec::new();
        let mut at = 0;
        while let Some(n) = s.get(at..).and_then(|s| find(s, b"obj")) {
            at += n + 3;
            let Some((number, from)) = numbered(s, at - 3) else { continue };
            // a file of nothing but "1 0 obj" would be looked through hundreds of times
            if !self.spend(400) {
                break;
            }
            if !matches!(self.places.get(&number), Some(Place::In(..))) {
                self.places.insert(number, Place::At(from));
            }
            let start = &s[at..s.len().min(at + 400)];
            let start = &start[..find(start, b"endobj").unwrap_or(start.len())];
            if find(start, b"/ObjStm").is_some() {
                packs.push(number);
            } else if find(start, b"/XRef").is_some() {
                if let Obj::Stream(x) = self.parse(from, None) {
                    self.newer(&x.dict);
                }
            } else if find(start, b"/Catalog").is_some() {
                self.trailer.insert(b"Root".to_vec(), Obj::Ref(number));
            }
        }
        for p in packs {
            let Some(pack) = self.pack(p) else { continue };
            for (i, &(n, at)) in pack.at.iter().enumerate() {
                self.places.entry(n).or_insert(Place::In(p, i));
                if pack.b.get(at..).is_some_and(|b| find(&b[..b.len().min(200)], b"/Catalog").is_some()) {
                    self.trailer.entry(b"Root".to_vec()).or_insert(Obj::Ref(n));
                }
            }
        }
        let mut at = 0;
        while let Some(n) = s.get(at..).and_then(|s| find(s, b"trailer")) {
            at += n + 7;
            let mut l = Lex::new(s, at, true);
            let d = l.object().dict();
            if !self.spend((l.at - at) * 4) {
                return;
            }
            if let Some(d) = d {
                self.newer(&d);
            }
        }
    }

    fn newer(&mut self, d: &Dict) {
        for k in [&b"Root"[..], b"Info", b"Encrypt"] {
            if let Some(v @ (Obj::Ref(_) | Obj::Dict(_))) = d.get(k) {
                self.trailer.insert(k.to_vec(), v.clone());
            }
        }
    }

    /// The object at a place, which must have the number `want`.
    fn parse(&self, at: usize, want: Option<u32>) -> Obj {
        let mut l = Lex::new(self.s, at, false);
        let (Tok::Is(Obj::Num(n)), Tok::Is(Obj::Num(_)), Tok::Word(w)) = (l.next(), l.next(), l.next()) else {
            return Obj::Null;
        };
        if want.is_some_and(|w| w as f64 != n) || !w.starts_with(b"obj") {
            return Obj::Null;
        }
        // "obj" and what follows may stand together
        l.at -= w.len() - 3;
        l.refs = true;
        let o = l.object();
        if !self.spend(l.at.saturating_sub(at) + 200) {
            return Obj::Null;
        }
        l.space();
        match o {
            Obj::Dict(dict) if self.s[l.at..].starts_with(b"stream") => {
                let mut at = l.at + 6;
                at += (self.s.get(at) == Some(&13)) as usize;
                at += (self.s.get(at) == Some(&10)) as usize;
                Obj::Stream(Rc::new(Stream { dict, at }))
            }
            o => o,
        }
    }

    fn load(&self, n: u32) -> Obj {
        match self.places.get(&n) {
            Some(&Place::At(at)) => self.parse(at, Some(n)),
            Some(&Place::In(pack, i)) => {
                let Some(p) = self.pack(pack) else { return Obj::Null };
                let Some(&(_, at)) = p.at.get(i).filter(|a| a.0 == n) else { return Obj::Null };
                let mut l = Lex::new(&p.b, at, true);
                let o = l.object();
                self.spend(l.at.saturating_sub(at) + 200);
                o
            }
            None => Obj::Null,
        }
    }

    fn pack(&self, n: u32) -> Option<Rc<Pack>> {
        if let Some(p) = self.packs.borrow().get(&n) {
            return p.clone();
        }
        // A pack can need a number that lies in another pack, and that one the next. Real files don't go deep, and
        // one that is made to would use up the stack.
        if self.deep.get() >= 16 {
            return None;
        }
        // stays like this if it needs itself
        self.packs.borrow_mut().insert(n, None);
        let Some(&Place::At(at)) = self.places.get(&n) else { return None };
        let Obj::Stream(s) = self.parse(at, Some(n)) else { return None };
        self.deep.set(self.deep.get() + 1);
        let b = self.data(&s);
        self.deep.set(self.deep.get() - 1);
        let first = self.get(&s.dict, b"First").index()?;
        let count = self.get(&s.dict, b"N").index()?;
        let mut l = Lex::new(&b, 0, false);
        let mut at = Vec::new();
        while at.len() < count {
            let (Some(n), Some(o)) = (l.object().index(), l.object().index()) else { break };
            at.push((n as u32, first.saturating_add(o)));
        }
        let p = Some(Rc::new(Pack { b, at }));
        self.packs.borrow_mut().insert(n, p.clone());
        p
    }

    /// The object itself when `o` only points to it.
    pub fn solve(&self, o: &Obj) -> Obj {
        let mut o = o.clone();
        for _ in 0..16 {
            match o {
                Obj::Ref(n) => o = self.load(n),
                o => return o,
            }
        }
        Obj::Null
    }

    pub fn get(&self, d: &Dict, key: &[u8]) -> Obj {
        d.get(key).map_or(Obj::Null, |o| self.solve(o))
    }

    fn raw(&self, s: &Stream) -> &'a [u8] {
        let rest = self.s.get(s.at..).unwrap_or_default();
        let ends = |n: usize| {
            let after = rest.get(n..)?;
            let gap = after.iter().take(4).take_while(|&&c| blank(c)).count();
            after[gap..].starts_with(b"endstream").then_some(n)
        };
        let n = self.get(&s.dict, b"Length").index().and_then(ends).unwrap_or_else(|| {
            let n = find(rest, b"endstream").unwrap_or(rest.len());
            self.spend(n);
            n
        });
        &rest[..n]
    }

    /// The unpacked bytes of a stream. Empty for pictures, and as far as it goes for broken ones.
    pub fn data(&self, s: &Stream) -> Vec<u8> {
        let raw = self.raw(s);
        let either = |a: &[u8], b: &[u8]| match self.get(&s.dict, a) {
            Obj::Null => self.get(&s.dict, b),
            o => o,
        };
        let all = |o: Obj| match &o {
            Obj::List(l) => l.iter().take(8).map(|o| self.solve(o)).collect(),
            Obj::Null => Vec::new(),
            _ => vec![o],
        };
        let (filters, settings) = (all(either(b"Filter", b"F")), all(either(b"DecodeParms", b"DP")));
        if !self.spend(raw.len() + 1000) {
            return Vec::new();
        }
        let mut b = Cow::Borrowed(raw);
        for (i, f) in filters.iter().enumerate() {
            let set = settings.get(i).and_then(Obj::dict).unwrap_or_default();
            let n = |k: &[u8], other: usize| self.get(&set, k).index().unwrap_or(other);
            let most = self.left.get();
            let mut out = Vec::new();
            let r = match f.name().unwrap_or_default() {
                b"FlateDecode" | b"Fl" => inflate::zlib(&b, &mut out, most),
                b"LZWDecode" | b"LZW" => lzw(&b, n(b"EarlyChange", 1) != 0, &mut out, most),
                b"ASCIIHexDecode" | b"AHx" => {
                    out = hex(b.split(|&c| c == b'>').next().unwrap_or_default());
                    Ok(())
                }
                b"ASCII85Decode" | b"A85" => {
                    out = ascii85(&b);
                    Ok(())
                }
                b"RunLengthDecode" | b"RL" => run_length(&b, &mut out, most),
                _ => return Vec::new(),
            };
            self.left.set(most.saturating_sub(out.len()));
            if r == Err(inflate::Bad::Large) {
                self.large.set(true);
                return Vec::new();
            }
            b = Cow::Owned(match n(b"Predictor", 1) {
                0 | 1 => out,
                p => predict(out, p, n(b"Colors", 1), n(b"BitsPerComponent", 8), n(b"Columns", 1)),
            });
        }
        b.into_owned()
    }

    /// Calls `f` with each page and its resources, until it gives false. Gives the number of pages.
    fn pages(&self, f: &mut dyn FnMut(&Dict, Rc<Dict>) -> bool) -> usize {
        let root = self.trailer.get(&b"Root"[..]).and_then(|r| self.solve(r).dict()).unwrap_or_default();
        let mut todo = vec![(root.get(&b"Pages"[..]).cloned().unwrap_or(Obj::Null), Rc::new(Dict::new()))];
        let mut seen = HashSet::new();
        let mut count = 0;
        while let Some((o, above)) = todo.pop() {
            if matches!(o, Obj::Ref(n) if !seen.insert(n)) {
                continue;
            }
            let Obj::Dict(d) = self.solve(&o) else { continue };
            let res = self.get(&d, b"Resources").dict().unwrap_or(above);
            if let Some(kids) = self.get(&d, b"Kids").list() {
                todo.extend(kids.iter().rev().map(|k| (k.clone(), res.clone())));
            } else if d.contains_key(&b"Contents"[..]) || d.get(&b"Type"[..]).and_then(Obj::name) == Some(b"Page") {
                count += 1;
                if !f(&d, res) {
                    return count;
                }
            }
        }
        if count == 0 {
            // the tree is broken, so all pages in the order of their numbers
            let mut all: Vec<u32> = self.places.keys().copied().collect();
            all.sort_unstable();
            for n in all {
                let Obj::Dict(d) = self.load(n) else { continue };
                if d.get(&b"Type"[..]).and_then(Obj::name) == Some(b"Page") {
                    count += 1;
                    if !f(&d, self.get(&d, b"Resources").dict().unwrap_or_default()) {
                        break;
                    }
                }
            }
        }
        count
    }
}

/// Number and start of the object whose word "obj" is at `at`.
fn numbered(s: &[u8], at: usize) -> Option<(u32, usize)> {
    let back = |mut at: usize, what: fn(u8) -> bool| {
        let from = at;
        while at > 0 && from - at < 12 && what(s[at - 1]) {
            at -= 1;
        }
        (from > at).then_some(at)
    };
    let digit = |c: u8| c.is_ascii_digit();
    let a = back(at, blank)?;
    let a = back(back(a, digit)?, blank)?;
    let from = back(a, digit)?;
    Some((std::str::from_utf8(&s[from..a]).ok()?.parse().ok()?, from))
}

fn lzw(b: &[u8], early: bool, out: &mut Vec<u8>, most: usize) -> Result<(), inflate::Bad> {
    // each code stands for a part of what was written already: start and length
    let mut table: Vec<(usize, usize)> = Vec::new();
    let (mut bits, mut n, mut width) = (0u32, 0, 9);
    let mut before: Option<(usize, usize)> = None;
    for &c in b {
        bits = bits << 8 | c as u32;
        n += 8;
        if n < width {
            continue;
        }
        n -= width;
        let code = (bits >> n) as usize & ((1 << width) - 1);
        let start = out.len();
        let (from, len) = match code {
            256 => {
                table.clear();
                (width, before) = (9, None);
                continue;
            }
            257 => return Ok(()),
            0..=255 => (0, 1),
            _ => match (table.get(code - 258), before) {
                (Some(&t), _) => t,
                // the code that is being made right now
                (None, Some((from, len))) if code - 258 == table.len() => (from, len + 1),
                _ => return Err(inflate::Bad::Broken),
            },
        };
        if start + len > most {
            return Err(inflate::Bad::Large);
        }
        if code < 256 {
            out.push(code as u8);
        } else {
            for i in from..from + len {
                out.push(out[i]);
            }
        }
        if let Some((from, len)) = before {
            if table.len() < 4096 - 258 {
                table.push((from, len + 1));
            }
        }
        before = Some((start, len));
        width = match table.len() + 258 + early as usize {
            2048.. => 12,
            1024.. => 11,
            512.. => 10,
            _ => 9,
        };
    }
    Ok(())
}

fn ascii85(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut five = Vec::with_capacity(5);
    let all = |five: &[u32]| five.iter().fold(0u32, |v, d| v.wrapping_mul(85).wrapping_add(*d)).to_be_bytes();
    let b = b.strip_prefix(b"<~").unwrap_or(b);
    for &c in b.iter().take_while(|&&c| c != b'~') {
        match c {
            b'z' if five.is_empty() => out.extend([0; 4]),
            b'!'..=b'u' => five.push((c - b'!') as u32),
            _ => {}
        }
        if five.len() == 5 {
            out.extend(all(&five));
            five.clear();
        }
    }
    if five.len() > 1 {
        let n = five.len() - 1;
        five.resize(5, 84);
        out.extend(&all(&five)[..n]);
    }
    out
}

fn run_length(mut b: &[u8], out: &mut Vec<u8>, most: usize) -> Result<(), inflate::Bad> {
    while let Some((&n, rest)) = b.split_first() {
        let n = n as usize;
        if n == 128 {
            break;
        }
        if out.len() + 129 > most {
            return Err(inflate::Bad::Large);
        }
        if n < 128 {
            let (a, more) = rest.split_at((n + 1).min(rest.len()));
            out.extend_from_slice(a);
            b = more;
        } else {
            let Some((&c, more)) = rest.split_first() else { break };
            out.resize(out.len() + 257 - n, c);
            b = more;
        }
    }
    Ok(())
}

/// Undoes what was done before packing: each byte is the difference to one on the left or above.
fn predict(mut b: Vec<u8>, kind: usize, colors: usize, bits: usize, columns: usize) -> Vec<u8> {
    let all = colors.saturating_mul(bits);
    let pixel = all.div_ceil(8).max(1);
    let row = all.saturating_mul(columns).div_ceil(8);
    if row == 0 || row > b.len() {
        return b;
    }
    if kind == 2 {
        if bits == 8 {
            for r in b.chunks_mut(row) {
                for i in pixel..r.len() {
                    r[i] = r[i].wrapping_add(r[i - pixel]);
                }
            }
        }
        return b;
    }
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    for line in b.chunks(row + 1) {
        let from = out.len();
        for (i, &x) in line[1..].iter().enumerate() {
            let left = if i >= pixel { out[from + i - pixel] } else { 0 };
            let up = if from >= row { out[from - row + i] } else { 0 };
            let corner = if i >= pixel && from >= row { out[from - row + i - pixel] } else { 0 };
            let add = match line[0] {
                1 => left,
                2 => up,
                3 => ((left as u32 + up as u32) / 2) as u8,
                4 => {
                    let p = left as i32 + up as i32 - corner as i32;
                    let d = |v: u8| (p - v as i32).abs();
                    if d(left) <= d(up) && d(left) <= d(corner) {
                        left
                    } else if d(up) <= d(corner) {
                        up
                    } else {
                        corner
                    }
                }
                _ => 0,
            };
            out.push(x.wrapping_add(add));
        }
    }
    out
}

type Mat = [f64; 6];
const SAME: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// First `a`, then `b`.
fn mul(a: &Mat, b: &Mat) -> Mat {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn moved(x: f64, y: f64, m: &Mat) -> Mat {
    mul(&[1.0, 0.0, 0.0, 1.0, x, y], m)
}

#[derive(Clone)]
struct State {
    page: Mat,
    font: Option<Rc<Font>>,
    size: f64,
    letter: f64,
    word: f64,
    stretch: f64,
    line: f64,
    rise: f64,
}

/// Writes the text of pages.
struct Writer<'p, 'a, 'o, 't> {
    pdf: &'p Pdf<'a>,
    out: &'o mut Out<'t>,
    fonts: HashMap<u32, Option<Rc<Font>>>,
    /// Where the last letter ended.
    pen: Option<(f64, f64)>,
    /// Forms that are being drawn, as one may draw another but not itself.
    forms: Vec<usize>,
}

impl Writer<'_, '_, '_, '_> {
    fn font(&mut self, fonts: &Dict, name: &[u8]) -> Option<Rc<Font>> {
        let o = fonts.get(name)?;
        if let Obj::Ref(n) = o {
            if let Some(f) = self.fonts.get(n) {
                return f.clone();
            }
        }
        let f = self.pdf.solve(o).dict().map(|d| Rc::new(Font::new(self.pdf, &d)));
        if let Obj::Ref(n) = o {
            self.fonts.insert(*n, f.clone());
        }
        f
    }

    /// Writes one string and gives how far it goes.
    fn show(&mut self, s: &[u8], st: &State, text: &Mat) -> f64 {
        let Some(font) = &st.font else { return 0.0 };
        let m = mul(text, &st.page);
        let place = |x: f64| (x * m[0] + st.rise * m[2] + m[4], x * m[1] + st.rise * m[3] + m[5]);
        // how large a letter is on the page, along the line and across
        let size = st.size.abs();
        let (wide, high) = (m[0].hypot(m[1]) * size, m[2].hypot(m[3]) * size);
        if let (Some(pen), true) = (self.pen, wide > 0.0 && high > 0.0) {
            let forward = (st.size * st.stretch).signum() * size / wide;
            let (ux, uy) = (m[0] * forward, m[1] * forward);
            let to = place(0.0);
            let (dx, dy) = (to.0 - pen.0, to.1 - pen.1);
            let along = (dx * ux + dy * uy) / wide;
            let away = (dy * ux - dx * uy).abs() / high;
            if away > 0.5 || along < -1.0 {
                self.out.gap('\n');
            } else if along > 0.18 {
                self.out.gap(' ');
            }
        }
        let mut x = 0.0;
        let out = &mut *self.out;
        font.each(s, &mut |text, width, space| {
            match text {
                " " | "\u{A0}" => out.gap(' '),
                // the soft hyphen only says where a word may be broken
                "\u{AD}" => {}
                t => out.push(t),
            }
            x += (width * st.size + st.letter + if space { st.word } else { 0.0 }) * st.stretch;
        });
        self.pen = Some(place(x));
        x
    }

    /// Follows the code of a page, or of a form on it.
    fn run(&mut self, code: &[u8], res: &Dict, page: Mat) {
        let pdf = self.pdf;
        let fonts = pdf.get(res, b"Font").dict().unwrap_or_default();
        let forms = pdf.get(res, b"XObject").dict().unwrap_or_default();
        let mut named: HashMap<Vec<u8>, Option<Rc<Font>>> = HashMap::new();
        let mut st = State { page, font: None, size: 1.0, letter: 0.0, word: 0.0, stretch: 1.0, line: 0.0, rise: 0.0 };
        let mut saved: Vec<State> = Vec::new();
        // where the next letter goes, and where the line started
        let (mut text, mut start) = (SAME, SAME);
        let mut args: Vec<Obj> = Vec::new();
        let mut l = Lex::new(code, 0, false);
        if !pdf.spend(code.len()) {
            return;
        }
        loop {
            let op = match l.next() {
                Tok::Is(o) => {
                    args.push(o);
                    if args.len() > 1000 {
                        args.clear();
                    }
                    continue;
                }
                Tok::Word(w) => w,
                Tok::End => return,
                _ => continue,
            };
            if self.out.stop || pdf.large.get() {
                return;
            }
            l.room = ROOM;
            let n = |i: usize| args.get(i).and_then(Obj::num).unwrap_or(0.0);
            let mat = || [n(0), n(1), n(2), n(3), n(4), n(5)];
            match op {
                b"q" if saved.len() < 10_000 => saved.push(st.clone()),
                b"Q" => st = saved.pop().unwrap_or(st),
                b"cm" => st.page = mul(&mat(), &st.page),
                b"BT" => (text, start) = (SAME, SAME),
                b"Tf" => {
                    st.size = n(1);
                    if let Some(Obj::Name(k)) = args.first() {
                        if !named.contains_key(k) {
                            named.insert(k.clone(), self.font(&fonts, k));
                        }
                        st.font = named[k].clone();
                    }
                }
                b"Tc" => st.letter = n(0),
                b"Tw" => st.word = n(0),
                b"Tz" => st.stretch = n(0) / 100.0,
                b"TL" => st.line = n(0),
                b"Ts" => st.rise = n(0),
                b"Td" | b"TD" => {
                    if op == b"TD" {
                        st.line = -n(1);
                    }
                    start = moved(n(0), n(1), &start);
                    text = start;
                }
                b"Tm" => (text, start) = (mat(), mat()),
                b"T*" | b"Tj" | b"'" | b"\"" | b"TJ" => {
                    if op == b"\"" {
                        (st.word, st.letter) = (n(0), n(1));
                    }
                    if op != b"Tj" && op != b"TJ" {
                        start = moved(0.0, -st.line, &start);
                        text = start;
                    }
                    let parts = match args.last() {
                        _ if op == b"T*" => &[],
                        Some(Obj::List(l)) => &l[..],
                        Some(o) => std::slice::from_ref(o),
                        None => &[],
                    };
                    for p in parts {
                        let x = match p {
                            Obj::Str(s) => self.show(s, &st, &text),
                            Obj::Num(n) => -n / 1000.0 * st.size * st.stretch,
                            _ => 0.0,
                        };
                        text = moved(x, 0.0, &text);
                    }
                }
                b"Do" => {
                    let form = args.first().and_then(Obj::name).and_then(|k| forms.get(k));
                    if let Some(Obj::Stream(s)) = form.map(|o| pdf.solve(o)) {
                        self.form(&s, res, &st.page);
                    }
                }
                b"ID" => {
                    // a picture in the middle of the code
                    let mut at = l.at;
                    l.at = loop {
                        let Some(n) = find(&code[at..], b"EI") else { break code.len() };
                        at += n + 2;
                        let free = |c: Option<&u8>| c.is_none_or(|&c| blank(c));
                        if at - 2 > l.at && free(code.get(at - 3)) && free(code.get(at)) {
                            break at;
                        }
                    };
                }
                _ => {}
            }
            args.clear();
        }
    }

    fn form(&mut self, s: &Stream, above: &Dict, page: &Mat) {
        let pdf = self.pdf;
        if self.forms.len() >= 8 || self.forms.contains(&s.at) || pdf.get(&s.dict, b"Subtype").name() != Some(b"Form") {
            return;
        }
        let m = pdf.get(&s.dict, b"Matrix");
        let mut mat = SAME;
        for (to, n) in mat.iter_mut().zip(m.list().unwrap_or_default()) {
            *to = n.num().unwrap_or(0.0);
        }
        let own = pdf.get(&s.dict, b"Resources").dict();
        self.forms.push(s.at);
        self.run(&pdf.data(s), own.as_deref().unwrap_or(above), mul(&mat, page));
        self.forms.pop();
    }

    fn page(&mut self, page: &Dict, res: &Dict) {
        let pdf = self.pdf;
        let contents = pdf.get(page, b"Contents");
        let mut code = Vec::new();
        for part in contents.list().unwrap_or(std::slice::from_ref(&contents)) {
            if let Obj::Stream(s) = pdf.solve(part) {
                let more = pdf.data(&s);
                if code.is_empty() {
                    code = more;
                } else {
                    code.push(b'\n');
                    code.extend(more);
                }
            }
        }
        self.pen = None;
        self.run(&code, res, SAME);
        // notes and filled in fields
        for a in pdf.get(page, b"Annots").list().unwrap_or_default() {
            if self.out.stop || !pdf.spend(100) {
                return;
            }
            let look = pdf.solve(a).dict().and_then(|a| pdf.get(&a, b"AP").dict());
            if let Some(Obj::Stream(s)) = look.map(|l| pdf.get(&l, b"N")) {
                self.out.gap('\n');
                self.pen = None;
                self.form(&s, res, &SAME);
            }
        }
        self.out.gap('\n');
    }
}

pub fn text(b: &[u8], out: &mut Out) -> Result<(), Why> {
    let pdf = Pdf::open(b)?;
    let mut w = Writer { pdf: &pdf, out, fonts: HashMap::new(), pen: None, forms: Vec::new() };
    let pages = pdf.pages(&mut |page, res| {
        w.page(page, &res);
        !w.out.stop && !pdf.large.get()
    });
    if pdf.large.get() {
        Err(Why::TooLarge)
    } else if pages == 0 {
        Err(Why::Broken)
    } else if !out.any && out.buf.trim().is_empty() {
        Err(Why::NoText)
    } else {
        Ok(())
    }
}

pub fn meta(b: &[u8]) -> Result<Meta, Why> {
    let pdf = Pdf::open(b)?;
    let info = pdf.get(&pdf.trailer, b"Info").dict().unwrap_or_default();
    let get = |k: &[u8]| match pdf.get(&info, k) {
        Obj::Str(s) if s.starts_with(b"\xFE\xFF") || s.starts_with(b"\xFF\xFE") || s.starts_with(b"\xEF\xBB\xBF") => {
            plain::decode(&s).trim().to_string()
        }
        Obj::Str(s) => s.iter().map(|&b| plain::windows(b)).collect::<String>().trim().to_string(),
        _ => String::new(),
    };
    Ok(Meta { title: get(b"Title"), author: get(b"Author"), ..Meta::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_the_rare_filters() {
        assert_eq!(ascii85(b"87cURD]i,\"Ebo80~>"), b"Hello World!");
        let mut o = Vec::new();
        run_length(&[2, b'a', b'b', b'c', 254, b'd', 128], &mut o, 1000).unwrap();
        assert_eq!(o, b"abcddd");
        o.clear();
        // the example of the PDF specification
        lzw(&[0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01], true, &mut o, 1000).unwrap();
        assert_eq!(o, [45, 45, 45, 45, 45, 65, 45, 45, 45, 66]);
        // each line starts with how it was changed: 2 is above, 1 is left
        assert_eq!(predict(vec![2, 1, 2, 3, 2, 1, 1, 1, 1, 5, 1, 1], 12, 1, 8, 3), [1, 2, 3, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn reads_words_and_numbers() {
        assert_eq!(number(b"-12.50"), -12.5);
        assert_eq!(number(b".5"), 0.5);
        assert_eq!(number(b"--3"), -3.0);
        let mut l = Lex::new(b"(a\\(b\\051 (c) \\101\\\n) <4a4B4> /A#20b [1 0 R 2]", 0, true);
        assert!(matches!(l.next(), Tok::Is(Obj::Str(s)) if s == b"a(b) (c) A"));
        assert!(matches!(l.next(), Tok::Is(Obj::Str(s)) if s == b"JK@"));
        assert!(matches!(l.next(), Tok::Is(Obj::Name(s)) if s == b"A b"));
        let Tok::Is(Obj::List(v)) = l.next() else { panic!() };
        assert!(matches!(v[..], [Obj::Ref(1), Obj::Num(n)] if n == 2.0));
    }
}
