//! Reads what is inside files: text in documents, names in archives, fields of music and photos.
//!
//! These files come from anywhere, so nothing written in them is believed: sizes are checked against what is really
//! there, unpacking stops at a limit, and broken files give an error and no panic.
//! Files are only read. Those that are not really on this PC (cloud files) are left alone.

mod archive;
mod font;
mod inflate;
mod markup;
mod office;
mod pdf;
mod plain;
mod rar;
mod rtf;
mod win;
mod zip;

use std::borrow::Cow;
use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;

/// A file or folder in an archive.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Path inside the archive, with \ between folders.
    pub name: String,
    pub size: u64,
    /// Unix seconds, 0 when unknown.
    pub mtime: u32,
    pub dir: bool,
}

/// Why a file could not be read.
#[derive(Debug)]
pub enum Why {
    Password,
    /// A PDF without any text, mostly scanned pages.
    NoText,
    Unsupported,
    TooLarge,
    Broken,
    Io(io::Error),
}

impl From<io::Error> for Why {
    fn from(e: io::Error) -> Why {
        Why::Io(e)
    }
}

impl From<inflate::Bad> for Why {
    fn from(b: inflate::Bad) -> Why {
        match b {
            inflate::Bad::Broken => Why::Broken,
            inflate::Bad::Large => Why::TooLarge,
        }
    }
}

/// What is known about a song, photo, video or document. Empty or 0 when unknown.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Meta {
    pub artist: String,
    pub album: String,
    pub title: String,
    pub genre: String,
    pub year: u32,
    pub camera: String,
    /// Unix seconds.
    pub taken: u32,
    /// Seconds.
    pub length: u32,
    pub author: String,
}

/// The most that one document may hold after unpacking.
const MOST: usize = 200 << 20;
/// PDF files are read whole, and scanned books are large.
const PDF_MOST: usize = 500 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Plain,
    Html,
    Xml,
    Word,
    Excel,
    Slides,
    Open,
    Epub,
    Rtf,
    Pdf,
    Old,
}

/// The ending of a file name in small letters. It needs no memory of its own: this is asked for every name that
/// a search finds.
#[derive(Clone, Copy)]
struct Ending([u8; 16], usize);

impl Ending {
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0[..self.1]).unwrap_or_default()
    }
}

fn ending(name: &str) -> Ending {
    let file = name.rsplit(['\\', '/']).next().unwrap_or_default();
    let e = file.rsplit_once('.').map_or("", |(_, e)| e);
    let mut b = [0u8; 16];
    // no ending that is known here is longer
    let Some(room) = b.get_mut(..e.len()) else { return Ending(b, 0) };
    room.copy_from_slice(e.as_bytes());
    room.make_ascii_lowercase();
    Ending(b, e.len())
}

/// If `word` is one of the words of `list`, which has a blank before and after each.
fn listed(list: &str, word: &str) -> bool {
    let mut b = [b' '; 18];
    if word.is_empty() || word.len() > 16 {
        return false;
    }
    b[1..word.len() + 1].copy_from_slice(word.as_bytes());
    std::str::from_utf8(&b[..word.len() + 2]).is_ok_and(|w| list.contains(w))
}

const PLAIN: &str = " txt text md markdown rst adoc org log csv tsv json jsonl json5 ini cfg conf config \
    properties env toml yaml yml reg inf nfo diz srt vtt ass ssa sub lrc cue m3u m3u8 pls tex bib sty diff patch \
    sql c h cc cpp cxx hh hpp hxx ino cs vb fs java kt kts scala groovy gradle go rs swift m mm d zig nim dart \
    js mjs cjs jsx ts tsx vue svelte css scss sass less php py pyw rb pl pm lua r jl hs ml ex exs erl clj lisp \
    el sh bash zsh fish bat cmd ps1 psm1 psd1 ahk au3 vbs asm s pas f90 cmake mk make proto graphql tf gitignore \
    gitattributes editorconfig dockerfile ics vcf eml ";
const XML: &str = " xml xsd xsl xslt svg rss atom opml kml gpx plist resx xaml csproj vbproj vcxproj props \
    targets fb2 ";

