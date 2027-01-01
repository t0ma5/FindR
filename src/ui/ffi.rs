//! Windows calls for the window, declared by hand.
#![allow(clippy::upper_case_acronyms)]

use std::ffi::c_void;

pub type H = *mut c_void;
pub type Proc = unsafe extern "system" fn(H, u32, usize, isize) -> isize;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
pub struct WndClass {
    pub size: u32,
    pub style: u32,
    pub proc: Proc,
    pub extra: [i32; 2],
    pub instance: H,
    pub icon: H,
    pub cursor: H,
    pub brush: H,
    pub menu: *const u16,
    pub name: *const u16,
    pub small: H,
}

#[repr(C)]
pub struct Msg {
    pub hwnd: H,
    pub message: u32,
    pub w: usize,
    pub l: isize,
    pub time: u32,
    pub pt: Point,
    pub private: u32,
}

#[repr(C)]
pub struct Paint {
    pub dc: H,
    pub erase: i32,
    pub rect: Rect,
    pub restore: i32,
    pub update: i32,
    pub reserved: [u8; 32],
}

#[repr(C)]
pub struct DrawItem {
    pub kind: u32,
    pub id: u32,
    pub item: u32,
    pub action: u32,
    pub state: u32,
    pub hwnd: H,
    pub dc: H,
    pub rect: Rect,
    pub data: usize,
}

#[repr(C)]
pub struct MeasureItem {
    pub kind: u32,
    pub id: u32,
    pub item: u32,
    pub width: u32,
    pub height: u32,
    pub data: usize,
}

#[repr(C)]
pub struct Notify {
    pub hwnd: H,
    pub id: usize,
    pub code: i32,
}

#[repr(C)]
pub struct NotifyItem {
    pub head: Notify,
    pub item: i32,
    pub sub: i32,
    pub new: u32,
    pub old: u32,
    pub changed: u32,
    pub at: Point,
    pub l: isize,
    pub keys: u32,
}

#[repr(C)]
pub struct ListItem {
    pub mask: u32,
    pub item: i32,
    pub sub: i32,
    pub state: u32,
    pub state_mask: u32,
    pub text: *mut u16,
    pub text_max: i32,
    pub image: i32,
    pub l: isize,
    pub more: [i32; 3],
    pub columns: [*mut u32; 2],
    pub group: i32,
}

#[repr(C)]
pub struct NotifyText {
    pub head: Notify,
    pub item: ListItem,
}

#[repr(C)]
#[derive(Default)]
pub struct Column {
    pub mask: u32,
    pub fmt: i32,
    pub width: i32,
    pub text: usize,
    pub more: [i32; 8],
}

#[repr(C)]
pub struct MinMax {
    pub reserved: Point,
    pub max_size: Point,
    pub max_pos: Point,
    pub min_track: Point,
    pub max_track: Point,
}

#[repr(C)]
#[derive(Default)]
pub struct Monitor {
    pub size: u32,
    pub all: Rect,
    pub work: Rect,
    pub flags: u32,
}

#[repr(C)]
pub struct FileInfo {
    pub icon: H,
    pub index: i32,
    pub attributes: u32,
    pub name: [u16; 260],
    pub kind: [u16; 80],
}

#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq)]
pub struct Time {
    pub year: u16,
    pub month: u16,
    pub weekday: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub ms: u16,
}

#[repr(C)]
pub struct MenuInfo {
    pub size: u32,
    pub mask: u32,
    pub style: u32,
    pub max: u32,
    pub brush: H,
    pub help: u32,
    pub data: usize,
}

#[repr(C)]
pub struct FileOperation {
    pub hwnd: H,
    pub what: u32,
    pub from: *const u16,
    pub to: *const u16,
    pub flags: u16,
    pub stopped: i32,
    pub names: H,
    pub title: *const u16,
}

#[repr(C)]
pub struct BrowseInfo {
    pub owner: H,
    pub root: H,
    pub name: *mut u16,
    pub title: *const u16,
    pub flags: u32,
    pub callback: *const c_void,
    pub l: isize,
    pub image: i32,
}

#[repr(C)]
pub struct OpenFileName {
    pub size: u32,
    pub owner: H,
    pub instance: H,
    pub filter: *const u16,
    pub custom: *mut u16,
    pub custom_max: u32,
    pub filter_index: u32,
    pub file: *mut u16,
    pub file_max: u32,
    pub file_title: *mut u16,
    pub file_title_max: u32,
    pub dir: *const u16,
    pub title: *const u16,
    pub flags: u32,
    pub offsets: [u16; 2],
    pub ending: *const u16,
    pub data: isize,
    pub hook: *const c_void,
    pub template: *const u16,
    pub reserved: *mut c_void,
    pub reserved2: u32,
    pub flags_ex: u32,
}

