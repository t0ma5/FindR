//! Choosing a folder or a file list without a box of Windows: type a part of its name or its path, or go through the
//! folders. It uses the list of the settings page.

use super::page::Line;
use super::*;
use findr_core::places::split_root;

#[derive(Clone, Copy, PartialEq)]
pub enum For {
    Exclude,
    Folder,
    List,
}

/// One thing that can be opened or chosen.
#[derive(Clone)]
pub struct Found {
    path: String,
    name: String,
    /// Only files can't be gone into.
    dir: bool,
    /// Not one folder, but each with this name. So many there are now.
    every: Option<usize>,
}

pub struct Pick {
    pub what: For,
    /// The folder that is shown. None: the drives.
    at: Option<String>,
    shown: Vec<Found>,
    /// Counts the listings, so that a late one is not taken for the one asked for.
    number: u32,
}

/// Number, folder, what it holds.
pub type Listing = (u32, String, Option<Vec<Found>>);

/// More than anyone reads: then another letter helps more.
const MOST: usize = 200;

const LISTS: [&str; 2] = [".findr", ".efu"];

fn is_path(typed: &str) -> bool {
    typed.as_bytes().get(1) == Some(&b':') || typed.starts_with(r"\\")
}

/// The folder to list, and what the names in it must begin with.
fn cut_path(typed: &str) -> (String, String) {
    let (root, below) = split_root(typed);
    match below.split_last() {
        Some((last, above)) if !typed.ends_with('\\') => {
            let dir = std::iter::once(root).chain(above.iter().copied()).collect::<Vec<_>>().join("\\");
            (dir, last.to_lowercase())
        }
        _ => (typed.trim_end_matches('\\').to_string(), String::new()),
    }
}

fn read(dir: &str, files: bool) -> Option<Vec<Found>> {
    let mut v: Vec<Found> = std::fs::read_dir(sys::long(&format!("{dir}\\")))
        .ok()?
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().to_string_lossy().into_owned();
            let dir_entry = e.file_type().ok()?.is_dir();
            let wanted = dir_entry || files && LISTS.iter().any(|e| name.to_lowercase().ends_with(e));
            wanted.then(|| Found { path: format!("{dir}\\{name}"), name, dir: dir_entry, every: None })
        })
        .collect();
    v.sort_by_cached_key(|f| (!f.dir, f.name.to_lowercase()));
    Some(v)
}

impl App {
    pub fn make_pick_field(&self, w: H, instance: H) {
        unsafe {
            const CHILD_SCROLLS_SIDEWAYS: u32 = 0x4000_0080;
            let field = CreateWindowExW(
                0, wide("EDIT").as_ptr(), null(), CHILD_SCROLLS_SIDEWAYS, 0, 0, 0, 0, w, 6 as H, instance, null(),
            );
            self.pick_field.set(field);
            SendMessageW(field, 0xC5, 1000, 0);
            let p = SetWindowLongPtrW(field, -4, pick_proc as *const () as isize);
            self.pick_proc.set(Some(std::mem::transmute::<isize, Proc>(p)));
        }
    }

    pub fn start_pick(&self, what: For) {
        // nothing from before: not an Undo without its note, and not an Enter that waited when the window went away
        self.undo.borrow_mut().take();
        self.pick_late.set(None);
        *self.pick.borrow_mut() = Some(Pick { what, at: None, shown: Vec::new(), number: 0 });
        let cue = match what {
            For::Exclude => text::pick::EXCLUDE(),
            For::Folder => text::pick::FOLDER(),
            For::List => text::pick::LIST(),
        };
        unsafe { SendMessageW(self.pick_field.get(), 0x1501, 1, wide(cue).as_ptr() as isize) };
        self.note.borrow_mut().clear();
        self.go(Page::Pick);
        self.clear_pick_field();
        self.show_pick();
    }

    fn clear_pick_field(&self) {
        unsafe { SetWindowTextW(self.pick_field.get(), wide("").as_ptr()) };
    }