fn kind(name: &str) -> Option<Kind> {
    let e = ending(name);
    Some(match e.as_str() {
        "" => return None,
        "html" | "htm" | "xhtml" | "xht" => Kind::Html,
        "docx" | "docm" | "dotx" | "dotm" => Kind::Word,
        "xlsx" | "xlsm" | "xltx" | "xltm" => Kind::Excel,
        "pptx" | "pptm" | "ppsx" | "ppsm" | "potx" => Kind::Slides,
        "odt" | "ods" | "odp" | "odg" | "ott" | "ots" | "otp" => Kind::Open,
        "epub" => Kind::Epub,
        "rtf" => Kind::Rtf,
        "pdf" => Kind::Pdf,
        "doc" | "dot" | "xls" | "xlt" | "ppt" | "pps" => Kind::Old,
        e if listed(PLAIN, e) => Kind::Plain,
        e if listed(XML, e) => Kind::Xml,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Pack {
    Zip,
    Rar,
    Seven,
    /// Also when packed with something else.
    Tar,
    Cab,
    Iso,
}

/// The endings of all archives. Those in the second line count only behind ".tar", see `is_archive`.
pub const ARCHIVES: &[&str] = &[
    "zip", "cbz", "rar", "cbr", "7z", "cb7", "tar", "cbt", "tgz", "tbz", "tbz2", "txz", "tzst", "cab", "iso",
    "gz", "bz2", "xz", "zst",
];

fn pack(name: &str) -> Option<Pack> {
    Some(match ending(name).as_str() {
        "zip" | "cbz" => Pack::Zip,
        "rar" | "cbr" => Pack::Rar,
        "7z" | "cb7" => Pack::Seven,
        "tar" | "cbt" | "tgz" | "tbz" | "tbz2" | "txz" | "tzst" => Pack::Tar,
        "gz" | "bz2" | "xz" | "zst" if ending(name.rsplit_once('.')?.0).as_str() == "tar" => Pack::Tar,
        "cab" => Pack::Cab,
        "iso" => Pack::Iso,
        _ => return None,
    })
}

/// By the ending, like `ARCHIVES`. Office files are ZIP files too, but don't count.
pub fn is_archive(name: &str) -> bool {
    pack(name).is_some()
}

/// By the ending: files that `text` can try.
pub fn is_document(name: &str) -> bool {
    kind(name).is_some()
}

/// By the ending: files that `meta` can try.
pub fn has_meta(name: &str) -> bool {
    const MEDIA: &str = " mp3 m4a m4b aac flac wma wav ogg oga opus aif aiff mp4 m4v mov avi mkv webm wmv asf mpg mpeg \
        3gp 3g2 ts mts m2ts jpg jpeg jpe jfif tif tiff png heic heif avif webp dng cr2 cr3 nef nrw arw orf rw2 raf \
        pef srw ";
    let media = listed(MEDIA, ending(name).as_str());
    media || matches!(kind(name), Some(k) if !matches!(k, Kind::Plain | Kind::Html | Kind::Xml | Kind::Rtf))
}

thread_local! {
    /// Called between the parts of a long read.
    static BETWEEN_READS: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
}

/// Sets what this thread calls while it reads a file from the disk. A large file on a slow drive takes its time, and
/// whoever watches must not take that for a file that hangs.
pub fn while_reading(f: Option<Box<dyn Fn()>>) {
    BETWEEN_READS.with(|b| *b.borrow_mut() = f);
}

/// Where the bytes come from: a file on the disk, or something already unpacked.
#[derive(Clone, Copy)]
enum Source<'a> {
    File(&'a File),
    Bytes(&'a [u8]),
}

impl<'a> Source<'a> {
    fn len(&self) -> Result<u64, Why> {
        Ok(match self {
            Source::File(f) => f.metadata()?.len(),
            Source::Bytes(b) => b.len() as u64,
        })
    }

    /// Fills `buf` as far as there is something. Gives the number of bytes.
    fn read_at(&self, at: u64, buf: &mut [u8]) -> Result<usize, Why> {
        match self {
            Source::File(f) => {
                const PART: usize = 4 << 20;
                let mut n = 0;
                while n < buf.len() {
                    let Some(from) = at.checked_add(n as u64) else { break };
                    let end = buf.len().min(n + PART);
                    match f.seek_read(&mut buf[n..end], from) {
                        Ok(0) => break,
                        Ok(k) => {
                            n += k;
                            if n < buf.len() {
                                BETWEEN_READS.with(|b| b.borrow().iter().for_each(|f| f()));
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                Ok(n)
            }
            Source::Bytes(b) => {
                let b = usize::try_from(at).ok().and_then(|at| b.get(at..)).unwrap_or_default();
                let n = b.len().min(buf.len());
                buf[..n].copy_from_slice(&b[..n]);
                Ok(n)
            }
        }
    }

    /// `len` bytes, or Broken when there are fewer.
    fn part(&self, at: u64, len: usize) -> Result<Vec<u8>, Why> {
        let Some(end) = at.checked_add(len as u64) else { return Err(Why::Broken) };
        // Asking how long the file is costs a call to Windows, and archives are read in many small parts. So it is
        // asked only before a lot of memory is taken; for the others the read itself shows that something is missing.
        if len > 1 << 20 && self.len().map_or(true, |l| end > l) {
            return Err(Why::Broken);
        }
        let mut v = vec![0; len];
        if self.read_at(at, &mut v)? < len {
            return Err(Why::Broken);
        }
        Ok(v)
    }

    fn all(&self, most: usize) -> Result<Cow<'a, [u8]>, Why> {
        if self.len()? > most as u64 {
            return Err(Why::TooLarge);
        }
        Ok(match self {
            Source::File(_) => Cow::Owned(self.part(0, self.len()? as usize)?),
            Source::Bytes(b) => Cow::Borrowed(b),
        })
    }
}

/// Looks at small parts of a source and reads it in bigger ones.
struct Window<'a> {
    src: Source<'a>,
    step: usize,
    from: u64,
    buf: Vec<u8>,
}

impl<'a> Window<'a> {
    fn new(src: Source<'a>, step: usize) -> Window<'a> {
        Window { src, step, from: 0, buf: Vec::new() }
    }

    /// `n` bytes, or None behind the end.
    fn get(&mut self, at: u64, n: usize) -> Result<Option<&[u8]>, Why> {
        let inside = |w: &Window| {
            let from = usize::try_from(at.checked_sub(w.from)?).ok()?;
            (w.buf.len().checked_sub(from)? >= n).then_some(from)
        };
        if inside(self).is_none() {
            self.buf.resize(self.step.max(n), 0);
            let got = self.src.read_at(at, &mut self.buf)?;
            self.buf.truncate(got);
            self.from = at;
        }
        Ok(inside(self).map(|from| &self.buf[from..from + n]))
    }
}

const PIECE: usize = 64 << 10;
/// A "word" longer than this is cut after all.
const WORD: usize = 1 << 20;

/// Collects text and passes it on in pieces that end between words.
struct Out<'a> {
    buf: String,
    tell: &'a mut dyn FnMut(&str) -> bool,
    /// Pass on when `buf` is this long.
    full: usize,
    left: usize,
    /// Nobody wants more, so reading can end.
    stop: bool,
    large: bool,
    any: bool,
}

impl<'a> Out<'a> {
    fn new(most: usize, tell: &'a mut dyn FnMut(&str) -> bool) -> Out<'a> {
        Out { buf: String::new(), tell, full: PIECE, left: most, stop: false, large: false, any: false }
    }

    fn push(&mut self, s: &str) {
        if self.stop {
            return;
        }
        if s.len() > self.left {
            (self.stop, self.large) = (true, true);
            return;
        }
        self.left -= s.len();
        self.buf.push_str(s);
        if self.buf.len() >= self.full {
            self.pass();
        }
    }

    fn letter(&mut self, c: char) {
        self.push(c.encode_utf8(&mut [0; 4]));
    }

    /// Ends the word, once.
    fn gap(&mut self, c: char) {
        if self.buf.ends_with(|c: char| !c.is_whitespace()) {
            self.letter(c);
        }
    }

    fn pass(&mut self) {
        let end = |(i, c): (usize, char)| i + c.len_utf8();
        let cut = match self.buf.char_indices().rev().find(|(_, c)| c.is_whitespace()).map(end) {
            Some(cut) => cut,
            None if self.buf.len() < WORD => {
                self.full = self.buf.len() * 2;
                return;
            }
            None => self.buf.char_indices().rev().find(|(_, c)| !c.is_alphanumeric()).map_or(self.buf.len(), end),
        };
        self.send(cut);
    }

    fn send(&mut self, cut: usize) {
        let piece = &self.buf[..cut];
        if piece.chars().any(|c| !c.is_whitespace()) {
            self.any = true;
            self.stop |= !(self.tell)(piece);
        }
        self.buf.drain(..cut);
        self.full = PIECE.max(self.buf.len() * 2);
    }

    /// Passes on the rest. Gives the error of the reader, or if more is wanted.
    fn end(mut self, r: Result<(), Why>) -> Result<bool, Why> {
        if self.stop && !self.large {
            return Ok(false);
        }
        self.stop = false;
        self.send(self.buf.len());
        match r {
            _ if self.stop => Ok(false),
            _ if self.large => Err(Why::TooLarge),
            r => r.map(|_| true),
        }
    }
}

const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

/// Reads one document of any kind.
fn document(kind: Kind, src: Source, out: &mut Out) -> Result<(), Why> {
    if kind == Kind::Plain {
        return plain::stream(src, out);
    }
    let mut head = [0; 8];
    let n = src.read_at(0, &mut head)?;
    let head = &head[..n];
    if head.is_empty() {
        return Ok(());
    }
    let zipped = matches!(kind, Kind::Word | Kind::Excel | Kind::Slides | Kind::Open | Kind::Epub);
    // new Office files with a password are packed in the old format
    if zipped && head == OLE {
        return Err(Why::Password);
    }
    match kind {
        Kind::Plain => unreachable!("done above"),
        Kind::Html | Kind::Xml => {
            let all = src.all(MOST)?;
            let s = plain::decode(&all);
            if kind == Kind::Html { markup::html(&s, out) } else { markup::xml(&s, out) }
            Ok(())
        }
        Kind::Rtf => rtf::text(&src.all(MOST)?, out),
        Kind::Pdf => {
            let b = src.all(PDF_MOST)?;
            match pdf::text(&b, out) {
                Err(Why::Password) => win::locked_pdf(&b, out),
                r => r,
            }
        }
        // many programs write web pages or RTF and call them .doc or .xls
        Kind::Old if head == OLE => win::old_office(&src.all(MOST)?, out),
        Kind::Old if head.starts_with(b"{\\rtf") => document(Kind::Rtf, src, out),
        Kind::Old if head.starts_with(b"<") || head.starts_with(b"\xEF\xBB\xBF<") => document(Kind::Html, src, out),
        Kind::Old => Err(Why::Unsupported),
        _ => office::text(kind, src, out),
    }
}

/// What it really is. Comic books often have the wrong ending.
fn real(pack: Pack, src: Source) -> Result<Pack, Why> {
    let mut head = [0; 6];
    src.read_at(0, &mut head)?;
    Ok(match &head {
        b"Rar!\x1A\x07" => Pack::Rar,
        b"7z\xBC\xAF\x27\x1C" => Pack::Seven,
        h if h.starts_with(b"PK\x03\x04") => Pack::Zip,
        _ => pack,
    })
}

/// Names, sizes and dates in an archive, in its own order. `tell` gives false to stop.
/// A packed tar has to be unpacked for that, as a whole.
pub fn names(path: &str, tell: &mut dyn FnMut(Entry) -> bool) -> Result<(), Why> {
    let pack = pack(path).ok_or(Why::Unsupported)?;
    let file = win::open(path)?;
    list(pack, Source::File(&file), tell)
}

fn list(pack: Pack, src: Source, tell: &mut dyn FnMut(Entry) -> bool) -> Result<(), Why> {
    match real(pack, src)? {
        Pack::Zip => zip::Zip::open(src)?.each(&mut |i| tell(i.entry)),
        Pack::Rar => rar::names(src, tell),
        p => archive::each(p, src, &mut |e, _| Ok(tell(e))),
    }
}

/// The text of a document, in pieces and in order. A piece ends between two words, `tell` gives false to stop.
/// An error can also come after some text.
pub fn text(path: &str, tell: &mut dyn FnMut(&str) -> bool) -> Result<(), Why> {
    let kind = kind(path).ok_or(Why::Unsupported)?;
    let file = win::open(path)?;
    let mut out = Out::new(if kind == Kind::Plain { usize::MAX } else { MOST }, tell);
    let r = document(kind, Source::File(&file), &mut out);
    out.end(r).map(|_| ())
}

/// The text of documents in an archive. Archives in archives are not opened. `want` picks the files, `tell` gets their
/// text in pieces, or why there is none, and gives false to end everything.
pub fn texts_in(
    path: &str,
    want: &dyn Fn(&Entry) -> bool,
    tell: &mut dyn FnMut(&Entry, Result<&str, Why>) -> bool,
) -> Result<(), Why> {
    let pack = pack(path).ok_or(Why::Unsupported)?;
    let file = win::open(path)?;
    inside(pack, Source::File(&file), want, tell)
}

/// The most that all files of an archive may hold together. A small one can't have gigabytes in it, unless it is made
/// to do harm.
fn most_inside(len: u64) -> u64 {
    len.saturating_mul(50).saturating_add(1 << 30)
}

fn inside(
    pack: Pack,
    src: Source,
    want: &dyn Fn(&Entry) -> bool,
    tell: &mut dyn FnMut(&Entry, Result<&str, Why>) -> bool,
) -> Result<(), Why> {
    let want = |e: &Entry| !e.dir && is_document(&e.name) && want(e);
    let mut left = most_inside(src.len()?);
    let mut one = |e: &Entry, data: Result<Vec<u8>, Why>| {
        let r = data.and_then(|d| {
            left = left.saturating_sub(d.len() as u64);
            let mut piece = |s: &str| tell(e, Ok(s));
            let mut out = Out::new(MOST, &mut piece);
            let r = document(kind(&e.name).ok_or(Why::Unsupported)?, Source::Bytes(&d), &mut out);
            out.end(r)
        });
        // it said to be smaller than it is, so much was unpacked for nothing
        if matches!(r, Err(Why::TooLarge)) && e.size <= MOST as u64 {
            left = left.saturating_sub(MOST as u64);
        }
        let go = r.unwrap_or_else(|why| tell(e, Err(why)));
        if left == 0 { Err(Why::TooLarge) } else { Ok(go) }
    };
    let pack = real(pack, src)?;
    if pack != Pack::Zip {
        return archive::each(pack, src, &mut |e, unpack| if want(&e) { one(&e, unpack()) } else { Ok(true) });
    }
    let z = zip::Zip::open(src)?;
    let mut end = Ok(());
    z.each(&mut |i| {
        if !want(&i.entry) {
            return true;
        }
        match one(&i.entry, z.unpack(&i, MOST)) {
            Ok(go) => go,
            Err(e) => {
                end = Err(e);
                false
            }
        }
    })?;
    end
}

/// What makes a file the same as another one.
#[derive(Clone, Debug, PartialEq)]
pub struct Print {
    /// SHA-256 of what was read of it.
    pub digest: [u8; 32],
    pub size: u64,
    /// The drive and the number on it, for files with several names and folders that can be reached on several ways.
    /// The number is 0 when it is not known.
    pub file: (u32, u64),
}

/// So much is the beginning of a file.
pub const START: u64 = 64 << 10;

/// The fingerprint of a file, or of its beginning. `go` is asked between two parts. None when it says no.
pub fn print(path: &str, whole: bool, go: &dyn Fn() -> bool) -> Result<Option<Print>, Why> {
    let file = win::open(path)?;
    let (size, number) = win::identity(&file)?;
    let src = Source::File(&file);
    let most = if whole { u64::MAX } else { START };
    let mut buf = vec![0; (1 << 20).min(size.min(most).max(1) as usize)];
    let mut sum = win::Sha256::new()?;
    let mut at = 0;
    while at < most {
        if !go() {
            return Ok(None);
        }
        let n = buf.len().min((most - at).min(1 << 20) as usize);
        let n = src.read_at(at, &mut buf[..n])?;
        if n == 0 {
            break;
        }
        sum.add(&buf[..n])?;
        at += n as u64;
    }
    // it grew or shrank meanwhile: the fingerprint belongs to no size
    if at != size.min(most) {
        return Err(Why::Broken);
    }
    Ok(Some(Print { digest: sum.end()?, size, file: number }))
}

/// Fields of music, photos, videos and documents.
pub fn meta(path: &str) -> Result<Meta, Why> {
    let file = win::open(path)?;
    let src = Source::File(&file);
    match kind(path) {
        // Windows knows nothing about these, unless a program for them has added it, and is much slower
        Some(Kind::Pdf) => pdf::meta(&src.all(PDF_MOST)?),
        Some(k @ (Kind::Word | Kind::Excel | Kind::Slides | Kind::Open | Kind::Epub)) => office::meta(k, src),
        _ if has_meta(path) => win::meta(path),
        _ => Err(Why::Unsupported),
    }
}

#[cfg(test)]
mod tests;
