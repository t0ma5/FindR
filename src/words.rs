//! Sizes, dates and metadata as they are typed: `size:>100mb`, `dm:2026-01..2026-03`, `length:<3min`, `artist:bach`.

use crate::index::simplify;
use crate::read::Meta;
use crate::sys;

/// From, and up to but without.
type Range = (u64, u64);
const END: u64 = u64::MAX;

/// `one` gives what a single value covers, and where "more than" begins.
fn range(text: &str, one: &dyn Fn(&str) -> Option<(u64, u64, u64)>) -> Option<Range> {
    if let Some((a, b)) = text.split_once("..") {
        let from = if a.is_empty() { 0 } else { one(a)?.0 };
        let to = if b.is_empty() { END } else { one(b)?.2 };
        return (!a.is_empty() || !b.is_empty()).then_some((from, to));
    }
    Some(if let Some(t) = text.strip_prefix(">=") {
        (one(t)?.0, END)
    } else if let Some(t) = text.strip_prefix('>') {
        (one(t)?.2, END)
    } else if let Some(t) = text.strip_prefix("<=") {
        (0, one(t)?.2)
    } else if let Some(t) = text.strip_prefix('<') {
        (0, one(t)?.0)
    } else {
        let v = one(text)?;
        (v.0, v.1)
    })
}

/// "1.5" and "gb" of "1.5gb".
fn number(text: &str) -> Option<(f64, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    Some((text[..end].parse().ok()?, &text[end..]))
}

/// Steps of 1000, like the sizes that are shown.
pub fn size(text: &str) -> Option<Range> {
    range(&text.to_lowercase(), &|t| {
        let (n, unit) = number(t)?;
        let unit = match unit {
            "" | "b" => 1.0,
            "k" | "kb" => 1e3,
            "m" | "mb" => 1e6,
            "g" | "gb" => 1e9,
            "t" | "tb" => 1e12,
            _ => return None,
        };
        let from = (n * unit) as u64;
        // "5mb" alone: everything that is shown as 5 MB and something
        let step = if n.fract() == 0.0 { unit } else { unit / 10.0 };
        Some((from, from + (step as u64).max(1), from + 1))
    })
}

