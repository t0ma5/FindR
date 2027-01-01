//! Fonts in PDF files: which letters the codes in a text stand for, and how wide they are.

use super::pdf::{Dict, Lex, Obj, Pdf, Tok};
use super::{plain, win};
use std::collections::HashMap;
use std::sync::OnceLock;

/// From 80 on.
const MAC: &str = "\
    ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø\
    ¿¡¬√ƒ≈∆«»… ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄¤‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";
/// From A0 on, with a space where nothing is.
const STANDARD: &str = "\u{20}¡¢£⁄¥ƒ§¤'“«‹›ﬁﬂ –†‡· ¶•‚„”»…‰ ¿ `´ˆ˜¯˘˙¨ ˚¸ ˝˛ˇ\
    —                Æ ª    ŁØŒº     æ   ı  łøœß    ";

/// Widths of the letters from 20 to 7E in fonts that every reader has, so files don't tell them.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556,
    556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278,
    500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469,
    556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500,
    278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
const TIMES: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500, 500, 500,
    500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611, 556, 722, 722, 333,
    389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469,
    500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389,
    278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];

/// The letters that a glyph name stands for.
fn glyph(name: &str) -> String {
    static NAMES: OnceLock<HashMap<&str, char>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let mut words = include_str!("glyphs.txt").split_ascii_whitespace();
        let pair = || Some((words.next()?, char::from_u32(u32::from_str_radix(words.next()?, 16).ok()?)?));
        std::iter::from_fn(pair).collect()
    });
    // "a.alt" is another form of "a", and "f_i" is both in one
    let name = name.split('.').next().unwrap_or_default();
    let code = |s: &str| u32::from_str_radix(s, 16).ok().and_then(char::from_u32);
    let one = |n: &str| -> String {
        if let Some(&c) = names.get(n) {
            return c.into();
        }
        if n.chars().count() == 1 {
            return n.into();
        }
        if let Some(h) = n.strip_prefix("uni").filter(|h| h.len() >= 4) {
            return h.as_bytes().chunks_exact(4).filter_map(|c| code(std::str::from_utf8(c).ok()?)).collect();
        }
        if let Some(c) = n.strip_prefix('u').filter(|h| h.len() >= 4).and_then(code) {
            return c.into();
        }
        // Cyrillic
        let c = match n.strip_prefix("afii").and_then(|n| n.parse().ok()) {
            Some(n @ 10017..=10022u32) => n - 10017 + 0x410,
            Some(10023) => 0x401,
            Some(n @ 10024..=10049) => n - 10024 + 0x416,
            Some(n @ 10065..=10070) => n - 10065 + 0x430,
            Some(10071) => 0x451,
            Some(n @ 10072..=10097) => n - 10072 + 0x436,
            _ => return String::new(),
        };
        char::from_u32(c).map(String::from).unwrap_or_default()
    };
    name.split('_').take(8).map(one).collect()
}

/// How a text is cut into codes.
enum Codes {
    One,
    Two,
    /// Length, first and last.
    Ranges(Vec<(usize, u32, u32)>),
    Utf16,
    /// An old set of letters that Windows knows by number.
    Page(u32),
}

/// From, to, and what the first of them means.
type Ranges<T> = Vec<(u32, u32, T)>;

/// What a code means, and how far it is from the first of its range.
fn look<T>(r: &Ranges<T>, code: u32) -> Option<(u32, &T)> {
    let i = r.partition_point(|r| r.0 <= code).checked_sub(1)?;
    let (from, to, v) = &r[i];
    (code <= *to).then_some((code - from, v))
}

fn code(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |v, &b| v << 8 | b as u32)
}

/// A list of what codes mean (CMap).
#[derive(Default)]
struct Map {
    lengths: Vec<(usize, u32, u32)>,
    letters: Ranges<Vec<u16>>,
    glyphs: Ranges<u32>,
}

