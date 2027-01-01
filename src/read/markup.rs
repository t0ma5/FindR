//! Takes the text out of HTML and XML.

use super::Out;

pub enum Part<'a> {
    /// Text as it is written, so with `&amp;` and the like.
    Text(&'a str),
    /// Text where `&` means itself.
    Raw(&'a str),
    /// Name without its prefix, attributes, and whether it ends at once.
    Open(&'a str, &'a str, bool),
    Close(&'a str),
}

/// Goes through the parts of a page. Each byte is looked at a few times at most, also in broken files.
pub struct Parts<'a> {
    s: &'a str,
    at: usize,
    /// Quotes that never end have been seen, so they are ignored from there on.
    plain: bool,
}

impl<'a> Parts<'a> {
    pub fn new(s: &'a str) -> Parts<'a> {
        Parts { s, at: 0, plain: false }
    }

    /// Everything up to `end`, which is stepped over. All that is left when there is no such end.
    fn until(&mut self, end: &str) -> &'a str {
        let rest = &self.s[self.at..];
        let n = rest.find(end);
        self.at += n.map_or(rest.len(), |n| n + end.len());
        &rest[..n.unwrap_or(rest.len())]
    }

    /// Steps over the contents of a script or style element.
    fn leave_out(&mut self, name: &str) {
        let b = self.s.as_bytes();
        while let Some(n) = self.s[self.at..].find("</") {
            self.at += n + 2;
            let end = b.get(self.at..self.at + name.len());
            if end.is_some_and(|e| e.eq_ignore_ascii_case(name.as_bytes())) {
                self.until(">");
                return;
            }
        }
        self.at = self.s.len();
    }

    /// The inside of a tag: a `>` between quotes doesn't end it.
    fn tag(&mut self) -> &'a str {
        let rest = &self.s[self.at..];
        if !self.plain {
            let mut quote = 0;
            for (i, &c) in rest.as_bytes().iter().enumerate() {
                match c {
                    b'>' if quote == 0 => {
                        self.at += i + 1;
                        return &rest[..i];
                    }
                    b'"' | b'\'' if quote == 0 => quote = c,
                    _ if c == quote => quote = 0,
                    _ => {}
                }
            }
            self.plain = true;
        }
        self.until(">")
    }
}

impl<'a> Iterator for Parts<'a> {
    type Item = Part<'a>;

    fn next(&mut self) -> Option<Part<'a>> {
        loop {
            let rest = &self.s[self.at..];
            if rest.is_empty() {
                return None;
            }
            let b = rest.as_bytes();
            let starts = |c: u8| c.is_ascii_alphabetic() || b"/!?_".contains(&c) || c >= 0x80;
            let tag = b[0] == b'<' && b.get(1).is_some_and(|&c| starts(c));
            if !tag {
                let from = (b[0] == b'<') as usize;
                let n = rest[from..].find('<').map_or(rest.len(), |n| n + from);
                self.at += n;
                return Some(Part::Text(&rest[..n]));
            }
            if rest.starts_with("<!--") {
                self.at += 4;
                self.until("-->");
            } else if rest.starts_with("<![CDATA[") {
                self.at += 9;
                return Some(Part::Raw(self.until("]]>")));
            } else if b[1] == b'!' || b[1] == b'?' {
                self.until(">");
            } else if b[1] == b'/' {
                self.at += 2;
                return Some(Part::Close(short(self.until(">").trim())));
            } else {
                self.at += 1;
                let t = self.tag();
                let (t, ends) = t.strip_suffix('/').map_or((t, false), |t| (t, true));
                let (name, more) = t.split_once(|c: char| c.is_ascii_whitespace()).unwrap_or((t, ""));
                return Some(Part::Open(short(name), more, ends));
            }
        }
    }
}

/// A name without its prefix.
fn short(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or_default()
}

