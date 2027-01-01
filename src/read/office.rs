//! Word, Excel, PowerPoint, OpenDocument and EPUB: all are ZIP files with XML in them.

use super::markup::{self, attribute, Part, Parts};
use super::zip::{Item, Zip};
use super::{plain, Kind, Meta, Out, Source, Why, MOST};
use std::collections::HashMap;

/// A document with what may still be unpacked of it.
struct Pack<'a> {
    zip: Zip<'a>,
    left: usize,
}

impl Pack<'_> {
    fn read(&mut self, i: &Item) -> Result<String, Why> {
        let b = self.zip.unpack(i, self.left)?;
        self.left = self.left.saturating_sub(b.len());
        // nearly always it is UTF-8 without a mark at the start, and then the bytes are the text: no second copy
        if !b.starts_with(&[0xEF, 0xBB, 0xBF]) {
            return String::from_utf8(b).or_else(|e| Ok(plain::decode(e.as_bytes()).into_owned()));
        }
        Ok(plain::decode(&b).into_owned())
    }

    /// The files for which `pick` gives a place in the order.
    fn pick(&self, pick: impl Fn(&str) -> Option<u32>) -> Result<Vec<Item>, Why> {
        let mut v: Vec<(u32, Item)> = Vec::new();
        self.zip.each(&mut |i| {
            if let Some(n) = pick(&i.entry.name.to_lowercase()) {
                v.push((n, i));
            }
            v.len() < 100_000
        })?;
        v.sort_by_key(|(n, _)| *n);
        Ok(v.into_iter().map(|(_, i)| i).collect())
    }

    fn one(&mut self, name: &str) -> Result<Option<String>, Why> {
        match self.pick(|n| (n == name).then_some(0))?.first() {
            Some(i) => self.read(i).map(Some),
            None => Ok(None),
        }
    }
}

pub fn text(kind: Kind, src: Source, out: &mut Out) -> Result<(), Why> {
    let mut p = Pack { zip: Zip::open(src)?, left: MOST };
    let each = match kind {
        Kind::Epub => return epub(&mut p, out),
        Kind::Open => {
            if p.one("meta-inf\\manifest.xml")?.is_some_and(|m| m.contains("encryption-data")) {
                return Err(Why::Password);
            }
            open_document
        }
        _ => office,
    };
    let parts = p.pick(|n| place(kind, n))?;
    if parts.is_empty() {
        return Err(Why::Broken);
    }
    // a broken part doesn't hide the others
    let mut end = Ok(());
    for i in &parts {
        match p.read(i) {
            Ok(s) => each(&s, out),
            Err(Why::Broken) => end = Err(Why::Broken),
            Err(e) => return Err(e),
        }
        if out.stop {
            break;
        }
        out.gap('\n');
    }
    end
}

/// Which files hold text, and in which order.
fn place(kind: Kind, name: &str) -> Option<u32> {
    let (folder, file) = name.rsplit_once('\\').unwrap_or(("", name));
    let file = file.strip_suffix(".xml")?;
    let word = file.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = file[word.len()..].parse().unwrap_or(0).min(999_999);
    let group = match (kind, folder, word) {
        (Kind::Word, "word", "document") => 0,
        (Kind::Word, "word", "header" | "footer" | "footnotes" | "endnotes" | "comments") => 1,
        (Kind::Excel, "xl", "workbook") => 0,
        (Kind::Excel, "xl", "sharedstrings") => 1,
        (Kind::Excel, "xl\\worksheets", _) => 2,
        (Kind::Excel, "xl" | "xl\\comments" | "xl\\threadedcomments", "comments" | "threadedcomment" | "comment") => 3,
        (Kind::Excel, "xl\\drawings", "drawing") => 3,
        (Kind::Slides, "ppt\\slides", "slide") => 0,
        (Kind::Slides, "ppt\\notesslides", "notesslide") => 1,
        (Kind::Slides, "ppt\\comments", _) => 2,
        (Kind::Word | Kind::Excel | Kind::Slides, _, "data") if folder.ends_with("\\diagrams") => 3,
        (Kind::Open, "", "content") => 0,
        (Kind::Open, "", "styles") => 1,
        _ => return None,
    };
    Some(group * 1_000_000 + number)
}

/// Word, Excel and PowerPoint: all text stands in elements called "t", and numbers of a table in "v".
fn office(s: &str, out: &mut Out) {
    let (mut text, mut number, mut value) = (false, false, false);
    let mut skip: Option<&str> = None;
    for p in Parts::new(s) {
        if out.stop {
            return;
        }
        match p {
            Part::Close(n) if skip == Some(n) => skip = None,
            _ if skip.is_some() => {}
            Part::Text(t) if text || value => markup::unescape(t, out),
            Part::Raw(t) if text => out.push(t),
            Part::Open(name, more, ends) => match name {
                "t" => text = !ends,
                // cells with a text have its number here
                "c" => {
                    out.gap('\n');
                    number = !matches!(attribute(more, "t"), Some("s" | "b" | "e"));
                }
                "v" => value = number && !ends,
                "tab" | "br" | "cr" => out.gap(' '),
                "noBreakHyphen" => out.push("-"),
                // names of sheets
                "sheet" => {
                    if let Some(n) = attribute(more, "name") {
                        markup::unescape(n, out);
                        out.gap('\n');
                    }
                }
                // the same text again for old programs, and how Japanese text is spoken
                "Fallback" | "rPh" if !ends => skip = Some(name),
                _ => {}
            },
            Part::Close(name) => match name {
                "t" => text = false,
                "v" => value = false,
                "p" | "si" | "is" | "c" | "comment" | "text" => out.gap('\n'),
                _ => {}
            },
            _ => {}
        }
    }
}

