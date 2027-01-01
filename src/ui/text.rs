//! All words the window shows, and how sizes, dates and counts are written.

use super::ffi::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime, Time};

pub const SEARCH: &str = "Search";
pub const COLUMNS: [&str; 4] = ["Name", "Path", "Size", "Date modified"];
pub const TYPE_SOMETHING: &str = "Type to search";
pub const NOTHING: &str = "Nothing found";
pub const LOOKING: &str = "Looking inside";
pub const IN_DOCUMENTS: &str = "Inside documents";
pub const IN_ARCHIVES: &str = "Inside archives";
pub const TEXT_INSIDE: &str = "Text inside";
pub const READING: &str = "Reading your drives";
pub const NO_SERVICE: [&str; 2] = [
    "FindR needs a small service to read your drives.",
    "Windows asks for admin rights, only this once.",
];
pub const INSTALL: &str = "Install";
pub const UPDATE_TITLE: &str = "Update FindR?";
pub const UPDATE: &str = "Update";
pub const NOT_INSTALLED: &str = "The service could not be installed";

pub const OPEN: &str = "Open";
pub const SHOW: &str = "Show in folder";
pub const COPY_PATH: &str = "Copy path";
pub const COPY: &str = "Copy";
pub const OPEN_WITH: &str = "Open with";
pub const PROPERTIES: &str = "Properties";
pub const RENAME: &str = "Rename";
pub const DELETE: &str = "Delete";
pub const SAVE: &str = "Save";
pub const CANCEL: &str = "Cancel";
pub const UNDO: &str = "Undo";
pub const OFFLINE: &str = "Offline · ";
pub const OPENED: &str = "Opened · ";
pub const FORGOTTEN: &str = "Forgotten";
pub const SORT: [&str; 4] = ["Sort by name", "Sort by path", "Sort by size", "Sort by date"];
pub const SAVE_RESULTS: &str = "Save results";
pub const SETTINGS: &str = "Settings";
pub const QUIT: &str = "Quit FindR";

pub const DRAG_IN_ARCHIVE: &str = "This is inside an archive, so it can't be dragged out";
pub const NOT_DRAGGED: &str = "This can't be dragged out. Copy and paste works";
pub const COPIED: &str = "Path copied";
pub const COPIED_FILES: &str = "Copied";
pub const COPIED_ONLY_PATHS: &str = "These are too many to copy as files. Their paths were copied";
pub const NOT_COPIED: &str = "Not copied: another program is using the clipboard. Try again";
pub const GONE: &str = "It is no longer there";
pub const NOT_OPENED: &str = "It could not be opened";
pub const RENAMED: &str = "Renamed";
pub const NOT_RENAMED: &str = "It could not be renamed";
pub const EXISTS: &str = "There is already something with this name";
pub const NOT_ALLOWED: &str = "Windows doesn't allow changes here";
pub const IN_USE: &str = "Another program is using it";
pub const BAD_NAME: &str = "A name can't be empty or have any of these: \\ / : * ? \" < > |";
pub const ONLY_A_LIST: &str = "This comes from a file list, so it can't be changed here";
pub const ONLY_IN_ARCHIVE: &str = "This is inside an archive, so it can't be changed here";
pub const WHOLE_DRIVE: &str = "This doesn't work for a whole drive";
pub const DELETE_TEXT: &str = "You can get them back from there. Folders go with everything in them.";
pub const NOT_DELETED: &str = "Not everything could be deleted";
pub const NOTHING_TO_SAVE: &str = "There are no results to save";
pub const NOT_WRITTEN: &str = "The file could not be written";
pub const SAVE_ANYWAY: &str = "Save these names?";
pub const SAVE_NAME: &str = "FindR results";
/// In the order of `save::Kind::ALL`.
pub const SAVE_KINDS: &str =
    "Text, paths only (*.txt)|*.txt|Table for Excel (*.csv)|*.csv|Web page (*.html)|*.html|FindR list (*.findr)|*.findr";
pub const ALREADY: &str = "This is already searched or on the list";
pub const NOT_CONNECTED: &str = "Not connected";
pub const READING_IT: &str = "Being read";
pub const TOO_MANY: &str = "too many places, 15 is the most";

