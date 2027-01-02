//! Places the service can't read: folders on USB, network and encrypted drives, and file lists (.findr, and .efu from Everything).
//!
//! Folders are walked with the rights of the user and watched with what Windows offers for it. Nothing about them is
//! written to the disk, and when a drive goes away its names are dropped.

use crate::client::Event;
use crate::index::{is_name, is_one_of, Index};
use crate::ntfs::{push_utf8, unix_seconds, RawName, RawVolume, CLOSED, DIR, LIVE, ROOT};
use crate::sys::{self, Watch};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

/// One file or folder as its folder lists it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entry {
    pub name: Vec<u8>,
    pub dir: bool,
    /// See `ntfs::CLOSED`.
    pub closed: bool,
    pub size: u64,
    pub mtime: u32,
}

/// What one folder holds now. The path is below the root, name by name. True when it holds more than these: something
/// that is left out, or that can't be seen.
pub type Listing = (Vec<Vec<u8>>, Vec<Entry>, bool);

/// Collects names under made-up record numbers.
struct Tree(RawVolume);

impl Tree {
    fn new() -> Tree {
        let mut t = Tree(RawVolume::default());
        for v in [&mut t.0.flags] {
            v.resize(24, 0);
        }
        t.0.size.resize(24, 0);
        t.0.mtime.resize(24, 0);
        t.0.flags[ROOT as usize] = LIVE | DIR;
        t.name(ROOT, ROOT, b".");
        t
    }
    fn name(&mut self, rec: u32, parent: u32, name: &[u8]) {
        let off = self.0.text.len() as u32;
        self.0.names.push(RawName { rec, parent, off, len: name.len() as u16 });
        self.0.text.extend_from_slice(name);
    }
    fn add(&mut self, parent: u32, e: &Entry) -> u32 {
        let rec = self.0.flags.len() as u32;
        self.0.flags.push(LIVE | if e.dir { DIR } else { 0 } | if e.closed { CLOSED } else { 0 });
        self.0.size.push(e.size);
        self.0.mtime.push(e.mtime);
        self.name(rec, parent, &e.name);
        rec
    }
}

/// "E:\Photos\2026" is "E:" and ["Photos", "2026"]; "\\server\share\x" is "\\server\share" and ["x"].
pub fn split_root(path: &str) -> (&str, Vec<&str>) {
    let path = path.trim_end_matches('\\');
    let root = if let Some(rest) = path.strip_prefix(r"\\") {
        let mut ends = rest.match_indices('\\').map(|(i, _)| i + 2);
        ends.nth(1).unwrap_or(path.len())
    } else {
        path.find('\\').unwrap_or(path.len())
    };
    (&path[..root], path[root..].split('\\').filter(|p| !p.is_empty()).collect())
}

/// What a folder holds: the entry, its path, and whether to go into it. Also if something is left out, or can't be seen.
fn list(dir: &str, exclude: &[String]) -> io::Result<(Vec<(Entry, String, bool)>, bool)> {
    let (names, paths): (Vec<String>, Vec<String>) =
        exclude.iter().map(|x| x.trim_end_matches('\\').to_lowercase()).partition(|x| is_name(x));
    let mut out = Vec::new();
    let mut more = false;
    for e in std::fs::read_dir(sys::long(&format!("{dir}\\")))? {
        let Ok((e, m)) = e.and_then(|e| e.metadata().map(|m| (e, m))) else {
            more = true;
            continue;
        };
        let name = e.file_name();
        let path = format!("{dir}\\{}", name.to_string_lossy());
        if !paths.is_empty() && paths.contains(&path.to_lowercase()) {
            more = true;
            continue;
        }
        let mut bytes = Vec::new();
        push_utf8(name.encode_wide(), &mut bytes);
        let is_dir = m.file_attributes() & 0x10 != 0;
        if is_dir && is_one_of(&bytes, &names) {
            more = true;
            continue;
        }
        let size = if is_dir { 0 } else { m.len() };
        // links to other folders are listed, but not followed
        let go_in = is_dir && !m.file_type().is_symlink();
        const REPARSE_POINT: u32 = 0x400;
        let closed = m.file_attributes() & REPARSE_POINT != 0;
        out.push((Entry { name: bytes, dir: is_dir, closed, size, mtime: unix_seconds(m.last_write_time()) }, path, go_in));
    }
    Ok((out, more))
}