    /// Shows what fits to the place and to what is typed.
    pub fn show_pick(&self) {
        unsafe { KillTimer(self.window.get(), TIMER_PICK) };
        // an Enter that is waiting already stays
        self.pick_late.set(Some(self.pick_late.get().flatten()));
        let typed = text_of(self.pick_field.get()).trim_matches([' ', '"']).to_string();
        let Some((what, at)) = self.pick.borrow().as_ref().map(|p| (p.what, p.at.clone())) else { return };
        if is_path(&typed) {
            return self.list_folder(cut_path(&typed).0);
        }
        // what is on USB and network drives is not known by name: there the typing only narrows what is shown
        if what != For::Folder && (!typed.is_empty() || what == For::List && at.is_none()) {
            return self.set_picks(None, Some(self.by_name(what, &typed)));
        }
        match at {
            Some(dir) => self.list_folder(dir),
            None => self.set_picks(None, Some(self.drives(what))),
        }
    }

    fn drives(&self, what: For) -> Vec<Found> {
        let own = sys::ntfs_drives();
        let all = sys::all_drives().into_iter();
        // built-in drives are searched anyway
        all.filter(|d| what != For::Folder || !own.contains(d))
            .map(|d| Found { name: format!("{d}\\"), path: d, dir: true, every: None })
            .collect()
    }

    /// FindR knows all folders on the built-in drives already.
    fn by_name(&self, what: For, typed: &str) -> Vec<Found> {
        let q = Query::parse(&format!("{} {typed}", if what == For::List { "ext:findr;efu" } else { "folder:" }));
        let ids = self.store.borrow_mut().find(&q, self.sort.get().0);
        let store = self.store.borrow();
        let lower = typed.to_lowercase();
        let mut v: Vec<(u8, usize, Id)> = ids
            .into_iter()
            .filter(|id| !store.drives[id.drive()].offline)
            .map(|id| {
                let name = String::from_utf8_lossy(store.drives[id.drive()].names.get(id.slot())).to_lowercase();
                // the word can also stand in a folder above
                let rank = if name == lower {
                    0
                } else if name.starts_with(&lower) {
                    1
                } else if name.contains(&lower) {
                    2
                } else {
                    3
                };
                (rank, id)
            })
            .map(|(rank, id)| (rank, if rank < 3 { store.path(id).len() } else { usize::MAX }, id))
            .collect();
        let same = v.iter().filter(|v| v.0 == 0).count();
        v.sort_by_key(|v| (v.0, v.1));
        v.truncate(MOST);
        let every = (what == For::Exclude && same > 0).then(|| Found {
            path: typed.to_string(),
            name: text::pick::every(typed),
            dir: false,
            every: Some(same),
        });
        let found = v
            .into_iter()
            .map(|(_, _, id)| {
                let path = String::from_utf8_lossy(&store.path(id)).into_owned();
                let name = path.rsplit('\\').next().unwrap_or(&path).to_string();
                Found { path, name, dir: what != For::List, every: None }
            });
        every.into_iter().chain(found).collect()
    }

    /// In a thread of its own: a drive that sleeps or a network can take its time.
    fn list_folder(&self, dir: String) {
        let (number, files) = {
            let mut pick = self.pick.borrow_mut();
            let Some(p) = pick.as_mut() else { return };
            p.number += 1;
            (p.number, p.what == For::List)
        };
        let (answers, to) = (self.listed.clone(), self.window.get() as usize);
        std::thread::spawn(move || {
            let all = read(&dir, files);
            answers.lock().unwrap().push((number, dir, all));
            unsafe { PostMessageW(to as H, WM_LISTED, 0, 0) };
        });
    }

    pub fn take_listed(&self) {
        for (number, dir, all) in std::mem::take(&mut *self.listed.lock().unwrap()) {
            if self.page.get() != Page::Pick || self.pick.borrow().as_ref().is_none_or(|p| p.number != number) {
                continue;
            }
            let typed = text_of(self.pick_field.get()).trim_matches([' ', '"']).to_string();
            let begin = if is_path(&typed) { cut_path(&typed).1 } else { typed.to_lowercase() };
            let Some(mut all) = all else {
                self.set_picks(Some(dir), None);
                continue;
            };
            all.retain(|f| f.name.to_lowercase().starts_with(&begin));
            self.set_picks(Some(dir), Some(all));
        }
    }

