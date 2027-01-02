//! The two toggles, the field "Text inside", and what the reader finds in files.

use super::*;
use findr_core::read;
use findr_core::store::{merge_in, Key};
use findr_core::reader::{start, Entry, Job, Link, Progress, PROBLEMS};

pub struct Inside {
    pub documents: Cell<bool>,
    archives: Cell<bool>,
    pub field: Cell<H>,
    field_proc: Cell<Option<Proc>>,
    buttons: Cell<[Rect; 2]>,
    pub cancel: Cell<Rect>,
    link: RefCell<Option<Link>>,
    answers: Arc<Mutex<Vec<Progress>>>,
    job: Cell<u32>,
    /// What waits for a moment without typing.
    next: RefCell<Option<Job>>,
    /// The files that were sent.
    sent: RefCell<Vec<Id>>,
    /// What the names alone have found, and in its place among them what was found inside. Some of it may be gone.
    merged: RefCell<Vec<Id>>,
    /// Things in archives: the archive, and what it is.
    entries: RefCell<Vec<(Id, Entry)>>,
    /// Where each of them stands in the order that is shown.
    keys: RefCell<Vec<Key>>,
    /// All archives that can be read, in the order they were asked for. Kept while the index stays as it is: every
    /// letter that is typed needs them again.
    all_archives: RefCell<Option<((Sort, bool), Vec<Id>)>>,
    state: Cell<State>,
    /// What is looked for in the files, to show it in the text around it, and that text for each row.
    words: RefCell<Query>,
    around: RefCell<HashMap<Id, String>>,
    /// The rows have a second line for it.
    pub tall: Cell<bool>,
}

#[derive(Clone, Copy, Default)]
struct State {
    runs: bool,
    done: usize,
    total: usize,
    problems: [u32; PROBLEMS],
    full: bool,
    /// `copies:` together with something that it doesn't go with.
    alone: bool,
}

impl Inside {
    pub fn new() -> Inside {
        Inside {
            documents: Cell::new(false),
            archives: Cell::new(false),
            field: Cell::new(null_mut()),
            field_proc: Cell::new(None),
            buttons: Cell::default(),
            cancel: Cell::default(),
            link: RefCell::default(),
            answers: Arc::default(),
            job: Cell::new(0),
            next: RefCell::default(),
            sent: RefCell::default(),
            merged: RefCell::default(),
            entries: RefCell::default(),
            keys: RefCell::default(),
            all_archives: RefCell::default(),
            state: Cell::default(),
            words: RefCell::default(),
            around: RefCell::default(),
            tall: Cell::new(false),
        }
    }

    /// Whether files have to be opened for this.
    pub fn on(&self, q: &Query) -> bool {
        !q.is_empty() && (q.copies || self.archives.get() || !q.meta.is_empty() || self.text().is_some())
    }

    /// The text around what was found in this file. Empty when there is none.
    pub fn around(&self, id: Id) -> String {
        self.around.borrow().get(&id).cloned().unwrap_or_default()
    }

    pub fn show_state(&self, runs: bool, done: usize, total: usize, problems: [u32; PROBLEMS]) {
        self.state.set(State { runs, done, total, problems, ..Default::default() });
    }

    pub fn runs(&self) -> bool {
        self.state.get().runs
    }

    pub fn text(&self) -> Option<String> {
        let t = if self.documents.get() { text_of(self.field.get()) } else { String::new() };
        (!Query::parse_text(&t).is_empty()).then_some(t)
    }
}

impl App {
    /// Where the titles of the columns begin.
    pub fn head(&self) -> i32 {
        self.dp(TOP + TOGGLES) + if self.inside.documents.get() { self.dp(FIELD) } else { 0 }
    }