/// Walks a folder with all it holds.
pub fn read_folder(path: &str, exclude: &[String], stop: &dyn Fn() -> bool) -> io::Result<Index> {
    let (root, above) = split_root(path);
    let path = path.trim_end_matches('\\');
    let mut t = Tree::new();
    let mut at = ROOT;
    for name in above {
        at = t.add(at, &Entry { name: name.into(), dir: true, ..Default::default() });
    }
    let mut todo = vec![(at, path.to_string())];
    let mut first = true;
    while let Some((rec, dir)) = todo.pop() {
        if stop() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let (entries, more) = match list(&dir, exclude) {
            Ok(e) => e,
            Err(e) if first => return Err(e),
            Err(_) => (Vec::new(), true), // a folder we may not open
        };
        first = false;
        if more {
            t.0.flags[rec as usize] |= CLOSED;
        }
        for (e, path, go_in) in entries {
            let r = t.add(rec, &e);
            if go_in {
                todo.push((r, path));
            }
        }
    }
    let mut x = Index::build(t.0, root, &[]);
    x.source = path.to_string();
    Ok(x)
}

/// Turns what Windows reported into folders to look at again, the upper ones first.
fn look_again(path: &str, changes: &[(u32, String)], exclude: &[String]) -> Vec<Listing> {
    const ADDED: u32 = 1;
    const NEW_NAME: u32 = 5;
    let mut dirs: BTreeSet<(usize, String)> = BTreeSet::new();
    // folders that hold more than is known here
    let mut closed: HashSet<String> = HashSet::new();
    let depth = |p: &str| p.matches('\\').count();
    for (what, rel) in changes {
        let full = format!("{path}\\{rel}");
        let parent = full.rsplit_once('\\').map_or(path, |p| p.0).to_string();
        dirs.insert((depth(&parent), parent));
        // a folder that is new here may have brought its contents along
        if matches!(*what, ADDED | NEW_NAME) {
            let mut todo = vec![full];
            while let Some(d) = todo.pop() {
                let Ok((entries, more)) = list(&d, exclude) else {
                    // a file, or a folder we may not open
                    if std::fs::symlink_metadata(sys::long(&d)).is_ok_and(|m| m.is_dir()) {
                        closed.insert(d);
                    }
                    continue;
                };
                todo.extend(entries.into_iter().filter(|e| e.2).map(|e| e.1));
                if more {
                    closed.insert(d.clone());
                }
                dirs.insert((depth(&d), d));
            }
        }
    }
    let mut out = Vec::new();
    for (_, d) in dirs {
        // not to be opened any more: then the folder above shows that it is gone
        // `more`: a folder that was here before is told by nobody else that it is not empty
        let Ok((entries, more)) = list(&d, exclude) else { continue };
        let below = split_root(&d).1.iter().map(|n| n.as_bytes().to_vec()).collect();
        let entry = |(e, path, _): (Entry, String, bool)| Entry { closed: e.closed || closed.contains(&path), ..e };
        out.push((below, entries.into_iter().map(entry).collect(), more));
    }
    out
}

