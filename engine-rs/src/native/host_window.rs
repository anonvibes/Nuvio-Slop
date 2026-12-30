//! A player host window of our own, with its own message loop thread. Replaces the ComposeWindow +
//! NativePlayerHost Canvas the Kotlin engine used when the Tauri shell gave no window to embed in
//! (and the AWT PiP window). The C++ player creates its container as a child of this HWND, so this
//! thread must keep pumping messages for as long as the player lives: never block it.

use std::sync::Arc;

/// What the host window reports. Called on the host window's own thread: keep it short.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostWindowEvent {
    /// Client area changed (width, height): refresh the player's layout.
    Resized(i32, i32),
    /// The user pressed the close button. The window stays until `HostWindow::close`.
    CloseRequested,
    /// F11 or a double click on the bare host.
    ToggleFullscreen,
    /// Pointer moved over the host (cursor activity).
    CursorActivity,
    Focused,
}

pub type HostWindowCallback = Arc<dyn Fn(HostWindowEvent) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct HostWindowOptions {
    pub title: String,
    pub width: i32,
    pub height: i32,
    /// Keep the window out of Alt+Tab (excludeEmbeddedPlaybackWindowFromTaskSwitcher).
    pub exclude_from_task_switcher: bool,
}

impl Default for HostWindowOptions {
    fn default() -> Self {
        Self { title: "Nuvio".into(), width: 1280, height: 720, exclude_from_task_switcher: false }
    }
}

