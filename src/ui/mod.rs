//! The window: one search field, one list. Drawn with GDI, because Direct2D would load the graphics driver into the
//! program and take more memory than the index of a small drive.
//!
//! Everything here runs on one thread. Windows can call `window_proc` again from inside almost any call, so the
//! cells of `App` are never kept borrowed while one is made.

mod copies;
mod ffi;
mod files;
mod first;
mod filters;
mod inside;
mod page;
mod pick;
mod shell;
mod text;
mod typo;

use ffi::*;
use findr_core::client::{Event, Place, Stop};
use findr_core::index::to_utf16;
use findr_core::search::{marks, Query};
use findr_core::settings::{self, Settings, Shortcut};
use findr_core::setup::{self, Standing};
use findr_core::store::{Id, Sort, Store};
use findr_core::{service, sys};
use std::cell::{Cell, RefCell};
use inside::Inside;
use page::{Act, Line, Page, Question, Undo};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::mem::ManuallyDrop;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use sys::wide;

const CLASS: &str = "FindR.window";

// colors are written as blue, green, red
const BACK: u32 = 0x11_1111;
const FORE: u32 = 0xE6_E6E6;
const QUIET: u32 = 0x8C_8C8C;
const LINE: u32 = 0x2C_2C2C;
const SECOND: u32 = 0x1C_1C1C;

const WM_EVENTS: u32 = 0x8001;
const WM_SHOW: u32 = 0x8002;
/// For measuring from outside: microseconds of the last search (0) or the last time the window opened (1).
const WM_TOOK: u32 = 0x8003;
const WM_FOUND: u32 = 0x8004;
/// Installing is over; 0 when it went well.
const WM_INSTALLED: u32 = 0x8005;
const WM_LISTED: u32 = 0x8006;

const TIMER_REFRESH: usize = 1;
const TIMER_NOTE: usize = 2;
const TIMER_DRIVES: usize = 7;
const TIMER_INSIDE: usize = 8;
const TIMER_PICK: usize = 9;
const TIMER_TYPO: usize = 10;

// heights and widths for 96 dpi
const TOP: i32 = 60;
const HEAD: i32 = 32;
const TOGGLES: i32 = 36;
const FIELD: i32 = 44;
const ROW: i32 = 36;
/// What a row is higher by when it also shows the text around what was found.
const AROUND: i32 = 20;
const STATUS: i32 = 32;
const SIDE: i32 = 20;
const SIDE_OF_MENU: i32 = 12;
const TICK: i32 = 16;
const BEFORE_TICK: i32 = 12;
const EDGE: i32 = 5;
const MENU: i32 = 56;

#[derive(Clone, Copy)]
struct Fonts {
    search: H,
    name: H,
    name_bold: H,
    note: H,
    note_bold: H,
    label: H,
    button: H,
    title: H,
}

struct App {
    window: Cell<H>,
    edit: Cell<H>,
    list: Cell<H>,
    edit_proc: Cell<Option<Proc>>,
    list_proc: Cell<Option<Proc>>,
    dpi: Cell<i32>,
    fonts: Cell<Option<Fonts>>,
    /// The height of a text field with these fonts. 0: not measured yet.
    field_high: Cell<i32>,
    logo: Cell<H>,
    brushes: [H; 5],
    store: RefCell<Store>,
    query: RefCell<Query>,
    rows: RefCell<Vec<Id>>,
    sort: Cell<(Sort, bool)>,
    events: Arc<Mutex<Vec<Event>>>,
    failed: RefCell<BTreeMap<String, String>>,
    no_service: Cell<bool>,
    shortcut: Cell<Shortcut>,
    taken: Cell<bool>,
    /// The next keys become the shortcut.
    capture: Cell<bool>,
    swallow: Cell<bool>,
    note: RefCell<String>,
    refresh: Cell<bool>,
    icons: RefCell<HashMap<String, i32>>,
    images: Cell<H>,
    install: Cell<Rect>,
    took: [Cell<usize>; 2],
    page: Cell<Page>,
    settings: RefCell<Settings>,
    /// The places that are read, by where they come from.
    watching: RefCell<BTreeMap<String, (Place, Stop)>>,
    gone: RefCell<BTreeSet<String>>,
    lines: RefCell<Vec<Line>>,
    lines_list: Cell<H>,
    lines_proc: Cell<Option<Proc>>,
    question: RefCell<Option<Question>>,
    ask_focus: Cell<usize>,
    ask_buttons: Cell<[Rect; 2]>,
    undo: RefCell<Option<Undo>>,
    undo_button: Cell<Rect>,
    rename: RefCell<Option<files::Rename>>,
    rename_proc: Cell<Option<Proc>>,
    held: Cell<bool>,
    inside: Inside,
    same: copies::Same,
    typo: typo::Typo,
    opened: first::Opened,
    /// A column was clicked since the window opened.
    sorted: Cell<bool>,
    filters: Cell<[Rect; 4]>,
    pick: RefCell<Option<pick::Pick>>,
    pick_field: Cell<H>,
    /// What had the keyboard when another window came to the front.
    was_in: Cell<H>,
    /// Some while the folders for the newest words are on their way, with the Enter that waits for them.
    pick_late: Cell<Option<Option<bool>>>,
    pick_proc: Cell<Option<Proc>>,
    listed: Arc<Mutex<Vec<pick::Listing>>>,
    /// Only here to offer the update.
    offers: Cell<bool>,
    installing: Cell<bool>,
    /// Start the installed program when this one ends.
    hand_over: Cell<bool>,
}

thread_local! {
    // never dropped: when the program ends Windows stops the threads of the pool first, and waiting for them never ends
    static APP: ManuallyDrop<App> = ManuallyDrop::new(App {
        window: Cell::new(null_mut()),
        edit: Cell::new(null_mut()),
        list: Cell::new(null_mut()),
        edit_proc: Cell::new(None),
        list_proc: Cell::new(None),
        dpi: Cell::new(96),
        fonts: Cell::new(None),
        field_high: Cell::new(0),
        logo: Cell::new(null_mut()),
        brushes: [BACK, FORE, QUIET, LINE, SECOND].map(|c| unsafe { CreateSolidBrush(c) }),
        store: RefCell::new(Store::new()),
        query: RefCell::new(Query::default()),
        rows: RefCell::new(Vec::new()),
        sort: Cell::new((Sort::Date, true)),
        events: Arc::default(),
        failed: RefCell::default(),
        no_service: Cell::new(false),
        shortcut: Cell::new(Shortcut::DEFAULT),
        taken: Cell::new(false),
        capture: Cell::new(false),
        swallow: Cell::new(false),
        note: RefCell::default(),
        refresh: Cell::new(false),
        icons: RefCell::default(),
        images: Cell::new(null_mut()),
        install: Cell::new(Rect { left: 0, top: 0, right: 0, bottom: 0 }),
        took: [Cell::new(0), Cell::new(0)],
        opened: Default::default(),
        sorted: Cell::new(false),
        page: Cell::new(Page::Search),
        settings: RefCell::new(settings::load()),
        watching: RefCell::default(),
        gone: RefCell::default(),
        lines: RefCell::default(),
        lines_list: Cell::new(null_mut()),
        lines_proc: Cell::new(None),
        question: RefCell::default(),
        ask_focus: Cell::new(0),
        ask_buttons: Cell::default(),
        undo: RefCell::default(),
        undo_button: Cell::default(),
        rename: RefCell::default(),
        rename_proc: Cell::new(None),
        held: Cell::new(false),
        inside: Inside::new(),
        same: Default::default(),
        typo: Default::default(),
        filters: Cell::default(),
        pick: RefCell::default(),
        pick_field: Cell::new(null_mut()),
        was_in: Cell::new(null_mut()),
        pick_late: Cell::default(),
        pick_proc: Cell::new(None),
        listed: Arc::default(),
        offers: Cell::new(false),
        installing: Cell::new(false),
        hand_over: Cell::new(false),
    });
}

