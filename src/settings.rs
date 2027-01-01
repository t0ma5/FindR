//! `%APPDATA%\FindR\settings.txt`: a few lines that can also be written by hand.

use std::io;
use std::path::PathBuf;

const FIRST_TEXT: &str = "\
# Settings of FindR. Lines with # in front do nothing.
# Changes made here by hand count from the next start of FindR.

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

/// None when there is no file, or none that can be read.
pub fn read() -> Option<Settings> {
    std::fs::read_to_string(file()).ok().map(|t| parse(&t))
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
    match std::fs::read_to_string(file()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(FIRST_TEXT.to_string()),
        r => r,
    }
}

/// Also makes the file if there is none yet.
pub fn save(s: &Settings) -> io::Result<()> {
    let old = read_or_first()?;
    let new = with(&old, s);
    if new != old || !file().exists() {
        std::fs::create_dir_all(file().parent().unwrap())?;
        std::fs::write(file(), new)?;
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