    pub fn make_field(&self, w: H, instance: H) {
        unsafe {
            const CHILD_SCROLLS_SIDEWAYS: u32 = 0x4000_0080;
            let field = CreateWindowExW(
                0, wide("EDIT").as_ptr(), null(), CHILD_SCROLLS_SIDEWAYS, 0, 0, 0, 0, w, 5 as H, instance, null(),
            );
            self.inside.field.set(field);
            SendMessageW(field, 0x1501, 1, wide(text::TEXT_INSIDE()).as_ptr() as isize);
            SendMessageW(field, 0xC5, 1000, 0);
            let p = SetWindowLongPtrW(field, -4, field_proc as *const () as isize);
            self.inside.field_proc.set(Some(std::mem::transmute::<isize, Proc>(p)));
        }
    }

    // ---- toggles ----

    pub fn toggle(&self, documents: bool) {
        if self.page.get() != Page::Search {
            return;
        }
        let i = &self.inside;
        let t = if documents { &i.documents } else { &i.archives };
        t.set(!t.get());
        self.layout();
        if documents {
            unsafe { SetFocus(if t.get() { i.field.get() } else { self.edit.get() }) };
        }
        self.search(false);
    }

    pub fn click_toggle(&self, x: i32, y: i32) {
        if let Some(k) = self.filters.get().iter().position(|b| inside(b, x, y)) {
            return self.filter_menu(k);
        }
        let hit = self.inside.buttons.get().iter().position(|b| inside(b, x, y));
        match hit {
            Some(i) => self.toggle(i == 0),
            // the whole row belongs to the field
            None if y > self.dp(TOP + TOGGLES) => unsafe {
                SetFocus(self.inside.field.get());
            },
            None => self.focus(),
        }
    }

    pub fn paint_toggles(&self, pen: &Pen, f: &Fonts, r: Rect) {
        let dp = |n| self.dp(n);
        let (top, bottom) = (dp(TOP) + 1, dp(TOP + TOGGLES));
        let mut x = dp(SIDE + 24 + 16);
        let mut buttons = [Rect::default(); 2];
        let i = &self.inside;
        for (k, (name, on)) in
            [(text::IN_DOCUMENTS(), i.documents.get()), (text::IN_ARCHIVES(), i.archives.get())].into_iter().enumerate()
        {
            let w = pen.label(name, f.button, if on { FORE } else { QUIET }, dp(1), x, top, bottom);
            if on {
                self.fill(pen.dc, x, bottom - dp(2), x + w, bottom, 1);
            }
            buttons[k] = Rect { left: x - dp(8), top, right: x + w + dp(8), bottom };
            x += w + dp(28);
        }
        i.buttons.set(buttons);
        self.paint_filters(pen, f, r, top, bottom);
        self.fill(pen.dc, 0, bottom, r.right, bottom + 1, 3);
        if i.documents.get() {
            self.fill(pen.dc, 0, self.head(), r.right, self.head() + 1, 3);
        }
    }

    /// In the last row, after the number of results. Gives where the next thing can begin.
    pub fn paint_progress(&self, pen: &Pen, f: &Fonts, r: Rect, mut x: i32) -> i32 {
        let dp = |n| self.dp(n);
        let top = r.bottom - dp(STATUS);
        self.inside.cancel.set(Rect::default());
        let s = self.inside.state.get();
        let t = if s.alone {
            text::COPIES_ALONE().to_string()
        } else if s.runs && s.total == 0 {
            // it begins in a moment
            String::new()
        } else if s.runs {
            text::progress(s.done, s.total)
        } else if s.full {
            text::too_many(self.rows.borrow().len())
        } else {
            text::not_read(&s.problems)
        };
        if t.is_empty() {
            return x;
        }
        let t = utf16(&t);
        unsafe { SelectObject(pen.dc, f.note) };
        let w = pen.width(&t);
        pen.runs(&[(t, f.note, QUIET)], x, w.min(r.right - dp(SIDE) - x), top, r.bottom);
        x += w + dp(SIDE);
        if s.runs {
            let w = pen.label(text::CANCEL(), f.button, FORE, dp(1), x, top, r.bottom);
            self.inside.cancel.set(Rect { left: x - dp(8), top, right: x + w + dp(8), bottom: r.bottom });
            x += w + dp(SIDE);
        }
        x
    }

    // ---- searching ----