#[cfg(windows)]
pub use imp::HostWindow;

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::native::win32::*;
    use crate::native::NativeError;
    use std::sync::mpsc;

    const WM_NUVIO_CLOSE: u32 = WM_APP + 0x4E;
    const WM_NUVIO_TITLE: u32 = WM_APP + 0x4F;
    const CLASS_NAME: &str = "NuvioRustPlayerHost";

    struct WindowState {
        callback: HostWindowCallback,
    }

    pub struct HostWindow {
        hwnd: HWND,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if message == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowState;
        let emit = |event: HostWindowEvent| {
            if !state.is_null() {
                let callback = (*state).callback.clone();
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(event)));
            }
        };
        match message {
            WM_SIZE => {
                let width = (lparam & 0xFFFF) as i32;
                let height = ((lparam >> 16) & 0xFFFF) as i32;
                emit(HostWindowEvent::Resized(width, height));
                0
            }
            WM_CLOSE => {
                emit(HostWindowEvent::CloseRequested);
                0
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if wparam == VK_F11 => {
                emit(HostWindowEvent::ToggleFullscreen);
                0
            }
            WM_LBUTTONDBLCLK => {
                emit(HostWindowEvent::ToggleFullscreen);
                0
            }
            WM_MOUSEMOVE => {
                emit(HostWindowEvent::CursorActivity);
                0
            }
            WM_SETFOCUS => {
                emit(HostWindowEvent::Focused);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_ERASEBKGND => {
                let mut rect = RECT::default();
                GetClientRect(hwnd, &mut rect);
                FillRect(wparam as isize, &rect, GetStockObject(BLACK_BRUSH));
                1
            }
            WM_NUVIO_TITLE => {
                let title = Box::from_raw(lparam as *mut Vec<u16>);
                SetWindowTextW(hwnd, title.as_ptr());
                0
            }
            WM_NUVIO_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if !state.is_null() {
                    drop(Box::from_raw(state as *mut WindowState));
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    fn register_class() -> Result<(), NativeError> {
        static REGISTERED: once_cell::sync::OnceCell<bool> = once_cell::sync::OnceCell::new();
        let ok = *REGISTERED.get_or_init(|| unsafe {
            let class_name = wide(CLASS_NAME);
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: GetModuleHandleW(std::ptr::null()),
                hIcon: 0,
                hCursor: LoadCursorW(0, IDC_ARROW as *const u16),
                hbrBackground: GetStockObject(BLACK_BRUSH),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: 0,
            };
            // The class name buffer only needs to live through the call.
            RegisterClassExW(&class) != 0
        });
        if ok {
            Ok(())
        } else {
            Err(NativeError::Window("RegisterClassExW failed".into()))
        }
    }

    impl HostWindow {
        /// Creates the window on a new thread that then pumps its messages; returns once it exists.
        pub fn open(options: HostWindowOptions, callback: HostWindowCallback) -> Result<Self, NativeError> {
            let (sender, receiver) = mpsc::channel::<Result<isize, String>>();
            let thread = std::thread::Builder::new()
                .name("nuvio-player-host-window".into())
                .spawn(move || unsafe {
                    if let Err(error) = register_class() {
                        let _ = sender.send(Err(error.to_string()));
                        return;
                    }
                    let state = Box::into_raw(Box::new(WindowState { callback }));
                    let class_name = wide(CLASS_NAME);
                    let title = wide(&options.title);
                    let ex_style = if options.exclude_from_task_switcher {
                        0x0000_0080 /* WS_EX_TOOLWINDOW */ | 0x0800_0000 /* WS_EX_NOACTIVATE */
                    } else {
                        0
                    };
                    let hwnd = CreateWindowExW(
                        ex_style,
                        class_name.as_ptr(),
                        title.as_ptr(),
                        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                        CW_USEDEFAULT,
                        CW_USEDEFAULT,
                        options.width.max(320),
                        options.height.max(180),
                        0,
                        0,
                        GetModuleHandleW(std::ptr::null()),
                        state as *mut _,
                    );
                    if hwnd == 0 {
                        drop(Box::from_raw(state));
                        let _ = sender.send(Err("CreateWindowExW failed".into()));
                        return;
                    }
                    ShowWindow(hwnd, SW_SHOW);
                    let _ = sender.send(Ok(hwnd));
                    let mut message: MSG = std::mem::zeroed();
                    while GetMessageW(&mut message, 0, 0, 0) > 0 {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                })
                .map_err(|error| NativeError::Window(error.to_string()))?;
            match receiver.recv() {
                Ok(Ok(hwnd)) => Ok(Self { hwnd, thread: Some(thread) }),
                Ok(Err(message)) => {
                    let _ = thread.join();
                    Err(NativeError::Window(message))
                }
                Err(_) => Err(NativeError::Window("host window thread ended".into())),
            }
        }

        pub fn hwnd(&self) -> isize {
            self.hwnd
        }

        pub fn is_open(&self) -> bool {
            unsafe { IsWindow(self.hwnd) != 0 }
        }

        pub fn set_title(&self, title: &str) {
            let text = Box::into_raw(Box::new(wide(title)));
            if unsafe { PostMessageW(self.hwnd, WM_NUVIO_TITLE, 0, text as isize) } == 0 {
                drop(unsafe { Box::from_raw(text) });
            }
        }

        pub fn bring_to_front(&self) {
            unsafe { SetForegroundWindow(self.hwnd) };
        }

        pub fn client_size(&self) -> (i32, i32) {
            let mut rect = RECT::default();
            unsafe { GetClientRect(self.hwnd, &mut rect) };
            (rect.right - rect.left, rect.bottom - rect.top)
        }

        /// Destroys the window and joins its thread. Dispose the player first: its windows are children.
        pub fn close(mut self) {
            self.close_inner();
        }

        fn close_inner(&mut self) {
            unsafe { PostMessageW(self.hwnd, WM_NUVIO_CLOSE, 0, 0) };
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    impl Drop for HostWindow {
        fn drop(&mut self) {
            if self.thread.is_some() {
                self.close_inner();
            }
        }
    }
}

#[cfg(not(windows))]
pub struct HostWindow;

#[cfg(not(windows))]
#[allow(unused_variables)]
impl HostWindow {
    pub fn open(options: HostWindowOptions, callback: HostWindowCallback) -> Result<Self, crate::native::NativeError> {
        Err(crate::native::NativeError::Unsupported)
    }
    pub fn hwnd(&self) -> isize { 0 }
    pub fn is_open(&self) -> bool { false }
    pub fn set_title(&self, title: &str) {}
    pub fn bring_to_front(&self) {}
    pub fn client_size(&self) -> (i32, i32) { (0, 0) }
    pub fn close(self) {}
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn opens_pumps_and_closes() {
        let events = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let seen = events.clone();
        let window = HostWindow::open(
            HostWindowOptions { title: "nuvio test".into(), width: 320, height: 180, exclude_from_task_switcher: true },
            Arc::new(move |event| seen.lock().push(event)),
        )
        .expect("window opens");
        assert!(window.is_open());
        let hwnd = window.hwnd();
        let (w, h) = window.client_size();
        assert!(w > 0 && h > 0);
        window.set_title("renamed");
        window.close();
        assert_eq!(unsafe { crate::native::win32::IsWindow(hwnd) }, 0);
        assert!(events.lock().iter().any(|e| matches!(e, HostWindowEvent::Resized(..))));
    }
}