impl Map {
    fn new(b: &[u8]) -> Map {
        let mut m = Map::default();
        let mut args: Vec<Obj> = Vec::new();
        let mut l = Lex::new(b, 0, false);
        let code = |o: &Obj| if let Obj::Str(s) = o { code(s) } else { 0 };
        let units = |o: &Obj| -> Vec<u16> {
            match o {
                Obj::Str(s) if s.len() == 1 => vec![s[0] as u16],
                Obj::Str(s) => s.chunks_exact(2).take(64).map(|c| u16::from_be_bytes([c[0], c[1]])).collect(),
                _ => Vec::new(),
            }
        };
        loop {
            let word = match l.next() {
                Tok::Is(o) => {
                    args.push(o);
                    continue;
                }
                Tok::Word(w) => w,
                Tok::End => break,
                _ => continue,
            };
            match word {
                b"endcodespacerange" => {
                    for a in args.chunks_exact(2) {
                        let Obj::Str(s) = &a[0] else { continue };
                        if (1..=4).contains(&s.len()) && m.lengths.len() < 100 {
                            m.lengths.push((s.len(), code(&a[0]), code(&a[1])));
                        }
                    }
                }
                b"endbfchar" => {
                    let one = |a: &[Obj]| (code(&a[0]), code(&a[0]), units(&a[1]));
                    m.letters.extend(args.chunks_exact(2).map(one));
                }
                b"endbfrange" => {
                    for a in args.chunks_exact(3) {
                        let (from, to) = (code(&a[0]), code(&a[1]));
                        match &a[2] {
                            Obj::List(l) => m.letters.extend(l.iter().zip(from..=to).map(|(o, c)| (c, c, units(o)))),
                            o => m.letters.push((from, to, units(o))),
                        }
                    }
                }
                b"endcidchar" => {
                    let one = |a: &[Obj]| (code(&a[0]), code(&a[0]), a[1].num().unwrap_or(0.0) as u32);
                    m.glyphs.extend(args.chunks_exact(2).map(one));
                }
                b"endcidrange" => {
                    let range = |a: &[Obj]| (code(&a[0]), code(&a[1]), a[2].num().unwrap_or(0.0) as u32);
                    m.glyphs.extend(args.chunks_exact(3).map(range));
                }
                _ => {}
            }
            args.clear();
        }
        m.letters.sort_by_key(|r| r.0);
        m.glyphs.sort_by_key(|r| r.0);
        m
    }
}

pub struct Font {
    codes: Codes,
    letters: Ranges<Vec<u16>>,
    /// For fonts with one byte for a letter, where `letters` has nothing.
    table: Vec<String>,
    glyphs: Ranges<u32>,
    widths: Ranges<f64>,
    /// Width of all others.
    width: f64,
}

impl Font {
    pub fn new(pdf: &Pdf, d: &Dict) -> Font {
        let letters = match pdf.get(d, b"ToUnicode") {
            Obj::Stream(s) => Map::new(&pdf.data(&s)).letters,
            // the codes are Unicode
            Obj::Name(_) => vec![(0, 0xFFFF, vec![0])],
            _ => Vec::new(),
        };
        if pdf.get(d, b"Subtype").name() == Some(b"Type0") {
            Font::big(pdf, d, letters)
        } else {
            Font::small(pdf, d, letters)
        }
    }

    /// Thousands of letters, mostly with two bytes each.
    fn big(pdf: &Pdf, d: &Dict, letters: Ranges<Vec<u16>>) -> Font {
        let (mut codes, mut glyphs) = (Codes::Two, Vec::new());
        match pdf.get(d, b"Encoding") {
            Obj::Name(n) => {
                let n = String::from_utf8_lossy(&n).into_owned();
                let has = |w: &[&str]| w.iter().any(|w| n.contains(w));
                if has(&["UCS2", "UTF16"]) {
                    codes = Codes::Utf16;
                } else if has(&["RKSJ"]) {
                    codes = Codes::Page(932);
                } else if has(&["GBK", "GB-", "GBpc"]) {
                    codes = Codes::Page(936);
                } else if has(&["KSC"]) {
                    codes = Codes::Page(949);
                } else if has(&["B5", "HKscs"]) {
                    codes = Codes::Page(950);
                }
            }
            Obj::Stream(s) => {
                let m = Map::new(&pdf.data(&s));
                glyphs = m.glyphs;
                if !m.lengths.is_empty() {
                    codes = Codes::Ranges(m.lengths);
                }
            }
            _ => {}
        }
        let below = pdf.get(d, b"DescendantFonts");
        let below = below.list().and_then(|l| pdf.solve(l.first()?).dict()).unwrap_or_default();
        let mut widths = Vec::new();
        let list = pdf.get(&below, b"W");
        let mut list = list.list().unwrap_or_default().iter().map(|o| pdf.solve(o));
        // "5 [500 600]" from 5 on, or "5 9 500" from 5 to 9
        while let (Some(from), Some(next)) = (list.next(), list.next()) {
            let from = from.num().unwrap_or(0.0) as u32;
            match next {
                Obj::List(l) => {
                    let each = l.iter().zip(from..).map(|(w, c)| (c, c, pdf.solve(w).num().unwrap_or(0.0) / 1000.0));
                    widths.extend(each);
                }
                to => {
                    let w = list.next().and_then(|w| w.num()).unwrap_or(0.0);
                    widths.push((from, to.num().unwrap_or(0.0) as u32, w / 1000.0));
                }
            }
        }
        widths.sort_by_key(|r| r.0);
        let width = pdf.get(&below, b"DW").num().unwrap_or(1000.0) / 1000.0;
        Font { codes, letters, table: Vec::new(), glyphs, widths, width }
    }

