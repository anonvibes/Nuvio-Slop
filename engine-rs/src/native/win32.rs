//! The few Win32 calls the native area makes itself, declared here so this area needs no extra
//! `windows-sys` features.
#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms, dead_code)]

use std::ffi::c_void;

pub type HWND = isize;
pub type HINSTANCE = isize;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type BOOL = i32;
pub type ATOM = u16;
pub type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: isize,
    pub hCursor: isize,
    pub hbrBackground: isize,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
    pub hIconSm: isize,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
}

#[repr(C)]
pub struct CREATESTRUCTW {
    pub lpCreateParams: *mut c_void,
    pub hInstance: HINSTANCE,
    pub hMenu: isize,
    pub hwndParent: HWND,
    pub cy: i32,
    pub cx: i32,
    pub y: i32,
    pub x: i32,
    pub style: i32,
    pub lpszName: *const u16,
    pub lpszClass: *const u16,
    pub dwExStyle: u32,
}

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_NCCREATE: u32 = 0x0081;
pub const WM_NCDESTROY: u32 = 0x0082;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_APP: u32 = 0x8000;

pub const VK_F11: usize = 0x7A;

pub const CS_DBLCLKS: u32 = 0x0008;
pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const CW_USEDEFAULT: i32 = 0x8000_0000_u32 as i32;
pub const GWLP_USERDATA: i32 = -21;
pub const SW_SHOW: i32 = 5;
pub const BLACK_BRUSH: i32 = 4;
pub const IDC_ARROW: usize = 32512;
pub const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

#[cfg(windows)]
mod system {
    use super::*;

    #[link(name = "user32")]
    extern "system" {
        pub fn RegisterClassExW(class: *const WNDCLASSEXW) -> ATOM;
        pub fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: HWND,
            menu: isize,
            instance: HINSTANCE,
            param: *mut c_void,
        ) -> HWND;
        pub fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
        pub fn DestroyWindow(hwnd: HWND) -> BOOL;
        pub fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
        pub fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> BOOL;
        pub fn TranslateMessage(msg: *const MSG) -> BOOL;
        pub fn DispatchMessageW(msg: *const MSG) -> LRESULT;
        pub fn PostMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> BOOL;
        pub fn PostQuitMessage(code: i32);
        pub fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
        pub fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
        pub fn IsWindow(hwnd: HWND) -> BOOL;
        pub fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> BOOL;
        pub fn FillRect(hdc: isize, rect: *const RECT, brush: isize) -> i32;
        pub fn LoadCursorW(instance: HINSTANCE, name: *const u16) -> isize;
    }
    
    #[link(name = "gdi32")]
    extern "system" {
        pub fn GetStockObject(index: i32) -> isize;
    }
    
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    }
}
/// Stand-ins so the engine and its tests build on the Linux server. The app is Windows only.
#[cfg(not(windows))]
mod system {
    use super::*;

    pub unsafe fn RegisterClassExW(_: *const WNDCLASSEXW) -> ATOM { 0 }
    pub unsafe fn CreateWindowExW(_: u32, _: *const u16, _: *const u16, _: u32, _: i32, _: i32, _: i32, _: i32, _: HWND, _: isize, _: HINSTANCE, _: *mut c_void) -> HWND { 0 }
    pub unsafe fn DefWindowProcW(_: HWND, _: u32, _: WPARAM, _: LPARAM) -> LRESULT { 0 }
    pub unsafe fn DestroyWindow(_: HWND) -> BOOL { 0 }
    pub unsafe fn ShowWindow(_: HWND, _: i32) -> BOOL { 0 }
    pub unsafe fn GetMessageW(_: *mut MSG, _: HWND, _: u32, _: u32) -> BOOL { 0 }
    pub unsafe fn TranslateMessage(_: *const MSG) -> BOOL { 0 }
    pub unsafe fn DispatchMessageW(_: *const MSG) -> LRESULT { 0 }
    pub unsafe fn PostMessageW(_: HWND, _: u32, _: WPARAM, _: LPARAM) -> BOOL { 0 }
    pub unsafe fn PostQuitMessage(_: i32) {}
    pub unsafe fn SetWindowLongPtrW(_: HWND, _: i32, _: isize) -> isize { 0 }
    pub unsafe fn GetWindowLongPtrW(_: HWND, _: i32) -> isize { 0 }
    pub unsafe fn IsWindow(_: HWND) -> BOOL { 0 }
    pub unsafe fn GetClientRect(_: HWND, _: *mut RECT) -> BOOL { 0 }
    pub unsafe fn FillRect(_: isize, _: *const RECT, _: isize) -> i32 { 0 }
    pub unsafe fn LoadCursorW(_: HINSTANCE, _: *const u16) -> isize { 0 }
    pub unsafe fn GetStockObject(_: i32) -> isize { 0 }
    pub unsafe fn GetModuleHandleW(_: *const u16) -> HINSTANCE { 0 }
}
pub use system::*;

pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
