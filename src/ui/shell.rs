//! What the shell of Windows does for us: "Open with", "Properties", and dragging files out of the list.

use super::*;
use std::ffi::c_void;

type Id0 = *mut c_void;
/// A COM object: the first thing in it is its table of functions.
type Object = *mut *const *const c_void;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
const AS_DATA: Guid = Guid(0xB8C0_BD9F, 0xED24, 0x455C, [0x83, 0xE6, 0xD5, 0x39, 0x0C, 0x4F, 0xE8, 0xC4]);
const I_DATA: Guid = Guid(0x0000_010E, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

#[repr(C)]
struct OpenAs {
    file: *const u16,
    class: *const u16,
    flags: u32,
}

#[repr(C)]
struct Execute {
    size: u32,
    mask: u32,
    window: H,
    verb: *const u16,
    file: *const u16,
    args: *const u16,
    dir: *const u16,
    show: i32,
    instance: H,
    list: *mut c_void,
    class: *const u16,
    key: H,
    hot_key: u32,
    icon: H,
    process: H,
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn ShellExecuteExW(e: *mut Execute) -> i32;
    fn SHOpenWithDialog(window: H, what: *const OpenAs) -> i32;
    fn SHParseDisplayName(name: *const u16, bind: *mut c_void, out: *mut Id0, ask: u32, answer: *mut u32) -> i32;
    fn SHCreateShellItemArrayFromIDLists(n: u32, ids: *const Id0, out: *mut Object) -> i32;
    fn ILFree(id: Id0);
    fn SHDoDragDrop(window: H, data: Object, source: *mut c_void, allowed: u32, done: *mut u32) -> i32;
}

/// More would take too long to look up while the mouse button is down.
const MOST_DRAGGED: usize = 1000;

/// SAFETY: `o` is a COM object that is not used afterwards.
unsafe fn release(o: Object) {
    type Release = unsafe extern "system" fn(Object) -> u32;
    let f: Release = std::mem::transmute(*(*o).add(2));
    f(o);
}

/// Files as other programs take them when they are dropped or pasted. They can lie in different folders.
/// The paths end with 0. None when one of them is gone.
fn data_of(paths: &[Vec<u16>]) -> Option<Object> {
    let mut ids: Vec<Id0> = Vec::new();
    // SAFETY: the numbers are the places in the tables of IUnknown and IShellItemArray, which never change
    unsafe {
        for p in paths {
            let mut id = null_mut();
            if SHParseDisplayName(p.as_ptr(), null_mut(), &mut id, 0, null_mut()) < 0 {
                break;
            }
            ids.push(id);
        }
        let mut data: Object = null_mut();
        if ids.len() == paths.len() && !ids.is_empty() {
            let mut items: Object = null_mut();
            let mut r = SHCreateShellItemArrayFromIDLists(ids.len() as u32, ids.as_ptr(), &mut items);
            if r >= 0 {
                type Bind =
                    unsafe extern "system" fn(Object, *mut c_void, *const Guid, *const Guid, *mut Object) -> i32;
                let bind: Bind = std::mem::transmute(*(*items).add(3));
                r = bind(items, null_mut(), &AS_DATA, &I_DATA, &mut data);
                release(items);
            }
            if r < 0 {
                data = null_mut();
            }
        }
        ids.into_iter().for_each(|i| ILFree(i));
        (!data.is_null()).then_some(data)
    }
}

impl App {
    /// Only for files: a folder opens with the Explorer.
    pub fn can_open_with(&self, id: Id) -> bool {
        !id.is_in_archive() && !self.about(id).dir
    }

    pub fn open_with(&self) {
        let Some(&id) = self.chosen().first() else { return };
        if !self.can_open_with(id) {
            return;
        }
        let mut p = self.path(id);
        p.push(0);
        const MAY_BECOME_THE_USUAL_ONE: u32 = 1;
        const AND_OPEN_IT: u32 = 4;
        let what = OpenAs { file: p.as_ptr(), class: null(), flags: MAY_BECOME_THE_USUAL_ONE | AND_OPEN_IT };
        // the file may be another one in the list by the time a program is chosen: what is remembered is its path
        let id = self.outside(id);
        let path = self.store.borrow().path(id);
        let r = self.hold(|| unsafe { SHOpenWithDialog(self.window.get(), &what) });
        const SAID_NO: i32 = 0x8007_04C7u32 as i32;
        match r {
            SAID_NO => {}
            0.. => self.was_opened(id, path),
            _ => self.say(text::NOT_OPENED),
        }
    }

    pub fn properties(&self) {
        let Some(&id) = self.chosen().first() else { return };
        let mut p = self.path(id);
        p.push(0);
        let verb = wide("properties");
        // SAFETY: zeros are fine for all of it, and the texts live longer than the call
        let ok = unsafe {
            let mut e: Execute = std::mem::zeroed();
            e.size = std::mem::size_of::<Execute>() as u32;
            e.mask = 0xC; // ask the file itself what it can do
            e.window = self.window.get();
            (e.verb, e.file, e.show) = (verb.as_ptr(), p.as_ptr(), 1);
            self.hold(|| ShellExecuteExW(&mut e))
        };
        if ok == 0 {
            self.say(text::GONE);
        }
    }

    /// Lets the user drop the chosen files on another program or folder. They are copied or linked, never moved: a slip
    /// of the mouse must not take a file away from its place.
    pub fn drag(&self) {
        let ids = self.chosen();
        if ids.iter().any(|id| id.is_in_archive()) {
            return self.say(text::DRAG_IN_ARCHIVE);
        }
        if ids.len() > MOST_DRAGGED {
            return self.say(text::drag_fewer(MOST_DRAGGED));
        }
        let paths: Vec<Vec<u16>> = ids
            .into_iter()
            .map(|id| {
                let mut p = self.path(id);
                p.push(0);
                p
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        self.hold(|| {
            let Some(data) = data_of(&paths) else {
                // Windows makes no such thing for a path that is too long for it, and for some network places
                let there = |p: &Vec<u16>| std::path::Path::new(&String::from_utf16_lossy(&p[..p.len() - 1])).exists();
                return self.say(if paths.iter().all(there) { text::NOT_DRAGGED } else { text::GONE });
            };
            const COPY_OR_LINK: u32 = 1 | 4;
            let mut done = 0;
            // SAFETY: `data` is ours until it is released
            unsafe {
                SHDoDragDrop(self.window.get(), data, null_mut(), COPY_OR_LINK, &mut done);
                release(data);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    struct Format {
        what: u16,
        device: *const c_void,
        aspect: u32,
        index: i32,
        medium: u32,
    }
    #[repr(C)]
    struct Medium {
        kind: u32,
        h: H,
        owner: *mut c_void,
    }
    #[link(name = "shell32", kind = "raw-dylib")]
    extern "system" {
        fn DragQueryFileW(h: H, i: u32, out: *mut u16, n: u32) -> u32;
    }
    #[link(name = "ole32", kind = "raw-dylib")]
    extern "system" {
        fn ReleaseStgMedium(m: *mut Medium);
    }

    /// What another program gets when files from two folders are dropped on it.
    #[test]
    fn files_to_drop() {
        // the path to it can have short names like RUNNER~1, and Windows hands out the long ones
        let temp = std::env::temp_dir().canonicalize().unwrap().to_string_lossy().replace(r"\\?\", "");
        let base = std::path::Path::new(&temp).join(format!("findr-drag-{}", std::process::id()));
        let files = [base.join("one\\a ä.txt"), base.join("two\\b.txt")];
        for f in &files {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "x").unwrap();
        }
        let paths: Vec<Vec<u16>> = files.iter().map(|f| wide(&f.to_string_lossy())).collect();
        unsafe {
            OleInitialize(null());
            let data = data_of(&paths).unwrap();
            type Get = unsafe extern "system" fn(Object, *const Format, *mut Medium) -> i32;
            let get: Get = std::mem::transmute(*(*data).add(3));
            let want = Format { what: 15, device: null(), aspect: 1, index: -1, medium: 1 };
            let mut m: Medium = std::mem::zeroed();
            assert_eq!(get(data, &want, &mut m), 0);
            let got: Vec<String> = (0..DragQueryFileW(m.h, u32::MAX, null_mut(), 0))
                .map(|i| {
                    let mut b = [0u16; 1000];
                    let n = DragQueryFileW(m.h, i, b.as_mut_ptr(), 1000);
                    String::from_utf16_lossy(&b[..n as usize])
                })
                .collect();
            assert_eq!(got, files.iter().map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>());
            ReleaseStgMedium(&mut m);
            release(data);
            assert!(data_of(&[wide(r"C:\not here\x.txt")]).is_none() && data_of(&[]).is_none());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