    /// `shown`: None when the folder can't be opened, then it can't be chosen either.
    fn set_picks(&self, at: Option<String>, shown: Option<Vec<Found>>) {
        let opened = shown.is_some();
        let shown = shown.unwrap_or_default();
        let mut lines = Vec::new();
        {
            let mut pick = self.pick.borrow_mut();
            let Some(p) = pick.as_mut() else { return };
            if at.is_none() {
                p.number += 1; // a listing that is still on its way is not wanted any more
            }
            if let Some(dir) = &at {
                let root = split_root(dir).1.is_empty();
                lines.push(Line::pick(dir, text::pick::UP(), Act::Up(opened && self.can_take(p.what, true, root))));
            }
            for (i, f) in shown.iter().enumerate() {
                let root = split_root(&f.path).1.is_empty();
                // where it lies, when that isn't clear from the line above
                let note = match f.every {
                    Some(n) => text::pick::every_note(n),
                    None if at.is_some() || root => String::new(),
                    None => f.path[..f.path.len() - f.name.len() - 1].to_string(),
                };
                let can = f.every.is_some() || self.can_take(p.what, f.dir, root);
                lines.push(Line::pick(&f.name, &note, Act::Pick(i, can)));
            }
            if shown.is_empty() {
                let t = match p.what {
                    _ if !opened => text::pick::NOT_OPENED(),
                    For::Folder if at.is_none() => text::pick::NO_DRIVES(),
                    _ => text::NOTHING(),
                };
                lines.push(Line::pick(t, "", Act::Nothing));
            }
            p.shown = shown;
            p.at = at;
        }
        // one Enter too many must not leave out every folder with this name
        let every = self.pick.borrow().as_ref().is_some_and(|p| p.shown.first().is_some_and(|f| f.every.is_some()));
        let first = if lines.len() > 1 && (every || matches!(lines[0].act(), Act::Up(_))) { 1 } else { 0 };
        let n = lines.len();
        *self.lines.borrow_mut() = lines;
        let l = self.lines_list.get();
        unsafe {
            SendMessageW(l, 0x102F, n, 0);
            self.select_in(l, -1, false);
            self.select_in(l, first, true);
            SendMessageW(l, 0x1013, 0, 0);
            InvalidateRect(l, null(), 0);
            InvalidateRect(self.window.get(), null(), 0);
        }
        self.fit_column();
        // Enter was pressed before this was there
        if let Some(Some(take)) = self.pick_late.take() {
            self.press_pick(first, take);
        }
    }

    /// What is shown belongs to older words: then the press waits for the new ones.
    fn enter_pick(&self, row: isize, take: bool) {
        if self.pick_late.get().is_some() {
            self.pick_late.set(Some(Some(take)));
        } else {
            self.press_pick(row, take);
        }
    }

    /// Back to the settings, to the line that was pressed.
    pub fn leave_pick(&self) {
        let what = self.pick.borrow_mut().take().map(|p| p.what);
        self.pick_late.set(None);
        self.go(Page::Settings);
        if let Some(w) = what {
            self.show_add_line(w);
        }
    }

    fn can_take(&self, what: For, dir: bool, root: bool) -> bool {
        match what {
            For::Exclude => dir && !root,
            For::Folder => dir,
            For::List => !dir,
        }
    }

    /// `take`: choose it instead of going into it.
    pub fn press_pick(&self, row: isize, take: bool) {
        let Some(act) = self.lines.borrow().get(row as usize).map(Line::act) else { return };
        let (at, found) = {
            let pick = self.pick.borrow();
            let Some(p) = pick.as_ref() else { return };
            let found = if let Act::Pick(i, _) = act { p.shown.get(i).cloned() } else { None };
            (p.at.clone(), found)
        };
        match (act, at, found) {
            (Act::Up(true), Some(dir), _) if take => self.picked(dir),
            (Act::Up(_), ..) if !take => self.pick_up(),
            (Act::Pick(_, can), _, Some(f)) if can && (take || !f.dir) => self.picked(f.path),
            (Act::Pick(..), _, Some(f)) if f.dir && !take => {
                if let Some(p) = self.pick.borrow_mut().as_mut() {
                    p.at = Some(f.path);
                }
                self.clear_pick_field();
                self.show_pick();
            }
            _ => {}
        }
    }

