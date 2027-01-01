//! The settings page, the question box, and the places that are searched.

use super::pick::For;
use super::*;
use findr_core::client::{watch, Place};
use findr_core::index::is_name;
use findr_core::settings::Settings;

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Search,
    Settings,
    /// Choosing a folder, for the settings.
    Pick,
    Ask,
}

/// What a line of the settings does when it is pressed.
#[derive(Clone, Copy, PartialEq)]
pub enum Act {
    Nothing,
    Shortcut,
    Close,
    Remember,
    Forget,
    Autostart,
    AddExclude,
    RemoveExclude(usize),
    AddFolder,
    RemoveFolder(usize),
    Daily,
    AddList,
    RemoveList(usize),
    Export,
    Import,
    File,
    Updates,
    Source,
    /// While choosing: to the folder above, or a line of the list. True: it can be chosen.
    Up(bool),
    Pick(usize, bool),
}

pub struct Line {
    name: String,
    note: String,
    act: Act,
    /// Some for a switch.
    on: Option<bool>,
}

impl Line {
    pub fn pick(name: &str, note: &str, act: Act) -> Line {
        Line { name: name.to_string(), note: note.to_string(), act, on: None }
    }

    /// The word at its right.
    fn word(&self) -> &'static str {
        match self.act {
            Act::RemoveExclude(_) | Act::RemoveFolder(_) | Act::RemoveList(_) => text::settings::REMOVE(),
            Act::Up(true) | Act::Pick(_, true) => text::pick::CHOOSE(),
            _ => "",
        }
    }

    pub fn act(&self) -> Act {
        self.act
    }
}

pub struct Question {
    pub title: String,
    pub text: String,
    pub button: &'static str,
    pub then: Box<dyn FnOnce(&App)>,
    /// Which button the Enter key presses at first: 0 is Cancel.
    pub first: usize,
}

pub enum Undo {
    Settings(Box<Settings>),
    /// The path now, and the one before.
    Rename(Vec<u16>, Vec<u16>),
    /// What was opened before.
    Opened(Vec<String>),
}

const REPOSITORY: &str = "https://github.com/t0ma5/FindR";
const LINE_HEIGHT: i32 = 56;

fn same_path(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').to_lowercase() == b.trim_end_matches('\\').to_lowercase()
}

impl App {
    // ---- places ----

    pub fn sync_places(&self, again: bool) {
        self.sync(again, again);
    }

