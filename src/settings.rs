//! `%APPDATA%\FindR\settings.txt`: a few lines that can also be written by hand.

use std::io;
use std::path::{Path, PathBuf};

#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(page: u32, flags: u32, s: *const u8, n: i32, out: *mut u16, max: i32) -> i32;
}

const FIRST_TEXT: &str = "\
# Settings of FindR. Lines with # in front do nothing.
# Changes made here by hand count when the Settings page of FindR is opened, or at its next start.

shortcut = Ctrl+Space

# Keep the window open after opening a file:
# close = no

# Don't show files first that were opened before:
# remember = no

# Folders to leave out, one in each line. Only a name: all folders with this name:
# exclude = C:\\Windows
# exclude = node_modules

# More places: folders on USB, network and encrypted drives, and file lists:
# folder = E:\\Photos
# list = C:\\Lists\\old disk.findr

# Read the folders again every night at 3:00:
# daily = yes
";

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shortcut {
    /// As Windows wants them: 1 Alt, 2 Ctrl, 4 Shift, 8 Windows key.
    pub with: u32,
    pub key: u32,
}

const WITH: [(u32, &str); 4] = [(2, "Ctrl"), (1, "Alt"), (4, "Shift"), (8, "Win")];
const KEYS: [(u32, &str); 14] = [
    (0x20, "Space"),
    (0x09, "Tab"),
    (0x0D, "Enter"),
    (0x13, "Pause"),
    (0x91, "ScrollLock"),
    (0x2D, "Insert"),
    (0x24, "Home"),
    (0x23, "End"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x26, "Up"),
    (0x28, "Down"),
    (0x25, "Left"),
    (0x27, "Right"),
];

impl Shortcut {
    pub const DEFAULT: Shortcut = Shortcut { with: 2, key: 0x20 };

    /// None for keys that would get in the way of typing, and for ones without a name here.
    pub fn new(with: u32, key: u32) -> Option<Shortcut> {
        let function_key = (0x70..=0x87).contains(&key);
        let named = function_key
            || (0x30..=0x39).contains(&key)
            || (0x41..=0x5A).contains(&key)
            || KEYS.iter().any(|k| k.0 == key);
        (named && (function_key || with & !4 != 0)).then_some(Shortcut { with, key })
    }

    pub fn parse(text: &str) -> Option<Shortcut> {
        let mut with = 0;
        let mut key = 0;
        for part in text.split('+').map(str::trim) {
            let same = |n: &str| n.eq_ignore_ascii_case(part);
            if let Some(w) = WITH.iter().find(|w| same(w.1)) {
                with |= w.0;
            } else if key != 0 {
                return None;
            } else if let Some(k) = KEYS.iter().find(|k| same(k.1)) {
                key = k.0;
            } else if let (Some(c), 1) = (part.chars().next().filter(char::is_ascii_alphanumeric), part.len()) {
                key = c.to_ascii_uppercase() as u32;
            } else {
                let n: u32 = part.strip_prefix(['f', 'F'])?.parse().ok()?;
                key = (1..=24).contains(&n).then_some(0x6F + n)?;
            }
        }
        Shortcut::new(with, key)
    }
}

impl std::fmt::Display for Shortcut {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for (w, name) in WITH {
            if self.with & w != 0 {
                write!(f, "{name}+")?;
            }
        }
        match KEYS.iter().find(|k| k.0 == self.key) {
            Some(k) => f.write_str(k.1),
            None if self.key >= 0x70 => write!(f, "F{}", self.key - 0x6F),
            None => write!(f, "{}", self.key as u8 as char),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub shortcut: Shortcut,
    /// The window closes after a file was opened.
    pub close: bool,
    /// What was opened before comes first.
    pub remember: bool,
    pub exclude: Vec<String>,
    pub folders: Vec<String>,
    pub lists: Vec<String>,
    pub daily: bool,
}

pub fn file() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("FindR").join("settings.txt")
}

fn parse(text: &str) -> Settings {
    let mut s = Settings {
        shortcut: Shortcut::DEFAULT,
        close: true,
        remember: true,
        exclude: Vec::new(),
        folders: Vec::new(),
        lists: Vec::new(),
        daily: false,
    };
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        match (name.trim(), value.trim().trim_matches('"')) {
            ("shortcut", v) => s.shortcut = Shortcut::parse(v).unwrap_or(Shortcut::DEFAULT),
            ("close", v) => s.close = !v.eq_ignore_ascii_case("no"),
            ("remember", v) => s.remember = !v.eq_ignore_ascii_case("no"),
            ("exclude", v) if !v.is_empty() => s.exclude.push(v.to_string()),
            ("folder", v) if !v.is_empty() => s.folders.push(v.trim_end_matches('\\').to_string()),
            ("list", v) if !v.is_empty() => s.lists.push(v.to_string()),
            ("daily", v) => s.daily = v.eq_ignore_ascii_case("yes"),
            _ => {}
        }
    }
    s
}