/// Goes through attributes: name without prefix, and value as it is written.
pub fn attributes(mut s: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let (name, rest) = s.split_once('=')?;
        let name = short(name.trim().rsplit(|c: char| c.is_ascii_whitespace()).next().unwrap_or_default());
        let rest = rest.trim_start();
        let quote = rest.chars().next()?;
        let (value, rest) = if quote == '"' || quote == '\'' {
            rest[1..].split_once(quote).unwrap_or((&rest[1..], ""))
        } else {
            rest.split_once(|c: char| c.is_ascii_whitespace()).unwrap_or((rest, ""))
        };
        s = rest;
        Some((name, value))
    })
}

pub fn attribute<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    attributes(s).find(|(n, _)| *n == name).map(|(_, v)| v)
}

const LATIN: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg \
    plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute \
    Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve \
    Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde \
    auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc \
    otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml";

fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let n = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16),
            None => n.parse(),
        };
        return n.ok().and_then(char::from_u32);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "hellip" => '…',
        "bull" => '•',
        "euro" => '€',
        "trade" => '™',
        "OElig" => 'Œ',
        "oelig" => 'œ',
        "Scaron" => 'Š',
        "scaron" => 'š',
        "ensp" | "emsp" | "thinsp" => ' ',
        "zwnj" => '\u{200C}',
        _ => char::from_u32(0xA0 + LATIN.split_ascii_whitespace().position(|n| n == name)? as u32)?,
    })
}

/// Writes text with its entities replaced.
pub fn unescape(mut s: &str, out: &mut Out) {
    while let Some(n) = s.find('&') {
        out.push(&s[..n]);
        s = &s[n + 1..];
        let end = s.bytes().take(12).position(|c| c == b';');
        match end.and_then(|e| Some((e, entity(&s[..e])?))) {
            Some((e, c)) => {
                // the soft hyphen only says where a word may be broken
                if c != '\u{AD}' {
                    out.letter(c);
                }
                s = &s[e + 1..];
            }
            None => out.push("&"),
        }
    }
    out.push(s);
}

/// The same as a string, for short values.
pub fn plain(s: &str) -> String {
    let mut all = String::new();
    let mut tell = |s: &str| {
        all.push_str(s);
        true
    };
    let mut out = Out::new(1 << 16, &mut tell);
    unescape(s, &mut out);
    let _ = out.end(Ok(()));
    all.trim().to_string()
}

pub fn html(s: &str, out: &mut Out) {
    // these stand inside words, all others end one
    const INSIDE: &str = " a b i u em strong span font sub sup small big code tt mark abbr acronym s strike del ins \
        wbr q kbd var samp cite dfn bdi bdo ruby ";
    let gap = |name: &str, out: &mut Out| {
        // in small letters, without asking for memory for every tag
        let mut b = [0u8; 8];
        let small = b.get_mut(..name.len()).map(|b: &mut [u8]| {
            b.copy_from_slice(name.as_bytes());
            b.make_ascii_lowercase();
            &*b
        });
        if !small.and_then(|b: &[u8]| std::str::from_utf8(b).ok()).is_some_and(|n: &str| super::listed(INSIDE, n)) {
            out.gap('\n');
        }
    };
    let mut parts = Parts::new(s);
    while let Some(p) = parts.next() {
        match p {
            _ if out.stop => break,
            Part::Text(t) => unescape(t, out),
            Part::Raw(t) => out.push(t),
            Part::Open(name, more, ends) => {
                gap(name, out);
                if !ends && (name.eq_ignore_ascii_case("script") || name.eq_ignore_ascii_case("style")) {
                    parts.leave_out(name);
                }
                if name.eq_ignore_ascii_case("img") {
                    if let Some(alt) = attribute(more, "alt") {
                        unescape(alt, out);
                        out.gap(' ');
                    }
                }
            }
            Part::Close(name) => gap(name, out),
        }
    }
}

/// Text and the values of attributes, where many XML files keep what matters.
pub fn xml(s: &str, out: &mut Out) {
    for p in Parts::new(s) {
        match p {
            _ if out.stop => break,
            Part::Text(t) => unescape(t, out),
            Part::Raw(t) => out.push(t),
            Part::Open(_, more, _) => {
                out.gap('\n');
                for (_, value) in attributes(more) {
                    unescape(value, out);
                    out.gap(' ');
                }
            }
            Part::Close(_) => out.gap('\n'),
        }
    }
}