/// Waits in small steps, so that stopping doesn't take long.
fn pause(seconds: u64, stop: &dyn Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end && !stop() {
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Keeps a folder up to date until `stop`. `daily`: read it all again every night at 3:00.
pub fn follow_folder(path: &str, exclude: &[String], daily: bool, stop: &dyn Fn() -> bool, tell: &dyn Fn(Event)) {
    let path = path.trim_end_matches('\\');
    let there = || std::fs::metadata(sys::long(&format!("{path}\\"))).is_ok_and(|m| m.is_dir());
    let mut said_gone = false;
    // how often in a row more changed than Windows could tell
    let mut floods = 0usize;
    while !stop() {
        // Then everything is read again. A folder that is this busy all the time would be read without end, so the
        // breaks get longer.
        if floods > 0 {
            pause([2, 5, 15, 60, 300][floods.min(5) - 1], stop);
        }
        if !there() {
            if !said_gone {
                said_gone = true;
                tell(Event::Gone(path.to_string()));
            }
            pause(5, stop);
            continue;
        }
        said_gone = false;
        // watching starts first, so nothing is missed while reading
        let mut watch = Watch::new(path).ok();
        match read_folder(path, exclude, stop) {
            Ok(x) => tell(Event::Put(path.to_string(), vec![x])),
            Err(e) => {
                if !stop() {
                    tell(Event::Failed(path.to_string(), e.to_string()));
                }
                pause(10, stop);
                continue;
            }
        }
        let read_at = sys::now_and_last_three().0;
        loop {
            if stop() {
                return;
            }
            let news = match &mut watch {
                Some(w) => w.next(5000),
                None => {
                    pause(5, stop);
                    Ok(None)
                }
            };
            match news {
                Ok(None) => {
                    floods = 0;
                    if !there() || daily && read_at < sys::now_and_last_three().1 {
                        break;
                    }
                }
                Ok(Some(mut changes)) if !changes.is_empty() => {
                    std::thread::sleep(Duration::from_millis(200));
                    let mut missed = false;
                    while let Some(Ok(Some(more))) = watch.as_mut().map(|w| w.next(0)) {
                        missed |= more.is_empty();
                        changes.extend(more);
                        if missed || changes.len() > 20_000 {
                            break;
                        }
                    }
                    if missed || changes.len() > 20_000 {
                        floods += 1;
                        break;
                    }
                    floods = 0;
                    let folders = look_again(path, &changes, exclude);
                    if !folders.is_empty() {
                        tell(Event::Folders(path.to_string(), folders));
                    }
                }
                // too much at once for Windows to tell, or the drive went away
                _ => {
                    floods += 1;
                    break;
                }
            }
        }
    }
}

// ---- file lists ----

/// Cuts a CSV text into lines of fields. Fields in quotes may hold commas and line breaks.
fn csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                it.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut field)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// Reads a file list: one index for each drive in it.
pub fn read_list(file: &str, text: &str) -> io::Result<Vec<Index>> {
    let rows = csv(text.trim_start_matches('\u{FEFF}'));
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "this is not a file list");
    let head = rows.first().ok_or_else(bad)?;
    let column = |n: &str| head.iter().position(|h| h.eq_ignore_ascii_case(n));
    let name = column("Filename").ok_or_else(bad)?;
    let (size, date, attributes) = (column("Size"), column("Date Modified"), column("Attributes"));

    struct Root {
        tree: Tree,
        known: HashMap<String, u32>,
        /// Files of a list that doesn't say what is a folder, by path in small letters.
        files: HashMap<String, u32>,
        /// Sizes the list gives for folders, by record.
        given: HashMap<u32, u64>,
    }
    let mut roots: Vec<(String, Root)> = Vec::new();
    for row in &rows[1..] {
        let Some(path) = row.get(name).filter(|p| !p.is_empty()) else { continue };
        let field = |c: Option<usize>| c.and_then(|c| row.get(c)).map_or("", String::as_str);
        let number = |c| field(c).parse::<u64>().unwrap_or(0);
        let (root, parts) = split_root(path);
        let r = match roots.iter().position(|r| r.0.eq_ignore_ascii_case(root)) {
            Some(i) => i,
            None => {
                roots.push((root.to_string(), Root { tree: Tree::new(), known: HashMap::new(), files: HashMap::new(), given: HashMap::new() }));
                roots.len() - 1
            }
        };
        let r = &mut roots[r].1;
        let mtime = match number(date) {
            0 => 0,
            t => unix_seconds(t),
        };
        let dir = number(attributes) & 0x10 != 0;
        let Some((last, above)) = parts.split_last() else {
            r.tree.0.mtime[ROOT as usize] = mtime;
            r.given.insert(ROOT, number(size));
            continue;
        };
        // folders that the list doesn't name itself, or names only later
        let mut at = ROOT;
        let mut so_far = String::new();
        for part in above {
            so_far.push('\\');
            so_far.push_str(&part.to_lowercase());
            at = match r.known.get(&so_far) {
                Some(&rec) => rec,
                None => {
                    let rec = match r.files.remove(&so_far) {
                        // it was taken for a file, but something lies in it: not a second entry for the folder
                        Some(rec) => {
                            r.tree.0.flags[rec as usize] |= DIR;
                            r.given.insert(rec, r.tree.0.size[rec as usize]);
                            rec
                        }
                        None => r.tree.add(at, &Entry { name: part.as_bytes().into(), dir: true, ..Default::default() }),
                    };
                    r.known.insert(so_far.clone(), rec);
                    rec
                }
            };
        }
        so_far.push('\\');
        so_far.push_str(&last.to_lowercase());
        if let Some(&rec) = r.known.get(&so_far) {
            r.tree.0.mtime[rec as usize] = mtime;
            r.given.insert(rec, number(size));
            continue;
        }
        let rec = r.tree.add(at, &Entry { name: last.as_bytes().into(), dir, closed: false, size: number(size), mtime });
        if dir {
            r.known.insert(so_far, rec);
            r.given.insert(rec, number(size));
        } else if attributes.is_none() {
            r.files.insert(so_far, rec);
        }
    }
    Ok(roots
        .into_iter()
        .map(|(root, r)| {
            let mut x = Index::build(r.tree.0, &root, &[]);
            x.source = file.to_string();
            x.offline = true;
            // the list may hold a folder without all that is in it
            x.give_sizes(r.given);
            x
        })
        .collect())
}

