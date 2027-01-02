//! "Did you mean": words from the names on the drives that look like one that is in none of them.

use crate::index::{Index, Names};
use crate::pool::Pool;
use std::collections::HashMap;
use std::sync::Mutex;

/// Shorter words look like too many others.
pub const SHORTEST: usize = 4;

/// How many letters may be different.
fn most_wrong(letters: usize) -> usize {
    if letters < 8 { 1 } else { 2 }
}

/// Letters that are missing, too many, wrong, or swapped with the next one. None when there are more than `most`.
fn distance(a: &[char], b: &[char], most: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for k in 1..=b.len() {
            let same = (a[i - 1] != b[k - 1]) as usize;
            row[k] = (last[k - 1] + same).min(last[k] + 1).min(row[k - 1] + 1);
            if i > 1 && k > 1 && a[i - 1] == b[k - 2] && a[i - 2] == b[k - 1] {
                row[k] = row[k].min(before[k - 2] + 1);
            }
        }
        if row.iter().min().is_some_and(|m| *m > most) {
            return None;
        }
        before = std::mem::replace(&mut last, row);
    }
    last.pop().filter(|d| *d <= most)
}

/// One bit for each letter that is in the word.
fn letters_in(word: &[u8]) -> u32 {
    word.iter().fold(0, |m, b| m | 1 << (b & 31))
}

struct Wanted {
    chars: Vec<char>,
    most: usize,
    bits: u32,
    /// Shortest and longest in bytes.
    len: (usize, usize),
    /// So many bits can differ.
    other: u32,
}

impl Wanted {
    fn new(word: &str) -> Wanted {
        let chars: Vec<char> = word.chars().collect();
        let most = most_wrong(chars.len());
        // another letter outside ASCII is several other bytes
        let bytes = if word.is_ascii() { 1 } else { 4 };
        let len = (word.len().saturating_sub(most * bytes).max(SHORTEST), word.len() + most * bytes);
        Wanted { chars, most, bits: letters_in(word.as_bytes()), len, other: (2 * most * bytes) as u32 }
    }

    /// `word` has small and capital letters, and ASCII only when `word` of `new` had.
    fn fits(&self, word: &[u8]) -> Option<usize> {
        if word.len() < self.len.0 || word.len() > self.len.1 || (letters_in(word) ^ self.bits).count_ones() > self.other {
            return None;
        }
        let w: Vec<char> = std::str::from_utf8(word).ok()?.chars().map(|c| c.to_ascii_lowercase()).collect();
        // the word itself is no help: it is there, but in a place that isn't searched
        (w.len() >= SHORTEST).then(|| distance(&self.chars, &w, self.most))?.filter(|d| *d > 0)
    }
}

/// Words like `word`, which is simplified. The most alike first, and of these the most common.
pub fn alike(drives: &[Index], pool: &mut Pool, word: &str, most: usize) -> Vec<String> {
    const PART: usize = 1 << 15;
    let wanted = Wanted::new(word);
    let plain = word.is_ascii();
    // (names, from, to): first the names as they are, then the plain copies of those with other letters
    let mut parts: Vec<(&Names, usize, usize)> = Vec::new();
    for x in drives {
        for names in [&x.names, &x.plain] {
            parts.extend((0..names.len()).step_by(PART).map(|from| (names, from, (from + PART).min(names.len()))));
        }
    }
    let all: Mutex<HashMap<Vec<u8>, (usize, usize)>> = Mutex::default();
    pool.run(parts.len(), &|p: usize| {
        let (names, from, to) = parts[p];
        let text = &names.text[names.off[from] as usize..names.off[to] as usize];
        let mut found: HashMap<Vec<u8>, (usize, usize)> = HashMap::new();
        for w in text.split(|b| !b.is_ascii_alphabetic() && *b < 0x80) {
            // with letters outside ASCII a name counts in its plain copy only, which has no accents
            if w.len() < wanted.len.0 || plain && !w.is_ascii() {
                continue;
            }
            if let Some(d) = wanted.fits(w) {
                found.entry(w.to_ascii_lowercase()).or_insert((d, 0)).1 += 1;
            }
        }
        if !found.is_empty() {
            let mut all = all.lock().unwrap();
            for (w, (d, n)) in found {
                all.entry(w).or_insert((d, 0)).1 += n;
            }
        }
    });
    let mut all: Vec<(Vec<u8>, (usize, usize))> = all.into_inner().unwrap().into_iter().collect();
    all.sort_unstable_by(|a, b| (a.1 .0, b.1 .1, &a.0).cmp(&(b.1 .0, a.1 .1, &b.0)));
    all.truncate(most);
    all.into_iter().filter_map(|w| String::from_utf8(w.0).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::fake;

    #[test]
    fn how_far_apart() {
        let d = |a: &str, b: &str, most| distance(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), most);
        assert_eq!(d("recipt", "receipt", 1), Some(1));
        assert_eq!(d("recieve", "receive", 1), Some(1)); // two letters swapped
        assert_eq!(d("phto", "photo", 1), Some(1));
        assert_eq!(d("photoo", "photo", 1), Some(1));
        assert_eq!(d("same", "same", 1), Some(0));
        assert_eq!(d("invoice", "invite", 1), None);
        assert_eq!(d("sertificat", "certificate", 2), Some(2));
        assert_eq!(d("ab", "abcd", 1), None);
    }

    #[test]
    fn finds_words_like_it() {
        let names = [
            "Receipt 2026.pdf", "receipts", "receipt_old", "recipe.txt", "Recipes", "recipe-2", "recipe 3", "CAFETERÍA.txt",
            "письмо.txt", "certificate", "recip",
        ];
        let items: Vec<_> = names.iter().enumerate().map(|(k, n)| (30 + k as u32, 5, n.to_string(), false)).collect();
        let x = [Index::build(fake::volume(&items), "C:", &[])];
        let mut pool = Pool::new(2);
        let mut like = |w: &str| alike(&x, &mut pool, w, 3);
        // one letter off: what is there most often comes first
        assert_eq!(like("recipt"), ["recipe", "receipt", "recip"]);
        assert_eq!(like("cafetreia"), ["cafeteria"]);
        assert_eq!(like("писмо"), ["письмо"]);
        assert_eq!(like("sertificat"), ["certificate"]);
        assert!(like("zzzzzz").is_empty() && like("recipe").iter().all(|w| w != "recipe"));
    }
}