/// Text on its way into a Windows call.
fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn inside(r: &Rect, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Square corners and a thin border for a window.
fn square(w: H) {
    for (what, value) in [(33, 1), (34, LINE)] {
        unsafe { DwmSetWindowAttribute(w, what, (&value as *const u32).cast(), 4) };
    }
}

/// One entry of a menu. It begins the way screen readers expect it for menus that are drawn by the program.
#[repr(C)]
struct MenuEntry {
    sign: u32,
    len: u32,
    text: *const u16,
    /// The menu has room for ticks.
    ticks: bool,
}

impl MenuEntry {
    fn text(&self) -> &[u16] {
        unsafe { std::slice::from_raw_parts(self.text, self.len as usize) }
    }
}

const OF_A_MENU: u32 = 1;

/// Two strokes with soft edges, which GDI has no lines for.
fn tick(dc: H, left: i32, top: i32, size: i32, back: u32) {
    // in sixteenths of its size
    const STROKES: [[f32; 4]; 2] = [[2.5, 8.5, 6.2, 12.2], [6.2, 12.2, 13.5, 4.4]];
    const HALF_A_LINE: f32 = 0.8;
    let unit = size as f32 / 16.0;
    for (x, y) in (0..size).flat_map(|y| (0..size).map(move |x| (x, y))) {
        let (px, py) = ((x as f32 + 0.5) / unit, (y as f32 + 0.5) / unit);
        let away = |[ax, ay, bx, by]: [f32; 4]| {
            let (dx, dy) = (bx - ax, by - ay);
            let along = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (px - ax - along * dx).hypot(py - ay - along * dy)
        };
        let near = STROKES.map(away).into_iter().fold(f32::MAX, f32::min);
        let ink = ((HALF_A_LINE - near) * unit + 0.5).clamp(0.0, 1.0);
        if ink > 0.0 {
            // both are grays
            let (a, b) = ((back & 0xFF) as f32, (FORE & 0xFF) as f32);
            let gray = (a + (b - a) * ink).round() as u32;
            unsafe { SetPixelV(dc, left + x, top + y, gray * 0x01_0101) };
        }
    }
}

/// What is typed into a field.
fn text_of(field: H) -> String {
    unsafe {
        let n = GetWindowTextLengthW(field);
        let mut b = vec![0u16; n as usize + 1];
        let n = GetWindowTextW(field, b.as_mut_ptr(), n + 1);
        String::from_utf16_lossy(&b[..n as usize])
    }
}

/// What a row shows.
struct About {
    name: String,
    folder: String,
    dir: bool,
    size: u64,
    mtime: u32,
    offline: bool,
}

fn down(key: i32) -> bool {
    unsafe { GetKeyState(key) < 0 }
}

/// For the message that sets the cursor in a field: behind the last letter. Windows takes 32 bits of it, and all of
/// them set would mean "nothing chosen, and the cursor stays".
const END: usize = i32::MAX as usize;

/// Ctrl for a shortcut. Not AltGr: for Windows that is Ctrl and Alt together, and it types letters like @ or {.
fn ctrl_down() -> bool {
    down(0x11) && !down(0x12)
}

/// Draws one line of text, cut off with "…" where it doesn't fit.
struct Pen {
    dc: H,
}

impl Pen {
    fn width(&self, s: &[u16]) -> i32 {
        let mut p = Point::default();
        unsafe { GetTextExtentPoint32W(self.dc, s.as_ptr(), s.len() as i32, &mut p) };
        p.x
    }

    /// Runs of (text, font, color), from `x`, at most `max` wide, in the middle of `top` to `bottom`.
    fn runs(&self, runs: &[(Vec<u16>, H, u32)], x: i32, max: i32, top: i32, bottom: i32) {
        unsafe {
            let mut widths = Vec::with_capacity(runs.len());
            for (s, font, _) in runs {
                SelectObject(self.dc, *font);
                widths.push(self.width(s));
            }
            let whole = widths.iter().sum::<i32>() <= max;
            let mut x = x;
            let end = x + max;
            for ((s, font, color), &w) in runs.iter().zip(&widths) {
                SelectObject(self.dc, *font);
                SetTextColor(self.dc, *color);
                let mut size = Point::default();
                GetTextExtentPoint32W(self.dc, [b'X' as u16].as_ptr(), 1, &mut size);
                let y = top + (bottom - top - size.y) / 2;
                let dots = [0x2026u16];
                let room = end - x - if whole { 0 } else { self.width(&dots) };
                if w <= room {
                    TextOutW(self.dc, x, y, s.as_ptr(), s.len() as i32);
                    x += w;
                    continue;
                }
                let mut fit = 0;
                let n = s.len() as i32;
                GetTextExtentExPointW(self.dc, s.as_ptr(), n, room.max(0), &mut fit, null_mut(), &mut size);
                // not in the middle of a letter that takes two units
                if fit > 0 && (0xD800..0xDC00).contains(&s[fit as usize - 1]) {
                    fit -= 1;
                }
                TextOutW(self.dc, x, y, s.as_ptr(), fit);
                let part = self.width(&s[..fit as usize]);
                TextOutW(self.dc, x + part, y, dots.as_ptr(), 1);
                return;
            }
        }
    }

    fn plain(&self, s: &str, font: H, color: u32, r: Rect) {
        self.runs(&[(utf16(s), font, color)], r.left, r.right - r.left, r.top, r.bottom);
    }

    fn right(&self, s: &str, font: H, color: u32, r: Rect) {
        let s = utf16(s);
        unsafe { SelectObject(self.dc, font) };
        let x = r.left.max(r.right - self.width(&s));
        self.runs(&[(s, font, color)], x, r.right - x, r.top, r.bottom);
    }

    fn label_width(&self, s: &str, font: H, space: i32) -> i32 {
        unsafe {
            SetTextCharacterExtra(self.dc, space);
            SelectObject(self.dc, font);
            let w = self.width(&utf16(&s.to_uppercase()));
            SetTextCharacterExtra(self.dc, 0);
            w
        }
    }

    /// Small labels in capitals. Gives the width.
    fn label(&self, s: &str, font: H, color: u32, space: i32, x: i32, top: i32, bottom: i32) -> i32 {
        let s = utf16(&s.to_uppercase());
        unsafe {
            SetTextCharacterExtra(self.dc, space);
            SelectObject(self.dc, font);
            let w = self.width(&s);
            self.runs(&[(s, font, color)], x, w, top, bottom);
            SetTextCharacterExtra(self.dc, 0);
            w
        }
    }
}

/// Splits a text into runs of found and other letters.
fn split(s: &str, q: &Query, fonts: [H; 2], colors: [u32; 2]) -> Vec<(Vec<u16>, H, u32)> {
    let m = marks(q, s);
    let mut out: Vec<(Vec<u16>, H, u32)> = Vec::new();
    let mut last = None;
    for (i, c) in s.char_indices() {
        let on = m[i];
        if last != Some(on) {
            out.push((Vec::new(), fonts[on as usize], colors[on as usize]));
            last = Some(on);
        }
        out.last_mut().unwrap().0.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    out
}

impl App {
    fn dp(&self, n: i32) -> i32 {
        (n * self.dpi.get() + 48) / 96
    }

    fn make_fonts(&self) {
        let font = |size: i32, weight: i32| unsafe {
            const DEFAULT_CHARSET: u32 = 1;
            const CLEARTYPE: u32 = 5;
            // All three files call themselves this, whatever their weight. Windows picks the right one by the weight.
            let face = wide("Montserrat Thin");
            CreateFontW(-self.dp(size), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE, 0, face.as_ptr())
        };
        let new = Fonts {
            search: font(16, 400),
            name: font(14, 400),
            name_bold: font(14, 600),
            note: font(13, 400),
            note_bold: font(13, 600),
            label: font(11, 500),
            button: font(12, 500),
            title: font(14, 600),
        };
        self.field_high.set(0);
        if let Some(f) = self.fonts.replace(Some(new)) {
            for h in [f.search, f.name, f.name_bold, f.note, f.note_bold, f.label, f.button, f.title] {
                unsafe { DeleteObject(h) };
            }
        }
        let size = self.dp(24);
        unsafe {
            let icon = LoadImageW(GetModuleHandleW(null()), 1 as *const u16, 1, size, size, 0);
            let old = self.logo.replace(icon);
            if !old.is_null() {
                DestroyIcon(old);
            }
            SendMessageW(self.edit.get(), 0x30, new.search as usize, 1);
            SendMessageW(self.inside.field.get(), 0x30, new.search as usize, 1);
            SendMessageW(self.pick_field.get(), 0x30, new.search as usize, 1);
        }
    }

    /// As high as a line of its text, because the blinking cursor is as high as that. What sticks out of the field is not
    /// wiped away, and leaves dots behind.
    fn field_height(&self) -> i32 {
        // asked for with every layout, and the same until the fonts change
        if self.field_high.get() == 0 {
            self.field_high.set(self.measure_field());
        }
        self.field_high.get()
    }

    fn measure_field(&self) -> i32 {
        let Some(f) = self.fonts.get() else { return self.dp(24) };
        let mut size = Point::default();
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let old = SelectObject(dc, f.search);
            GetTextExtentPoint32W(dc, [b'X' as u16].as_ptr(), 1, &mut size);
            SelectObject(dc, old);
            DeleteDC(dc);
        }
        size.y.max(self.dp(24))
    }

    fn client(&self) -> Rect {
        let mut r = Rect::default();
        unsafe { GetClientRect(self.window.get(), &mut r) };
        r
    }

    fn layout(&self) {
        let r = self.client();
        if r.right == 0 {
            return;
        }
        const NO_ZORDER_NO_ACTIVATE: u32 = 0x14;
        let high = self.field_height();
        let left = self.dp(SIDE + 24 + 16);
        let top = self.head() + self.dp(HEAD) + 1;
        let width = r.right - 2 * self.dp(EDGE);
        unsafe {
            let y = (self.dp(TOP) - high) / 2;
            SetWindowPos(
                self.edit.get(), null_mut(), left, y, r.right - left - self.dp(MENU), high, NO_ZORDER_NO_ACTIVATE,
            );
            SetWindowPos(
                self.inside.field.get(), null_mut(), left, self.dp(TOP + TOGGLES) + (self.dp(FIELD) - high) / 2,
                r.right - left - self.dp(MENU), high, NO_ZORDER_NO_ACTIVATE,
            );
            // a short list is only as high as its rows: Windows draws a line beside the empty part
            let room = (r.bottom - self.dp(STATUS) - 1 - top).max(0);
            let rows = self.rows.borrow().len() as i64 * self.row_height() as i64;
            let high = rows.min(room as i64) as i32;
            SetWindowPos(self.list.get(), null_mut(), self.dp(EDGE), top, width, high, NO_ZORDER_NO_ACTIVATE);
            let page = self.page.get();
            let top = self.dp(TOP) + 1;
            let high = (r.bottom - self.dp(STATUS) - 1 - top).max(0);
            let l = self.lines_list.get();
            SetWindowPos(l, null_mut(), self.dp(EDGE), top, width, high, NO_ZORDER_NO_ACTIVATE);
            let show = |h, on| ShowWindow(h, if on { 8 } else { 0 });
            show(self.edit.get(), page == Page::Search);
            show(self.inside.field.get(), page == Page::Search && self.inside.documents.get());
            show(self.list.get(), page == Page::Search && rows > 0);
            show(l, matches!(page, Page::Settings | Page::Pick));
            let high = self.field_height();
            let y = (self.dp(TOP) - high) / 2;
            SetWindowPos(
                self.pick_field.get(), null_mut(), left, y, r.right - left - self.dp(SIDE), high,
                NO_ZORDER_NO_ACTIVATE,
            );
            show(self.pick_field.get(), page == Page::Pick);
            InvalidateRect(self.window.get(), null(), 0);
        }
        self.fit_column();
    }

    /// One column as wide as the list, so there is never a horizontal scroll bar.
    fn fit_column(&self) {
        let mut r = Rect::default();
        unsafe {
            for l in [self.list.get(), self.lines_list.get()] {
                GetClientRect(l, &mut r);
                SendMessageW(l, 0x101E, 0, r.right as isize);
            }
        }
    }

    /// Left and right of the four columns, inside the list.
    fn columns(&self, width: i32) -> [(i32, i32); 4] {
        let gap = self.dp(16);
        let left = self.dp(SIDE - EDGE) + self.dp(24) + self.dp(16);
        let right = width - self.dp(SIDE - EDGE);
        let date = (right - self.dp(160), right);
        let size = (date.0 - gap - self.dp(80), date.0 - gap);
        let rest = size.0 - gap - left;
        let name = (left, left + rest * 45 / 100);
        [name, (name.1 + gap, size.0 - gap), size, date]
    }

    /// Without the scroll bar, also when there is none, so that the columns don't move.
    fn list_width(&self) -> i32 {
        const WIDTH_OF_SCROLL_BAR: i32 = 2;
        let bar = unsafe { GetSystemMetricsForDpi(WIDTH_OF_SCROLL_BAR, self.dpi.get() as u32) };
        self.client().right - 2 * self.dp(EDGE) - bar
    }

    // ---- searching ----

    fn typed(&self) -> String {
        text_of(self.edit.get())
    }

    /// `again`: the same words, because files have changed. Then the selection and the place in the list stay.
    fn search(&self, again: bool) {
        let t = Instant::now();
        let mut q = Query::parse(&self.typed());
        // with a text to look for in the files, these words say where to look
        q.anywhere |= self.inside.text().is_some();
        if again && self.inside.on(&q) {
            // what was found inside stays; only what is gone goes
            return self.show_found();
        }
        let (sort, turned) = self.sort.get();
        let mut rows = self.store.borrow_mut().find(&q, sort);
        if turned {
            rows.reverse();
        }
        let rows = self.start_inside(&q, rows);
        self.show_rows(q, rows, again);
        self.took[0].set(t.elapsed().as_micros() as usize);
    }

    /// `again`: the selection and the place in the list stay.
    fn show_rows(&self, q: Query, mut rows: Vec<Id>, again: bool) {
        self.opened_first(&q, &mut rows);
        if !again || !rows.is_empty() {
            self.expect_typo(rows.is_empty() && !q.is_empty() && !self.inside.on(&q));
        }
        let kept = if again { self.selected() } else { Vec::new() };
        let n = rows.len();
        *self.query.borrow_mut() = q;
        if again && *self.rows.borrow() == rows {
            // the same files: only sizes and dates may be new
            unsafe { InvalidateRect(self.list.get(), null(), 0) };
            return;
        }
        let was_all = !kept.is_empty() && kept.len() == self.rows.borrow().len();
        let at = kept.first().and_then(|k| rows.iter().position(|r| r == k));
        let others: Vec<usize> = if kept.len() > 1 {
            let kept: HashSet<Id> = kept.into_iter().collect();
            (0..n).filter(|&i| kept.contains(&rows[i])).collect()
        } else {
            Vec::new()
        };
        *self.rows.borrow_mut() = rows;

        let list = self.list.get();
        self.layout();
        unsafe {
            const KEEP_PLACE: isize = 3;
            SendMessageW(list, 0x102F, n, if again { KEEP_PLACE } else { 0 });
            self.select(-1, false);
            if n > 0 && (!again || at.is_some()) {
                self.select(at.unwrap_or(0) as isize, true);
                if !again {
                    SendMessageW(list, 0x1013, 0, 0);
                }
            }
            if was_all && others.len() == n {
                self.select(-1, true);
            } else {
                others.iter().for_each(|&i| self.select_too(i));
            }
            InvalidateRect(list, null(), 0);
            InvalidateRect(self.window.get(), null(), 0);
        }
        self.fit_column();
    }

    fn select(&self, row: isize, on: bool) {
        self.select_in(self.list.get(), row, on);
    }

    fn select_in(&self, list: H, row: isize, on: bool) {
        let mut i: ListItem = unsafe { std::mem::zeroed() };
        i.state = if on { 3 } else { 0 }; // selected and focused
        i.state_mask = 3;
        unsafe { SendMessageW(list, 0x102B, row as usize, &i as *const ListItem as isize) };
    }

    /// One more row, without moving the focus.
    fn select_too(&self, row: usize) {
        let mut i: ListItem = unsafe { std::mem::zeroed() };
        i.state = 2;
        i.state_mask = 2;
        unsafe { SendMessageW(self.list.get(), 0x102B, row, &i as *const ListItem as isize) };
    }

    fn selected(&self) -> Vec<Id> {
        let mut at = -1isize;
        let mut rows = Vec::new();
        loop {
            at = unsafe { SendMessageW(self.list.get(), 0x100C, at as usize, 2) };
            if at < 0 {
                break;
            }
            rows.push(at as usize);
        }
        let all = self.rows.borrow();
        rows.into_iter().filter_map(|r| all.get(r).copied()).collect()
    }

    /// What is chosen, to do something with it. A row may still be there for a moment after its folder has gone, and
    /// then its path is no longer whole: nothing must be done with half a path.
    fn chosen(&self) -> Vec<Id> {
        let all = self.selected();
        let whole = {
            let store = self.store.borrow();
            all.iter().all(|&id: &Id| store.is_whole(self.outside(id)))
        };
        if !whole {
            self.say(text::GONE());
            return Vec::new();
        }
        all
    }

    /// The paths of the chosen rows, to find them again when the index is numbered anew. None: nothing is chosen.
    fn chosen_paths(&self) -> Option<Vec<String>> {
        // more than that was not chosen one by one, and is not worth the time
        const MOST: isize = 1000;
        let n = unsafe { SendMessageW(self.list.get(), 0x1032, 0, 0) };
        if n == 0 || self.rows.borrow().is_empty() {
            return None;
        }
        if n > MOST {
            return Some(Vec::new());
        }
        let store = self.store.borrow();
        let ids = self.selected().into_iter().filter(|id: &Id| !id.is_in_archive());
        Some(ids.filter_map(|id: Id| String::from_utf8(store.path(id)).ok()).collect())
    }

    /// Chooses the rows with these paths again. When none of them is left, the first row stays chosen only while the
    /// keyboard is in a field: in the list a key like Delete would hit a file that nobody chose.
    fn choose_again(&self, paths: Vec<String>) {
        let wanted: HashSet<Id> = {
            let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
            self.store.borrow().find_paths(&paths).into_iter().flatten().collect()
        };
        let at: Vec<usize> = {
            let rows = self.rows.borrow();
            (0..rows.len()).filter(|&i: &usize| !wanted.is_empty() && wanted.contains(&rows[i])).collect()
        };
        let list = self.list.get();
        unsafe {
            if let Some(&first) = at.first() {
                self.select(-1, false);
                self.select(first as isize, true);
                at[1..].iter().for_each(|&i: &usize| self.select_too(i));
                SendMessageW(list, 0x1013, first, 0);
            } else if GetFocus() == list {
                self.select(-1, false);
            }
        }
    }

    fn path(&self, id: Id) -> Vec<u16> {
        let id = self.outside(id);
        let mut p = to_utf16(&self.store.borrow().path(id));
        if p.len() == 2 {
            p.push(b'\\' as u16); // "C:" alone means something else to Windows
        }
        p
    }

    fn set_sort(&self, s: Sort) {
        let (old, turned) = self.sort.get();
        let natural = matches!(s, Sort::Size | Sort::Date);
        self.sorted.set(true);
        self.sort.set((s, if s == old { !turned } else { natural }));
        // copies are not compared all over again only to stand in another order
        if self.query.borrow().copies && self.show_copies() {
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
            return;
        }
        self.search(false);
    }

    /// The list still looks as it did when the search began: the first row is chosen, or there is none.
    fn nobody_moved(&self) -> bool {
        let list = self.list.get();
        let (count, chosen, top) = unsafe {
            (SendMessageW(list, 0x1032, 0, 0), SendMessageW(list, 0x100C, usize::MAX, 2), SendMessageW(list, 0x1027, 0, 0))
        };
        self.rows.borrow().is_empty() || count == 1 && chosen == 0 && top == 0
    }

    fn row_height(&self) -> i32 {
        self.dp(ROW) + if self.inside.tall.get() { self.dp(AROUND) } else { 0 }
    }

    /// Makes the list ask again how high a row is. It does that when its size changes, or when it is told so.
    fn measure_rows(&self) {
        #[repr(C)]
        struct WindowPlace {
            hwnd: H,
            after: H,
            place: [i32; 4],
            flags: u32,
        }
        let list = self.list.get();
        let mut r = Rect::default();
        unsafe { GetWindowRect(list, &mut r) };
        const SAME_PLACE_AND_ORDER: u32 = 2 | 4 | 0x10 | 0x200;
        let p = WindowPlace {
            hwnd: list,
            after: null_mut(),
            place: [0, 0, r.right - r.left, r.bottom - r.top],
            flags: SAME_PLACE_AND_ORDER,
        };
        unsafe { SendMessageW(list, 0x47, 0, &p as *const WindowPlace as isize) };
    }

    // ---- what comes from the drives ----

    /// While a menu, a question, a box or the field for a new name is open, the rows stay as they are: what is done
    /// then must hit what was chosen.
    fn busy(&self) -> bool {
        self.held.get() || self.page.get() == Page::Ask || self.rename.borrow().is_some()
    }

    /// Runs something that waits for the user.
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let before = self.held.replace(true);
        let r = f();
        self.held.set(before);
        self.catch_up();
        r
    }

    /// What came in meanwhile.
    fn catch_up(&self) {
        for m in [WM_EVENTS, WM_FOUND] {
            unsafe { PostMessageW(self.window.get(), m, 0, 0) };
        }
    }

    fn take_events(&self) {
        if self.busy() {
            return;
        }
        let events = std::mem::take(&mut *self.events.lock().unwrap());
        if !events.is_empty() {
            self.forget_archives();
        }
        let mut changed = false;
        let mut renumbered = false;
        let mut told = false;
        let visible = unsafe { IsWindowVisible(self.window.get()) != 0 };
        // what is chosen, by its path: looked at before the first change that gives the rows new numbers
        let mut chosen: Option<Option<Vec<String>>> = None;
        // what is new, to see if a file that was opened before is among it
        let mut new: Vec<Id> = Vec::new();
        for e in events {
            let source = match &e {
                Event::Put(s, _) | Event::Changes(s, _) | Event::Folders(s, _) | Event::Gone(s) | Event::Failed(s, _) => s,
                Event::NoService => "",
            };
            // a place that was taken away while it still had something to say
            if !source.is_empty() && !self.watching.borrow().contains_key(source) {
                continue;
            }
            match e {
                Event::Put(from, new) => {
                    if matches!(self.watching.borrow().get(&from), Some((Place::Drive(_), _))) {
                        self.no_service.set(false);
                    }
                    self.failed.borrow_mut().remove(&from);
                    self.gone.borrow_mut().remove(&from);
                    if visible {
                        chosen.get_or_insert_with(|| self.chosen_paths());
                    }
                    // rows point into the old drive
                    self.rows.borrow_mut().clear();
                    let mut s = self.store.borrow_mut();
                    if !s.put(&from, new) {
                        self.failed.borrow_mut().insert(from, text::TOO_MANY().to_string());
                    }
                    s.warm(self.sort.get().0);
                    renumbered = true;
                }
                Event::Gone(from) => {
                    if visible {
                        chosen.get_or_insert_with(|| self.chosen_paths());
                    }
                    self.rows.borrow_mut().clear();
                    self.store.borrow_mut().remove(&from);
                    self.failed.borrow_mut().remove(&from);
                    self.gone.borrow_mut().insert(from);
                    renumbered = true;
                }
                Event::Changes(d, states) => {
                    let again = {
                        let mut s = self.store.borrow_mut();
                        new.extend(s.apply(&d, &states));
                        s.drives.iter().any(|x| x.source == d && x.read_again)
                    };
                    if again {
                        self.restart_place(&d);
                    }
                    changed = true;
                }
                Event::Folders(d, folders) => {
                    let ids = self.store.borrow_mut().apply_folders(&d, &folders);
                    new.extend(ids);
                    changed = true;
                }
                Event::NoService => {
                    if !self.no_service.replace(true) {
                        unsafe { InvalidateRect(self.window.get(), null(), 0) };
                    }
                }
                Event::Failed(d, why) => {
                    let old = self.failed.borrow_mut().insert(d, why.clone());
                    told |= old != Some(why);
                }
            }
        }
        if self.page.get() == Page::Settings && (renumbered || told) {
            self.make_lines();
        }
        if told {
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
        }
        if changed {
            if visible {
                chosen.get_or_insert_with(|| self.chosen_paths());
            }
            let mut s = self.store.borrow_mut();
            if s.backlog() > 20_000 {
                s.warm(self.sort.get().0);
            }
            renumbered |= s.tidy();
        }
        if renumbered {
            self.place_opened();
        } else if !new.is_empty() {
            self.place_new(&new);
        }
        if renumbered && visible {
            self.search(false);
            if let Some(Some(paths)) = chosen {
                self.choose_again(paths);
            }
        } else if renumbered {
            self.rows.borrow_mut().clear();
        } else if changed && visible && !self.refresh.replace(true) {
            unsafe { SetTimer(self.window.get(), TIMER_REFRESH, 400, null()) };
        }
    }

    // ---- showing and hiding ----

    fn show(&self) {
        let t = Instant::now();
        let w = self.window.get();
        unsafe {
            if IsWindowVisible(w) == 0 {
                self.place();
                self.search(false);
            }
            SendMessageW(self.edit.get(), 0xB1, 0, -1); // select what was typed, so typing replaces it
            ShowWindow(w, if IsIconic(w) != 0 { 9 } else { 5 });
            SetForegroundWindow(w);
            self.focus();
            UpdateWindow(w);
            UpdateWindow(self.list.get());
            // files came and went while nobody looked: the sizes of folders follow in a moment
            if self.store.borrow().sums_are_old() && !self.refresh.replace(true) {
                SetTimer(w, TIMER_REFRESH, 50, null());
            }
        }
        self.took[1].set(t.elapsed().as_micros() as usize);
    }

    fn close(&self) {
        // only here to ask for the update: nothing stays behind
        if self.offers.get() && self.installing.get() {
            // Windows is asking for the administrator right now: what comes after the answer must still happen
            unsafe { ShowWindow(self.window.get(), 0) };
        } else if self.offers.get() {
            unsafe { PostQuitMessage(0) };
        } else {
            self.hide();
        }
    }

    fn hide(&self) {
        unsafe {
            self.end_capture();
            self.question.borrow_mut().take();
            self.go(Page::Search);
            self.catch_up();
            KillTimer(self.window.get(), TIMER_REFRESH);
            self.refresh.set(false);
            self.note.borrow_mut().clear();
            self.undo.borrow_mut().take();
            self.sorted.set(false);
            ShowWindow(self.window.get(), 0);
            // the rows are found again when the window opens
            *self.rows.borrow_mut() = Vec::new();
            SendMessageW(self.list.get(), 0x102F, 0, 0);
            self.expect_typo(false);
            self.reset_inside();
        }
    }

    /// In the middle of the screen where the mouse is, in the size it had.
    fn place(&self) {
        let w = self.window.get();
        unsafe {
            let (mut p, mut r) = (Point::default(), Rect::default());
            GetCursorPos(&mut p);
            let mut m = Monitor { size: std::mem::size_of::<Monitor>() as u32, ..Default::default() };
            GetMonitorInfoW(MonitorFromPoint(p, 2), &mut m);
            GetWindowRect(w, &mut r);
            if r.left >= m.work.left && r.right <= m.work.right && r.top >= m.work.top && r.bottom <= m.work.bottom {
                return; // stays where it was put
            }
            let (ww, wh) = (m.work.right - m.work.left, m.work.bottom - m.work.top);
            let (rw, rh) = ((r.right - r.left).min(ww), (r.bottom - r.top).min(wh));
            SetWindowPos(w, null_mut(), m.work.left + (ww - rw) / 2, m.work.top + (wh - rh) / 2, rw, rh, 0x14);
        }
    }

    fn say(&self, text: impl Into<String>) {
        *self.note.borrow_mut() = text.into();
        self.undo.borrow_mut().take();
        unsafe {
            SetTimer(self.window.get(), TIMER_NOTE, 5000, null());
            InvalidateRect(self.window.get(), null(), 0);
        }
    }

    // ---- shortcut ----

    fn register(&self, s: Shortcut) -> bool {
        const NO_REPEAT: u32 = 0x4000;
        unsafe {
            UnregisterHotKey(self.window.get(), 1);
            RegisterHotKey(self.window.get(), 1, s.with | NO_REPEAT, s.key) != 0
        }
    }

    fn start_capture(&self) {
        unsafe {
            UnregisterHotKey(self.window.get(), 1); // so the old keys can be pressed too
            KillTimer(self.window.get(), TIMER_NOTE);
            self.capture.set(true);
            *self.note.borrow_mut() = text::press_new(&self.shortcut.get().to_string());
            InvalidateRect(self.window.get(), null(), 0);
            self.focus();
        }
    }

    fn end_capture(&self) {
        if self.capture.replace(false) {
            self.taken.set(!self.register(self.shortcut.get()));
            self.note.borrow_mut().clear();
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
        }
    }

    fn captured(&self, key: u32) {
        const ONLY_WITH: [u32; 11] = [0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5];
        if ONLY_WITH.contains(&key) {
            return;
        }
        let with = [(0x12, 1), (0x11, 2), (0x10, 4), (0x5B, 8), (0x5C, 8)];
        let with = with.iter().filter(|w| down(w.0)).fold(0, |a, w| a | w.1);
        if key == 0x1B && with == 0 {
            self.end_capture();
            return;
        }
        let Some(s) = Shortcut::new(with, key) else {
            *self.note.borrow_mut() = text::not_usable();
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
            return;
        };
        if !self.register(s) {
            unsafe { UnregisterHotKey(self.window.get(), 1) };
            *self.note.borrow_mut() = text::taken(&s.to_string());
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
            return;
        }
        self.capture.set(false);
        self.taken.set(false);
        self.shortcut.set(s);
        self.settings.borrow_mut().shortcut = s;
        self.make_lines();
        let saved = settings::save(&self.settings.borrow());
        match saved {
            Ok(()) => self.say(text::new_shortcut(&s.to_string())),
            Err(_) => self.say(text::NOT_SAVED()),
        }
    }

    // ---- what can be done with a file ----

    fn open(&self) {
        let Some(&id) = self.chosen().first() else { return };
        let mut p = self.path(id);
        p.push(0);
        // while Windows opens it, the list may change and `id` may become another file
        let id = self.outside(id);
        let path = self.store.borrow().path(id);
        let end = p.iter().rposition(|&c| c == b'\\' as u16).unwrap_or(0);
        let mut dir = p[..end].to_vec();
        dir.push(b'\\' as u16);
        dir.push(0);
        let (r, said_no) = unsafe {
            let r = ShellExecuteW(self.window.get(), null(), p.as_ptr(), null(), dir.as_ptr(), 1);
            const CANCELLED: i32 = 1223;
            (r, std::io::Error::last_os_error().raw_os_error() == Some(CANCELLED))
        };
        match r {
            2 | 3 => self.say(text::GONE()),
            5 if said_no => {} // the user said no to the question of Windows
            0..=32 => self.say(text::NOT_OPENED()),
            // later, because the list may be in the middle of a double click
            _ => self.was_opened(id, path),
        }
    }

    /// `id`: where it was in the index before it was opened.
    fn was_opened(&self, id: Id, path: Vec<u8>) {
        self.remember(id, path);
        self.after_opening();
    }

    fn after_opening(&self) {
        if self.settings.borrow().close {
            unsafe { PostMessageW(self.window.get(), 0x10, 0, 0) };
        }
    }

    fn show_in_folder(&self) {
        let Some(&id) = self.chosen().first() else { return };
        let mut args = utf16("/select,\"");
        args.extend(self.path(id));
        args.extend([b'"' as u16, 0]);
        let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let explorer = wide(&format!("{windows}\\explorer.exe"));
        unsafe { ShellExecuteW(self.window.get(), null(), explorer.as_ptr(), args.as_ptr(), null(), 1) };
    }

    /// Puts the paths on the clipboard as text, and with `files` also so that they can be pasted in a folder.
    fn copy(&self, files: bool) {
        let ids = self.chosen();
        // what lies in an archive is no file that could be copied
        const MOST_FILES: usize = 10_000;
        let wanted = files;
        let files = files && ids.len() <= MOST_FILES && !ids.iter().any(|id| id.is_in_archive());
        let paths: Vec<Vec<u16>> = ids.into_iter().map(|id| self.whole_path(id)).collect();
        if paths.is_empty() {
            return;
        }
        let bytes = |u: &[u16]| u.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
        let mut text = paths.join(&[13, 10][..]);
        text.push(0);
        unsafe {
            if OpenClipboard(self.window.get()) == 0 {
                // another program holds it right now
                return self.say(text::NOT_COPIED());
            }
            EmptyClipboard();
            let put = |format: u32, b: &[u8]| {
                let h = GlobalAlloc(2, b.len());
                let p = GlobalLock(h);
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
                    GlobalUnlock(h);
                    SetClipboardData(format, h);
                }
            };
            put(13, &bytes(&text));
            if files {
                // where the list begins, no point, UTF-16
                let mut drop: Vec<u8> = [20u32, 0, 0, 0, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
                for p in &paths {
                    drop.extend(bytes(p));
                    drop.extend([0, 0]);
                }
                drop.extend([0, 0]);
                put(15, &drop);
            }
            CloseClipboard();
        }
        self.say(match (files, wanted && paths.len() > MOST_FILES) {
            (true, _) => text::COPIED_FILES(),
            (false, true) => text::COPIED_ONLY_PATHS(),
            (false, false) => text::COPIED(),
        });
    }

    fn install_service(&self) {
        let Ok(sid) = service::own_sid() else { return };
        if self.installing.replace(true) {
            return;
        }
        let w = self.window.get() as usize;
        setup::close_others(w as H);
        std::thread::spawn(move || {
            let code = match setup::as_admin(&format!("install {sid}")) {
                Ok(()) => 0,
                Err(e) => e.raw_os_error().unwrap_or(1),
            };
            unsafe { PostMessageW(w as H, WM_INSTALLED, code as usize, 0) };
        });
    }

    fn installed(&self, code: i32) {
        self.installing.set(false);
        const SAID_NO: i32 = 1223;
        if code == 0 {
            if !self.offers.get() {
                // the first time: on, until it is switched off in the settings
                let _ = setup::start_with_windows(true);
            }
            if std::env::current_exe().is_ok_and(|e| e != service::installed_exe()) {
                self.hand_over.set(true);
                unsafe { PostQuitMessage(0) };
            }
        } else if self.offers.get() {
            // the old one was closed for this
            self.hand_over.set(true);
            unsafe { PostQuitMessage(0) };
        } else if code != SAID_NO {
            self.say(text::NOT_INSTALLED());
        }
    }

    fn offer_update(&self, old: Option<String>) {
        self.ask(Question {
            title: text::UPDATE_TITLE().to_string(),
            text: text::update(old.as_deref(), setup::VERSION),
            button: text::UPDATE(),
            then: Box::new(|a| a.install_service()),
            first: 1,
        });
    }

    // ---- menus ----

    /// Entries are (text, chosen); an empty text is a line. `ticks`: something can be chosen in it.
    fn menu(&self, entries: &[(&str, bool)], ticks: bool, x: i32, y: i32) -> usize {
        let texts: Vec<Vec<u16>> = entries.iter().map(|e| utf16(e.0)).collect();
        let items: Vec<MenuEntry> = texts
            .iter()
            .map(|t| MenuEntry { sign: 0xAA0D_F00D, len: t.len() as u32, text: t.as_ptr(), ticks })
            .collect();
        unsafe {
            let m = CreatePopupMenu();
            for (i, e) in items.iter().enumerate() {
                const DRAWN_BY_US: u32 = 0x100;
                const CHECKED: u32 = 8;
                let more = match (e.len, entries[i].1) {
                    (0, _) => 0x800, // a line
                    (_, true) => CHECKED,
                    _ => 0,
                };
                AppendMenuW(m, DRAWN_BY_US | more, i + 1, (e as *const MenuEntry).cast());
            }
            let info = MenuInfo {
                size: std::mem::size_of::<MenuInfo>() as u32,
                mask: 0x12,        // background and style
                style: 0x8000_0000, // no strip for check marks
                max: 0,
                brush: self.brushes[0],
                help: 0,
                data: 0,
            };
            SetMenuInfo(m, &info);
            const RETURN_IT: u32 = 0x100;
            let n = self.hold(|| TrackPopupMenu(m, RETURN_IT | 2, x, y, 0, self.window.get(), null()));
            DestroyMenu(m);
            n as usize
        }
    }

    fn measure_entry(&self, m: &mut MeasureItem) {
        let Some(f) = self.fonts.get() else { return };
        // SAFETY: `menu` keeps its entries until the menu is closed
        let e = unsafe { &*(m.data as *const MenuEntry) };
        let t = e.text();
        if t.is_empty() {
            m.height = self.dp(9) as u32;
            return;
        }
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            SelectObject(dc, f.name);
            // Windows adds the width of a check mark by itself
            const CHECK_MARK: i32 = 71;
            let extra = GetSystemMetricsForDpi(CHECK_MARK, self.dpi.get() as u32);
            let tick = if e.ticks { self.dp(BEFORE_TICK + TICK) } else { 0 };
            m.width = (Pen { dc }.width(t) + tick + 2 * self.dp(SIDE_OF_MENU) - extra).max(0) as u32;
            m.height = self.dp(ROW) as u32;
            DeleteDC(dc);
        }
    }

    fn paint_entry(&self, d: &DrawItem) {
        let Some(f) = self.fonts.get() else { return };
        // SAFETY: as in `measure_entry`
        let t = unsafe { (*(d.data as *const MenuEntry)).text() };
        let r = d.rect;
        let under_mouse = d.state & 1 != 0 && !t.is_empty();
        self.fill(d.dc, r.left, r.top, r.right, r.bottom, if under_mouse { 4 } else { 0 });
        if t.is_empty() {
            let y = (r.top + r.bottom) / 2;
            self.fill(d.dc, r.left, y, r.right, y + 1, 3);
            return;
        }
        unsafe { SetBkMode(d.dc, 1) };
        let left = r.left + self.dp(SIDE_OF_MENU);
        Pen { dc: d.dc }.runs(&[(t.to_vec(), f.name, FORE)], left, r.right - left, r.top, r.bottom);
        if d.state & 8 != 0 {
            let size = self.dp(TICK);
            let x = r.right - self.dp(SIDE_OF_MENU) - size;
            tick(d.dc, x, (r.top + r.bottom - size) / 2, size, if under_mouse { SECOND } else { BACK });
        }
    }

    fn main_menu(&self, x: i32, y: i32) {
        let sort = self.sort.get().0;
        let on = |s: Sort| sort == s;
        let s = text::SORT();
        let n = self.menu(
            &[
                (s[0], on(Sort::Name)),
                (s[1], on(Sort::Path)),
                (s[2], on(Sort::Size)),
                (s[3], on(Sort::Date)),
                ("", false),
                (text::SAVE_RESULTS(), false),
                (text::SETTINGS(), false),
                (text::QUIT(), false),
            ],
            true,
            x,
            y,
        );
        match n {
            1..=4 => self.set_sort([Sort::Name, Sort::Path, Sort::Size, Sort::Date][n - 1]),
            6 => self.save_results(),
            7 => self.go(Page::Settings),
            8 => unsafe { PostQuitMessage(0) },
            _ => {}
        }
    }

    fn row_menu(&self, by_key: bool) {
        if self.chosen().is_empty() {
            return;
        }
        let mut p = Point::default();
        unsafe { GetCursorPos(&mut p) };
        if by_key {
            // below the chosen row, where its name begins
            let list = self.list.get();
            let (mut r, mut at) = (Rect::default(), Rect::default());
            unsafe {
                let row = SendMessageW(list, 0x100C, usize::MAX, 2);
                SendMessageW(list, 0x1013, row as usize, 0);
                SendMessageW(list, 0x100E, row as usize, &mut r as *mut Rect as isize);
                GetWindowRect(list, &mut at);
            }
            p = Point { x: at.left + self.columns(self.list_width())[0].0, y: at.top + r.bottom };
        }
        let with = self.selected().first().is_some_and(|&id| self.can_open_with(id));
        let entries: Vec<(&str, fn(&App))> = [
            (text::OPEN(), App::open as fn(&App)),
            (text::OPEN_WITH(), App::open_with),
            (text::SHOW(), App::show_in_folder),
            (text::COPY_PATH(), |a| a.copy(false)),
            (text::COPY(), |a| a.copy(true)),
            (text::RENAME(), App::start_rename),
            (text::DELETE(), App::delete),
            (text::PROPERTIES(), App::properties),
        ]
        .into_iter()
        .filter(|e| with || e.0 != text::OPEN_WITH())
        .collect();
        let names: Vec<(&str, bool)> = entries.iter().map(|e| (e.0, false)).collect();
        let n = self.menu(&names, false, p.x, p.y);
        if let Some(e) = entries.get(n.wrapping_sub(1)) {
            e.1(self);
        }
    }

    // ---- painting ----

    fn fill(&self, dc: H, left: i32, top: i32, right: i32, bottom: i32, brush: usize) {
        unsafe { FillRect(dc, &Rect { left, top, right, bottom }, self.brushes[brush]) };
    }

    /// The last line changes most often: with every row that is chosen, and while files are read.
    fn redraw_status(&self) {
        let r = self.client();
        let status = Rect { top: r.bottom - self.dp(STATUS), ..r };
        unsafe { InvalidateRect(self.window.get(), &status, 0) };
    }

    /// `part`: what has to be drawn anew. Everything may be drawn, but what lies outside is not seen.
    fn paint(&self, dc: H, r: Rect, part: Rect) {
        let Some(f) = self.fonts.get() else { return };
        let dp = |n| self.dp(n);
        let pen = Pen { dc };
        unsafe { SetBkMode(dc, 1) };
        self.fill(dc, 0, 0, r.right, r.bottom, 0);
        if part.top >= r.bottom - dp(STATUS) {
            return self.paint_status(&pen, &f, r);
        }
        let page = self.page.get();
        if page != Page::Search {
            if page != Page::Ask {
                let arrow = Rect { left: dp(SIDE), top: 0, right: dp(SIDE + 24), bottom: dp(TOP) };
                pen.plain("\u{2190}", f.search, FORE, arrow);
                if page == Page::Pick {
                    self.paint_pick(&pen, &f, r);
                } else {
                    let space = self.dpi.get() * 21 / 960; // 0.15 of the letter height
                    pen.label(text::SETTINGS(), f.title, FORE, space, dp(SIDE + 24 + 16), 0, dp(TOP));
                }
                self.fill(dc, 0, dp(TOP), r.right, dp(TOP) + 1, 3);
            } else {
                self.paint_question(&pen, &f, r);
            }
            return self.paint_status(&pen, &f, r);
        }
        unsafe { DrawIconEx(dc, dp(SIDE), (dp(TOP) - dp(24)) / 2, self.logo.get(), dp(24), dp(24), 0, null_mut(), 3) };
        // three square dots for the menu
        let dot = dp(3);
        for i in -1..=1 {
            let x = r.right - dp(MENU) / 2 - dot / 2 + i * dp(7);
            let y = (dp(TOP) - dot) / 2;
            self.fill(dc, x, y, x + dot, y + dot, 1);
        }
        self.fill(dc, 0, dp(TOP), r.right, dp(TOP) + 1, 3);
        self.paint_toggles(&pen, &f, r);

        let head = self.head() + 1;
        let (sort, turned) = self.sort.get();
        for (i, (left, right)) in self.columns(self.list_width()).into_iter().enumerate() {
            let on = sort == [Sort::Name, Sort::Path, Sort::Size, Sort::Date][i];
            let color = if on { FORE } else { QUIET };
            let title = text::COLUMNS()[i];
            let title = if on { format!("{title} {}", if turned { '↓' } else { '↑' }) } else { title.to_string() };
            let (mut x, space) = (left + dp(EDGE), dp(1));
            if i == 2 {
                unsafe {
                    SelectObject(dc, f.label);
                    SetTextCharacterExtra(dc, space);
                    x = right + dp(EDGE) - pen.width(&utf16(&title.to_uppercase()));
                    SetTextCharacterExtra(dc, 0);
                }
            }
            let w = pen.label(&title, f.label, color, space, x, head, head + dp(HEAD));
            if on {
                self.fill(dc, x, head + dp(HEAD) - dp(2), x + w, head + dp(HEAD), 1);
            }
        }
        self.fill(dc, 0, head + dp(HEAD), r.right, head + dp(HEAD) + 1, 3);

        self.install.set(Rect::default());
        let rows = self.rows.borrow().len();
        if rows == 0 {
            self.paint_empty(&pen, &f, r);
        }
        self.paint_status(&pen, &f, r);
    }

    /// The last line of the window, with the line above it.
    fn paint_status(&self, pen: &Pen, f: &Fonts, r: Rect) {
        let dp = |n| self.dp(n);
        let top = r.bottom - dp(STATUS);
        self.fill(pen.dc, 0, top - 1, r.right, top, 3);
        let mut x = dp(SIDE);
        if self.page.get() != Page::Search {
            return self.paint_note(pen, f, r, x);
        }
        if !self.query.borrow().is_empty() {
            let rows = self.rows.borrow().len();
            let s = text::results(rows, unsafe { SendMessageW(self.list.get(), 0x1032, 0, 0) } as usize);
            let s = utf16(&s);
            unsafe { SelectObject(pen.dc, f.note) };
            let w = pen.width(&s);
            pen.runs(&[(s, f.note, QUIET)], x, w, top, r.bottom);
            x += w + dp(SIDE);
        }
        x = self.paint_progress(pen, f, r, x);
        self.paint_note(pen, f, r, x);
    }

    /// What there is to tell, at the right of the last row.
    fn paint_note(&self, pen: &Pen, f: &Fonts, r: Rect, x: i32) {
        let dp = |n| self.dp(n);
        let top = r.bottom - dp(STATUS);
        let mut right = r.right - dp(SIDE);
        self.undo_button.set(Rect::default());
        if self.undo.borrow().is_some() {
            let w = pen.label_width(text::UNDO(), f.button, dp(1));
            pen.label(text::UNDO(), f.button, FORE, dp(1), right - w, top, r.bottom);
            self.undo_button.set(Rect { left: right - w - dp(8), top, right: r.right, bottom: r.bottom });
            right -= w + dp(16);
        }
        let note = self.note.borrow();
        let failed = self.failed.borrow();
        let (s, color) = if !note.is_empty() {
            (note.clone(), FORE)
        } else if self.taken.get() {
            (text::taken(&self.shortcut.get().to_string()), FORE)
        } else if let Some((d, why)) = failed.iter().next() {
            (text::drive_failed(d, why), FORE)
        } else {
            return;
        };
        pen.right(&s, f.note, color, Rect { left: x, top, right, bottom: r.bottom });
    }

    fn paint_empty(&self, pen: &Pen, f: &Fonts, r: Rect) {
        let dp = |n| self.dp(n);
        let middle = (self.head() + dp(HEAD) + r.bottom - dp(STATUS)) / 2;
        self.paint_suggestions(pen, f, r, middle + dp(16));
        let center = |s: &str, font: H, color: u32, y: i32| {
            let s = utf16(s);
            unsafe { SelectObject(pen.dc, font) };
            let w = pen.width(&s);
            pen.runs(&[(s, font, color)], (r.right - w) / 2, w, y, y + dp(24));
        };
        let reading = self.store.borrow().is_empty();
        if reading && self.no_service.get() {
            center(text::NO_SERVICE()[0], f.name, FORE, middle - dp(60));
            center(text::NO_SERVICE()[1], f.note, QUIET, middle - dp(36));
            let (w, h) = (dp(128), dp(48));
            let b = Rect { left: (r.right - w) / 2, top: middle, right: (r.right + w) / 2, bottom: middle + h };
            self.fill(pen.dc, b.left, b.top, b.right, b.bottom, 1);
            self.fill(pen.dc, b.left + 1, b.top + 1, b.right - 1, b.bottom - 1, 0);
            self.install.set(b);
            let s = utf16(&text::INSTALL().to_uppercase());
            unsafe {
                SelectObject(pen.dc, f.button);
                SetTextCharacterExtra(pen.dc, dp(1));
            }
            let sw = pen.width(&s);
            unsafe { SetTextCharacterExtra(pen.dc, 0) };
            pen.label(text::INSTALL(), f.button, FORE, dp(1), (r.right - sw) / 2, b.top, b.bottom);
            return;
        }
        let s = if reading {
            text::READING()
        } else if self.query.borrow().is_empty() {
            text::TYPE_SOMETHING()
        } else if self.inside.runs() {
            text::LOOKING()
        } else {
            text::NOTHING()
        };
        let s16 = utf16(&s.to_uppercase());
        unsafe {
            SelectObject(pen.dc, f.button);
            SetTextCharacterExtra(pen.dc, dp(1));
        }
        let w = pen.width(&s16);
        unsafe { SetTextCharacterExtra(pen.dc, 0) };
        pen.label(s, f.button, QUIET, dp(1), (r.right - w) / 2, middle - dp(12), middle + dp(12));
    }

    fn paint_row(&self, d: &DrawItem) {
        let (Some(f), Some(&id)) = (self.fonts.get(), self.rows.borrow().get(d.item as usize)) else { return };
        let on = unsafe { SendMessageW(self.list.get(), 0x102C, d.item as usize, 2) } != 0;
        let r = d.rect;
        let dc = d.dc;
        let line = r.bottom - 1;
        self.fill(dc, r.left, r.top, r.right, line, if on { 4 } else { 0 });
        self.fill(dc, r.left, line, r.right, r.bottom, 3);
        if on {
            self.fill(dc, r.left, r.top, r.left + self.dp(2), line, 1);
        }
        unsafe { SetBkMode(dc, 1) };
        if self.inside.tall.get() {
            let c = self.columns(self.list_width());
            let (left, right) = (r.left + c[0].0, r.left + c[3].1);
            self.paint_around(&Pen { dc }, &f, id, left, right - left, line - self.dp(AROUND + 7), line - self.dp(7));
        }
        // the rest stands where it always does
        let line = r.top + self.dp(ROW) - 1;

        let About { name, folder, dir, size, mtime: date, offline } = self.about(id);

        let image = self.icon(&name, dir);
        let images = self.images.get();
        unsafe {
            let (mut w, mut h) = (0, 0);
            ImageList_GetIconSize(images, &mut w, &mut h);
            let left = r.left + self.dp(SIDE - EDGE) + (self.dp(24) - w) / 2;
            ImageList_Draw(images, image, dc, left, r.top + (line - r.top - h) / 2, 1);
        }
        let pen = Pen { dc };
        let c = self.columns(self.list_width());
        let at = |k: usize| Rect { left: r.left + c[k].0, top: r.top, right: r.left + c[k].1, bottom: line };
        let q = self.query.borrow();
        let n = split(&name, &q, [f.name, f.name_bold], [FORE, FORE]);
        pen.runs(&n, at(0).left, at(0).right - at(0).left, r.top, line);
        let mut p = split(&folder, &q, [f.note, f.note_bold], [QUIET, FORE]);
        if offline {
            p.insert(0, (utf16(text::OFFLINE()), f.note, FORE));
        }
        if self.is_opened(d.item as usize) {
            p.insert(0, (utf16(text::OPENED()), f.note, FORE));
        }
        let copy = self.copy_number(id);
        if !copy.is_empty() {
            p.insert(0, (utf16(&copy), f.note, FORE));
        }
        pen.runs(&p, at(1).left, at(1).right - at(1).left, r.top, line);
        if !dir || !id.is_in_archive() {
            pen.right(&text::size(size), f.note, QUIET, at(2));
        }
        pen.plain(&text::date(date, text::now()), f.note, QUIET, at(3));
    }

    /// The picture Windows has for this kind of file, by its ending only: the file itself is not touched.
    fn icon(&self, name: &str, dir: bool) -> i32 {
        let ending = match name.rfind('.') {
            _ if dir => "\\".to_string(),
            Some(i) => name[i..].to_lowercase(),
            None => String::new(),
        };
        if let Some(&i) = self.icons.borrow().get(&ending) {
            return i;
        }
        const BY_NAME_SMALL: u32 = 0x10 | 0x4000 | 1;
        let mut info: FileInfo = unsafe { std::mem::zeroed() };
        let (path, kind) = if dir { (wide("folder"), 0x10) } else { (wide(&format!("file{ending}")), 0x80) };
        let size = std::mem::size_of::<FileInfo>() as u32;
        let images = unsafe { SHGetFileInfoW(path.as_ptr(), kind, &mut info, size, BY_NAME_SMALL) };
        if !images.is_null() {
            self.images.set(images);
        }
        let mut icons = self.icons.borrow_mut();
        if icons.len() > 2000 {
            icons.clear();
        }
        icons.insert(ending, info.index);
        info.index
    }

    // ---- keys ----

    /// Keys that work in the field and in the list. True when the key is used up.
    fn key(&self, key: u32, in_list: bool) -> bool {
        let (ctrl, shift) = (ctrl_down(), down(0x10));
        let list = self.list.get();
        match key {
            0x1B => self.hide(),
            0x0D if ctrl => self.show_in_folder(),
            0x0D if self.rows.borrow().is_empty() && self.take_suggestion(0) => {}
            0x0D => self.open(),
            0x43 if ctrl && shift => self.copy(false),
            0x43 if ctrl && in_list => self.copy(true),
            0x41 if ctrl && in_list => self.select(-1, true),
            0x53 if ctrl => self.save_results(),
            0x71 => self.start_rename(),
            0x2E if in_list => self.delete(),
            0x5A if ctrl && in_list => self.undo(),
            0x31 if ctrl => self.toggle(true),
            0x32 if ctrl => self.toggle(false),
            0x33..=0x36 if ctrl => self.filter_menu(key as usize - 0x33),
            0x09 => unsafe {
                // the field, "Text inside" when it is there, the list
                let second = self.inside.documents.get().then(|| self.inside.field.get());
                let order: Vec<H> = [Some(self.edit.get()), second, Some(list)].into_iter().flatten().collect();
                let now = order.iter().position(|h| *h == GetFocus()).unwrap_or(0);
                let step = if shift { order.len() - 1 } else { 1 };
                SetFocus(order[(now + step) % order.len()]);
            },
            // up, down, page up, page down, and with Ctrl home and end move in the list
            0x26 | 0x28 | 0x21 | 0x22 if !in_list && !shift => unsafe {
                SendMessageW(list, 0x100, key as usize, 0);
            },
            0x24 | 0x23 if !in_list && ctrl => unsafe {
                let last = self.rows.borrow().len() as isize - 1;
                let row = if key == 0x24 { 0 } else { last };
                if row >= 0 {
                    self.select(-1, false);
                    self.select(row, true);
                    SendMessageW(list, 0x1013, row as usize, 0);
                }
            },
            0x08 if !in_list && ctrl => self.delete_word(),
            _ => return false,
        }
        true
    }

    fn delete_word(&self) {
        unsafe {
            let (mut from, mut to) = (0u32, 0u32);
            let e = GetFocus();
            SendMessageW(e, 0xB0, &mut from as *mut u32 as usize, &mut to as *mut u32 as isize);
            if from == to {
                let t = utf16(&text_of(e));
                let before = &t[..(to as usize).min(t.len())];
                let end = before.iter().rposition(|&c| c != 32).map_or(0, |i| i + 1);
                from = before[..end].iter().rposition(|&c| c == 32).map_or(0, |i| i + 1) as u32;
                SendMessageW(e, 0xB1, from as usize, to as isize);
            }
            SendMessageW(e, 0xC2, 1, wide("").as_ptr() as isize);
        }
    }

    /// For both the field and the list. None: Windows does the rest.
    fn child_message(&self, m: u32, w: usize, l: isize, in_list: bool) -> Option<isize> {
        match m {
            // whoever clicks somewhere doesn't want to press new keys any more
            0x201 | 0x204 => {
                self.end_capture();
                None
            }
            // the menu key and Shift+F10, not the mouse
            0x7B if l == -1 && !self.capture.get() => {
                self.row_menu(true);
                Some(0)
            }
            // key down, also with Alt
            0x100 | 0x104 if self.capture.get() => {
                self.captured(w as u32);
                self.swallow.set(true);
                Some(0)
            }
            // Alt+Enter, as in the Explorer
            0x104 if w == 0x0D => {
                self.swallow.set(true);
                // held down, the key comes again and again: one window is enough
                const WAS_DOWN: isize = 1 << 30;
                if l & WAS_DOWN == 0 {
                    self.properties();
                }
                Some(0)
            }
            0x100 => {
                let used = self.key(w as u32, in_list);
                self.swallow.set(used);
                used.then_some(0)
            }
            0x102 | 0x106 if self.swallow.get() || self.capture.get() => Some(0),
            // typing while the list has the focus goes on in the field
            0x102 if in_list => unsafe {
                if w >= 32 || w == 8 {
                    SetFocus(self.edit.get());
                    SendMessageW(self.edit.get(), 0xB1, END, -1);
                    SendMessageW(self.edit.get(), m, w, l);
                }
                Some(0)
            },
            _ => None,
        }
    }

    // ---- the window ----

    /// Dark, one column, no flicker.
    fn dress_list(&self, list: H) {
        unsafe {
            AllowDarkModeForWindow(list, 1);
            SetWindowTheme(list, wide("DarkMode_Explorer").as_ptr(), null());
            SendMessageW(list, 0x1036, 0x1_0020, 0x1_0020); // whole rows, drawn without flicker
            SendMessageW(list, 0x1001, 0, BACK as isize);
            SendMessageW(list, 0x1026, 0, BACK as isize);
            let c = Column { mask: 2, width: 100, ..Default::default() };
            SendMessageW(list, 0x1061, 0, &c as *const Column as isize);
        }
    }

    /// Keys on the settings page. None: Windows does the rest.
    fn lines_message(&self, m: u32, w: usize) -> Option<isize> {
        if m == 0x201 || m == 0x204 {
            self.end_capture();
        }
        if m == 0x106 && self.capture.get() {
            return Some(0); // or Alt+Space, taken as the new shortcut, would open the menu of the window too
        }
        if m != 0x100 && m != 0x104 && m != 0x102 {
            return None;
        }
        if self.capture.get() && m != 0x102 {
            self.captured(w as u32);
            return Some(0);
        }
        let row = unsafe { SendMessageW(self.lines_list.get(), 0x100C, usize::MAX, 2) };
        if self.page.get() == Page::Pick {
            return self.pick_list_key(m, w, row);
        }
        let can_go = self.can_remove(row);
        match (m, w) {
            (0x102, _) => {}
            (_, 0x1B) => self.go(Page::Search),
            (_, 0x0D | 0x20) => self.press_line(row),
            (_, 0x2E) if can_go => self.press_line(row),
            (_, 0x5A) if ctrl_down() => self.undo(),
            _ => return None,
        }
        Some(0)
    }

    fn create(&self, w: H) {
        self.window.set(w);
        unsafe {
            self.dpi.set(GetDpiForWindow(w) as i32);
            let dark = 1u32;
            DwmSetWindowAttribute(w, 20, (&dark as *const u32).cast(), 4);
            square(w);
            AllowDarkModeForWindow(w, 1);

            let instance = GetModuleHandleW(null());
            const CHILD_VISIBLE: u32 = 0x5000_0000;
            const SCROLLS_SIDEWAYS: u32 = 0x80;
            let edit = CreateWindowExW(
                0, wide("EDIT").as_ptr(), null(), CHILD_VISIBLE | SCROLLS_SIDEWAYS, 0, 0, 0, 0, w, 1 as H, instance, null(),
            );
            self.edit.set(edit);
            SendMessageW(edit, 0x1501, 1, wide(text::SEARCH()).as_ptr() as isize);
            SendMessageW(edit, 0xC5, 1000, 0); // at most this many letters
            let p = SetWindowLongPtrW(edit, -4, edit_proc as *const () as isize);
            self.edit_proc.set(Some(std::mem::transmute::<isize, Proc>(p)));

            self.make_field(w, instance);
            self.make_pick_field(w, instance);

            // report, virtual, no header, drawn by us, selection always shown
            const LIST: u32 = 0x4000_0000 | 1 | 0x1000 | 0x4000 | 0x400 | 8;
            self.make_fonts();
            let list =
                CreateWindowExW(0, wide("SysListView32").as_ptr(), null(), LIST, 0, 0, 0, 0, w, 2 as H, instance, null());
            self.list.set(list);
            self.dress_list(list);
            let p = SetWindowLongPtrW(list, -4, list_proc as *const () as isize);
            self.list_proc.set(Some(std::mem::transmute::<isize, Proc>(p)));

            const ONE_AT_A_TIME: u32 = 4;
            let lines = CreateWindowExW(
                0, wide("SysListView32").as_ptr(), null(), LIST | ONE_AT_A_TIME, 0, 0, 0, 0, w, 3 as H, instance, null(),
            );
            self.lines_list.set(lines);
            self.dress_list(lines);
            let p = SetWindowLongPtrW(lines, -4, lines_proc as *const () as isize);
            self.lines_proc.set(Some(std::mem::transmute::<isize, Proc>(p)));
        }
        let s = self.settings.borrow().shortcut;
        self.shortcut.set(s);
        if !self.offers.get() {
            self.taken.set(!self.register(s));
            self.load_opened();
            self.sync_places(false);
        }
    }

    fn hit(&self, l: isize) -> isize {
        let mut p = Point { x: l as i16 as i32, y: (l >> 16) as i16 as i32 };
        unsafe { ScreenToClient(self.window.get(), &mut p) };
        let r = self.client();
        let e = self.dp(EDGE);
        let side = if p.x < e { 1 } else if p.x >= r.right - e { 2 } else { 0 };
        match side {
            _ if p.y < e => 12 + side,             // top, and its corners
            _ if p.y >= r.bottom - e => 15 + side, // bottom
            1 | 2 => 9 + side,                     // left, right
            _ if p.y < self.dp(TOP) => match self.page.get() {
                // empty space moves the window
                Page::Search if p.x < r.right - self.dp(MENU) => 2,
                Page::Settings | Page::Pick if p.x >= self.dp(SIDE + 24 + 16) => 2,
                Page::Ask => 2,
                _ => 1,
            },
            _ => 1,
        }
    }

    fn click(&self, x: i32, y: i32) {
        self.end_capture();
        let r = self.client();
        if inside(&self.undo_button.get(), x, y) {
            self.undo();
        } else if matches!(self.page.get(), Page::Settings | Page::Pick) {
            if y < self.dp(TOP) && x < self.dp(SIDE + 24 + 16) {
                if self.page.get() == Page::Pick {
                    self.leave_pick();
                } else {
                    self.go(Page::Search);
                }
            }
        } else if self.page.get() == Page::Ask {
            let b = self.ask_buttons.get();
            if let Some(i) = b.iter().position(|b| inside(b, x, y)) {
                self.answer(i);
            }
        } else if y < self.dp(TOP) {
            if x >= r.right - self.dp(MENU) {
                let mut w = Rect::default();
                unsafe { GetWindowRect(self.window.get(), &mut w) };
                // its right side under the dots
                self.main_menu(w.right - self.dp(MENU), w.top + self.dp(TOP));
            }
        } else if y < self.head() {
            return self.click_toggle(x, y);
        } else if self.click_suggestion(x, y) {
            return;
        } else if y < self.head() + self.dp(HEAD) {
            let x = x - self.dp(EDGE);
            let hit = self.columns(self.list_width()).iter().position(|c| x >= c.0 && x < c.1);
            if let Some(i) = hit {
                self.set_sort([Sort::Name, Sort::Path, Sort::Size, Sort::Date][i]);
            }
        } else if inside(&self.inside.cancel.get(), x, y) {
            self.cancel_inside();
        } else if inside(&self.install.get(), x, y) {
            self.install_service();
        }
        self.focus();
    }

    /// Windows draws a line at the end of the column, below the rows. It doesn't belong there.
    fn line_beside(&self, l: isize) -> Option<isize> {
        // SAFETY: this code always comes with this structure
        let d = unsafe { &*(l as *const NotifyDraw) };
        if d.head.hwnd != self.list.get() && d.head.hwnd != self.lines_list.get() {
            return None;
        }
        match d.stage {
            1 => Some(0x10), // tell me when all is drawn
            2 => {
                let mut r = Rect::default();
                let rows = unsafe {
                    GetClientRect(d.head.hwnd, &mut r);
                    SendMessageW(d.head.hwnd, 0x1004, 0, 0) - SendMessageW(d.head.hwnd, 0x1027, 0, 0)
                };
                let each = if d.head.hwnd == self.list.get() { self.row_height() as u32 } else { self.line_height() };
                let end = (rows as i32).saturating_mul(each as i32);
                if end < r.bottom {
                    self.fill(d.dc, r.right - self.dp(2), end, r.right, r.bottom, 0);
                }
                Some(0)
            }
            _ => Some(0),
        }
    }

    fn notify(&self, l: isize) {
        // SAFETY: Windows gives a pointer to the structure that belongs to the code
        unsafe {
            let n = &*(l as *const Notify);
            if n.hwnd == self.lines_list.get() {
                match n.code {
                    -177 => {
                        let d = &mut *(l as *mut NotifyText);
                        if d.item.mask & 1 != 0 && d.item.text_max > 0 {
                            let mut t = utf16(&self.line_text(d.item.item as usize));
                            t.truncate(d.item.text_max as usize - 1);
                            t.push(0);
                            std::ptr::copy_nonoverlapping(t.as_ptr(), d.item.text, t.len());
                        }
                    }
                    -2 => {
                        let row = (*(l as *const NotifyItem)).item;
                        let mut r = Rect::default();
                        GetClientRect(n.hwnd, &mut r);
                        let on_word = (*(l as *const NotifyItem)).at.x >= r.right - self.take_width();
                        if self.page.get() == Page::Pick {
                            self.press_pick(row as isize, on_word);
                        } else if on_word || !self.can_remove(row as isize) {
                            self.press_line(row as isize);
                        }
                    }
                    _ => {}
                }
                return;
            }
            if n.hwnd != self.list.get() {
                return;
            }
            match n.code {
                // the list asks for its text, for example for a screen reader
                -177 => {
                    let d = &mut *(l as *mut NotifyText);
                    if d.item.mask & 1 != 0 && d.item.text_max > 0 {
                        let Some(&id) = self.rows.borrow().get(d.item.item as usize) else { return };
                        // also for what lies in an archive
                        let a = self.about(id);
                        let before = if self.is_opened(d.item.item as usize) { text::OPENED() } else { "" };
                        let mut t = format!("{}, {before}{}{}", a.name, self.copy_number(id), a.folder);
                        if !a.dir || !id.is_in_archive() {
                            t += &format!(", {}", text::size(a.size));
                        }
                        t += &format!(", {}", text::date(a.mtime, text::now()));
                        let around = self.inside.around(id);
                        if !around.is_empty() {
                            t += &format!(", {around}");
                        }
                        let mut t = utf16(&t);
                        t.truncate(d.item.text_max as usize - 1);
                        t.push(0);
                        std::ptr::copy_nonoverlapping(t.as_ptr(), d.item.text, t.len());
                    }
                }
                // double click: on the path it opens the folder
                -3 => {
                    let a = &*(l as *const NotifyItem);
                    if a.item >= 0 {
                        let path = self.columns(self.list_width())[1];
                        if a.at.x >= path.0 && a.at.x < path.1 {
                            self.show_in_folder();
                        } else {
                            self.open();
                        }
                    }
                }
                -5 => self.row_menu(false),
                -109 => self.drag(),
                // selection
                -101 | -115 => self.redraw_status(),
                _ => {}
            }
        }
    }

    fn message(&self, h: H, m: u32, w: usize, l: isize) -> Option<isize> {
        unsafe {
            match m {
                0x01 => self.create(h),
                0x05 => self.layout(),
                0x0F => {
                    let mut p: Paint = std::mem::zeroed();
                    let dc = BeginPaint(h, &mut p);
                    let r = self.client();
                    // a picture only as large as the part that Windows wants drawn anew, with the same places in it
                    let part = p.rect;
                    let (wide, high) = (part.right - part.left, part.bottom - part.top);
                    if wide > 0 && high > 0 {
                        let mem = CreateCompatibleDC(dc);
                        let bitmap = CreateCompatibleBitmap(dc, wide, high);
                        let old = SelectObject(mem, bitmap);
                        SetViewportOrgEx(mem, -part.left, -part.top, null_mut());
                        self.paint(mem, r, part);
                        BitBlt(dc, part.left, part.top, wide, high, mem, part.left, part.top, 0x00CC_0020);
                        SelectObject(mem, old);
                        DeleteObject(bitmap);
                        DeleteDC(mem);
                    }
                    EndPaint(h, &p);
                }
                0x14 => return Some(1),
                0x10 => self.close(),
                // another window comes to the front
                0x06 if w & 0xFFFF == 0 => {
                    self.was_in.set(GetFocus());
                    // the keys go to the other window now
                    self.end_capture();
                }
                // back again: typing goes on where it was
                0x06 if !self.edit.get().is_null() => {
                    let was = self.was_in.get();
                    let ours = [self.edit.get(), self.inside.field.get(), self.list.get(), self.lines_list.get(), self.pick_field.get()];
                    if ours.contains(&was) && IsWindowVisible(was) != 0 {
                        SetFocus(was);
                    } else {
                        self.focus();
                    }
                }
                0x24 => {
                    let i = &mut *(l as *mut MinMax);
                    i.min_track = Point { x: self.dp(text::least_width()), y: self.dp(320) };
                }
                0x2B if (*(l as *const DrawItem)).kind == OF_A_MENU => self.paint_entry(&*(l as *const DrawItem)),
                0x2B if (*(l as *const DrawItem)).hwnd == self.lines_list.get() => self.paint_line(&*(l as *const DrawItem)),
                0x2B => self.paint_row(&*(l as *const DrawItem)),
                0x2C if (*(l as *const MeasureItem)).kind == OF_A_MENU => self.measure_entry(&mut *(l as *mut MeasureItem)),
                0x2C if (*(l as *const MeasureItem)).id == 3 => (*(l as *mut MeasureItem)).height = self.line_height(),
                0x2C => (*(l as *mut MeasureItem)).height = self.row_height() as u32,
                // a menu of ours has opened, `l` is its window: square corners and a thin line like the rest
                0x121 if w == 2 => square(l as H),
                0x4E if (*(l as *const Notify)).code == -12 => return self.line_beside(l),
                0x4E => self.notify(l),
                // no frame of Windows: the whole window is ours
                0x83 if w != 0 => {}
                0x84 => return Some(self.hit(l)),
                // the frame would be drawn light for a moment when the window loses the focus
                0x86 => return Some(DefWindowProcW(h, m, w, -1)),
                0x111 if l as H == self.edit.get() && w >> 16 == 0x300 => self.search(false),
                // not when it is emptied because the window goes away: nobody sees what that search finds
                0x111 if l as H == self.inside.field.get() && w >> 16 == 0x300 && IsWindowVisible(h) != 0 => {
                    self.search(false)
                }
                0x113 if w == TIMER_INSIDE => {
                    KillTimer(h, TIMER_INSIDE);
                    self.send_inside();
                }
                WM_FOUND => self.take_found(),
                0x111 if l as H == self.pick_field.get() && w >> 16 == 0x300 => {
                    self.pick_late.set(Some(None));
                    SetTimer(h, TIMER_PICK, 150, null());
                }
                0x113 if w == TIMER_PICK => self.show_pick(),
                0x113 if w == TIMER_TYPO => {
                    KillTimer(h, TIMER_TYPO);
                    self.look_for_typo();
                }
                WM_LISTED => self.take_listed(),
                0x113 if matches!(w, TIMER_REFRESH | TIMER_DRIVES) && self.busy() => {}
                0x113 if w == TIMER_DRIVES => {
                    KillTimer(h, TIMER_DRIVES);
                    self.sync_places(false);
                }
                // drives come and go
                0x219 => {
                    SetTimer(h, TIMER_DRIVES, 1000, null());
                    return Some(1);
                }
                0x100 if self.page.get() == Page::Ask => self.ask_key(w as u32),
                0x113 if w == TIMER_REFRESH => {
                    KillTimer(h, TIMER_REFRESH);
                    self.refresh.set(false);
                    self.store.borrow_mut().add_up();
                    self.search(true);
                }
                0x113 if w == TIMER_NOTE => {
                    KillTimer(h, TIMER_NOTE);
                    if !self.capture.get() {
                        self.undo.borrow_mut().take();
                        self.note.borrow_mut().clear();
                        InvalidateRect(h, null(), 0);
                    }
                }
                0x133 => {
                    SetTextColor(w as H, FORE);
                    SetBkColor(w as H, BACK);
                    return Some(self.brushes[0] as isize);
                }
                0x201 => self.click(l as i16 as i32, (l >> 16) as i16 as i32),
                0x2E0 => {
                    self.dpi.set((w & 0xFFFF) as i32);
                    self.make_fonts();
                    let r = &*(l as *const Rect);
                    SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, 0x14);
                    self.layout();
                }
                0x312 => {
                    if IsWindowVisible(h) != 0 && GetForegroundWindow() == h {
                        self.hide();
                    } else {
                        self.show();
                    }
                }
                WM_EVENTS => self.take_events(),
                WM_SHOW => self.show(),
                WM_INSTALLED => self.installed(w as i32),
                WM_TOOK => return Some(self.took[w.min(1)].get() as isize),
                0x02 => PostQuitMessage(0),
                _ => return None,
            }
        }
        Some(0)
    }
}