    /// Up to 256 letters with one byte each.
    fn small(pdf: &Pdf, d: &Dict, letters: Ranges<Vec<u16>>) -> Font {
        let encoding = pdf.get(d, b"Encoding");
        let about = pdf.get(d, b"FontDescriptor").dict().unwrap_or_default();
        let name = pdf.get(d, b"BaseFont");
        let name = String::from_utf8_lossy(name.name().unwrap_or_default()).into_owned();
        let changes = encoding.dict().unwrap_or_default();
        let base = match &encoding {
            Obj::Name(n) => Some(n.clone()),
            _ => pdf.get(&changes, b"BaseEncoding").name().map(<[u8]>::to_vec),
        };
        let type1 = pdf.get(d, b"Subtype").name() == Some(b"Type1");
        let upper: Vec<char> = match base.as_deref() {
            Some(b"MacRomanEncoding") => MAC.chars().collect(),
            None if type1 => [' '; 32].into_iter().chain(STANDARD.chars()).collect(),
            _ => (0x80..=0xFF).map(plain::windows).collect(),
        };
        let lower = (0..0x80u8).map(|b| if b < 0x20 { String::new() } else { (b as char).to_string() });
        let mut table: Vec<String> = lower.chain(upper.iter().map(|c| c.to_string())).collect();
        table.resize(256, String::new());
        if base.is_none() {
            if let Obj::Stream(s) = pdf.get(&about, b"FontFile") {
                built_in(&pdf.data(&s), &mut table);
            }
        }
        let mut at = 0usize;
        for o in pdf.get(&changes, b"Differences").list().unwrap_or_default() {
            match pdf.solve(o) {
                Obj::Num(n) => at = n as usize,
                Obj::Name(n) => {
                    if let Some(t) = table.get_mut(at) {
                        *t = glyph(&String::from_utf8_lossy(&n));
                    }
                    at = at.saturating_add(1);
                }
                _ => {}
            }
        }
        // a font drawn in the file itself has a scale of its own
        let matrix = pdf.get(d, b"FontMatrix");
        let scale = matrix.list().and_then(|m| m.first()?.num()).map_or(0.001, f64::abs);
        let first = pdf.get(d, b"FirstChar").num().unwrap_or(0.0) as u32;
        let mut widths: Ranges<f64> = Vec::new();
        if let Some(l) = pdf.get(d, b"Widths").list() {
            let each = l.iter().take(256).zip(first..).map(|(w, c)| (c, c, pdf.solve(w).num().unwrap_or(0.0) * scale));
            widths.extend(each);
        } else if !name.contains("Courier") {
            let known = if name.contains("Times") { &TIMES } else { &HELVETICA };
            widths.extend(known.iter().zip(0x20..).map(|(&w, c)| (c, c, w as f64 / 1000.0)));
        }
        let other = if name.contains("Courier") { 600.0 } else { 500.0 };
        let width = pdf.get(&about, b"MissingWidth").num().filter(|&w| w > 0.0).unwrap_or(other) / 1000.0;
        Font { codes: Codes::One, letters, table, glyphs: Vec::new(), widths, width }
    }

