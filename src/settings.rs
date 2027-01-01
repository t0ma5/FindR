//! `%APPDATA%\FindR\settings.txt`: a few lines that can also be written by hand.

use std::io;
use std::path::PathBuf;

const FIRST_TEXT: &str = "\
# Settings of FindR. Lines with # in front do nothing.
# Changes made here by hand count from the next start of FindR.

shortcut = Ctrl+Space

# Folders to leave out, one in each line:
# exclude = C:\\Windows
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

pub struct Settings {
    pub shortcut: Shortcut,
    pub exclude: Vec<String>,
}

pub fn file() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("FindR").join("settings.txt")
}

fn parse(text: &str) -> Settings {
    let mut s = Settings { shortcut: Shortcut::DEFAULT, exclude: Vec::new() };
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        match (name.trim(), value.trim().trim_matches('"')) {
            ("shortcut", v) => s.shortcut = Shortcut::parse(v).unwrap_or(Shortcut::DEFAULT),
            ("exclude", v) if !v.is_empty() => s.exclude.push(v.to_string()),
            _ => {}
        }
    }
    s
}

pub fn load() -> Settings {
    parse(&std::fs::read_to_string(file()).unwrap_or_default())
}

/// The text with another shortcut. Everything else in it stays as it is.
fn with_shortcut(text: &str, s: Shortcut) -> String {
    let mut done = false;
    let mut out = String::new();
    for line in text.lines() {
        if !done && line.split_once('=').is_some_and(|l| l.0.trim() == "shortcut") {
            out.push_str(&format!("shortcut = {s}"));
            done = true;
        } else {
            out.push_str(line);
        }
        out.push_str("\r\n");
    }
    if !done {
        out.push_str(&format!("shortcut = {s}\r\n"));
    }
    out
}

fn read_or_first() -> io::Result<String> {
    match std::fs::read_to_string(file()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(FIRST_TEXT.to_string()),
        r => r,
    }
}

pub fn save_shortcut(s: Shortcut) -> io::Result<()> {
    let text = with_shortcut(&read_or_first()?, s);
    std::fs::create_dir_all(file().parent().unwrap())?;
    std::fs::write(file(), text)
}

/// Makes sure there is a file to open.
pub fn create(s: Shortcut) -> io::Result<()> {
    if file().exists() {
        return Ok(());
    }
    save_shortcut(s)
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
    fn keeps_what_was_written_by_hand() {
        let mine = "# mine\nexclude = C:\\Windows\nshortcut=Alt+X\nexclude = \"D:\\Old stuff\"\n";
        let s = parse(mine);
        assert_eq!(s.exclude, ["C:\\Windows", "D:\\Old stuff"]);
        let new = with_shortcut(mine, Shortcut::DEFAULT);
        assert_eq!(new, "# mine\r\nexclude = C:\\Windows\r\nshortcut = Ctrl+Space\r\nexclude = \"D:\\Old stuff\"\r\n");
        assert!(parse(FIRST_TEXT).exclude.is_empty());
    }
}