    /// Gets a job ready for what was typed, and gives the rows to show until its answers come.
    pub fn start_inside(&self, q: &Query, rows: Vec<Id>) -> Vec<Id> {
        let i = &self.inside;
        unsafe { KillTimer(self.window.get(), TIMER_INSIDE) };
        i.job.set(i.job.get().wrapping_add(1) & 0xFFFF_FFF);
        i.entries.borrow_mut().clear();
        i.keys.borrow_mut().clear();
        i.next.borrow_mut().take();
        i.state.set(State::default());
        i.around.borrow_mut().clear();
        self.forget_copies();
        let text = i.text();
        *i.words.borrow_mut() = text.as_ref().map(|t| Query::parse_text(t)).unwrap_or_default();
        let alone = q.copies && (text.is_some() || i.archives.get() || !q.meta.is_empty());
        let tall = text.is_some() && !q.is_empty() && !alone;
        if i.tall.replace(tall) != tall {
            // the old rows would be drawn in the new height for a moment
            self.rows.borrow_mut().clear();
            unsafe { SendMessageW(self.list.get(), 0x102F, 0, 0) };
            self.measure_rows();
        }
        if alone || !i.on(q) {
            if let Some(l) = i.link.borrow().as_ref() {
                l.cancel();
            }
            i.merged.borrow_mut().clear();
            i.state.set(State { alone, ..Default::default() });
            return if alone { Vec::new() } else { rows };
        }
        const A_MOMENT: u32 = 250;
        if q.copies {
            self.prepare_copies(rows);
            i.merged.borrow_mut().clear();
            i.state.set(State { runs: true, ..Default::default() });
            unsafe { SetTimer(self.window.get(), TIMER_INSIDE, A_MOMENT, null()) };
            return Vec::new();
        }
        let (in_text, in_meta) = (text.is_some(), !q.meta.is_empty());
        let mut send: Vec<Id> = Vec::new();
        {
            let store = self.store.borrow();
            let fits = |id: &Id, kind: &dyn Fn(&str) -> bool| {
                let (x, s) = (&store.drives[id.drive()], id.slot());
                !x.offline && !x.is_dir(s) && std::str::from_utf8(x.names.get(s)).is_ok_and(kind)
            };
            if in_meta {
                send.extend(rows.iter().filter(|id| fits(id, &|n| read::has_meta(n))));
            } else if in_text {
                send.extend(rows.iter().filter(|id| fits(id, &|n| read::is_document(n) && !read::is_archive(n))));
            }
        }
        if i.archives.get() && !in_meta {
            let order = self.sort.get();
            let mut kept = i.all_archives.borrow_mut();
            if !kept.as_ref().is_some_and(|k: &((Sort, bool), Vec<Id>)| k.0 == order) {
                let kinds = Query::parse(&format!("ext:{}", read::ARCHIVES.join(";")));
                let mut all = self.store.borrow_mut().find(&kinds, order.0);
                if order.1 {
                    all.reverse();
                }
                let store = self.store.borrow();
                all.retain(|id: &Id| {
                    let (x, s) = (&store.drives[id.drive()], id.slot());
                    let name = std::str::from_utf8(x.names.get(s));
                    !x.offline && !x.is_dir(s) && name.is_ok_and(read::is_archive)
                });
                *kept = Some((order, all));
            }
            send.extend_from_slice(&kept.as_ref().unwrap().1);
        }
        let total = send.len();
        *i.sent.borrow_mut() = send;
        // the paths are written when the job is sent: most jobs are typed over before that
        let job = Job { main: self.typed(), text: text.unwrap_or_default(), ..Default::default() };
        *i.next.borrow_mut() = Some(job);
        i.state.set(State { runs: total > 0, total, ..Default::default() });
        unsafe { SetTimer(self.window.get(), TIMER_INSIDE, A_MOMENT, null()) };
        // with text or metadata the names alone say nothing yet
        let rows = if in_text || in_meta { Vec::new() } else { rows };
        *i.merged.borrow_mut() = rows.clone();
        rows
    }

