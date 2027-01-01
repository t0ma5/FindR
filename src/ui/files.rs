//! Renaming, deleting and saving results, and the boxes of Windows for choosing a file or folder.

use super::page::{Question, Undo};
use super::*;
use findr_core::client::Place;
use findr_core::save::{self, Item, Kind};

const BACKSLASH: u16 = b'\\' as u16;

/// Like `sys::long`, for paths as Windows writes them.
fn long(p: &[u16]) -> Vec<u16> {
    let net = p.starts_with(&[BACKSLASH, BACKSLASH]);
    let mut out = utf16(if net { r"\\?\UNC\" } else { r"\\?\" });
    out.extend_from_slice(if net { &p[2..] } else { p });
    out.push(0);
    out
}

/// None when it worked, else what to tell.
pub fn move_file(from: &[u16], to: &[u16]) -> Option<&'static str> {
    if unsafe { MoveFileExW(long(from).as_ptr(), long(to).as_ptr(), 0) } != 0 {
        return None;
    }
    Some(match std::io::Error::last_os_error().raw_os_error() {
        Some(80 | 183) => text::EXISTS,
        Some(2 | 3) => text::GONE,
        Some(5) => text::NOT_ALLOWED,
        Some(32 | 33) => text::IN_USE,
        _ => text::NOT_RENAMED,
    })
}

/// A name as Windows would keep it, or None when it can't be one.
fn good_name(name: &str) -> Option<&str> {
    let name = name.trim_start().trim_end_matches([' ', '.']);
    let bad = |c: char| c < ' ' || r#"\/:*?"<>|"#.contains(c);
    (!name.is_empty() && !name.contains(bad)).then_some(name)
}

/// What lies in a folder that goes too needs no mention of its own.
fn without_contents(mut paths: Vec<Vec<u16>>) -> Vec<Vec<u16>> {
    // the backslash first, so that a folder stands right before what it holds
    paths.sort_unstable_by(|a, b| {
        let key = |c: &u16| if *c == BACKSLASH { 0 } else { *c };
        a.iter().map(key).cmp(b.iter().map(key))
    });
    let mut out: Vec<Vec<u16>> = Vec::new();
    for p in paths {
        let inside = |l: &Vec<u16>| p.starts_with(l) && p.get(l.len()).is_none_or(|&c| c == BACKSLASH);
        if !out.last().is_some_and(inside) {
            out.push(p);
        }
    }
    out
}

pub struct Rename {
    edit: H,
    path: Vec<u16>,
}

impl App {
    /// Why this can't be changed, if so.
    fn fixed(&self, id: Id) -> Option<&'static str> {
        if id.is_in_archive() {
            return Some(text::ONLY_IN_ARCHIVE);
        }
        self.store.borrow().drives[id.drive()].offline.then_some(text::ONLY_A_LIST)
    }

    // ---- rename ----

    pub fn start_rename(&self) {
        self.end_rename(false);
        let Some(&id) = self.selected().first() else { return };
        let path = self.path(id);
        if let Some(why) = self.fixed(id) {
            return self.say(why);
        }
        if path.len() <= 3 {
            return;
        }
        let Some(row) = self.rows.borrow().iter().position(|r| *r == id) else { return };
        let list = self.list.get();
        let name = &path[path.iter().rposition(|&c| c == BACKSLASH).unwrap_or(0) + 1..];
        // the ending stays unless it is changed on purpose
        let dir = self.store.borrow().drives[id.drive()].is_dir(id.slot());
        let end = name.iter().rposition(|&c| c == b'.' as u16).filter(|&i| i > 0 && !dir).unwrap_or(name.len());
        let mut text = name.to_vec();
        text.push(0);
        unsafe {
            SendMessageW(list, 0x1013, row, 0);
            let mut r = Rect::default();
            SendMessageW(list, 0x100E, row, &mut r as *mut Rect as isize);
            let (left, right) = self.columns(self.list_width())[0];
            const CHILD_VISIBLE_BORDER_SIDEWAYS: u32 = 0x5080_0080;
            let pad = self.dp(4);
            let edit = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                text.as_ptr(),
                CHILD_VISIBLE_BORDER_SIDEWAYS,
                left - pad,
                r.top + self.dp(4),
                right - left + 2 * pad,
                r.bottom - r.top - self.dp(8),
                list,
                4 as H,
                GetModuleHandleW(null()),
                null(),
            );
            let Some(f) = self.fonts.get() else { return };
            SendMessageW(edit, 0x30, f.name as usize, 1);
            SendMessageW(edit, 0xC5, 255, 0);
            SendMessageW(edit, 0xB1, 0, end as isize);
            let p = SetWindowLongPtrW(edit, -4, rename_proc as *const () as isize);
            self.rename_proc.set(Some(std::mem::transmute::<isize, Proc>(p)));
            *self.rename.borrow_mut() = Some(Rename { edit, path });
            SetFocus(edit);
        }
    }

    pub fn end_rename(&self, keep: bool) {
        let Some(r) = self.rename.borrow_mut().take() else { return };
        self.catch_up();
        let mut b = [0u16; 300];
        let n = unsafe { GetWindowTextW(r.edit, b.as_mut_ptr(), 300) } as usize;
        unsafe {
            if GetFocus() == r.edit {
                SetFocus(self.list.get());
            }
            DestroyWindow(r.edit);
        }
        if !keep {
            return;
        }
        let at = r.path.iter().rposition(|&c| c == BACKSLASH).unwrap_or(0) + 1;
        if b[..n] == r.path[at..] {
            return;
        }
        let typed = String::from_utf16_lossy(&b[..n]);
        let Some(name) = good_name(&typed) else { return self.say(text::BAD_NAME) };
        let mut to = r.path[..at].to_vec();
        to.extend(utf16(name));
        match move_file(&r.path, &to) {
            Some(problem) => self.say(problem),
            None => {
                self.say(text::RENAMED);
                *self.undo.borrow_mut() = Some(Undo::Rename(to, r.path));
            }
        }
    }

    // ---- delete ----

    pub fn delete(&self) {
        let ids = self.selected();
        if let Some(why) = ids.iter().find_map(|&id| self.fixed(id)) {
            return self.say(why);
        }
        if ids.iter().any(|&id| self.path(id).len() <= 3) {
            return self.say(text::WHOLE_DRIVE);
        }
        // these, whatever is selected when the question is answered
        let paths: Vec<Vec<u16>> = ids.iter().map(|&id| self.path(id)).collect();
        match ids.len() {
            0 => {}
            1 => self.delete_now(paths),
            n => self.ask(Question {
                title: text::delete_many(n),
                text: text::DELETE_TEXT.to_string(),
                button: text::DELETE,
                then: Box::new(move |a| a.delete_now(paths)),
                first: 0,
            }),
        }
    }

    fn delete_now(&self, paths: Vec<Vec<u16>>) {
        let paths = without_contents(paths);
        let n = paths.len();
        if n == 0 {
            return;
        }
        let mut list: Vec<u16> = Vec::new();
        for p in paths {
            list.extend_from_slice(&p);
            list.push(0);
        }
        list.push(0);
        const DELETE: u32 = 3;
        // to the bin, without the question of Windows, but it warns when something would be gone for good
        const FLAGS: u16 = 0x40 | 0x10 | 0x4000;
        let mut op = FileOperation {
            hwnd: self.window.get(),
            what: DELETE,
            from: list.as_ptr(),
            to: null(),
            flags: FLAGS,
            stopped: 0,
            names: null_mut(),
            title: null(),
        };
        let r = self.hold(|| unsafe { SHFileOperationW(&mut op) });
        const USER_SAID_NO: i32 = 1223;
        if op.stopped != 0 || r == USER_SAID_NO {
            return;
        }
        self.say(if r == 0 { text::deleted(n) } else { text::NOT_DELETED.to_string() });
    }

    // ---- save ----

    fn to_save(&self) -> Vec<Id> {
        let s = self.selected();
        if s.len() > 1 {
            s
        } else {
            self.rows.borrow().clone()
        }
    }

    pub fn save_results(&self) {
        let ids = self.to_save();
        if ids.is_empty() {
            return self.say(text::NOTHING_TO_SAVE);
        }
        // names of an encrypted drive would be readable outside it
        let own: Vec<String> = {
            let drives: HashSet<usize> = ids.iter().map(|&id| self.outside(id).drive()).collect();
            let store = self.store.borrow();
            let watching = self.watching.borrow();
            let used = |d: usize| drives.contains(&d);
            let folder = |s: &str| matches!(watching.get(s), Some((Place::Folder(_), _)));
            (0..store.drives.len())
                .filter(|&d| folder(&store.drives[d].source) && used(d))
                .map(|d| store.drives[d].source.clone())
                .collect()
        };
        if own.is_empty() {
            self.save_now(ids);
        } else {
            self.ask(Question {
                title: text::SAVE_ANYWAY.to_string(),
                text: text::save_private(&own.join(", ")),
                button: text::SAVE,
                then: Box::new(move |a| a.save_now(ids)),
                first: 1,
            });
        }
    }

    fn save_now(&self, ids: Vec<Id>) {
        // the ids mean the same names only for as long as nothing else comes in
        let Some(result) = self.hold(|| {
            let (path, chosen) = self.choose_save()?;
            Some(self.write_results(&path, Kind::of(&path).unwrap_or(chosen), &ids))
        }) else {
            return;
        };
        match result {
            Ok(()) => self.say(text::saved(ids.len())),
            Err(_) => self.say(text::NOT_WRITTEN),
        }
    }

    fn write_results(&self, path: &str, kind: Kind, ids: &[Id]) -> std::io::Result<()> {
        let mut items = ids.iter().map(|id| {
            let a = self.about(*id);
            Item { name: a.name, folder: a.folder, size: (!a.dir).then_some(a.size), mtime: a.mtime }
        });
        let mut s = [0u16; 8];
        const LIST_SEPARATOR: u32 = 0xC;
        let n = unsafe { GetLocaleInfoEx(null(), LIST_SEPARATOR, s.as_mut_ptr(), 8) };
        let separator = String::from_utf16_lossy(&s[..(n.max(1) - 1) as usize]);
        let separator = if separator.is_empty() { ",".to_string() } else { separator };
        let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
        save::write(&mut out, kind, &mut items, &separator, &text::sortable_date)?;
        std::io::Write::flush(&mut out)
    }

    // ---- boxes of Windows ----

    fn file_box(&self, save: bool, filter: &str, title: &str) -> Option<(String, usize)> {
        let filter: Vec<u16> = filter.split('|').flat_map(wide).chain([0]).collect();
        let title = wide(title);
        let mut file = vec![0u16; 4096];
        if save {
            let first = utf16(text::SAVE_NAME);
            file[..first.len()].copy_from_slice(&first);
        }
        let ending = wide("txt");
        let mut o: OpenFileName = unsafe { std::mem::zeroed() };
        o.size = std::mem::size_of::<OpenFileName>() as u32;
        o.owner = self.window.get();
        o.filter = filter.as_ptr();
        o.filter_index = 1;
        o.file = file.as_mut_ptr();
        o.file_max = file.len() as u32;
        o.title = title.as_ptr();
        // explorer style, folder must be there, keep the current folder, no "read only"
        o.flags = 0x8_0000 | 0x800 | 8 | 4 | if save { 2 } else { 0x1000 };
        if save {
            o.ending = ending.as_ptr();
        }
        let ok = unsafe { if save { GetSaveFileNameW(&mut o) } else { GetOpenFileNameW(&mut o) } };
        let n = file.iter().position(|&c| c == 0)?;
        (ok != 0).then(|| (String::from_utf16_lossy(&file[..n]), o.filter_index as usize))
    }

    fn choose_save(&self) -> Option<(String, Kind)> {
        let (p, i) = self.file_box(true, text::SAVE_KINDS, text::SAVE_RESULTS)?;
        let kind = Kind::ALL.get(i.wrapping_sub(1)).map_or(Kind::Txt, |k| k.0);
        // "x.txt" can be what Windows added by itself while another kind was chosen
        match (p.strip_suffix(".txt"), kind) {
            (Some(stem), k) if k != Kind::Txt => {
                let p = format!("{stem}.{}", Kind::ALL[i - 1].1);
                // Windows asked about the other name only
                if std::path::Path::new(&p).exists() {
                    self.say(text::EXISTS);
                    return None;
                }
                Some((p, k))
            }
            _ => Some((p, kind)),
        }
    }

    pub fn choose_list(&self) -> Option<String> {
        self.file_box(false, text::settings::LIST_KINDS, text::settings::ADD_LIST).map(|r| r.0)
    }

    pub fn choose_folder(&self, title: &str) -> Option<String> {
        let title = wide(title);
        let mut name = [0u16; 260];
        let b = BrowseInfo {
            owner: self.window.get(),
            root: null_mut(),
            name: name.as_mut_ptr(),
            title: title.as_ptr(),
            flags: 1 | 0x10 | 0x40, // real folders, a field to type in, can be resized
            callback: null(),
            l: 0,
            image: 0,
        };
        unsafe {
            let id = SHBrowseForFolderW(&b);
            if id.is_null() {
                return None;
            }
            let mut path = [0u16; 1024];
            let ok = SHGetPathFromIDListEx(id, path.as_mut_ptr(), 1024, 0);
            CoTaskMemFree(id);
            let n = path.iter().position(|&c| c == 0)?;
            (ok != 0 && n > 0).then(|| String::from_utf16_lossy(&path[..n]))
        }
    }
}