/// Reads a file list again whenever it changes.
pub fn follow_list(file: &str, stop: &dyn Fn() -> bool, tell: &dyn Fn(Event)) {
    let mut seen = None;
    while !stop() {
        let now = std::fs::metadata(Path::new(file)).map(|m| (m.last_write_time(), m.len())).map_err(|e| e.to_string());
        if seen.as_ref() != Some(&now) {
            let read = std::fs::read(file).and_then(|b| read_list(file, &String::from_utf8_lossy(&b)));
            match read {
                Ok(x) => tell(Event::Put(file.to_string(), x)),
                Err(e) => tell(Event::Failed(file.to_string(), e.to_string())),
            }
            seen = Some(now);
        }
        pause(5, stop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(x: &Index) -> Vec<String> {
        let mut v: Vec<_> =
            (0..x.len()).filter(|&i| x.visible.has(i)).map(|i| String::from_utf8(x.path(i)).unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn roots() {
        assert_eq!(split_root(r"E:\Photos\2026\"), ("E:", vec!["Photos", "2026"]));
        assert_eq!(split_root(r"Z:\"), ("Z:", vec![]));
        assert_eq!(split_root(r"\\server\share\x\y"), (r"\\server\share", vec!["x", "y"]));
        assert_eq!(split_root(r"\\server\share"), (r"\\server\share", vec![]));
    }

    #[test]
    fn reads_file_lists() {
        let text = "\u{FEFF}Filename,Size,Date Modified,Date Created,Attributes\r\n\
            \"E:\\a, b\\x \"\"y\"\".txt\",1234,133444736000000000,,32\r\n\
            \"E:\\a, b\",,133444736000000000,,16\r\n\
            E:\\Empty,700,,,16\r\n\
            \"F:\\ä.bin\",5000000000,,,\r\n";
        let x = read_list("l.efu", text).unwrap();
        assert_eq!(paths(&x[0]), ["E:", "E:\\Empty", "E:\\a, b", "E:\\a, b\\x \"y\".txt"]);
        assert_eq!(paths(&x[1]), ["F:", "F:\\ä.bin"]);
        let file = (0..x[0].len()).find(|&i| !x[0].is_dir(i)).unwrap();
        assert_eq!((x[0].size(file), x[0].mtime[file]), (1234, 1_700_000_000));
        let dir = (0..x[0].len()).find(|&i| x[0].names.get(i) == b"a, b").unwrap();
        assert!(x[0].is_dir(dir) && x[0].mtime[dir] == 1_700_000_000);
        // a folder has what the list says or what its files add up to, whichever is more; nothing counts twice above
        let size = |name: &str| x[0].size((0..x[0].len()).find(|&i: &usize| x[0].names.get(i) == name.as_bytes()).unwrap());
        assert_eq!((size("a, b"), size("Empty"), size("E:")), (1234, 700, 1934));
        assert!(x[1].size(1) == 5_000_000_000 && x[1].offline);
        assert!(read_list("l.efu", "hello").is_err());
    }

    /// A list that doesn't say what is a folder, and names a folder before what lies in it.
    #[test]
    fn lists_without_attributes_have_each_folder_once() {
        let text = "Filename,Size\r\nE:\\docs,10\r\nE:\\docs\\a.txt,5\r\nE:\\b.txt,7\r\n";
        let x = read_list("l.csv", text).unwrap();
        assert_eq!(paths(&x[0]), ["E:", "E:\\b.txt", "E:\\docs", "E:\\docs\\a.txt"]);
        let docs = (0..x[0].len()).find(|&i: &usize| x[0].names.get(i) == b"docs").unwrap();
        assert!(x[0].is_dir(docs) && x[0].size(docs) == 10);
    }

    /// Changes a real folder and compares what was followed with a fresh walk.
    #[test]
    fn folder_changes_equal_a_fresh_walk() {
        let base = std::env::temp_dir().join(format!("findr-places-{}", std::process::id()));
        let b = |p: &str| base.join(p);
        std::fs::create_dir_all(b("one/two/three")).unwrap();
        std::fs::create_dir_all(b("skip")).unwrap();
        std::fs::write(b("one/two/ä.txt"), "abc").unwrap();
        std::fs::write(b("skip/hidden.txt"), "abc").unwrap();
        let path = base.to_str().unwrap().to_string();
        let exclude = [format!("{path}\\SKIP\\")];
        let never = || false;
        let mut watch = Watch::new(&path).unwrap();
        let mut x = read_folder(&path, &exclude, &never).unwrap();
        assert!(paths(&x).contains(&format!("{path}\\one\\two\\ä.txt")));
        assert!(!paths(&x).iter().any(|p| p.contains("skip")));

        std::fs::rename(b("one/two"), b("moved")).unwrap();
        std::fs::write(b("moved/three/new.bin"), vec![0; 5000]).unwrap();
        std::fs::write(b("moved/ä.txt"), "longer now").unwrap();
        std::fs::create_dir_all(b("fresh/deep/er")).unwrap();
        std::fs::create_dir_all(b("fresh/nothing")).unwrap();
        std::fs::write(b("fresh/nothing.txt"), "").unwrap();
        std::fs::write(b("fresh/deep/er/f.txt"), "f").unwrap();
        std::fs::remove_dir(b("one")).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let mut changes = Vec::new();
        while let Some(more) = watch.next(300).unwrap() {
            assert!(!more.is_empty());
            changes.extend(more);
        }
        let mut touched = Vec::new();
        for (below, entries, more) in look_again(&path, &changes, &exclude) {
            x.apply_folder(&below, &entries, more, &mut touched);
        }
        x.refresh();
        x.add_up(&mut touched);
        let fresh = read_folder(&path, &exclude, &never).unwrap();
        assert_eq!(paths(&x), paths(&fresh));
        // "fresh/deep/er" has a file, "moved/three" too; nothing else is a folder without anything in it
        let bare = |x: &Index| {
            let h = x.holders();
            let mut v: Vec<_> =
                (0..x.len()).filter(|&i| x.visible.has(i) && x.is_bare(i, &h)).map(|i| x.path(i)).collect();
            v.sort();
            v
        };
        assert_eq!(bare(&x), bare(&fresh));
        let ends: Vec<_> = ["fresh\\nothing", "fresh\\nothing.txt"].map(|e| format!("{path}\\{e}").into_bytes()).into();
        assert_eq!(bare(&x), ends);
        let sizes = |x: &Index| {
            let mut v: Vec<_> = (0..x.len()).filter(|&i| x.visible.has(i)).map(|i| (x.path(i), x.size(i))).collect();
            v.sort();
            v
        };
        assert_eq!(sizes(&x), sizes(&fresh));
        drop(watch);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
