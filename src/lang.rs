//! English, or Spanish when Windows itself is in Spanish. There is no setting for it.

use std::cell::Cell;

#[link(name = "kernel32")]
extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

thread_local! {
    /// Asked once. For each thread, so that a test can choose without changing the others.
    static SPANISH: Cell<Option<bool>> = const { Cell::new(None) };
}

pub fn spanish() -> bool {
    SPANISH.get().unwrap_or_else(|| {
        // the lower ten bits are the language, the others the country: Spanish of Mexico is Spanish too
        const LANGUAGE: u16 = 0x3FF;
        const IS_SPANISH: u16 = 0x0A;
        let yes = unsafe { GetUserDefaultUILanguage() } & LANGUAGE == IS_SPANISH;
        SPANISH.set(Some(yes));
        yes
    })
}

/// For tests: the language of this thread, whatever Windows has.
pub fn choose(spanish: bool) {
    SPANISH.set(Some(spanish));
}

pub fn pick(english: &'static str, in_spanish: &'static str) -> &'static str {
    if spanish() { in_spanish } else { english }
}