    pub fn send_inside(&self) {
        if self.start_copies() {
            return;
        }
        let i = &self.inside;
        let Some(mut job) = i.next.borrow_mut().take() else { return };
        {
            // the ids still mean the same files: when they change, there is a new search and a new job
            let store = self.store.borrow();
            let path = |id: &Id| String::from_utf8_lossy(&store.path(*id)).into_owned();
            job.files = i.sent.borrow().iter().map(path).collect();
        }
        self.send_job(job);
    }

    /// Takes the place of the job before.
    pub fn send_job(&self, job: Job) {
        let i = &self.inside;
        i.job.set(i.job.get().wrapping_add(1) & 0xFFFF_FFF);
        let mut link = i.link.borrow_mut();
        if link.is_none() {
            let Ok(exe) = std::env::current_exe() else { return };
            let (answers, to) = (i.answers.clone(), self.window.get() as usize);
            *link = Some(start(exe, move |p| {
                answers.lock().unwrap().push(p);
                unsafe { PostMessageW(to as H, WM_FOUND, 0, 0) };
            }));
        }
        link.as_ref().unwrap().search(i.job.get(), job);
    }

    pub fn take_found(&self) {
        let i = &self.inside;
        if self.busy() {
            return; // asked for again when that is over
        }
        let news: Vec<Progress> =
            std::mem::take(&mut *i.answers.lock().unwrap()).into_iter().filter(|p| p.job == i.job.get()).collect();
        if self.take_prints(&news) {
            return;
        }
        let mut any = false;
        let mut new: Vec<(Key, Id)> = Vec::new();
        let (sort, down) = self.sort.get();
        for p in news {
            any = true;
            let sent = i.sent.borrow();
            let store = self.store.borrow();
            let mut entries = i.entries.borrow_mut();
            let mut keys = i.keys.borrow_mut();
            let mut around = i.around.borrow_mut();
            let mut note = |id: Id, text: String| {
                if !text.is_empty() {
                    around.insert(id, text);
                }
            };
            for h in p.hits {
                let Some(&id) = sent.get(h.file as usize) else { continue };
                let Some(e) = h.entry else {
                    new.push((store.key(id, sort), id));
                    note(id, h.around);
                    continue;
                };
                // its folder is the archive, and the folders in the archive
                let mut folder = store.path(id);
                let name = match e.name.rsplit_once('\\') {
                    Some((f, n)) => {
                        folder.push(b'\\');
                        folder.extend_from_slice(f.as_bytes());
                        n
                    }
                    None => e.name.as_str(),
                };
                // one for the list, where later hits look for their place, and one for this hit on its way there
                let key = || Key::new(sort, id.drive(), &folder, name, e.size, e.mtime);
                keys.push(key());
                new.push((key(), Id::in_archive(entries.len())));
                note(Id::in_archive(entries.len()), h.around);
                entries.push((id, e));
            }
            let (done, total, problems, full) = (p.done, p.total, p.problems, p.full);
            i.state.set(State { runs: !p.over, done, total, problems, full, alone: false });
        }
        if !new.is_empty() {
            // only what is new looks for its place: the rest is in order already
            let all = {
                let (old, store, keys) = (i.merged.borrow(), self.store.borrow(), i.keys.borrow());
                merge_in(&old, new, down, |id: Id, k: &Key| {
                    if id.is_in_archive() {
                        keys[id.slot()].cmp(k)
                    } else {
                        store.against(id, k, sort)
                    }
                })
            };
            *i.merged.borrow_mut() = all;
            self.show_found();
        } else if any && self.rows.borrow().is_empty() {
            // the middle of the window says if it is still looking
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
        } else if any {
            self.redraw_status();
        }
    }