    /// Starts and stops reading so that it fits the settings. Also reads built-in drives or folders again if asked.
    fn sync(&self, drives: bool, folders: bool) {
        let s = self.settings.borrow().clone();
        let mut want: Vec<Place> = sys::ntfs_drives().into_iter().map(Place::Drive).collect();
        want.extend(s.folders.iter().cloned().map(Place::Folder));
        want.extend(s.lists.iter().cloned().map(Place::List));

        let old: Vec<Place> = self.watching.borrow().values().map(|w| w.0.clone()).collect();
        let mut removed = false;
        for p in old {
            let keep = want.contains(&p);
            let again = match p {
                Place::Drive(_) => drives,
                Place::Folder(_) => folders,
                Place::List(_) => false,
            };
            if keep && !again {
                continue;
            }
            if let Some((_, stop)) = self.watching.borrow_mut().remove(p.source()) {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if !keep {
                self.store.borrow_mut().remove(p.source());
                self.failed.borrow_mut().remove(p.source());
                self.gone.borrow_mut().remove(p.source());
                removed = true;
            }
        }
        for p in want {
            self.start_place(p, &s);
        }
        if removed {
            self.rows.borrow_mut().clear();
            // the drives behind it have new numbers
            self.forget_archives();
            self.place_opened();
            self.search(false);
        }
    }

    fn start_place(&self, p: Place, s: &Settings) {
        if self.watching.borrow().contains_key(p.source()) {
            return;
        }
        let (events, to) = (self.events.clone(), self.window.get() as usize);
        let stop = watch(p.clone(), s.exclude.clone(), s.daily, move |e| {
            let first = {
                let mut q = events.lock().unwrap();
                q.push(e);
                q.len() == 1
            };
            if first {
                unsafe { PostMessageW(to as H, WM_EVENTS, 0, 0) };
            }
        });
        self.watching.borrow_mut().insert(p.source().to_string(), (p, stop));
    }

    /// Reads one place anew.
    pub fn restart_place(&self, source: &str) {
        let old = self.watching.borrow_mut().remove(source);
        if let Some((p, stop)) = old {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let s = self.settings.borrow().clone();
            self.start_place(p, &s);
        }
    }

    /// Undo would bring back all the settings as they were before a line was removed. When they change in another
    /// way after that, it would take that change back too, so it is over then.
    fn end_settings_undo(&self) {
        let mut undo = self.undo.borrow_mut();
        if matches!(*undo, Some(Undo::Settings(_))) {
            *undo = None;
            self.note.borrow_mut().clear();
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
        }
    }

    /// Saves new settings and puts them to use at once.
    fn change(&self, new: Settings) -> bool {
        if settings::save(&new).is_err() {
            self.say(text::NOT_SAVED());
            return false;
        }
        self.end_settings_undo();
        let old = self.settings.replace(new.clone());
        self.use_shortcut(new.shortcut);
        let left_out = old.exclude != new.exclude;
        self.sync(left_out, left_out || old.daily != new.daily);
        self.make_lines();
        true
    }

    fn use_shortcut(&self, new: Shortcut) {
        if new != self.shortcut.get() {
            self.shortcut.set(new);
            self.taken.set(!self.register(new));
        }
    }

    /// Takes over what was written into the file by hand, so that it isn't lost. True when there was something.
    pub fn reload(&self) -> bool {
        let Some(new) = settings::read() else { return false };
        let old = self.settings.borrow().clone();
        if new == old {
            return false;
        }
        self.end_settings_undo();
        self.use_shortcut(new.shortcut);
        *self.settings.borrow_mut() = new.clone();
        let left_out = old.exclude != new.exclude;
        self.sync(left_out, left_out || old.daily != new.daily);
        self.make_lines();
        true
    }

    // ---- pages ----

    pub fn go(&self, p: Page) {
        self.end_rename(false);
        self.page.set(p);
        if p == Page::Settings {
            self.reload();
            self.make_lines();
        }
        self.layout();
        self.focus();
    }

    /// Puts the keyboard where this page needs it. Whoever types in "Text inside" stays there.
    pub fn focus(&self) {
        unsafe {
            let field = self.inside.field.get();
            if self.page.get() == Page::Search && GetFocus() == field && IsWindowVisible(field) != 0 {
                return;
            }
            SetFocus(match self.page.get() {
                Page::Search => self.edit.get(),
                Page::Settings => self.lines_list.get(),
                Page::Pick => self.pick_field.get(),
                Page::Ask => self.window.get(),
            })
        };
    }

    // ---- settings ----

    fn place_note(&self, source: &str) -> String {
        if let Some(why) = self.failed.borrow().get(source) {
            return text::cant_read(why);
        }
        if self.gone.borrow().contains(source) {
            return text::NOT_CONNECTED().to_string();
        }
        self.store.borrow().count(source).map_or(text::READING_IT().to_string(), text::names)
    }

    pub fn make_lines(&self) {
        let s = self.settings.borrow();
        let mut v: Vec<Line> = Vec::new();
        let mut add = |name: &str, note: &str, act: Act, on: Option<bool>| {
            v.push(Line { name: name.to_string(), note: note.to_string(), act, on });
        };
        use text::settings as t;
        add(t::KEYS(), "", Act::Nothing, None);
        add(t::SHORTCUT(), &self.shortcut.get().to_string(), Act::Shortcut, None);

        add(t::CLOSE(), t::CLOSE_NOTE(), Act::Close, Some(s.close));
        add(t::REMEMBER(), t::REMEMBER_NOTE(), Act::Remember, Some(s.remember));
        if self.opened_count() > 0 {
            add(t::FORGET(), &t::forget_note(self.opened_count()), Act::Forget, None);
        }
        // another copy of the program would not be the one that starts
        if std::env::current_exe().is_ok_and(|e| e == service::installed_exe()) {
            add(t::AUTOSTART(), t::AUTOSTART_NOTE(), Act::Autostart, Some(setup::starts_with_windows()));
        }

        add(t::LEFT_OUT(), "", Act::Nothing, None);
        for (i, p) in s.exclude.iter().enumerate() {
            add(p, if is_name(p) { t::EVERYWHERE() } else { "" }, Act::RemoveExclude(i), None);
        }
        add(t::ADD_EXCLUDE(), t::ADD_EXCLUDE_NOTE(), Act::AddExclude, None);

        add(t::PLACES(), "", Act::Nothing, None);
        for (i, p) in s.folders.iter().enumerate() {
            add(p, &self.place_note(p), Act::RemoveFolder(i), None);
        }
        add(t::ADD_FOLDER(), t::ADD_FOLDER_NOTE(), Act::AddFolder, None);
        if !s.folders.is_empty() {
            add(t::DAILY(), t::DAILY_NOTE(), Act::Daily, Some(s.daily));
        }

        add(t::LISTS(), "", Act::Nothing, None);
        for (i, p) in s.lists.iter().enumerate() {
            add(p, &self.place_note(p), Act::RemoveList(i), None);
        }
        add(t::ADD_LIST(), t::ADD_LIST_NOTE(), Act::AddList, None);

        add(t::MORE(), "", Act::Nothing, None);
        add(t::EXPORT(), t::EXPORT_NOTE(), Act::Export, None);
        add(t::IMPORT(), t::IMPORT_NOTE(), Act::Import, None);
        add(t::FILE(), t::FILE_NOTE(), Act::File, None);

        add(t::ABOUT(), "", Act::Nothing, None);
        add(t::UPDATES(), &t::updates_note(env!("CARGO_PKG_VERSION")), Act::Updates, None);
        add(t::SOURCE(), REPOSITORY.trim_start_matches("https://"), Act::Source, None);
        drop(s);

        let n = v.len();
        *self.lines.borrow_mut() = v;
        let l = self.lines_list.get();
        unsafe {
            SendMessageW(l, 0x102F, n, 3);
            if SendMessageW(l, 0x100C, usize::MAX, 2) < 0 {
                self.select_in(l, 1, true);
            }
            InvalidateRect(l, null(), 0);
        }
    }

    pub fn can_remove(&self, row: isize) -> bool {
        matches!(
            self.lines.borrow().get(row as usize).map(Line::act),
            Some(Act::RemoveExclude(_) | Act::RemoveFolder(_) | Act::RemoveList(_))
        )
    }

    pub fn press_line(&self, row: isize) {
        let Some(act) = self.lines.borrow().get(row as usize).map(|l| l.act) else { return };
        // the lines may stand for something else now: then nothing happens, and the new ones are shown
        if act != Act::Nothing && self.reload() {
            return;
        }
        let old = self.settings.borrow().clone();
        let mut new = old.clone();
        let removed = match act {
            Act::Nothing | Act::Up(_) | Act::Pick(..) => return,
            Act::Shortcut => return self.start_capture(),
            Act::Autostart => {
                if setup::start_with_windows(!setup::starts_with_windows()).is_err() {
                    self.say(text::NOT_SAVED());
                }
                return self.make_lines();
            }
            Act::Close => {
                new.close = !new.close;
                self.change(new);
                return;
            }
            Act::Remember => {
                new.remember = !new.remember;
                self.change(new);
                return;
            }
            Act::Forget => {
                let Some(list) = self.forget_opened() else { return self.say(text::NOT_SAVED()) };
                self.make_lines();
                self.say(text::FORGOTTEN());
                *self.undo.borrow_mut() = Some(Undo::Opened(list));
                return;
            }
            Act::Daily => {
                new.daily = !new.daily;
                self.change(new);
                return;
            }
            Act::RemoveExclude(i) => new.exclude.remove(i),
            Act::RemoveFolder(i) => new.folders.remove(i),
            Act::RemoveList(i) => new.lists.remove(i),
            Act::AddExclude => return self.start_pick(For::Exclude),
            Act::AddFolder => return self.start_pick(For::Folder),
            Act::AddList => return self.start_pick(For::List),
            Act::Export => return self.export(),
            Act::Import => return self.import(),
            Act::File => {
                if settings::save(&old).is_err() {
                    return self.say(text::NOT_SAVED());
                }
                return self.start(&settings::file().to_string_lossy());
            }
            Act::Updates => return self.start(&format!("{REPOSITORY}/releases/latest")),
            Act::Source => return self.start(REPOSITORY),
        };
        if self.change(new) {
            self.say(text::removed(&removed));
            *self.undo.borrow_mut() = Some(Undo::Settings(Box::new(old)));
        }
    }

    fn export(&self) {
        use text::settings as t;
        let Some((to, _)) = self.hold(|| self.file_box(true, &text::export_name(), t::FILES(), t::EXPORT())) else { return };
        let done = settings::export(std::path::Path::new(&to));
        self.say(if done.is_ok() { text::EXPORTED() } else { text::NOT_WRITTEN() });
    }

    fn import(&self) {
        use text::settings as t;
        let Some((from, _)) = self.hold(|| self.file_box(false, "", t::FILES(), t::IMPORT())) else { return };
        let Some(mut new) = settings::import(std::path::Path::new(&from)) else { return self.say(text::NOT_IMPORTED()) };
        let old = self.settings.borrow().clone();
        let wanted = new.shortcut;
        // keys that another program has would leave no way to open FindR
        let taken = wanted != self.shortcut.get() && !self.register(wanted);
        if taken {
            new.shortcut = old.shortcut;
            self.taken.set(!self.register(self.shortcut.get()));
        }
        if !self.change(new) {
            self.taken.set(!self.register(self.shortcut.get()));
            return;
        }
        if taken {
            self.say(text::imported_without_keys(&wanted.to_string()));
        } else {
            self.say(text::IMPORTED());
        }
        *self.undo.borrow_mut() = Some(Undo::Settings(Box::new(old)));
    }

    /// Marks "Leave out a folder" or its like, so that the page is where it was.
    pub fn show_add_line(&self, what: For) {
        let act = match what {
            For::Exclude => Act::AddExclude,
            For::Folder => Act::AddFolder,
            For::List => Act::AddList,
        };
        let Some(row) = self.lines.borrow().iter().position(|l| l.act == act) else { return };
        let l = self.lines_list.get();
        self.select_in(l, -1, false);
        self.select_in(l, row as isize, true);
        unsafe { SendMessageW(l, 0x1013, row, 0) };
    }

    pub fn add_picked(&self, what: For, path: String) {
        let s = self.settings.borrow().clone();
        match what {
            For::Exclude => self.add(s, |s| &mut s.exclude, path),
            For::List => self.add(s, |s| &mut s.lists, path),
            For::Folder => {
                if sys::ntfs_drives().iter().any(|d| path.get(..2).is_some_and(|q| q.eq_ignore_ascii_case(d))) {
                    return self.say(text::ALREADY());
                }
                self.add(s, |s| &mut s.folders, path)
            }
        }
    }

    fn add(&self, mut s: Settings, list: fn(&mut Settings) -> &mut Vec<String>, p: String) {
        if list(&mut s).iter().any(|o| same_path(o, &p)) {
            return self.say(text::ALREADY());
        }
        list(&mut s).push(p);
        self.change(s);
    }

    fn start(&self, what: &str) {
        let w = wide(what);
        if unsafe { ShellExecuteW(self.window.get(), null(), w.as_ptr(), null(), null(), 1) } <= 32 {
            self.say(text::NOT_OPENED());
        }
    }

    pub fn undo(&self) {
        let Some(u) = self.undo.borrow_mut().take() else { return };
        self.note.borrow_mut().clear();
        match u {
            Undo::Settings(s) => {
                self.change(*s);
            }
            Undo::Opened(list) => {
                self.bring_back_opened(&list);
                self.make_lines();
            }
            Undo::Rename(now, before) => {
                if let Some(problem) = files::move_file(&now, &before) {
                    self.say(problem);
                }
            }
        }
        unsafe { InvalidateRect(self.window.get(), null(), 0) };
    }

    pub fn line_height(&self) -> u32 {
        self.dp(LINE_HEIGHT) as u32
    }

    pub fn line_text(&self, row: usize) -> String {
        self.lines.borrow().get(row).map_or(String::new(), |l| {
            let state = match (l.on, l.act) {
                (Some(true), _) => text::settings::ON(),
                (Some(false), _) => text::settings::OFF(),
                _ => l.word(),
            };
            [l.name.as_str(), &l.note, state].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ")
        })
    }

    pub fn paint_line(&self, d: &DrawItem) {
        let Some(f) = self.fonts.get() else { return };
        let lines = self.lines.borrow();
        let Some(l) = lines.get(d.item as usize) else { return };
        let dp = |n| self.dp(n);
        let (r, dc) = (d.rect, d.dc);
        let pen = Pen { dc };
        unsafe { SetBkMode(dc, 1) };
        // below the title of the page
        let (left, mut right) = (r.left + dp(SIDE + 24 + 16 - EDGE), r.right - dp(SIDE - EDGE));
        if l.act == Act::Nothing && self.page.get() == Page::Pick {
            self.fill(dc, r.left, r.top, r.right, r.bottom, 0);
            pen.plain(&l.name, f.name, QUIET, Rect { left, top: r.top, right, bottom: r.bottom });
            return;
        }
        if l.act == Act::Nothing {
            self.fill(dc, r.left, r.top, r.right, r.bottom, 0);
            pen.label(&l.name, f.label, QUIET, dp(1), left, r.bottom - dp(24), r.bottom - dp(4));
            return;
        }
        let on = unsafe { SendMessageW(self.lines_list.get(), 0x102C, d.item as usize, 2) } != 0;
        self.fill(dc, r.left, r.top, r.right, r.bottom - 1, if on { 4 } else { 0 });
        self.fill(dc, r.left, r.bottom - 1, r.right, r.bottom, 3);
        if on {
            self.fill(dc, r.left, r.top, r.left + dp(2), r.bottom - 1, 1);
        }
        if let Some(on) = l.on {
            let (w, h) = (dp(40), dp(22));
            let (x, y) = (right - w, r.top + (r.bottom - r.top - h) / 2);
            let border = if on { 1 } else { 2 };
            self.fill(dc, x, y, x + w, y + h, border);
            self.fill(dc, x + 1, y + 1, x + w - 1, y + h - 1, 0);
            let (k, gap) = (dp(14), dp(4));
            let kx = if on { x + w - gap - k } else { x + gap };
            self.fill(dc, kx, y + (h - k) / 2, kx + k, y + (h - k) / 2 + k, border);
            right = x - dp(16);
        } else if !l.word().is_empty() {
            let s = l.word();
            let w = pen.label_width(s, f.button, dp(1));
            pen.label(s, f.button, QUIET, dp(1), right - w, r.top, r.bottom);
            right -= w + dp(16);
        }
        let row = |top, bottom| Rect { left, top, right, bottom };
        if l.note.is_empty() {
            pen.plain(&l.name, f.search, FORE, row(r.top, r.bottom));
        } else {
            let middle = r.top + dp(30);
            pen.plain(&l.name, f.search, FORE, row(middle - dp(24), middle));
            pen.plain(&l.note, f.note, QUIET, row(middle, middle + dp(19)));
        }
    }

    // ---- questions ----

    pub fn ask(&self, q: Question) {
        self.note.borrow_mut().clear();
        self.ask_focus.set(q.first);
        *self.question.borrow_mut() = Some(q);
        self.go(Page::Ask);
    }

    pub fn answer(&self, button: usize) {
        if self.offers.get() && button == 0 {
            return unsafe { PostQuitMessage(0) };
        }
        let q = self.question.borrow_mut().take();
        self.hold(|| {
            self.go(Page::Search);
            if let (Some(q), 1) = (q, button) {
                (q.then)(self);
            }
        });
    }

    pub fn ask_key(&self, key: u32) {
        match key {
            0x1B => self.answer(0),
            0x0D | 0x20 => self.answer(self.ask_focus.get()),
            0x09 | 0x25 | 0x27 => {
                self.ask_focus.set(1 - self.ask_focus.get());
                unsafe { InvalidateRect(self.window.get(), null(), 0) };
            }
            _ => {}
        }
    }

    pub fn paint_question(&self, pen: &Pen, f: &Fonts, r: Rect) {
        let question = self.question.borrow();
        let Some(q) = question.as_ref() else { return };
        let dp = |n| self.dp(n);
        let (w, h) = (dp(440), dp(212));
        let (x, y) = ((r.right - w) / 2, (r.bottom - h) / 2);
        self.fill(pen.dc, x, y, x + w, y + h, 1);
        self.fill(pen.dc, x + 1, y + 1, x + w - 1, y + h - 1, 0);
        let (left, right) = (x + dp(SIDE), x + w - dp(SIDE));
        pen.plain(&q.title, f.search, FORE, Rect { left, top: y + dp(20), right, bottom: y + dp(44) });
        let mut t = utf16(&q.text);
        let mut area = Rect { left, top: y + dp(52), right, bottom: y + h - dp(76) };
        unsafe {
            SelectObject(pen.dc, f.name);
            SetTextColor(pen.dc, QUIET);
            const WRAP_NO_PREFIX: u32 = 0x10 | 0x800;
            DrawTextW(pen.dc, t.as_mut_ptr(), t.len() as i32, &mut area, WRAP_NO_PREFIX);
        }
        let mut buttons = [Rect::default(); 2];
        let mut end = right;
        for (i, label) in [(1, q.button), (0, text::CANCEL())] {
            let tw = pen.label_width(label, f.button, dp(1));
            let b = Rect { left: end - tw - dp(32), top: y + h - dp(64), right: end, bottom: y + h - dp(20) };
            self.fill(pen.dc, b.left, b.top, b.right, b.bottom, if i == 1 { 1 } else { 3 });
            let inner = if self.ask_focus.get() == i { 4 } else { 0 };
            self.fill(pen.dc, b.left + 1, b.top + 1, b.right - 1, b.bottom - 1, inner);
            pen.label(label, f.button, FORE, dp(1), b.left + dp(16), b.top, b.bottom);
            buttons[i] = b;
            end = b.left - dp(12);
        }
        self.ask_buttons.set(buttons);
    }
}