unsafe extern "system" fn window_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    // `try_with`: messages still come while the thread ends
    match APP.try_with(|a| a.message(h, m, w, l)) {
        Ok(Some(r)) => r,
        _ => DefWindowProcW(h, m, w, l),
    }
}

unsafe extern "system" fn edit_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    let (r, old) = APP.with(|a| (a.child_message(m, w, l, false), a.edit_proc.get().unwrap()));
    r.unwrap_or_else(|| CallWindowProcW(old, h, m, w, l))
}

unsafe extern "system" fn list_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    // the field for a new name lies in the list
    if m == 0x133 {
        return window_proc(h, m, w, l);
    }
    if matches!(m, 0x115 | 0x20A) {
        APP.with(|a| a.end_rename(false));
    }
    // the field hands on up and down by sending them here: those go straight to the list
    let (r, old) = APP.with(|a| {
        let ours = GetFocus() == h;
        (if ours { a.child_message(m, w, l, true) } else { None }, a.list_proc.get().unwrap())
    });
    r.unwrap_or_else(|| CallWindowProcW(old, h, m, w, l))
}

/// Not as a child with our rights and folders, but the way a click on it would.
fn start_installed() {
    let exe = wide(&service::installed_exe().to_string_lossy());
    unsafe {
        AllowSetForegroundWindow(u32::MAX);
        ShellExecuteW(null_mut(), null(), exe.as_ptr(), null(), null(), 1);
    }
}