    /// The rows again, without what is gone.
    pub fn show_found(&self) {
        let i = &self.inside;
        if self.query.borrow().copies {
            self.show_copies();
            return;
        }
        // nobody has moved yet: then the first row stays the chosen one, whatever comes in above it
        let first = self.nobody_moved();
        let rows: Vec<Id> = {
            let store = self.store.borrow();
            let there = |id: &Id| {
                // gone, or in a folder that has gone or is left out now
                let o = self.outside(*id);
                store.drives[o.drive()].visible.has(o.slot())
            };
            let all: Vec<Id> = i.merged.borrow().iter().copied().filter(there).collect();
            all
        };
        // the first ones are shown like a new search: the first row is chosen
        self.show_rows(Query::parse(&self.typed()), rows, !first);
    }

    /// Files have come, gone or changed: the list of archives is made anew when it is needed.
    pub fn forget_archives(&self) {
        self.inside.all_archives.borrow_mut().take();
    }

    pub fn cancel_inside(&self) {
        let i = &self.inside;
        unsafe { KillTimer(self.window.get(), TIMER_INSIDE) };
        self.stop_copies();
        i.next.borrow_mut().take();
        i.job.set(i.job.get().wrapping_add(1) & 0xFFFF_FFF);
        if let Some(l) = i.link.borrow().as_ref() {
            l.cancel();
        }
        i.state.set(State { runs: false, ..i.state.get() });
        unsafe { InvalidateRect(self.window.get(), null(), 0) };
    }

    /// The window goes away: the reader ends, and both toggles are off the next time.
    pub fn reset_inside(&self) {
        let i = &self.inside;
        self.cancel_inside();
        i.link.borrow_mut().take();
        i.documents.set(false);
        i.archives.set(false);
        i.state.set(State::default());
        for list in [&i.sent, &i.merged] {
            *list.borrow_mut() = Vec::new();
        }
        *i.entries.borrow_mut() = Vec::new();
        *i.keys.borrow_mut() = Vec::new();
        *i.around.borrow_mut() = HashMap::new();
        self.forget_copies();
        self.forget_archives();
        unsafe { SetWindowTextW(i.field.get(), wide("").as_ptr()) };
        self.layout();
    }

    // ---- rows ----

    /// The second line of a row: the text around what was found.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_around(&self, pen: &Pen, f: &Fonts, id: Id, left: i32, wide: i32, top: i32, bottom: i32) {
        let t = self.inside.around(id);
        let runs = split(&t, &self.inside.words.borrow(), [f.note, f.note_bold], [QUIET, FORE]);
        pen.runs(&runs, left, wide, top, bottom);
    }

    /// The file itself, or the archive it lies in.
    pub fn outside(&self, id: Id) -> Id {
        if id.is_in_archive() {
            self.inside.entries.borrow()[id.slot()].0
        } else {
            id
        }
    }

    /// Also goes on into the archive.
    pub fn whole_path(&self, id: Id) -> Vec<u16> {
        let mut p = self.path(id);
        if id.is_in_archive() {
            p.push(b'\\' as u16);
            p.extend(self.inside.entries.borrow()[id.slot()].1.name.encode_utf16());
        }
        p
    }

    pub fn about(&self, id: Id) -> About {
        let lossy = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let store = self.store.borrow();
        if id.is_in_archive() {
            let entries = self.inside.entries.borrow();
            let (archive, e) = &entries[id.slot()];
            let archive = lossy(&store.path(*archive));
            let (folder, name) = match e.name.rsplit_once('\\') {
                Some((f, n)) => (format!("{archive}\\{f}"), n.to_string()),
                None => (archive, e.name.clone()),
            };
            return About { name, folder, dir: e.dir, size: e.size, mtime: e.mtime, offline: false };
        }
        let (x, i) = (&store.drives[id.drive()], id.slot());
        About {
            name: lossy(x.names.get(i)),
            folder: lossy(&x.folder(i)),
            dir: x.is_dir(i),
            size: x.size(i),
            mtime: x.mtime[i],
            offline: x.offline,
        }
    }
}

unsafe extern "system" fn field_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    let (r, old) = APP.with(|a| (a.child_message(m, w, l, false), a.inside.field_proc.get().unwrap()));
    r.unwrap_or_else(|| CallWindowProcW(old, h, m, w, l))
}
