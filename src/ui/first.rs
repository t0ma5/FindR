//! Files that were opened before come first when a search finds them again.

use super::*;
use findr_core::opened;

#[derive(Default)]
pub struct Opened {
    /// The newest first, with the place in the index if it is known.
    list: RefCell<Vec<(String, Option<Id>)>>,
    /// So many rows at the top are there because they were opened before.
    shown: Cell<usize>,
}

impl App {
    pub fn load_opened(&self) {
        *self.opened.list.borrow_mut() = opened::load().into_iter().map(|p| (p, None)).collect();
        self.place_opened();
    }

    /// Looks up where all the files are in the index, after it was numbered anew. This goes through the whole index.
    pub fn place_opened(&self) {
        let store = self.store.borrow();
        let mut list = self.opened.list.borrow_mut();
        let found = store.find_paths(&list.iter().map(|o: &(String, Option<Id>)| o.0.as_str()).collect::<Vec<&str>>());
        for (o, id) in list.iter_mut().zip(found) {
            o.1 = id;
        }
    }

    /// Programs often save by making a new file with the old name, and then it has another place: it is among what
    /// has just changed. A place that is lost stays as it is: a folder that was renamed may get its old name back.
    pub fn place_new(&self, new: &[Id]) {
        let store = self.store.borrow();
        let mut list = self.opened.list.borrow_mut();
        let lost: Vec<usize> =
            (0..list.len()).filter(|&i| !list[i].1.is_some_and(|id| store.is_at(id, &list[i].0))).collect();
        if lost.is_empty() {
            return;
        }
        let paths: Vec<&str> = lost.iter().map(|&i| list[i].0.as_str()).collect();
        let found = store.find_paths_among(&paths, new);
        for (i, id) in lost.into_iter().zip(found) {
            if id.is_some() {
                list[i].1 = id;
            }
        }
    }

    /// `id`: where it was in the index when it was chosen. That may be another file by now, so it only counts if the
    /// path is still there.
    pub fn remember(&self, id: Id, path: Vec<u8>) {
        if !self.settings.borrow().remember {
            return;
        }
        let Ok(path) = String::from_utf8(path) else { return };
        // another window may have written something since. If the file can't be read just now, what is known here
        // must not be lost
        let mut list = opened::read().unwrap_or_else(|_| self.opened.list.borrow().iter().map(|o| o.0.clone()).collect());
        opened::add(&mut list, path);
        // not worth a message: the file was opened, and that is what counts
        let _ = opened::save(&list);
        let old = self.opened.list.take();
        let known = |p: &String| old.iter().find(|o| o.0 == *p).and_then(|o| o.1);
        let mut new: Vec<(String, Option<Id>)> = list.into_iter().map(|p| (known(&p), p)).map(|(i, p)| (p, i)).collect();
        // the newest is the first. Its place is known at once, so that it comes first in the next search already
        if let Some(first) = new.first_mut() {
            let store = self.store.borrow();
            first.1 = if store.is_at(id, &first.0) { Some(id) } else { store.find_paths(&[first.0.as_str()])[0] };
        }
        *self.opened.list.borrow_mut() = new;
    }

    pub fn opened_count(&self) -> usize {
        self.opened.list.borrow().len()
    }

    /// Returns what was forgotten, for Undo.
    pub fn forget_opened(&self) -> Option<Vec<String>> {
        opened::save(&[]).ok()?;
        self.opened.shown.set(0);
        Some(self.opened.list.take().into_iter().map(|o| o.0).collect())
    }

    pub fn bring_back_opened(&self, list: &[String]) {
        if opened::save(list).is_err() {
            self.say(text::NOT_SAVED());
        }
        self.load_opened();
    }

    /// Moves what was opened before to the top. Not after a click on a column: then the order is what the user wants.
    pub fn opened_first(&self, q: &Query, rows: &mut Vec<Id>) {
        self.opened.shown.set(0);
        // copies stay next to each other
        if q.copies || self.sorted.get() || !self.settings.borrow().remember || rows.is_empty() {
            return;
        }
        let places: Vec<Id> = {
            let (store, list) = (self.store.borrow(), self.opened.list.borrow());
            list.iter().filter_map(|(p, id)| id.filter(|&id| store.is_at(id, p))).collect()
        };
        let n = bring_first(rows, &places);
        self.opened.shown.set(n);
    }

    pub fn is_opened(&self, row: usize) -> bool {
        row < self.opened.shown.get()
    }
}

/// Moves the first few of `wanted` that are among the rows to the top, in their order. Returns how many.
fn bring_first(rows: &mut Vec<Id>, wanted: &[Id]) -> usize {
    if wanted.is_empty() {
        return 0;
    }
    // there can be a million rows: most are ruled out with one look
    let mut maybe = [false; 4096];
    wanted.iter().for_each(|id| maybe[id.0 as usize % 4096] = true);
    let mut at: Vec<(usize, usize)> = rows
        .iter()
        .enumerate()
        .filter(|(_, id)| maybe[id.0 as usize % 4096])
        .filter_map(|(row, id)| wanted.iter().position(|w| w == id).map(|k| (k, row)))
        .collect();
    at.sort_unstable();
    at.truncate(opened::SHOWN);
    let top: Vec<Id> = at.iter().map(|&(_, row)| rows[row]).collect();
    let mut gone: Vec<usize> = at.into_iter().map(|a| a.1).collect();
    gone.sort_unstable();
    for row in gone.into_iter().rev() {
        rows.remove(row);
    }
    let n = top.len();
    rows.splice(0..0, top);
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_come_first() {
        let ids = |l: &[u32]| l.iter().map(|&n| Id(n)).collect::<Vec<_>>();
        let mut rows = ids(&[10, 11, 12, 13, 14, 4106]);
        assert_eq!(bring_first(&mut rows, &ids(&[99, 14, 10, 12, 11])), 3);
        assert_eq!(rows, ids(&[14, 10, 12, 11, 13, 4106]));
        assert_eq!(bring_first(&mut rows, &ids(&[99])), 0);
        assert_eq!(bring_first(&mut rows, &[]), 0);
        assert_eq!(rows.len(), 6);
    }
}