/// Text stands in paragraphs and headings.
fn open_document(s: &str, out: &mut Out) {
    // text that was deleted but is kept to undo it, and numbers that are only right when printed
    const HIDDEN: [&str; 6] = ["tracked-changes", "page-number", "page-count", "sheet-name", "date", "time"];
    let mut depth = 0u32;
    let mut skip: Option<&str> = None;
    for p in Parts::new(s) {
        if out.stop {
            return;
        }
        match p {
            Part::Close(n) if skip == Some(n) => skip = None,
            _ if skip.is_some() => {}
            Part::Open(n, _, false) if HIDDEN.contains(&n) => skip = Some(n),
            Part::Text(t) if depth > 0 => markup::unescape(t, out),
            Part::Raw(t) if depth > 0 => out.push(t),
            Part::Open("p" | "h", _, ends) => {
                out.gap('\n');
                depth += !ends as u32;
            }
            Part::Close("p" | "h") => {
                out.gap('\n');
                depth = depth.saturating_sub(1);
            }
            Part::Open("s" | "tab" | "line-break", ..) => out.gap(' '),
            _ => {}
        }
    }
}

/// The path of the file that lists all others, and its contents.
fn package(p: &mut Pack) -> Result<(String, String), Why> {
    let c = p.one("meta-inf\\container.xml")?.ok_or(Why::Broken)?;
    let path = Parts::new(&c).find_map(|p| match p {
        Part::Open("rootfile", more, _) => attribute(more, "full-path").map(markup::plain),
        _ => None,
    });
    let path = path.ok_or(Why::Broken)?.replace('/', "\\").to_lowercase();
    let list = p.one(&path)?.ok_or(Why::Broken)?;
    Ok((path, list))
}

fn epub(p: &mut Pack, out: &mut Out) -> Result<(), Why> {
    let (path, list) = package(p)?;
    let folder = path.rsplit_once('\\').map_or("", |(f, _)| f);
    if let Some(e) = p.one("meta-inf\\encryption.xml")? {
        // fonts alone may be locked too, that doesn't matter
        let page = |v: &str| [".xhtml", ".html", ".htm", ".xml"].iter().any(|e| v.to_lowercase().ends_with(e));
        let locked = Parts::new(&e).any(|p| match p {
            Part::Open("CipherReference", more, _) => attribute(more, "URI").is_some_and(page),
            _ => false,
        });
        if locked {
            return Err(Why::Password);
        }
    }
    let mut files = HashMap::new();
    let mut order: HashMap<String, u32> = HashMap::new();
    for p in Parts::new(&list) {
        match p {
            Part::Open("item", more, _) => {
                let get = |n: &str| attribute(more, n).unwrap_or_default();
                if get("media-type").contains("html") {
                    files.insert(get("id"), join(folder, &markup::plain(get("href"))));
                }
            }
            Part::Open("itemref", more, _) => {
                if let Some(f) = attribute(more, "idref").and_then(|id| files.get(id)) {
                    let n = order.len() as u32;
                    order.entry(f.clone()).or_insert(n);
                }
            }
            _ => {}
        }
    }
    // files that are not in the reading order come last
    for f in files.into_values() {
        order.entry(f).or_insert(u32::MAX);
    }
    let pages = p.pick(|n| order.get(n).copied())?;
    if pages.is_empty() {
        return Err(Why::Broken);
    }
    for i in &pages {
        let s = p.read(i)?;
        markup::html(&s, out);
        if out.stop {
            break;
        }
        out.gap('\n');
    }
    Ok(())
}

/// Path of a file named in a list that is in `folder`, in lower case.
fn join(folder: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or_default();
    let mut b = Vec::new();
    let mut rest = href.as_bytes();
    while let Some((&c, more)) = rest.split_first() {
        let hex = more.get(..2).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(h) if c == b'%' => {
                b.push(h);
                rest = &more[2..];
            }
            _ => {
                b.push(c);
                rest = more;
            }
        }
    }
    let mut path: Vec<&str> = folder.split('\\').filter(|s| !s.is_empty()).collect();
    let href = String::from_utf8_lossy(&b);
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(path.pop()),
            s => path.push(s),
        }
    }
    path.join("\\").to_lowercase()
}

pub fn meta(kind: Kind, src: Source) -> Result<Meta, Why> {
    let mut p = Pack { zip: Zip::open(src)?, left: MOST };
    let list = match kind {
        Kind::Epub => Some(package(&mut p)?.1),
        Kind::Open => p.one("meta.xml")?,
        _ => p.one("docprops\\core.xml")?,
    };
    let list = list.unwrap_or_default();
    let mut m = Meta::default();
    let mut first = String::new();
    let mut parts = Parts::new(&list);
    while let Some(p) = parts.next() {
        let Part::Open(name @ ("title" | "creator" | "initial-creator"), _, false) = p else { continue };
        let Some(Part::Text(t)) = parts.next() else { continue };
        let t = markup::plain(t);
        match name {
            "title" if m.title.is_empty() => m.title = t,
            "initial-creator" => first = t,
            "creator" if m.author.is_empty() => m.author = t,
            "creator" => m.author = format!("{}; {t}", m.author),
            _ => {}
        }
        if m.author.len() > 10_000 {
            break;
        }
    }
    // who made it, not who changed it last
    if !first.is_empty() {
        m.author = first;
    }
    Ok(m)
}