#[link(name = "comdlg32", kind = "raw-dylib")]
extern "system" {
    pub fn GetSaveFileNameW(o: *mut OpenFileName) -> i32;
    pub fn GetOpenFileNameW(o: *mut OpenFileName) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    pub fn GetLocaleInfoEx(name: *const u16, what: u32, out: *mut u16, n: i32) -> i32;
    pub fn GetModuleHandleW(n: *const u16) -> H;
    pub fn GlobalAlloc(flags: u32, n: usize) -> H;
    pub fn GlobalLock(h: H) -> *mut u8;
    pub fn GlobalUnlock(h: H) -> i32;
    pub fn FileTimeToSystemTime(t: *const u64, out: *mut Time) -> i32;
    pub fn SystemTimeToTzSpecificLocalTime(z: *const c_void, t: *const Time, out: *mut Time) -> i32;
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    pub fn RegisterClassExW(c: *const WndClass) -> u16;
    pub fn CreateWindowExW(
        ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: H, menu: H,
        instance: H, data: *const c_void,
    ) -> H;
    pub fn DefWindowProcW(h: H, m: u32, w: usize, l: isize) -> isize;
    pub fn CallWindowProcW(p: Proc, h: H, m: u32, w: usize, l: isize) -> isize;
    pub fn SetWindowLongPtrW(h: H, i: i32, v: isize) -> isize;
    pub fn GetMessageW(m: *mut Msg, h: H, a: u32, b: u32) -> i32;
    pub fn TranslateMessage(m: *const Msg) -> i32;
    pub fn DispatchMessageW(m: *const Msg) -> isize;
    pub fn PostMessageW(h: H, m: u32, w: usize, l: isize) -> i32;
    pub fn SendMessageW(h: H, m: u32, w: usize, l: isize) -> isize;
    pub fn PostQuitMessage(code: i32);
    pub fn FindWindowW(class: *const u16, title: *const u16) -> H;
    pub fn AllowSetForegroundWindow(pid: u32) -> i32;
    pub fn SetForegroundWindow(h: H) -> i32;
    pub fn GetForegroundWindow() -> H;
    pub fn ShowWindow(h: H, how: i32) -> i32;
    pub fn IsWindowVisible(h: H) -> i32;
    pub fn IsIconic(h: H) -> i32;
    pub fn SetWindowPos(h: H, after: H, x: i32, y: i32, w: i32, he: i32, flags: u32) -> i32;
    pub fn GetWindowRect(h: H, r: *mut Rect) -> i32;
    pub fn GetClientRect(h: H, r: *mut Rect) -> i32;
    pub fn ScreenToClient(h: H, p: *mut Point) -> i32;
    pub fn ClientToScreen(h: H, p: *mut Point) -> i32;
    pub fn GetCursorPos(p: *mut Point) -> i32;
    pub fn MonitorFromPoint(p: Point, flags: u32) -> H;
    pub fn GetMonitorInfoW(m: H, i: *mut Monitor) -> i32;
    pub fn GetDpiForWindow(h: H) -> u32;
    pub fn GetSystemMetricsForDpi(i: i32, dpi: u32) -> i32;
    pub fn DestroyWindow(h: H) -> i32;
    pub fn DrawTextW(dc: H, s: *mut u16, n: i32, r: *mut Rect, flags: u32) -> i32;
    pub fn SetFocus(h: H) -> H;
    pub fn GetFocus() -> H;
    pub fn GetKeyState(k: i32) -> i16;
    pub fn InvalidateRect(h: H, r: *const Rect, erase: i32) -> i32;
    pub fn UpdateWindow(h: H) -> i32;
    pub fn BeginPaint(h: H, p: *mut Paint) -> H;
    pub fn EndPaint(h: H, p: *const Paint) -> i32;
    pub fn FillRect(dc: H, r: *const Rect, b: H) -> i32;
    pub fn SetTimer(h: H, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn KillTimer(h: H, id: usize) -> i32;
    pub fn RegisterHotKey(h: H, id: i32, with: u32, key: u32) -> i32;
    pub fn UnregisterHotKey(h: H, id: i32) -> i32;
    pub fn GetWindowTextLengthW(h: H) -> i32;
    pub fn SetWindowTextW(h: H, t: *const u16) -> i32;
    pub fn GetWindowTextW(h: H, b: *mut u16, n: i32) -> i32;
    pub fn LoadCursorW(i: H, n: *const u16) -> H;
    pub fn LoadImageW(i: H, n: *const u16, kind: u32, w: i32, h: i32, flags: u32) -> H;
    pub fn DrawIconEx(dc: H, x: i32, y: i32, icon: H, w: i32, h: i32, step: u32, b: H, flags: u32) -> i32;
    pub fn DestroyIcon(h: H) -> i32;
    pub fn CreatePopupMenu() -> H;
    pub fn AppendMenuW(m: H, flags: u32, id: usize, text: *const u16) -> i32;
    pub fn SetMenuInfo(m: H, i: *const MenuInfo) -> i32;
    pub fn TrackPopupMenu(m: H, flags: u32, x: i32, y: i32, r: i32, h: H, rect: *const Rect) -> i32;
    pub fn DestroyMenu(m: H) -> i32;
    pub fn OpenClipboard(h: H) -> i32;
    pub fn CloseClipboard() -> i32;
    pub fn EmptyClipboard() -> i32;
    pub fn SetClipboardData(f: u32, h: H) -> H;
}

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    pub fn CreateSolidBrush(c: u32) -> H;
    pub fn CreateFontW(
        h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, under: u32, strike: u32, charset: u32, out: u32,
        clip: u32, quality: u32, family: u32, face: *const u16,
    ) -> H;
    pub fn DeleteObject(o: H) -> i32;
    pub fn SelectObject(dc: H, o: H) -> H;
    pub fn SetTextColor(dc: H, c: u32) -> u32;
    pub fn SetBkColor(dc: H, c: u32) -> u32;
    pub fn SetBkMode(dc: H, m: i32) -> i32;
    pub fn SetTextCharacterExtra(dc: H, n: i32) -> i32;
    pub fn TextOutW(dc: H, x: i32, y: i32, s: *const u16, n: i32) -> i32;
    pub fn GetTextExtentPoint32W(dc: H, s: *const u16, n: i32, out: *mut Point) -> i32;
    pub fn GetTextExtentExPointW(dc: H, s: *const u16, n: i32, max: i32, fit: *mut i32, d: *mut i32, out: *mut Point) -> i32;
    pub fn CreateCompatibleDC(dc: H) -> H;
    pub fn CreateCompatibleBitmap(dc: H, w: i32, h: i32) -> H;
    pub fn DeleteDC(dc: H) -> i32;
    pub fn BitBlt(dc: H, x: i32, y: i32, w: i32, h: i32, from: H, fx: i32, fy: i32, op: u32) -> i32;
    pub fn AddFontMemResourceEx(p: *const u8, n: u32, r: *const c_void, count: *mut u32) -> H;
}