fn days_in(year: u32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn back(mut day: (u32, u32, u32), days: u32) -> (u32, u32, u32) {
    for _ in 0..days {
        day = match day {
            (y, 1, 1) => (y - 1, 12, 31),
            (y, m, 1) => (y, m - 1, days_in(y, m - 1)),
            (y, m, d) => (y, m, d - 1),
        };
    }
    day
}

/// `today`, `yesterday`, `week`, `month`, `year` (the last 7, 30 and 365 days), `2026`, `2026-03`, `2026-03-14`.
pub fn date(text: &str) -> Option<Range> {
    range(&text.to_lowercase(), &|t| {
        let begin = |d: (u32, u32, u32)| sys::midnight(d.0, d.1, d.2);
        let whole = |from: (u32, u32, u32), to: (u32, u32, u32)| {
            let (a, b) = (begin(from), begin(to));
            Some((a, b, b))
        };
        let after = |(y, m, d)| match (m, d) {
            (12, 31) => (y + 1, 1, 1),
            (m, d) if d == days_in(y, m) => (y, m + 1, 1),
            _ => (y, m, d + 1),
        };
        let today = sys::today();
        let last = |days: u32| whole(back(today, days - 1), after(today));
        match t {
            "today" => return whole(today, after(today)),
            "yesterday" => return whole(back(today, 1), today),
            "week" => return last(7),
            "month" => return last(30),
            "year" => return last(365),
            _ => {}
        }
        let parts: Vec<u32> = t.split('-').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        match parts[..] {
            [y] if (1970..3000).contains(&y) => whole((y, 1, 1), (y + 1, 1, 1)),
            [y, m] if (1970..3000).contains(&y) && (1..=12).contains(&m) => {
                whole((y, m, 1), after((y, m, days_in(y, m))))
            }
            [y, m, d] if (1970..3000).contains(&y) && (1..=12).contains(&m) && (1..=days_in(y, m)).contains(&d) => {
                whole((y, m, d), after((y, m, d)))
            }
            _ => None,
        }
    })
}

/// `3:30`, `90s`, `5min`, `1h`. A plain number is minutes.
fn length(text: &str) -> Option<Range> {
    range(&text.to_lowercase(), &|t| {
        if t.contains(':') {
            let parts: Vec<u64> = t.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
            let s = parts.iter().try_fold(0u64, |a, p| a.checked_mul(60)?.checked_add(*p))?;
            return Some((s, s + 1, s + 1));
        }
        let (n, unit) = number(t)?;
        let unit = match unit {
            "s" | "sec" => 1.0,
            "" | "m" | "min" => 60.0,
            "h" => 3600.0,
            _ => return None,
        };
        let s = (n * unit) as u64;
        Some((s, s + unit as u64, s + 1))
    })
}

fn year(text: &str) -> Option<Range> {
    range(text, &|t| {
        let y = t.parse().ok()?;
        Some((y, y + 1, y + 1))
    })
}

/// Endings of one kind of file, for `type:picture`. Also with an "s" at the end.
pub fn kind(name: &str) -> Option<&'static [&'static str]> {
    Some(match name.to_lowercase().trim_end_matches('s') {
        "document" => &[
            "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "csv", "epub",
        ],
        "picture" => &[
            "jpg", "jpeg", "png", "gif", "webp", "heic", "avif", "bmp", "tif", "tiff", "svg", "ico", "psd", "dng",
            "cr2", "cr3", "nef", "arw", "orf", "rw2",
        ],
        "music" => &["mp3", "flac", "m4a", "ogg", "opus", "wma", "wav", "aac", "aif", "aiff", "mid"],
        "video" => &["mp4", "m4v", "mov", "mkv", "avi", "wmv", "webm", "mpg", "mpeg", "flv", "3gp"],
        "archive" => &["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "cab", "iso"],
        "program" => &["exe", "msi", "bat", "cmd", "ps1", "lnk", "appx", "msix"],
        _ => return None,
    })
}

// ---- changing what is typed, for the menus ----

/// How words match: written in front of everything they count for all words.
pub const MATCH: [&str; 3] = ["case:", "accents:", "near:"];

/// One of these at a time, and one of `EXTRA` beside it.
pub const TYPE: [&str; 4] = ["type:", "ext:", "file:", "folder:"];
pub const EXTRA: [&str; 2] = ["copies:", "empty:"];

/// A word of the menu Type was chosen: an empty one for any type, and one of `EXTRA` again to take it away.
/// What can't be found together, like folders with copies, doesn't stay together.
pub fn choose_type(text: &str, word: &str) -> String {
    if EXTRA.contains(&word) {
        if has_word(text, word) {
            return replace(text, &[word], "");
        }
        let folders = (word == "copies:").then_some("folder:");
        let gone: Vec<&str> = EXTRA.into_iter().chain(folders).collect();
        return replace(text, &gone, word);
    }
    let copies = (word == "folder:").then_some("copies:");
    let gone: Vec<&str> = TYPE.into_iter().chain(copies).collect();
    replace(text, &gone, word)
}

/// The words, where quotes hold some together.
fn split(text: &str) -> Vec<&str> {
    let mut quoted = false;
    let gap = |c: char| {
        quoted ^= c == '"';
        c == ' ' && !quoted
    };
    text.split(gap).filter(|w| !w.is_empty()).collect()
}

fn begins(word: &str, with: &[&str]) -> bool {
    let word = word.trim_start_matches('!');
    with.iter().any(|b| word.starts_with(b))
}

pub fn has(text: &str, with: &[&str]) -> bool {
    split(text).iter().any(|w| begins(w, with))
}

pub fn has_word(text: &str, word: &str) -> bool {
    split(text).contains(&word)
}

/// Another filter in the place of those that begin like this. A space at the end, to go on typing.
pub fn replace(text: &str, with: &[&str], new: &str) -> String {
    let mut w = split(text);
    w.retain(|w| !begins(w, with));
    if !new.is_empty() {
        w.push(new);
    }
    w.iter().map(|w| format!("{w} ")).collect()
}

pub fn without(text: &str, word: &str) -> String {
    let mut w = split(text);
    w.retain(|w| *w != word);
    w.join(" ")
}

/// A word of a name, not a filter.
fn is_plain(word: &str) -> bool {
    !word.starts_with('!') && !word.contains(['|', '*', '?', '\\']) && (word.starts_with('"') || !word.contains(':'))
}

pub fn can_be_near(text: &str) -> bool {
    split(text).windows(2).any(|w| is_plain(w[0]) && is_plain(w[1]))
}

/// `near:6` between words that stand next to each other.
pub fn make_near(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for w in split(text) {
        if is_plain(w) && out.last().is_some_and(|l| is_plain(l)) {
            out.push("near:6");
        }
        out.push(w);
    }
    out.join(" ")
}

/// Where words for names stand that have at least so many letters, without the signs and numbers between them.
pub fn of_letters(text: &str, least: usize) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    for w in split(text).into_iter().filter(|w| is_plain(w)) {
        let at = w.as_ptr() as usize - text.as_ptr() as usize;
        for run in w.split(|c: char| !c.is_alphabetic()).filter(|r| r.chars().count() >= least) {
            let from = at + run.as_ptr() as usize - w.as_ptr() as usize;
            out.push(from..from + run.len());
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    Artist,
    Album,
    Title,
    Genre,
    Year,
    Camera,
    Taken,
    Length,
    Author,
}

#[derive(Clone, Debug, PartialEq)]
enum Want {
    Word(Vec<u8>),
    Between(Range),
}

/// One word about what a file says of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct MetaTest {
    field: Field,
    not: bool,
    want: Want,
}

const MUSIC: &[&str] = &["mp3", "flac", "m4a", "ogg", "opus", "wma", "wav", "aac"];
const MUSIC_VIDEO: &[&str] = &[
    "mp3", "flac", "m4a", "ogg", "opus", "wma", "wav", "aac", "mp4", "m4v", "mov", "mkv", "avi", "wmv", "webm",
];
const PHOTOS: &[&str] = &["jpg", "jpeg", "heic", "tif", "tiff", "png", "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2"];
const DOCUMENTS: &[&str] =
    &["pdf", "docx", "xlsx", "pptx", "doc", "xls", "ppt", "odt", "ods", "odp", "epub", "jpg", "jpeg"];
const TITLES: &[&str] = &[
    "mp3", "flac", "m4a", "ogg", "opus", "wma", "wav", "aac", "mp4", "m4v", "mov", "mkv", "avi", "wmv", "webm", "pdf",
    "docx", "xlsx", "pptx", "doc", "xls", "ppt", "odt", "ods", "odp", "epub",
];

pub enum Found {
    /// The test, and the endings of files that can have such a field.
    Test(MetaTest, &'static [&'static str]),
    /// Known, but what comes after the colon is missing or makes no sense yet.
    Unfinished,
    No,
}

