//! The menus Type, Date, Size and Match. They only write search words into the field, so what is chosen is always seen
//! there, and can be changed or deleted like any other word.

use super::*;
use findr_core::words::{self, EXTRA, MATCH, TYPE};

/// What a menu offers: the text, and the word it writes. An empty word takes the filter away.
type Choices = &'static [(Name, &'static str)];

/// Asked for when it is shown, because the language is known only then.
type Name = fn() -> &'static str;

pub const MENUS: [(Name, Choices); 3] = [
    (
        text::filters::TYPE,
        &[
            (text::filters::ANY_TYPE, ""),
            (text::filters::FOLDERS, "folder:"),
            (text::filters::DOCUMENTS, "type:document"),
            (text::filters::PICTURES, "type:picture"),
            (text::filters::MUSIC, "type:music"),
            (text::filters::VIDEOS, "type:video"),
            (text::filters::ARCHIVES, "type:archive"),
            (text::filters::PROGRAMS, "type:program"),
            // a line: these two can be chosen beside a type
            (|| "", ""),
            (text::filters::COPIES, EXTRA[0]),
            (text::filters::EMPTY, EXTRA[1]),
        ],
    ),
    (
        text::filters::DATE,
        &[
            (text::filters::ANY_DATE, ""),
            (text::filters::TODAY, "dm:today"),
            (text::filters::YESTERDAY, "dm:yesterday"),
            (text::filters::WEEK, "dm:week"),
            (text::filters::MONTH, "dm:month"),
            (text::filters::YEAR, "dm:year"),
        ],
    ),
    (
        text::filters::SIZE,
        &[
            (text::filters::ANY_SIZE, ""),

            (text::filters::UNDER_1_MB, "size:<1mb"),
            (text::filters::OVER_10_MB, "size:>10mb"),
            (text::filters::OVER_100_MB, "size:>100mb"),
            (text::filters::OVER_1_GB, "size:>1gb"),
        ],
    ),
];

/// The words that each menu stands for, also when they were typed by hand.
const BEGINNINGS: [&[&str]; 3] = [&TYPE, &["dm:"], &["size:"]];

impl App {
    pub fn paint_filters(&self, pen: &Pen, f: &Fonts, r: Rect, top: i32, bottom: i32) {
        let dp = |n| self.dp(n);
        let typed = self.typed();
        let mut buttons = [Rect::default(); 4];
        let mut right = r.right - dp(SIDE);
        // from the right, so that they end where the columns end
        for k in (0..4).rev() {
            let (name, on) = match MENUS.get(k) {
                Some(m) => (m.0(), words::has(&typed, BEGINNINGS[k]) || k == 0 && words::has(&typed, &EXTRA)),
                None => (text::filters::MATCH(), words::has(&typed, &MATCH)),
            };
            let w = pen.label_width(name, f.button, dp(1));
            let x = right - w;
            pen.label(name, f.button, if on { FORE } else { QUIET }, dp(1), x, top, bottom);
            if on {
                self.fill(pen.dc, x, bottom - dp(2), right, bottom, 1);
            }
            buttons[k] = Rect { left: x - dp(10), top, right: right + dp(10), bottom };
            right = x - dp(24);
        }
        self.filters.set(buttons);
    }

    /// Opens one of the menus below its name.
    pub fn filter_menu(&self, k: usize) {
        if self.page.get() != Page::Search {
            return;
        }
        let mut p = Point { x: self.filters.get()[k].left, y: self.dp(TOP + TOGGLES) + 1 };
        unsafe { ClientToScreen(self.window.get(), &mut p) };
        let typed = self.typed();
        let new = match MENUS.get(k) {
            Some((_, choices)) => {
                let any = words::has(&typed, BEGINNINGS[k]);
                let on = |w: &str| if w.is_empty() { !any } else { words::has_word(&typed, w) };
                let entries: Vec<(&str, bool)> = choices.iter().map(|c| (c.0(), on(c.1))).collect();
                let n = self.menu(&entries, true, p.x, p.y);
                let Some(c) = n.checked_sub(1).and_then(|n| choices.get(n)) else { return self.focus() };
                if k == 0 { words::choose_type(&typed, c.1) } else { words::replace(&typed, BEGINNINGS[k], c.1) }
            }
            None => {
                // the text, and its place in `MATCH`
                let all: [(Name, usize); 3] = [
                    (text::filters::CAPITALS, 0),
                    (text::filters::ACCENTS, 1),
                    (text::filters::NEAR, NEAR),

                ];
                const NEAR: usize = 2;
                let near = words::has(&typed, &MATCH[NEAR..=NEAR]);
                let on = |k: usize| if k == NEAR { near } else { words::has_word(&typed, MATCH[k]) };
                let shown: Vec<(Name, usize)> =
                    all.into_iter().filter(|e| e.1 != NEAR || near || words::can_be_near(&typed)).collect();
                let entries: Vec<(&str, bool)> = shown.iter().map(|e| (e.0(), on(e.1))).collect();
                let n = self.menu(&entries, true, p.x, p.y);
                let Some(&(_, k)) = n.checked_sub(1).and_then(|n| shown.get(n)) else { return self.focus() };
                match (k, on(k)) {
                    (NEAR, true) => words::replace(&typed, &MATCH[NEAR..=NEAR], ""),
                    (NEAR, false) => words::make_near(&typed),
                    (_, true) => words::without(&typed, MATCH[k]),
                    (_, false) => format!("{} {typed}", MATCH[k]),
                }
            }
        };
        let e = self.edit.get();
        unsafe {
            SetWindowTextW(e, wide(&new).as_ptr());
            SetFocus(e);
            // behind it all, so that typing goes on there
            SendMessageW(e, 0xB1, END, -1);
        }
    }
}