#[link(name = "comctl32", kind = "raw-dylib")]
extern "system" {
    pub fn InitCommonControlsEx(p: *const [u32; 2]) -> i32;
    pub fn ImageList_Draw(l: H, i: i32, dc: H, x: i32, y: i32, style: u32) -> i32;
    pub fn ImageList_GetIconSize(l: H, w: *mut i32, h: *mut i32) -> i32;
}

#[link(name = "uxtheme", kind = "raw-dylib")]
extern "system" {
    pub fn SetWindowTheme(h: H, app: *const u16, ids: *const u16) -> i32;
    // Without a name in Windows, but used by its own programs for dark menus and scroll bars.
    #[link_ordinal(133)]
    pub fn AllowDarkModeForWindow(h: H, on: i32) -> i32;
    #[link_ordinal(135)]
    pub fn SetPreferredAppMode(mode: i32) -> i32;
}

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    pub fn DwmSetWindowAttribute(h: H, a: u32, v: *const c_void, n: u32) -> i32;
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    pub fn ShellExecuteW(h: H, verb: *const u16, file: *const u16, args: *const u16, dir: *const u16, show: i32) -> isize;
    pub fn SHFileOperationW(o: *mut FileOperation) -> i32;
    pub fn SHBrowseForFolderW(b: *const BrowseInfo) -> H;
    pub fn SHGetPathFromIDListEx(id: H, out: *mut u16, n: u32, flags: i32) -> i32;
    pub fn SHGetFileInfoW(p: *const u16, attributes: u32, out: *mut FileInfo, n: u32, flags: u32) -> H;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    pub fn CoTaskMemFree(p: H);
    pub fn CoInitializeEx(r: *const c_void, kind: u32) -> i32;
}
