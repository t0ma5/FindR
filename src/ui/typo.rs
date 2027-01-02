//! "Did you mean": shown in the empty list when a word is in no name. It is looked up when nothing was typed for a
//! moment, so that it never slows down the typing.

use super::*;

#[derive(Default)]
pub struct Typo {
    /// What to show, and what to search for instead.
    words: RefCell<Vec<(String, String)>>,
    places: RefCell<Vec<Rect>>,
}

impl App {
    /// After each search: forgets the old words, and looks for new ones in a moment if nothing was found.
    pub fn expect_typo(&self, nothing: bool) {
        self.typo.words.borrow_mut().clear();
        self.typo.places.borrow_mut().clear();
        const A_MOMENT: u32 = 300;
        unsafe {
            KillTimer(self.window.get(), TIMER_TYPO);
            if nothing {
                SetTimer(self.window.get(), TIMER_TYPO, A_MOMENT, null());
            }
        }
    }

    pub fn look_for_typo(&self) {
        if !self.rows.borrow().is_empty() || self.store.borrow().is_empty() {
            return;
        }
        let words = self.store.borrow_mut().suggest(&self.typed(), self.sort.get().0);
        if !words.is_empty() {
            *self.typo.words.borrow_mut() = words;
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
        }
    }

    /// Searches for one of the words that are shown. False when there is no such.
    pub fn take_suggestion(&self, k: usize) -> bool {
        let Some(new) = self.typo.words.borrow().get(k).map(|w| w.1.clone()) else { return false };
        let e = self.edit.get();
        unsafe {
            // like typing, so that Ctrl+Z brings the old words back
            SendMessageW(e, 0xB1, 0, -1);
            SendMessageW(e, 0xC2, 1, wide(&new).as_ptr() as isize);
            SetFocus(e);
        }
        true
    }

    pub fn click_suggestion(&self, x: i32, y: i32) -> bool {
        let hit = self.typo.places.borrow().iter().position(|p| inside(p, x, y));
        hit.is_some_and(|k| self.take_suggestion(k))
    }

    /// Below "Nothing found", in the middle of the window.
    pub fn paint_suggestions(&self, pen: &Pen, f: &Fonts, r: Rect, top: i32) {
        let words = self.typo.words.borrow();
        let mut places = Vec::new();
        if let Some((first, _)) = words.first() {
            let dp = |n| self.dp(n);
            let (quiet, mark) = (utf16(text::DID_YOU_MEAN()), utf16("?"));
            let words: Vec<Vec<u16>> = words.iter().map(|w| utf16(&w.0)).collect();
            unsafe { SelectObject(pen.dc, f.name) };
            let gap = dp(20);
            let widths: Vec<i32> = words.iter().map(|w| pen.width(w)).collect();
            let (before, after) = (pen.width(&quiet) + dp(8), pen.width(&mark) + dp(4));
            let all = before + widths.iter().sum::<i32>() + gap * (words.len() as i32 - 1) + after;
            let right = r.right - dp(SIDE);
            let (bottom, mut x) = (top + dp(32), ((r.right - all) / 2).max(dp(SIDE)));
            pen.runs(&[(quiet, f.name, QUIET)], x, right - x, top, bottom);
            x += before;
            for (w, wide) in words.into_iter().zip(widths) {
                let end = (x + wide).min(right);
                if end <= x {
                    break;
                }
                pen.runs(&[(w, f.name, FORE)], x, end - x, top, bottom);
                // a line says that it can be pressed
                self.fill(pen.dc, x, bottom - dp(5), end, bottom - dp(4), 2);
                places.push(Rect { left: x - gap / 2, top, right: end + gap / 2, bottom });
                x = end + gap;
            }
            let x = x - gap + dp(4);
            if x + after <= right {
                pen.runs(&[(mark, f.name, QUIET)], x, after, top, bottom);
            }
            let hint = utf16(&text::enter_takes(first));
            unsafe { SelectObject(pen.dc, f.note) };
            let w = pen.width(&hint);
            let x = ((r.right - w) / 2).max(dp(SIDE));
            pen.runs(&[(hint, f.note, QUIET)], x, right - x, bottom, bottom + dp(24));
        }
        *self.typo.places.borrow_mut() = places;
    }
}