    /// To the folder above, or to the drives.
    pub fn pick_up(&self) {
        if let Some(p) = self.pick.borrow_mut().as_mut() {
            p.at = p.at.take().filter(|d| !split_root(d).1.is_empty()).map(|d| d.rsplit_once('\\').unwrap().0.to_string());
        }
        self.clear_pick_field();
        self.show_pick();
    }

    fn picked(&self, path: String) {
        let Some(what) = self.pick.borrow().as_ref().map(|p| p.what) else { return };
        self.leave_pick();
        self.add_picked(what, path);
        self.show_add_line(what);
    }

    /// How wide the word "Choose" is at the right of a line, with some room around it.
    pub fn take_width(&self) -> i32 {
        self.dp(SIDE - EDGE + 90)
    }

    fn pick_key(&self, m: u32, w: usize) -> Option<isize> {
        let list = self.lines_list.get();
        match (m, w) {
            (0x100, 0x1B) => self.leave_pick(),
            (0x100, 0x0D) => self.enter_pick(unsafe { SendMessageW(list, 0x100C, usize::MAX, 2) }, ctrl_down()),
            (0x100, 0x26 | 0x28 | 0x21 | 0x22) => {
                unsafe { SendMessageW(list, 0x100, w, 0) };
            }
            (0x100, 0x09) => unsafe {
                SetFocus(list);
            },
            (0x100, 0x08) if text_of(self.pick_field.get()).is_empty() => self.pick_up(),
            (0x102, 0x0D | 0x0A | 0x1B | 0x09) => {}
            _ => return None,
        }
        Some(0)
    }

    /// Keys in the list while choosing.
    pub fn pick_list_key(&self, m: u32, w: usize, row: isize) -> Option<isize> {
        let field = self.pick_field.get();
        match (m, w) {
            (0x100, 0x1B) => self.leave_pick(),
            (0x100, 0x0D) => self.enter_pick(row, ctrl_down()),
            (0x100, 0x08) => self.pick_up(),
            (0x100, 0x09) => unsafe {
                SetFocus(field);
            },
            // typing goes on in the field
            (0x102, 33..) => unsafe {
                SetFocus(field);
                SendMessageW(field, 0xB1, END, -1);
                SendMessageW(field, m, w, 0);
            },
            (0x102, _) => {}
            _ => return None,
        }
        Some(0)
    }

    pub fn paint_pick(&self, pen: &Pen, f: &Fonts, r: Rect) {
        let dp = |n| self.dp(n);
        let top = r.bottom - dp(STATUS);
        if self.note.borrow().is_empty() {
            let hint = if self.pick.borrow().as_ref().is_some_and(|p| p.what == For::List) {
                text::pick::HINT_LIST()
            } else {
                text::pick::HINT()
            };
            pen.plain(hint, f.note, QUIET, Rect { left: dp(SIDE), top, right: r.right - dp(SIDE), bottom: r.bottom });
        }
    }
}

unsafe extern "system" fn pick_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    let (r, old) = APP.with(|a| (a.pick_key(m, w), a.pick_proc.get().unwrap()));
    r.unwrap_or_else(|| CallWindowProcW(old, h, m, w, l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_while_typing() {
        let cut = |t: &str| {
            let (a, b) = cut_path(t);
            format!("{a}|{b}")
        };
        assert_eq!(cut(r"C:"), "C:|");
        assert_eq!(cut(r"C:\"), "C:|");
        assert_eq!(cut(r"C:\Pro"), "C:|pro");
        assert_eq!(cut(r"C:\Program Files\"), r"C:\Program Files|");
        assert_eq!(cut(r"C:\Program Files\Fi"), r"C:\Program Files|fi");
        assert_eq!(cut(r"\\server\share"), r"\\server\share|");
        assert_eq!(cut(r"\\server\share\ab"), r"\\server\share|ab");
        assert!(is_path("e:") && is_path(r"\\x") && !is_path("photos") && !is_path(""));
    }
}