fn plain(text: &str) -> Vec<u8> {
    let (mut tmp, mut out) = (Vec::new(), Vec::new());
    simplify(&text.encode_utf16().collect::<Vec<_>>(), &mut tmp, &mut out);
    out
}

pub fn meta(text: &str, not: bool) -> Found {
    let Some((name, value)) = text.split_once(':') else { return Found::No };
    let (field, kinds) = match name {
        "artist" => (Field::Artist, MUSIC),
        "album" => (Field::Album, MUSIC),
        "title" => (Field::Title, TITLES),
        "genre" => (Field::Genre, MUSIC),
        "year" => (Field::Year, MUSIC),
        "camera" => (Field::Camera, PHOTOS),
        "taken" => (Field::Taken, PHOTOS),
        "length" => (Field::Length, MUSIC_VIDEO),
        "author" => (Field::Author, DOCUMENTS),
        _ => return Found::No,
    };
    let want = match field {
        Field::Year => year(value).map(Want::Between),
        Field::Taken => date(value).map(Want::Between),
        Field::Length => length(value).map(Want::Between),
        _ => Some(plain(value)).filter(|w| !w.is_empty()).map(Want::Word),
    };
    want.map_or(Found::Unfinished, |want| Found::Test(MetaTest { field, not, want }, kinds))
}

