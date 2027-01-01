//! All words the window shows, and how sizes, dates and counts are written.

use super::ffi::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime, Time};

pub const SEARCH: &str = "Search";
pub const COLUMNS: [&str; 4] = ["Name", "Path", "Size", "Date modified"];
pub const TYPE_SOMETHING: &str = "Type to search";
pub const NOTHING: &str = "Nothing found";
pub const READING: &str = "Reading your drives";
pub const NO_SERVICE: [&str; 2] = [
    "FindR needs a small service to read your drives.",
    "Windows asks for admin rights, only this once.",
];
pub const INSTALL: &str = "Install";
pub const NOT_INSTALLED: &str = "The service could not be installed";

pub const OPEN: &str = "Open";
pub const SHOW: &str = "Show in folder";
pub const COPY_PATH: &str = "Copy path";
pub const COPY: &str = "Copy";
pub const SORT: [&str; 4] = ["Sort by name", "Sort by path", "Sort by size", "Sort by date"];
pub const CHANGE_SHORTCUT: &str = "Change shortcut";
pub const SETTINGS: &str = "Open settings file";
pub const QUIT: &str = "Quit FindR";

pub const COPIED: &str = "Path copied";
pub const COPIED_FILES: &str = "Copied";
pub const GONE: &str = "It is no longer there";
pub const NOT_OPENED: &str = "It could not be opened";
pub const NOT_SAVED: &str = "The settings could not be saved";

pub fn press_new(old: &str) -> String {
    format!("Press the new keys, or Esc to keep {old}")
}
pub fn new_shortcut(s: &str) -> String {
    format!("FindR now opens with {s}")
}
pub fn taken(s: &str) -> String {
    format!("{s} is used by another program. Choose other keys in the menu.")
}
pub fn not_usable() -> String {
    "Use Ctrl, Alt or the Windows key with another key".to_string()
}
pub fn drive_failed(drive: &str, why: &str) -> String {
    format!("{drive} can't be read ({why})")
}

pub fn number(n: usize) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn results(n: usize, selected: usize) -> String {
    let all = if n == 1 { "1 result".to_string() } else { format!("{} results", number(n)) };
    if selected > 1 {
        format!("{all}, {} selected", number(selected))
    } else {
        all
    }
}

pub fn size(b: u64) -> String {
    match b {
        0..1_000 => format!("{b} B"),
        1_000..999_500 => format!("{} kB", (b + 500) / 1000),
        999_500..999_950_000 => format!("{:.1} MB", b as f64 / 1e6),
        999_950_000..999_950_000_000 => format!("{:.1} GB", b as f64 / 1e9),
        _ => format!("{:.1} TB", b as f64 / 1e12),
    }
}

/// Seconds since 1970 in the time of this place.
pub fn local(seconds: u32) -> Time {
    let t = (seconds as u64 + 11_644_473_600) * 10_000_000;
    let (mut utc, mut here) = (Time::default(), Time::default());
    unsafe {
        FileTimeToSystemTime(&t, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here);
    }
    here
}

pub fn now() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32)
}

pub fn date(seconds: u32, now: u32) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    if seconds == 0 {
        return String::new();
    }
    let t = local(seconds);
    let day = |t: &Time| (t.year, t.month, t.day);
    let time = format!("{:02}:{:02}", t.hour, t.minute);
    if day(&t) == day(&local(now)) {
        format!("Today · {time}")
    } else if day(&t) == day(&local(now.saturating_sub(86_400))) {
        format!("Yesterday · {time}")
    } else {
        format!("{} {} {} · {time}", t.day, MONTHS[(t.month as usize + 11) % 12], t.year)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_as_people_read_it() {
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(1_234_567), "1,234,567");
        assert_eq!(results(1, 1), "1 result");
        assert_eq!(results(2481, 3), "2,481 results, 3 selected");
        let s: Vec<_> = [0, 999, 1000, 5_400, 999_499, 999_500, 393_000_000, 999_950_000, 14_100_000_000].map(size).into();
        assert_eq!(s, ["0 B", "999 B", "1 kB", "5 kB", "999 kB", "1.0 MB", "393.0 MB", "1.0 GB", "14.1 GB"]);
        let now = now();
        assert!(date(now, now).starts_with("Today · "));
        assert!(date(now - 86_400, now).starts_with("Yesterday · "));
        assert!(date(1_763_730_000, now).ends_with(" · ".to_owned().as_str()) || date(1_763_730_000, now).contains(" Nov 2025 · "));
    }
}