pub fn load() -> Settings {
    read().unwrap_or_else(|| parse(""))
}

/// Writes a copy of all settings, to keep or for another PC. Notes made by hand come along.
pub fn export(to: &Path) -> io::Result<()> {
    std::fs::write(to, read_or_first()?)
}

/// Reads such a copy. None: it can't be read, or it is some other file.
pub fn import(from: &Path) -> Option<Settings> {
    const MOST: u64 = 1 << 20;
    if std::fs::metadata(from).ok()?.len() > MOST {
        return None;
    }
    let text = decode(&std::fs::read(from).ok()?);
    is_ours(&text).then(|| parse(&text))
}

/// Any text file can be chosen by mistake, and would set everything back to how it was at first.
fn is_ours(text: &str) -> bool {
    const NAMES: [&str; 7] = ["shortcut", "close", "remember", "exclude", "folder", "list", "daily"];
    let text = text.trim_start_matches('\u{FEFF}');
    text.lines().filter_map(|l| l.split_once('=')).any(|l| NAMES.contains(&l.0.trim()))
}

/// None when there is no file, or none that can be read.
pub fn read() -> Option<Settings> {
    std::fs::read(file()).ok().map(|b| parse(&decode(&b)))
}

/// The text of a file that was written by hand. Editors save in different ways: UTF-8, UTF-16 with its mark in front,
/// and old ones in the letters of the system (ANSI). All of them are read, so that no setting is ignored without a word.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |b: &[u8], number: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = b.chunks_exact(2).map(|c: &[u8]| number([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => return utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => return utf16(rest, u16::from_be_bytes),
        _ => {}
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    const OF_THE_SYSTEM: u32 = 0;
    let mut out = vec![0u16; bytes.len()];
    // SAFETY: there is never more UTF-16 than there were bytes, and `out` has room for that
    let n = unsafe {
        MultiByteToWideChar(OF_THE_SYSTEM, 0, bytes.as_ptr(), bytes.len() as i32, out.as_mut_ptr(), out.len() as i32)
    };
    String::from_utf16_lossy(&out[..n.max(0) as usize])
}

/// Writes a file in one go: first beside it, then in its place. So a crash or a full disk in the middle leaves the old
/// file whole, and nobody reads half of the new one.
pub fn write_whole(to: &Path, data: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new("")))?;
    let beside = to.with_extension("new");
    let done = std::fs::write(&beside, data).and_then(|()| std::fs::rename(&beside, to));
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
}