pub mod pick {
    pub const EXCLUDE: &str = "Name or path of a folder to leave out";
    pub const FOLDER: &str = "Path of a folder, or choose a drive";
    pub const LIST: &str = "Name or path of a file list";
    pub const UP: &str = "You are here. Press to go one level up";
    pub const CHOOSE: &str = "Choose";
    pub const NOT_OPENED: &str = "This folder can't be opened";
    pub const NO_DRIVES: &str = "No other drives are connected. For a network folder type its path, like \\\\server\\folder";
    pub fn every(name: &str) -> String {
        format!("All folders named \u{201C}{name}\u{201D}")
    }
    pub fn every_note(n: usize) -> String {
        format!("{} now, and new ones later", if n == 1 { "1 folder".to_string() } else { format!("{} folders", super::number(n)) })
    }
    pub const HINT: &str = "Enter opens a folder, Ctrl+Enter chooses it";
    pub const HINT_LIST: &str = "Enter chooses a list or opens a folder";
}

pub mod filters {
    pub const KIND: &str = "Kind";
    pub const ANY_KIND: &str = "Any kind";
    pub const FOLDERS: &str = "Folders";
    pub const DOCUMENTS: &str = "Documents";
    pub const PICTURES: &str = "Pictures";
    pub const MUSIC: &str = "Music";
    pub const VIDEOS: &str = "Videos";
    pub const ARCHIVES: &str = "Archives";
    pub const PROGRAMS: &str = "Programs";
    pub const DATE: &str = "Date";
    pub const ANY_DATE: &str = "Any date";
    pub const TODAY: &str = "Today";
    pub const YESTERDAY: &str = "Yesterday";
    pub const WEEK: &str = "Last 7 days";
    pub const MONTH: &str = "Last 30 days";
    pub const YEAR: &str = "Last 365 days";
    pub const SIZE: &str = "Size";
    pub const ANY_SIZE: &str = "Any size";
    pub const EMPTY: &str = "Empty files";
    pub const UNDER_1_MB: &str = "Under 1 MB";
    pub const OVER_10_MB: &str = "Over 10 MB";
    pub const OVER_100_MB: &str = "Over 100 MB";
    pub const OVER_1_GB: &str = "Over 1 GB";
    pub const MATCH: &str = "Match";
    pub const CAPITALS: &str = "Capital letters";
    pub const ACCENTS: &str = "Accents";
    pub const NEAR: &str = "Words close together";
}

pub mod settings {
    pub const KEYS: &str = "Opening";
    pub const AUTOSTART: &str = "Start with Windows";
    pub const AUTOSTART_NOTE: &str = "Without a window, so that the shortcut works at once";
    pub const SHORTCUT: &str = "Shortcut that opens FindR";
    pub const CLOSE: &str = "Close after opening a file";
    pub const CLOSE_NOTE: &str = "Only the window. The shortcut opens it again";
    pub const REMEMBER: &str = "Show opened files first";
    pub const REMEMBER_NOTE: &str = "Up to 3 files you opened before, when they fit the search";
    pub const FORGET: &str = "Forget opened files";
    pub const LEFT_OUT: &str = "Left out";
    pub const ADD_EXCLUDE: &str = "Leave out a folder";
    pub const ADD_EXCLUDE_NOTE: &str = "It is not found, with everything in it. Saves memory, too";
    pub const EVERYWHERE: &str = "All folders with this name";
    pub const PLACES: &str = "More places";
    pub const ADD_FOLDER: &str = "Add a folder or drive";
    pub const ADD_FOLDER_NOTE: &str = "On USB, network or encrypted drives. Built-in NTFS drives are searched anyway";
    pub const DAILY: &str = "Read them again every night";
    pub const DAILY_NOTE: &str = "At 3:00. For drives that don't tell when files change";
    pub const LISTS: &str = "File lists";
    pub const ADD_LIST: &str = "Add a file list";
    pub const ADD_LIST_NOTE: &str = "A .findr list, or .efu from Everything. For drives that are not connected";
    pub const MORE: &str = "Settings file";
    pub const EXPORT: &str = "Export settings";
    pub const EXPORT_NOTE: &str = "As a text file, to keep or for another PC. It names the folders listed here";
    pub const IMPORT: &str = "Import settings";
    pub const IMPORT_NOTE: &str = "They take the place of all the settings here";
    pub const FILES: &str = "Text file (*.txt)|*.txt|All files|*.*|";
    pub const FILE: &str = "Open settings file";
    pub const FILE_NOTE: &str = "What you change in it counts when this page is opened again";
    pub const ABOUT: &str = "About";
    pub const UPDATES: &str = "Check for updates";
    pub const SOURCE: &str = "Source code on GitHub";
    pub const REMOVE: &str = "Remove";
    pub const ON: &str = "on";
    pub const OFF: &str = "off";