unsafe extern "system" fn rename_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    let old = APP.with(|a| a.rename_proc.get().unwrap());
    let end = |keep| APP.with(|a| a.end_rename(keep));
    match (m, w) {
        (0x100, 0x0D) => end(true),
        (0x100, 0x1B) => end(false),
        // the focus goes elsewhere: as in the Explorer, the new name counts
        (0x08, _) => {
            let r = CallWindowProcW(old, h, m, w, l);
            end(true);
            return r;
        }
        (0x102, 0x0D | 0x1B) => {}
        _ => return CallWindowProcW(old, h, m, w, l),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_cover_what_they_hold() {
        let p = ["C:\\a b", "C:\\a\\x\\y", "C:\\a", "C:\\a b\\z", "C:\\a.txt", "C:\\a\\x"].map(utf16).to_vec();
        assert_eq!(without_contents(p), ["C:\\a", "C:\\a b", "C:\\a.txt"].map(utf16));
    }

    #[test]
    fn names() {
        assert_eq!(good_name(" new name. "), Some("new name"));
        for n in ["", " ", "..", "a/b", "a\\b", "a:b", "what?", "a\nb"] {
            assert_eq!(good_name(n), None, "{n:?}");
        }
        assert_eq!(String::from_utf16_lossy(&long(&utf16(r"\\s\d\x"))), "\\\\?\\UNC\\s\\d\\x\0");
    }
}
