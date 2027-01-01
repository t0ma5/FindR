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
