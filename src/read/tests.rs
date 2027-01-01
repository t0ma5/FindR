//! Small files of every type, made here.

use super::*;

/// A ZIP file with everything stored as it is.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut b, mut list) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let (at, n) = (b.len() as u32, (data.len() as u32).to_le_bytes());
        // date 1 June 2020, 12:00
        let same = [&[0; 8][..], &[0, 0x60, 0xC1, 0x50], &[0; 4], &n, &n, &[name.len() as u8, 0, 0, 0]].concat();
        b.extend([b"PK\x03\x04", &same[2..], name.as_bytes(), data].concat());
        list.extend([b"PK\x01\x02", &same[..], &[0; 10], &at.to_le_bytes(), name.as_bytes()].concat());
    }
    let (at, len, n) = (b.len() as u32, list.len() as u32, files.len() as u8);
    b.extend(list);
    b.extend([b"PK\x05\x06\0\0\0\0", &[n, 0, n, 0][..], &len.to_le_bytes(), &at.to_le_bytes(), &[0, 0]].concat());
    b
}

fn read(name: &str, b: &[u8]) -> Result<String, String> {
    let mut all = String::new();
    let mut tell = |s: &str| {
        all.push_str(s);
        true
    };
    let mut out = Out::new(MOST, &mut tell);
    let r = document(kind(name).unwrap(), Source::Bytes(b), &mut out);
    out.end(r).map_err(|e| format!("{e:?}"))?;
    Ok(all.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn ok(s: &str) -> Result<String, String> {
    Ok(s.to_string())
}

fn entries(name: &str, b: &[u8]) -> Result<Vec<Entry>, String> {
    let mut v = Vec::new();
    list(pack(name).unwrap(), Source::Bytes(b), &mut |e| {
        v.push(e);
        true
    })
    .map_err(|e| format!("{e:?}"))?;
    Ok(v)
}

fn word(text: &str) -> Vec<u8> {
    zip(&[("word/document.xml", format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>").as_bytes())])
}

const FONT: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";

/// A PDF with one page. The list of objects is left out, so they must be looked for.
fn pdf(code: &str, font: &str, more: &str) -> Vec<u8> {
    format!(
        "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] >> endobj\n\
         3 0 obj << /Type /Page /Contents 4 0 R /Resources \
         << /Font << /F 5 0 R >> /XObject << /X 6 0 R >> >> >> endobj\n\
         4 0 obj << /Length 7 0 R >>\nstream\n{code}\nendstream endobj\n5 0 obj {font} endobj\n{more}\n\
         trailer << /Root 1 0 R >>"
    )
    .into_bytes()
}

#[test]
fn endings() {
    assert!(is_archive(r"C:\a\b.ZIP") && is_archive("x.cbr") && !is_archive("x.docx") && !is_archive("zip"));
    assert!(is_archive("a.7z") && is_archive("a.b.TAR.gz") && is_archive("a.tgz") && !is_archive("a.gz"));
    assert!(ARCHIVES.iter().all(|e| is_archive(&format!("a.tar.{e}"))));
    assert!(is_document("a.TXT") && is_document("a.b.pdf") && !is_document("a.exe") && !is_document(r"a.txt\b"));
    assert!(has_meta("a.mp3") && has_meta("a.docx") && !has_meta("a.txt") && !has_meta("a"));
}

#[test]
fn plain_text() {
    assert_eq!(read("a.txt", "\u{FEFF}café".as_bytes()), ok("café"));
    assert_eq!(read("a.txt", b"caf\xE9 \x93x\x94 \x80"), ok("café “x” €"));
    assert_eq!(read("a.txt", b"\xFF\xFEc\0\xE9\0"), ok("cé"));
    assert_eq!(read("a.txt", b"\xFE\xFF\0c\0\xE9"), ok("cé"));
    assert_eq!(read("a.txt", b""), ok(""));
}

#[test]
fn pieces_end_between_words() {
    // letters of two bytes, so that some lie on the border of two parts
    for extra in 0..3 {
        let text = "x".repeat(extra) + &"größe ähm ".repeat(100_000);
        let mut all = Vec::new();
        let mut tell = |s: &str| {
            all.push(s.to_string());
            true
        };
        let mut out = Out::new(usize::MAX, &mut tell);
        plain::stream(Source::Bytes(text.as_bytes()), &mut out).unwrap();
        out.end(Ok(())).unwrap();
        assert!(all.len() > 3 && all.iter().all(|p| p.ends_with(' ')));
        assert_eq!(all.concat(), text);
    }
}

#[test]
fn stops_when_told() {
    let text = "word ".repeat(200_000);
    let mut n = 0;
    let mut tell = |_: &str| {
        n += 1;
        false
    };
    let mut out = Out::new(MOST, &mut tell);
    let r = plain::stream(Source::Bytes(text.as_bytes()), &mut out);
    assert!(matches!(out.end(r), Ok(false)));
    assert_eq!(n, 1);
    let z = zip(&[("a.txt", b"one"), ("b.txt", b"two")]);
    n = 0;
    inside(Pack::Zip, Source::Bytes(&z), &|_| true, &mut |_, _| {
        n += 1;
        false
    })
    .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn pages_and_xml() {
    let page = "<html><style>a{}</style><p title='a>b'>zeb<b>ra</b>&nbsp;&auml;&#8364;&amp;&x;\
        <script>if (a<b) {}</script><td>1<td>2";
    assert_eq!(read("a.html", page.as_bytes()), ok("zebra ä€&&x; 1 2"));
    assert_eq!(read("a.xml", b"<a b='one'><!-- no --><c>two</c><![CDATA[3 < 4]]></a>"), ok("one two 3 < 4"));
    // quotes and comments that never end
    assert_eq!(read("a.html", b"<p a=\"x>one</p> two"), ok("one two"));
    assert_eq!(read("a.html", b"one<!-- two"), ok("one"));
}

#[test]
fn rich_text() {
    let t = br"{\rtf1\ansi{\fonttbl{\f0 Arial;}{\f1\fcharset204 A;}}{\info hidden}
        zeb{\b ra} caf\'e9\par \u8364?\{x\}{\f1\'ef\'f0}{\*\x no}}";
    assert_eq!(read("a.rtf", t), ok("zebra café €{x}пр"));
    assert_eq!(read("a.doc", t), ok("zebra café €{x}пр"));
}

#[test]
fn office_files() {
    let w = "<w:p><w:r><w:t>zeb</w:t></w:r><w:r><w:t>ra</w:t></w:r><w:tab/>\
        <w:t>a&amp;b</w:t><w:instrText>no</w:instrText></w:p>";
    assert_eq!(read("a.docx", &zip(&[("word/document.xml", w.as_bytes())])), ok("zebra a&b"));
    let x = zip(&[
        ("xl/worksheets/sheet1.xml", b"<c t='s'><v>0</v></c><c><v>12.5</v></c><c t='inlineStr'><is><t>in</t></is></c>"),
        ("xl/sharedStrings.xml", b"<si><r><t>zeb</t></r><r><t>ra</t></r></si><si><t>two</t></si>"),
    ]);
    assert_eq!(read("a.xlsx", &x), ok("zebra two 12.5 in"));
    let p = zip(&[("ppt/slides/slide10.xml", b"<a:t>ten</a:t>"), ("ppt/slides/slide9.xml", b"<a:t>nine</a:t>")]);
    assert_eq!(read("a.pptx", &p), ok("nine ten"));
    let o = b"<office:text><text:tracked-changes><text:p>no</text:p></text:tracked-changes>\
        <text:p>zeb<text:span>ra</text:span>\
        <text:s/>x</text:p>no</office:text>";
    assert_eq!(read("a.odt", &zip(&[("content.xml", o)])), ok("zebra x"));
    assert_eq!(read("a.docx", &[OLE, b"12345678"].concat()), Err("Password".into()));
    let locked = zip(&[("META-INF/manifest.xml", b"<encryption-data/>"), ("content.xml", b"??")]);
    assert_eq!(read("a.ods", &locked), Err("Password".into()));
}

#[test]
fn books() {
    let b = zip(&[
        ("META-INF/container.xml", b"<rootfile full-path='O/b.opf'/>"),
        (
            "O/b.opf",
            b"<dc:title>T &amp; t</dc:title><dc:creator>Ann</dc:creator>\
              <item id='1' href='x%20y.html' media-type='text/html'/>\
              <item id='2' href='../z.html' media-type='text/html'/><itemref idref='2'/><itemref idref='1'/>",
        ),
        ("O/x y.html", b"<p>second"),
        ("z.html", b"<p>first"),
    ]);
    assert_eq!(read("a.epub", &b), ok("first second"));
    let m = office::meta(Kind::Epub, Source::Bytes(&b)).unwrap();
    assert_eq!((m.title.as_str(), m.author.as_str()), ("T & t", "Ann"));
}

#[test]
fn pdf_files() {
    let words = "BT /F 10 Tf (quiet ze) Tj (bra) Tj 60 0 Td [(cross) -20 (ing) -300 (x)] TJ 0 -12 Td (caf\\351) Tj ET";
    assert_eq!(read("a.pdf", &pdf(words, FONT, "")), ok("quiet zebra crossing x café"));
    let names = "<< /Subtype /Type1 /Encoding << /Differences [65 /z /e /b /r /a /adieresis] >> >>";
    assert_eq!(read("a.pdf", &pdf("BT /F 9 Tf (ABCDEF) Tj ET", names, "")), ok("zebraä"));
    let big = "<< /Subtype /Type0 /Encoding /Identity-H /ToUnicode 6 0 R /DescendantFonts [<< /DW 500 >>] >>";
    let map = "6 0 obj << >> stream\n1 beginbfrange <0001> <0003> <0061> endbfrange\nendstream endobj";
    assert_eq!(read("a.pdf", &pdf("BT /F 9 Tf <000300020001> Tj ET", big, map)), ok("cba"));
    // a form that draws itself
    let form = "6 0 obj << /Subtype /Form >> stream\nBT /F 9 Tf (in) Tj ET /X Do\nendstream endobj";
    assert_eq!(read("a.pdf", &pdf("/X Do", FONT, form)), ok("in"));
    assert_eq!(read("a.pdf", &pdf("/Im Do", FONT, "")), Err("NoText".into()));
    assert_eq!(read("a.pdf", b"%PDF-1.4 nothing"), Err("Broken".into()));
    let info = "8 0 obj << /Title (T) /Author <FEFF00E4> >> endobj trailer << /Info 8 0 R >>";
    let m = pdf::meta(&pdf("", FONT, info)).unwrap();
    assert_eq!((m.title.as_str(), m.author.as_str()), ("T", "ä"));
}

#[test]
fn names_in_zip() {
    let z = zip(&[("a/", b""), ("a/ä.txt", b"hello"), ("b.bin", b"")]);
    let e = entries("x.zip", &z).unwrap();
    let all: Vec<_> = e.iter().map(|e| (e.name.as_str(), e.size, e.dir)).collect();
    assert_eq!(all, [("a", 0, true), (r"a\ä.txt", 5, false), ("b.bin", 0, false)]);
    // local time, so the day before and after are right as well
    assert!(e[0].mtime.abs_diff(1_591_012_800) <= 14 * 3600, "{}", e[0].mtime);
    // something in front, and a comment at the end
    let front = [b"MZ program", &z[..z.len() - 2], b"\x02\0hi"].concat();
    assert_eq!(entries("x.zip", &front).unwrap(), e);
    // letters of DOS
    let mut dos = zip(&[("x??.txt", b"")]);
    while let Some(i) = dos.windows(2).position(|w| w == b"??") {
        dos[i..i + 2].copy_from_slice(b"\x84\x81");
    }
    assert_eq!(entries("x.zip", &dos).unwrap()[0].name, "xäü.txt");
    assert!(entries("x.zip", &z[..z.len() - 30]).is_err());
}

#[test]
fn documents_in_zip() {
    let two = word("two");
    let z = zip(&[("a.txt", b"one"), ("no.exe", b"MZ"), ("b/c.docx", &two), ("bad.docx", b"??"), ("skip.txt", b"x")]);
    let mut all = Vec::new();
    inside(Pack::Zip, Source::Bytes(&z), &|e| e.name != "skip.txt", &mut |e, r| {
        all.push(format!("{}: {:?}", e.name, r.map(str::trim)));
        true
    })
    .unwrap();
    assert_eq!(all, ["a.txt: Ok(\"one\")", r#"b\c.docx: Ok("two")"#, "bad.docx: Err(Broken)"]);
}

/// The start of a RAR 5 file with one folder and one file.
const RAR5: &[u8] = b"Rar!\x1A\x07\x01\x00\0\0\0\0\x03\x01\0\0\
    \0\0\0\0\x0E\x02\0\x03\0\x10\0\0\x5E\x5F\0\0\x01a\0\
    \0\0\0\0\x0C\x02\x02\x05\0\x05\x20\0\0\x03a/b\
    hello\0\0\0\0\x03\x05\0\0";

#[test]
fn names_in_rar() {
    let e = entries("x.rar", RAR5).unwrap();
    let all: Vec<_> = e.iter().map(|e| (e.name.as_str(), e.size, e.mtime, e.dir)).collect();
    assert_eq!(all, [("a", 0, 0x5F5E_0000, true), (r"a\b", 5, 0, false)]);
    let head = |kind: u8, flags: u16, len: u16| [&[0, 0, kind][..], &flags.to_le_bytes(), &len.to_le_bytes()].concat();
    let name = b"x_\0\0\xA0x\0\xE4\0";
    let about = [5, 0, 0, 0, 5, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0x60, 0xC1, 0x50, 29, 0x30, 9, 0, 0, 0, 0, 0];
    let file = [&head(0x74, 0x8200, 41)[..], &about, name, b"hello"].concat();
    let old = [b"Rar!\x1A\x07\x00", &head(0x73, 0, 13)[..], &[0; 6], &file, &head(0x7B, 0, 7)].concat();
    let e = entries("x.rar", &old).unwrap();
    assert_eq!((e.len(), e[0].name.as_str(), e[0].size, e[0].dir), (1, "xä", 5, false));
    let locked = [b"Rar!\x1A\x07\x00", &head(0x73, 0x80, 13)[..], &[0; 20]].concat();
    assert_eq!(entries("x.rar", &locked), Err("Password".into()));
}

/// A tar with files only.
fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut b = Vec::new();
    for (name, data) in files {
        let mut h = [0u8; 512];
        let mut put = |at: usize, s: &[u8]| h[at..at + s.len()].copy_from_slice(s);
        put(0, name.as_bytes());
        put(100, b"0000644\0");
        put(124, format!("{:011o}\0{:011o}\0", data.len(), 1_600_000_000).as_bytes());
        put(148, b"        0");
        put(257, b"ustar\x0000");
        let sum: u32 = h.iter().map(|&b| b as u32).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        b.extend(h);
        b.extend(*data);
        b.resize(b.len().next_multiple_of(512), 0);
    }
    b.resize(b.len() + 1024, 0);
    b
}

#[test]
fn other_archives() {
    let t = tar(&[("./a/b.txt", b"one"), ("a/c.docx", &word("two")), ("ä.txt", b"three")]);
    let e = match entries("x.tar", &t) {
        // a Windows without the library
        Err(e) if e == "Unsupported" => return,
        e => e.unwrap(),
    };
    let all: Vec<_> = e.iter().map(|e| (e.name.as_str(), e.size, e.mtime, e.dir)).collect();
    let size = word("two").len() as u64;
    let date = 1_600_000_000;
    assert_eq!(all, [(r"a\b.txt", 3, date, false), (r"a\c.docx", size, date, false), ("ä.txt", 5, date, false)]);
    let mut all = Vec::new();
    inside(Pack::Tar, Source::Bytes(&t), &|e| e.size != 3, &mut |e, r| {
        all.push(format!("{}: {}", e.name, r.unwrap().trim()));
        true
    })
    .unwrap();
    assert_eq!(all, [r"a\c.docx: two", "ä.txt: three"]);
    let mut n = 0;
    list(Pack::Tar, Source::Bytes(&t), &mut |_| {
        n += 1;
        false
    })
    .unwrap();
    assert_eq!(n, 1);
    for name in ["x.7z", "x.cab", "x.iso", "x.tar"] {
        assert!(entries(name, b"no such thing").is_err(), "{name}");
    }
}

#[test]
fn opens_only_what_is_there() {
    assert!(matches!(text(r"C:\no such folder\a.txt", &mut |_| true), Err(Why::Io(_))));
    let dir = std::env::temp_dir().join(format!("findr-read-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("a.txt").to_string_lossy().into_owned();
    std::fs::write(&f, "hello").unwrap();
    let mut all = String::new();
    text(&f, &mut |s| {
        all += s;
        true
    })
    .unwrap();
    assert_eq!(all, "hello");
    // marked as offline: reading it would fetch it
    const OFFLINE: u32 = 0x1000;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileAttributesW(path: *const u16, attributes: u32) -> i32;
    }
    assert_ne!(unsafe { SetFileAttributesW(crate::sys::wide(&f).as_ptr(), OFFLINE) }, 0);
    assert!(matches!(text(&f, &mut |_| true), Err(Why::Unsupported)));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Random numbers that are the same each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }

    fn damage(&mut self, b: &mut Vec<u8>) {
        const BAD: [u8; 8] = [0, 0xFF, 0x7F, 0x80, b'<', b'9', b'(', b'/'];
        for _ in 0..1 + self.roll(8) {
            let at = self.roll(b.len());
            match self.roll(6) {
                _ if b.is_empty() => return,
                0 | 1 => b[at] = self.roll(256) as u8,
                2 => b[at] = BAD[self.roll(8)],
                3 => b[at] ^= 1 << self.roll(8),
                4 => {
                    let to = (at + 1 + self.roll(40)).min(b.len());
                    b.drain(at..to);
                }
                _ => {
                    // the same part once more, somewhere else
                    let part = b[at..(at + 1 + self.roll(200)).min(b.len())].to_vec();
                    let to = self.roll(b.len());
                    b.splice(to..to, part);
                }
            }
        }
        if self.roll(10) == 0 {
            b.truncate(self.roll(b.len()));
        }
    }
}

/// Everything that can be done with a file of this name. Errors are fine, panics are not. Gives if there was text.
fn all_readers(name: &str, b: &[u8]) -> bool {
    let src = Source::Bytes(b);
    let mut any = false;
    if is_archive(name) {
        let _ = entries(name, b);
        let _ = inside(pack(name).unwrap(), src, &|_| true, &mut |_, r| {
            any |= r.is_ok();
            true
        });
    }
    if let Some(k) = kind(name) {
        any = read(name, b).is_ok_and(|s| !s.is_empty());
        match k {
            Kind::Pdf => drop(pdf::meta(b)),
            Kind::Word | Kind::Open | Kind::Epub => drop(office::meta(k, src)),
            _ => {}
        }
    }
    any
}

/// A part that is stored as it is and longer than its list says must not get past the limit: what is left of the
/// limit for a document is counted by what came out.
#[test]
fn stored_parts_keep_to_the_limit() {
    let mut b = zip(&[("word/document.xml", &[b' '; 100])]);
    let list = b.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    b[list + 24..list + 28].copy_from_slice(&10u32.to_le_bytes());
    let z = zip::Zip::open(Source::Bytes(&b)).unwrap();
    let mut items = Vec::new();
    z.each(&mut |i| {
        items.push(i);
        true
    })
    .unwrap();
    assert!(matches!(z.unpack(&items[0], 50), Err(Why::TooLarge)));
    assert_eq!(z.unpack(&items[0], 100).map(|v| v.len()).map_err(|e| format!("{e:?}")), Ok(100));
}

#[test]
fn broken_files_are_harmless() {
    let form = "6 0 obj << /Subtype /Form >> stream\n/X Do\nendstream";
    let samples = [
        ("a.zip", zip(&[("a/b.txt", b"hello"), ("c.docx", &word("two words"))])),
        ("a.rar", RAR5.to_vec()),
        ("a.tar", tar(&[("a/b.txt", b"hello"), ("c.docx", &word("two words"))])),
        ("a.docx", word("some text")),
        ("a.pdf", pdf("q BT /F 9 Tf [(one) -300 (two)] TJ ET Q /X Do", FONT, form)),
        ("a.html", b"<html><p a='b'>x&amp;y<script>z</script><!-- c --></p>".to_vec()),
        ("a.rtf", br"{\rtf1{\fonttbl{\f0 A;}}a\'e9\u8364?{\*\b c}\par}".to_vec()),
    ];
    let mut dice = Dice(0x1234_5678_9ABC_DEF1);
    for (name, b) in &samples {
        for _ in 0..500 {
            let mut b = b.clone();
            dice.damage(&mut b);
            all_readers(name, &b);
        }
    }
}

/// The same with the files of a folder, 2,000 times each: `FINDR_TEST_FILES=folder cargo test damaged -- --ignored`.
/// `FINDR_TEST_ONLY=.doc` takes only files with this in the name.
#[test]
#[ignore = "takes long"]
fn damaged_files_of_a_folder() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    let dir = std::env::var("FINDR_TEST_FILES").expect("FINDR_TEST_FILES is not set");
    let only = std::env::var("FINDR_TEST_ONLY").unwrap_or_default();
    let times = std::env::var("FINDR_TEST_TIMES").map_or(2000, |t| t.parse().unwrap());
    let files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let name = f.file_name().unwrap().to_string_lossy().into_owned();
                    let skip = name.contains("bomb") || !is_archive(&name) && !is_document(&name);
                    if skip || !name.contains(&only) {
                        continue;
                    }
                    let whole = std::fs::read(f).unwrap();
                    let mut dice = Dice(name.bytes().fold(7u64, |h, b| h.wrapping_mul(31) + b as u64) | 1);
                    let (begin, mut worst, mut good) = (Instant::now(), Duration::ZERO, 0);
                    for _ in 0..times {
                        let mut b = whole.clone();
                        dice.damage(&mut b);
                        let t = Instant::now();
                        good += all_readers(&name, &b) as u32;
                        worst = worst.max(t.elapsed());
                    }
                    let (all, worst_ms) = (begin.elapsed().as_secs_f64(), worst.as_secs_f64() * 1e3);
                    println!("{name}: {all:.1} s, longest {worst_ms:.0} ms, still with text {good} of {times}");
                    assert!(worst < Duration::from_secs(10), "{name}");
                }
            });
        }
    });
}