/// The text with other values for one setting, where the old ones were. Everything else stays as it is.
fn with_values(text: &str, name: &str, values: &[String]) -> String {
    let new = || values.iter().map(|v| format!("{name} = {v}\r\n")).collect::<String>();
    let mut done = false;
    let mut out = String::new();
    for line in text.lines() {
        if line.split_once('=').is_some_and(|l| l.0.trim() == name) {
            if !std::mem::replace(&mut done, true) {
                out.push_str(&new());
            }
        } else {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    if !done {
        out.push_str(&new());
    }
    out
}

fn with(text: &str, s: &Settings) -> String {
    let old = parse(text);
    let mut t = text.to_string();
    let mut put = |name: &str, changed: bool, values: &[String]| {
        if changed {
            t = with_values(&t, name, values);
        }
    };
    put("shortcut", old.shortcut != s.shortcut, &[s.shortcut.to_string()]);
    put("exclude", old.exclude != s.exclude, &s.exclude);
    put("folder", old.folders != s.folders, &s.folders);
    put("list", old.lists != s.lists, &s.lists);
    let yes = |on: bool| [if on { "yes" } else { "no" }.to_string()];
    put("close", old.close != s.close, &yes(s.close));
    put("remember", old.remember != s.remember, &yes(s.remember));
    put("daily", old.daily != s.daily, &yes(s.daily));
    t
}

fn read_or_first() -> io::Result<String> {
    match std::fs::read(file()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(FIRST_TEXT.to_string()),
        r => r.map(|b| decode(&b)),
    }
}

/// Also makes the file if there is none yet. It is written as UTF-8, whatever it was before.
pub fn save(s: &Settings) -> io::Result<()> {
    let old = read_or_first()?;
    let new = with(&old, s);
    if new != old || !file().exists() {
        write_whole(&file(), new.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_in_words() {
        for t in ["Ctrl+Space", "Ctrl+Alt+F", "Alt+Shift+F12", "F9", "Win+7", "Ctrl+PageUp"] {
            assert_eq!(Shortcut::parse(t).unwrap().to_string(), t);
        }
        assert_eq!(Shortcut::parse("ctrl + space"), Some(Shortcut::DEFAULT));
        for t in ["", "A", "Shift+A", "Ctrl", "Ctrl+A+B", "Ctrl+F25", "Ctrl+Ä", "Space"] {
            assert_eq!(Shortcut::parse(t), None, "{t}");
        }
    }

    #[test]
    fn reads_what_any_editor_saved() {
        let text = "# Küche\r\nexclude = C:\\Björk\r\nshortcut = Alt+X\r\n";
        let want = parse(text);
        assert_eq!((want.exclude[0].as_str(), want.shortcut.to_string()), ("C:\\Björk", "Alt+X".to_string()));
        assert_eq!(parse(&decode(text.as_bytes())), want);
        assert_eq!(parse(&decode(&[&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat())), want);
        for (mark, bytes) in [([0xFF, 0xFE], u16::to_le_bytes as fn(u16) -> [u8; 2]), ([0xFE, 0xFF], u16::to_be_bytes)] {
            let mut b = mark.to_vec();
            b.extend(text.encode_utf16().flat_map(bytes));
            assert_eq!(parse(&decode(&b)), want);
            // half a letter at the end does no harm
            b.push(0);
            assert_eq!(parse(&decode(&b)), want);
        }
        // the letters of the system: which letter 0xF6 is depends on the PC, but the line is there, and the next one too
        let ansi = b"exclude = C:\\Bj\xF6rk\r\nshortcut = Alt+X\r\n";
        let s = parse(&decode(ansi));
        assert!(s.exclude.len() == 1 && s.exclude[0].starts_with("C:\\Bj") && !s.exclude[0].contains('\u{FFFD}'));
        assert_eq!(s.shortcut.to_string(), "Alt+X");
        assert_eq!(decode(b""), "");
    }

    #[test]
    fn knows_its_own_files() {
        let all = Settings {
            shortcut: Shortcut::parse("Alt+X").unwrap(),
            close: false,
            remember: false,
            exclude: vec!["C:\\Küche".into(), "node_modules".into()],
            folders: vec!["Z:".into()],
            lists: vec!["C:\\a.findr".into()],
            daily: true,
        };
        let file = std::env::temp_dir().join(format!("findr import {}.txt", std::process::id()));
        std::fs::write(&file, with(FIRST_TEXT, &all)).unwrap();
        assert_eq!(import(&file), Some(all));
        // what the first file says in its notes is not a setting
        assert!(is_ours(FIRST_TEXT) && !is_ours("# close = no\n") && !is_ours("") && !is_ours("a = b\nshopping\n"));
        std::fs::write(&file, "some other text").unwrap();
        assert_eq!(import(&file), None);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(import(&file), None);
    }

    #[test]
    fn written_in_one_go() {
        let dir = std::env::temp_dir().join(format!("findr settings {}", std::process::id()));
        let to = dir.join("deep").join("opened.dat");
        write_whole(&to, b"one").unwrap();
        write_whole(&to, b"two").unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(to.parent().unwrap()).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_what_was_written_by_hand() {
        let mine = "# mine\nexclude = C:\\Windows\nshortcut=Alt+X\nexclude = \"D:\\Old stuff\"\n";
        let s = parse(mine);
        assert_eq!(s.exclude, ["C:\\Windows", "D:\\Old stuff"]);
        let mut t = s.clone();
        t.shortcut = Shortcut::DEFAULT;
        let new = with(mine, &t);
        assert_eq!(new, "# mine\r\nexclude = C:\\Windows\r\nshortcut = Ctrl+Space\r\nexclude = \"D:\\Old stuff\"\r\n");
        t.exclude.remove(0);
        t.folders = vec!["Z:".into(), r"\\server\share".into()];
        t.daily = true;
        assert!(t.close);
        assert!(t.remember);
        t.remember = false;
        t.close = false;
        assert_eq!(parse(&with(&new, &t)), t);
        assert!(with(&new, &t).starts_with("# mine\r\nexclude = D:\\Old stuff\r\nshortcut"));
        assert_eq!(with(mine, &s), mine);
        assert!(parse(FIRST_TEXT).exclude.is_empty());
    }
}