unsafe extern "system" fn lines_proc(h: H, m: u32, w: usize, l: isize) -> isize {
    let (r, old) = APP.with(|a| (a.lines_message(m, w), a.lines_proc.get().unwrap()));
    r.unwrap_or_else(|| CallWindowProcW(old, h, m, w, l))
}

/// `offer`: to install or update, when this isn't the installed program. `apart`: also if one is open already.
pub fn run(hidden: bool, offer: bool, apart: bool) {
    let standing = if offer { setup::standing() } else { Standing::Ready };
    if matches!(standing, Standing::Copy) {
        return start_installed();
    }
    unsafe {
        let class = wide(CLASS);
        let there = FindWindowW(class.as_ptr(), null());
        if !there.is_null() && !apart && matches!(standing, Standing::Ready) {
            AllowSetForegroundWindow(u32::MAX);
            PostMessageW(there, WM_SHOW, 0, 0);
            return;
        }
        OleInitialize(null());
        SetPreferredAppMode(2);
        InitCommonControlsEx(&[8, 1]);
        for font in [
            &include_bytes!("../../assets/montserrat_regular.ttf")[..],
            include_bytes!("../../assets/montserrat_medium.ttf"),
            include_bytes!("../../assets/montserrat_semibold.ttf"),
        ] {
            let mut n = 0;
            AddFontMemResourceEx(font.as_ptr(), font.len() as u32, null(), &mut n);
        }
        let instance = GetModuleHandleW(null());
        let icon = |size| LoadImageW(instance, 1 as *const u16, 1, size, size, 0);
        let c = WndClass {
            size: std::mem::size_of::<WndClass>() as u32,
            style: 0x2_0000, // shadow
            proc: window_proc,
            extra: [0; 2],
            instance,
            icon: icon(48),
            cursor: LoadCursorW(null_mut(), 32512 as *const u16),
            brush: null_mut(),
            menu: null(),
            name: class.as_ptr(),
            small: icon(24),
        };
        RegisterClassExW(&c);
        // no title bar, can be resized, in the task bar while it is open
        const STYLE: u32 = 0x8000_0000 | 0x0004_0000 | 0x0008_0000 | 0x0002_0000 | 0x0200_0000;
        const IN_TASK_BAR: u32 = 0x0004_0000;
        APP.with(|a| a.offers.set(matches!(standing, Standing::Other(_))));
        let w = CreateWindowExW(
            IN_TASK_BAR, class.as_ptr(), wide("FindR").as_ptr(), STYLE, -32000, -32000, 100, 100, null_mut(), null_mut(),
            instance, null(),
        );
        APP.with(|a| {
            SetWindowPos(w, null_mut(), 0, 0, a.dp(960), a.dp(620), 0x16);
            if !hidden {
                a.show();
            }
            if let Standing::Other(old) = standing {
                a.offer_update(old);
            }
        });
        let mut m: Msg = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if APP.with(|a| a.hand_over.get()) {
            DestroyWindow(w);
            start_installed();
        }
    }
    std::process::exit(0);
}