    pub fn forget_note(n: usize) -> String {
        let n = if n == 1 { "1 is".to_string() } else { format!("{n} are") };
        format!("{n} remembered, only on this PC and encrypted")
    }

    pub fn updates_note(version: &str) -> String {
        format!("Running version {version}. Click to see the latest release")
    }
}

pub fn update(old: Option<&str>, new: &str) -> String {
    let old = old.map_or("Another version is installed".to_string(), |v| format!("Version {v} is installed"));
    format!("{old}, this is version {new}. Windows asks for admin rights. Your settings stay.")
}
pub fn drag_fewer(most: usize) -> String {
    format!("Not more than {} at once. Copy and paste works with more", number(most))
}
pub fn names(n: usize) -> String {
    if n == 1 { "1 name".to_string() } else { format!("{} names", number(n)) }
}
pub fn cant_read(why: &str) -> String {
    format!("Can't be read ({why})")
}
pub fn removed(what: &str) -> String {
    format!("Removed: {what}")
}
pub fn delete_many(n: usize) -> String {
    format!("Move {} items to the recycle bin?", number(n))
}
pub fn deleted(n: usize) -> String {
    if n == 1 { "Moved to the recycle bin".to_string() } else { format!("{} items moved to the recycle bin", number(n)) }
}
pub fn saved(n: usize) -> String {
    format!("Saved, {}", names(n))
}
pub fn save_private(places: &str) -> String {
    format!("Some are from {places}. If that is an encrypted drive, everyone who has the saved file can read them.")
}

/// For saved files: a form that sorts and that Excel reads as a date.
pub fn sortable_date(seconds: u32) -> String {
    if seconds == 0 {
        return String::new();
    }
    let t = local(seconds);
    format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

pub const NOT_SAVED: &str = "The settings could not be saved";
pub const EXPORTED: &str = "Settings exported";
pub const IMPORTED: &str = "Settings imported";
pub const NOT_IMPORTED: &str = "This is not a settings file of FindR. Nothing was changed";

/// With the day, so that older copies stay.
pub fn export_name() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    format!("findr-settings_{}.txt", sortable_date(now).split(' ').next().unwrap_or(""))
}
pub fn imported_without_keys(taken: &str) -> String {
    format!("Settings imported, but {taken} is used by another program. Your old shortcut stays")
}

pub fn press_new(old: &str) -> String {
    format!("Press the new keys, or Esc to keep {old}")
}
pub fn new_shortcut(s: &str) -> String {
    format!("FindR now opens with {s}")
}
pub fn taken(s: &str) -> String {
    format!("{s} is used by another program. Choose other keys in the settings.")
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

pub fn progress(done: usize, total: usize) -> String {
    format!("Read {} of {}", number(done), number(total))
}

/// `problems`: counted in the order of `reader::Problem`.
pub fn not_read(problems: &[u32]) -> String {
    const WHY: [&str; 7] = ["", "with a password", "without text", "of an unknown kind", "too large", "damaged", "not opened"];
    let all: u32 = problems.iter().skip(1).sum();
    if all == 0 {
        return String::new();
    }
    let parts: Vec<String> = (1..WHY.len())
        .filter(|&i| problems[i] > 0)
        .map(|i| format!("{} {}", number(problems[i] as usize), WHY[i]))
        .collect();
    format!("Not read: {}", parts.join(", "))
}

pub fn too_many(n: usize) -> String {
    format!("Stopped after {}", number(n))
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