    /// Calls `f` for each letter of a text, with its width and if it is the code 32.
    pub fn each(&self, mut s: &[u8], f: &mut dyn FnMut(&str, f64, bool)) {
        let mut text = String::new();
        while !s.is_empty() {
            let n = match &self.codes {
                Codes::One => 1,
                Codes::Two | Codes::Utf16 => 2,
                Codes::Page(932) if matches!(s[0], 0xA0..=0xDF) => 1,
                Codes::Page(_) => 1 + (s[0] > 0x80) as usize,
                Codes::Ranges(r) => {
                    let fits = |n: usize| r.iter().any(|&(l, a, b)| l == n && a <= code(&s[..n]) && code(&s[..n]) <= b);
                    (1..=s.len().min(4)).find(|&n| fits(n)).unwrap_or(r[0].0)
                }
            };
            let (b, rest) = s.split_at(n.min(s.len()));
            s = rest;
            let code = code(b);
            text.clear();
            if let Some((more, units)) = look(&self.letters, code) {
                let last = units.len().saturating_sub(1);
                let add = |i| if i == last { more as u16 } else { 0 };
                let units = units.iter().enumerate().map(|(i, &u)| u.wrapping_add(add(i)));
                let letters = char::decode_utf16(units).flatten().filter(|&c| c != '\0' && c != '\u{FFFD}');
                text.extend(letters.map(private));
            }
            if text.is_empty() {
                match &self.codes {
                    Codes::One => text.push_str(&self.table[code as usize & 255]),
                    Codes::Utf16 => text.extend(char::from_u32(code)),
                    Codes::Page(p) => text = win::letters(*p, b),
                    _ => {}
                }
            }
            let glyph = look(&self.glyphs, code).map_or(code, |(more, g)| g.wrapping_add(more));
            let width = look(&self.widths, glyph).map_or(self.width, |(_, &w)| w);
            f(&text, width, b == [32]);
        }
    }
}

/// Symbol fonts of Windows have their letters in a range for private use, in the same order as ASCII.
fn private(c: char) -> char {
    match c as u32 {
        n @ 0xF020..=0xF07E => char::from_u32(n - 0xF000).unwrap_or(c),
        _ => c,
    }
}

/// Reads "dup 65 /A put" from the start of a Type 1 font, which old TeX files need.
fn built_in(b: &[u8], table: &mut [String]) {
    let mut l = Lex::new(b, 0, false);
    let mut last = [Obj::Null, Obj::Null];
    loop {
        match l.next() {
            Tok::Is(o) => {
                last.swap(0, 1);
                last[1] = o;
            }
            Tok::Word(b"put") => {
                if let [Obj::Num(n), Obj::Name(name)] = &last {
                    if let Some(t) = table.get_mut(*n as usize) {
                        *t = glyph(&String::from_utf8_lossy(name));
                    }
                }
            }
            Tok::Word(b"eexec") | Tok::End => return,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_glyph_names() {
        for (name, want) in [
            ("adieresis", "ä"),
            ("A", "A"),
            ("f_i", "fi"),
            ("uni00E400F6", "äö"),
            ("u1F600", "😀"),
            ("a.sc", "a"),
            ("afii10017", "А"),
            ("afii10097", "я"),
            ("g12", ""),
            ("Scaron", "Š"),
        ] {
            assert_eq!(glyph(name), want, "{name}");
        }
        assert_eq!((MAC.chars().count(), STANDARD.chars().count()), (128, 96));
    }

    #[test]
    fn reads_lists_of_codes() {
        let m = Map::new(
            b"1 begincodespacerange <00> <7F> <8000> <FFFF> endcodespacerange \
              2 beginbfchar <01> <0041> <02> <00660069> \
              endbfchar 2 beginbfrange <10> <12> <0061> <20> <21> [<0078> <0079>] endbfrange",
        );
        assert_eq!(m.lengths, [(1, 0, 0x7F), (2, 0x8000, 0xFFFF)]);
        let get = |c| look(&m.letters, c).map(|(more, u)| (more, String::from_utf16_lossy(u)));
        assert_eq!(get(1), Some((0, "A".into())));
        assert_eq!(get(2), Some((0, "fi".into())));
        assert_eq!(get(0x12), Some((2, "a".into())));
        assert_eq!(get(0x21), Some((0, "y".into())));
        assert_eq!(get(0x13), None);
    }
}