impl MetaTest {
    /// A file without this field doesn't fit, also not with `!`.
    pub fn fits(&self, m: &Meta) -> bool {
        let text = match self.field {
            Field::Artist => &m.artist,
            Field::Album => &m.album,
            Field::Title => &m.title,
            Field::Genre => &m.genre,
            Field::Camera => &m.camera,
            _ => &m.author,
        };
        let number = match self.field {
            Field::Year => m.year,
            Field::Taken => m.taken,
            _ => m.length,
        } as u64;
        let (there, yes) = match &self.want {
            Want::Word(w) => (!text.is_empty(), plain(text).windows(w.len()).any(|t| t == &w[..])),
            Want::Between((from, to)) => (number != 0, (*from..*to).contains(&number)),
        };
        there && yes != self.not
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size(">100mb"), Some((100_000_001, END)));
        assert_eq!(size(">=1.5GB"), Some((1_500_000_000, END)));
        assert_eq!(size("<5k"), Some((0, 5000)));
        assert_eq!(size("5mb"), Some((5_000_000, 6_000_000)));
        assert_eq!(size("1mb..2mb"), Some((1_000_000, 2_000_001)));
        assert_eq!(size("0"), Some((0, 1)));
        for t in ["", ">", "mb", "5xb", "..", "1.2.3mb"] {
            assert_eq!(size(t), None, "{t}");
        }
    }

    #[test]
    fn dates() {
        let (a, b) = date("2026-02").unwrap();
        assert_eq!(b - a, 28 * 86_400);
        assert_eq!(date("2026-02-28").unwrap().1, b);
        assert_eq!(date(">2026-02").unwrap(), (b, END));
        assert_eq!(date("<2026-02").unwrap(), (0, a));
        assert_eq!(date("2026-02..2026-02-28").unwrap(), (a, b));
        let (now, _) = sys::now_and_last_three();
        let (from, to) = date("today").unwrap();
        assert!((from..to).contains(&now));
        assert_eq!(date("yesterday").unwrap().1, from);
        assert!(date("week").unwrap().0 < from - 5 * 86_400 && date(">=yesterday").unwrap().1 == END);
        for t in ["", "20", "2026-13", "2026-02-30", "tomorrow", "2026-"] {
            assert_eq!(date(t), None, "{t}");
        }
        assert_eq!(back((2024, 3, 1), 1), (2024, 2, 29));
    }

    #[test]
    fn menus_change_the_words() {
        assert_eq!(replace("cat dm:today \"a dm: b\"", &["dm:"], "dm:week"), "cat \"a dm: b\" dm:week ");
        assert_eq!(choose_type("cat ext:jpg", ""), "cat ");
        assert_eq!(choose_type("cat type:music copies:", "type:picture"), "cat copies: type:picture ");
        assert_eq!(choose_type("cat type:music", "copies:"), "cat type:music copies: ");
        assert_eq!(choose_type("cat type:music copies:", "copies:"), "cat type:music ");
        assert_eq!(choose_type("folder: cat empty:", "copies:"), "cat copies: ");
        assert_eq!(choose_type("cat copies:", "folder:"), "cat folder: ");
        assert_eq!(choose_type("cat empty:", "folder:"), "cat empty: folder: ");
        assert_eq!(replace("", &["size:"], "size:0"), "size:0 ");
        assert!(has("!dm:2026 x", &["dm:"]) && !has("\"dm: x\"", &["dm:"]) && has_word("case: Anna", "case:"));
        assert_eq!(without("case: Anna", "case:"), "Anna");
        assert_eq!(make_near("cute \"fat cat\" ext:jpg dog run"), "cute near:6 \"fat cat\" ext:jpg dog near:6 run");
        assert!(can_be_near("a b") && !can_be_near("a size:0 b") && !can_be_near("a !b"));
        let text = "!photo ext:jpeg \"old recipt\" scan-2026.jpeg trip\\holiday año|mes Ärzte";
        let found: Vec<&str> = of_letters(text, 4).into_iter().map(|r| &text[r]).collect();
        assert_eq!(found, ["recipt", "scan", "jpeg", "Ärzte"]);
        assert!(kind("Pictures").is_some() && kind("").is_none() && kind("music").is_some());
    }

    #[test]
    fn metadata() {
        let m = Meta { artist: "Béla Bartók".into(), year: 1998, length: 215, ..Default::default() };
        let yes = |t: &str, not| match meta(t, not) {
            Found::Test(t, _) => t.fits(&m),
            _ => panic!("{t}"),
        };
        assert!(yes("artist:bela bartok", false) && !yes("artist:bach", false) && yes("artist:bach", true));
        assert!(!yes("genre:jazz", true) && yes("year:1998", false) && yes("year:<2000", false));
        assert!(yes("length:3:35", false) && yes("length:3", false) && yes("length:>3min", false));
        assert!(matches!(meta("artist:", false), Found::Unfinished) && matches!(meta("c:\\x", false), Found::No));
    }
}
