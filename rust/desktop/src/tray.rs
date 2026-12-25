//! Keeps the app at hand while its window is closed: an icon near the clock, and a second start that brings the window
//! back. Only on Windows for now. Elsewhere the app ends with its window.

/// What the user wants from the app without its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Said {
    Open,
    Quit,
    /// Windows or an installer closes the app and doesn't wait for an answer.
    End,
}

#[cfg(windows)]
pub use here::*;
#[cfg(not(windows))]
pub use nowhere::*;

#[cfg(windows)]
mod here {
    use super::Said;
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::w;

    /// Whether closing the window can leave the app running on this system.
    pub const HERE: bool = true;

    const CLASS: *const u16 = w!("AIAgentRoomListener");
    const ICON: u32 = 1;
    /// Something was done to the icon.
    const TOUCHED: u32 = WM_APP + 1;
    /// The icon should look different, or go.
    const CHANGED: u32 = WM_APP + 2;
    /// Another start of the app found this one.
    const WAKE: u32 = WM_APP + 3;
    /// The icon was chosen with the keyboard.
    const ENTERED: u32 = NIN_SELECT | NINF_KEY;
    /// Windows itself stops waiting for a program after 5 seconds.
    const SAVING: Duration = Duration::from_millis(4500);
    const OPEN: usize = 1;
    const QUIT: usize = 2;

    struct Shared {
        tell: Box<dyn Fn(Said) + Send + Sync>,
        /// Whether the icon is wanted, and its words.
        look: Mutex<(bool, String)>,
        there: AtomicBool,
        /// Windows sends this when its task bar started again and lost all icons.
        again: u32,
    }

    /// Listens for the icon and for other starts of the app until it is dropped.
    pub struct Tray {
        window: isize,
        shared: Arc<Shared>,
        thread: Option<JoinHandle<()>>,
    }

    impl Tray {
        pub fn start(folder: &Path, tell: impl Fn(Said) + Send + Sync + 'static) -> Option<Self> {
            let again = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
            let shared = Arc::new(Shared { tell: Box::new(tell), look: Mutex::default(), there: AtomicBool::new(false), again });
            let (made, window) = std::sync::mpsc::channel();
            let (title, kept) = (title(folder), shared.clone());
            let thread = std::thread::spawn(move || unsafe { listen(&title, &kept, |window| { let _ = made.send(window as isize); }) });
            let window = window.recv().ok().filter(|window| *window != 0)?;
            Some(Tray { window, shared, thread: Some(thread) })
        }

        /// Shows the icon with these words, or takes it away.
        pub fn show(&self, on: bool, words: &str) {
            let mut look = self.shared.look.lock().unwrap_or_else(PoisonError::into_inner);
            if (look.0, look.1.as_str()) != (on, words) {
                *look = (on, words.to_owned());
                unsafe { PostMessageW(self.window as HWND, CHANGED, 0, 0) };
            }
        }

        /// Whether the icon is there, so that a hidden window can be found again.
        pub fn is_there(&self) -> bool {
            self.shared.there.load(Ordering::Acquire)
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Each folder has its own listener, so a test never wakes the user's app.
    fn title(folder: &Path) -> Vec<u16> {
        let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned());
        wide(&folder.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase())
    }

    /// Asks the app that already has this folder open to show its window. False when there is none.
    pub fn wake(folder: &Path) -> bool {
        unsafe {
            let window = FindWindowW(CLASS, title(folder).as_ptr());
            if window.is_null() {
                return false;
            }
            // Windows lets only the program that the user just started come to the front, or one that it names.
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            AllowSetForegroundWindow(process);
            let mut answer = 0;
            SendMessageTimeoutW(window, WAKE, 0, 0, SMTO_ABORTIFHUNG, 3000, &mut answer) != 0 && answer == 1
        }
    }

    unsafe fn listen(title: &[u16], shared: &Arc<Shared>, made: impl FnOnce(HWND)) {
        unsafe {
            let program = GetModuleHandleW(null());
            let class = WNDCLASSW { style: 0, lpfnWndProc: Some(hear), cbClsExtra: 0, cbWndExtra: 0, hInstance: program, hIcon: null_mut(), hCursor: null_mut(), hbrBackground: null_mut(), lpszMenuName: null(), lpszClassName: CLASS };
            RegisterClassW(&class);
            // Never shown. A window for messages alone would not hear that the task bar started again.
            let window = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, title.as_ptr(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), program, null());
            if !window.is_null() {
                SetWindowLongPtrW(window, GWLP_USERDATA, Arc::as_ptr(shared) as isize);
            }
            made(window);
            if window.is_null() {
                return;
            }
            let mut message = std::mem::zeroed();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    unsafe extern "system" fn hear(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            // `listen` keeps it until the window is gone.
            let Some(shared) = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Shared).as_ref() else {
                return DefWindowProcW(window, message, w, l);
            };
            match message {
                TOUCHED => match l as u32 & 0xffff {
                    // A click, or Enter while the icon has the keys.
                    NIN_SELECT | ENTERED => (shared.tell)(Said::Open),
                    WM_CONTEXTMENU => menu(window, shared, (w & 0xffff) as i16, (w >> 16 & 0xffff) as i16),
                    _ => {}
                },
                CHANGED => put(window, shared),
                WAKE => {
                    (shared.tell)(Said::Open);
                    return 1;
                }
                WM_ENDSESSION if w != 0 => {
                    (shared.tell)(Said::End);
                    // Windows ends the program once this returns. The app closes this window when its work is saved.
                    let (start, mut message) = (Instant::now(), std::mem::zeroed());
                    while start.elapsed() < SAVING && PeekMessageW(&mut message, window, WM_CLOSE, WM_CLOSE, PM_NOREMOVE) == 0 {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                WM_CLOSE => {
                    EndMenu();
                    DestroyWindow(window);
                }
                WM_DESTROY => {
                    take_away(window, shared);
                    PostQuitMessage(0);
                }
                message if message == shared.again && message != 0 => {
                    shared.there.store(false, Ordering::Release);
                    put(window, shared);
                }
                _ => return DefWindowProcW(window, message, w, l),
            }
            0
        }
    }

    fn icon(window: HWND) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: ICON, ..Default::default() }
    }

    unsafe fn put(window: HWND, shared: &Shared) {
        let (on, words) = shared.look.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if !on {
            return unsafe { take_away(window, shared) };
        }
        // A test runs without the user's task bar.
        if crate::watched() {
            return shared.there.store(true, Ordering::Release);
        }
        let mut data = icon(window);
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = TOUCHED;
        for (to, from) in data.szTip.iter_mut().take(127).zip(words.encode_utf16()) {
            *to = from;
        }
        unsafe {
            // The program's own icon. It has the number 1 in app.rc.
            data.hIcon = LoadImageW(GetModuleHandleW(null()), 1 as *const u16, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_SHARED);
            if shared.there.load(Ordering::Acquire) && Shell_NotifyIconW(NIM_MODIFY, &data) != 0 {
                return;
            }
            let there = Shell_NotifyIconW(NIM_ADD, &data) != 0;
            if there {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &data);
            }
            shared.there.store(there, Ordering::Release);
        }
    }

    unsafe fn take_away(window: HWND, shared: &Shared) {
        if shared.there.swap(false, Ordering::AcqRel) && !crate::watched() {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &icon(window)) };
        }
    }

    unsafe fn menu(window: HWND, shared: &Shared, x: i16, y: i16) {
        let picked = unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, OPEN, w!("Open AI Agent Room"));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, QUIT, w!("Quit"));
            SetMenuDefaultItem(menu, OPEN as u32, 0);
            // Without these two, a click elsewhere would not close the menu.
            SetForegroundWindow(window);
            let picked = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, x.into(), y.into(), window, null());
            PostMessageW(window, WM_NULL, 0, 0);
            DestroyMenu(menu);
            picked as usize
        };
        match picked {
            OPEN => (shared.tell)(Said::Open),
            QUIT => (shared.tell)(Said::Quit),
            _ => {}
        }
    }

    fn handle(window: &Window) -> Option<HWND> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        }
    }

    /// Takes the window off the screen and the task bar. What it does goes on.
    pub fn hide(window: &Window) {
        if let Some(window) = handle(window) {
            unsafe { ShowWindowAsync(window, SW_HIDE) };
        }
    }

    /// Brings the window to the front, also when it was hidden.
    pub fn reveal(window: &Window) {
        if let Some(window) = handle(window)
            && unsafe { IsWindowVisible(window) } == 0
        {
            unsafe { ShowWindowAsync(window, SW_SHOW) };
        }
        window.activate_window();
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::prelude::v1::test;
        use std::sync::mpsc::channel;

        fn until(what: &str, done: impl Fn() -> bool) {
            let start = Instant::now();
            while !done() {
                assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        #[test]
        fn a_second_start_finds_the_first_one_by_its_folder() {
            let dir = tempfile::tempdir().unwrap();
            let (folder, other) = (dir.path().join("Rooms"), dir.path().join("Others"));
            assert!(!wake(&folder));
            let (tell, told) = channel();
            let tray = Tray::start(&folder, move |said| tell.send(said).unwrap()).unwrap();
            assert!(!tray.is_there() && !wake(&other));
            assert!(wake(&dir.path().join("rooms\\")));
            assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok(Said::Open));
            // A click on the icon opens it, and Windows waits with shutting down until the work is saved.
            let window = tray.window;
            unsafe { PostMessageW(window as HWND, TOUCHED, 0, NIN_SELECT as isize) };
            assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok(Said::Open));
            let (start, down) = (Instant::now(), std::thread::spawn(move || unsafe { SendMessageW(window as HWND, WM_ENDSESSION, 1, 0) }));
            assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok(Said::End));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!down.is_finished());
            drop(tray);
            down.join().unwrap();
            assert!(start.elapsed() < SAVING);
            assert!(!wake(&folder));
        }

        /// Puts an icon near the clock for a moment, so it only runs by hand on a PC with a task bar.
        #[test]
        #[ignore]
        fn the_icon_comes_changes_and_goes() {
            let dir = tempfile::tempdir().unwrap();
            let tray = Tray::start(dir.path(), |_| {}).unwrap();
            let place = || {
                let id = NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: tray.window as HWND, uID: ICON, ..Default::default() };
                unsafe { Shell_NotifyIconGetRect(&id, &mut std::mem::zeroed()) >= 0 }
            };
            assert!(!place());
            tray.show(true, "AI Agent Room test");
            until("the icon", || tray.is_there() && place());
            // The task bar started again and forgot it.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &icon(tray.window as HWND));
                PostMessageW(tray.window as HWND, tray.shared.again, 0, 0);
            }
            until("the icon again", || tray.is_there() && place());
            tray.show(true, &"long words ".repeat(20));
            tray.show(false, "");
            until("no icon", || !tray.is_there() && !place());
        }
    }
}

#[cfg(not(windows))]
mod nowhere {
    use super::Said;
    use gpui_kit::Window;
    use std::path::Path;

    pub const HERE: bool = false;

    /// There is none on this system yet.
    pub enum Tray {}

    impl Tray {
        pub fn start(_: &Path, _: impl Fn(Said) + Send + Sync + 'static) -> Option<Self> {
            None
        }

        pub fn show(&self, _: bool, _: &str) {}

        pub fn is_there(&self) -> bool {
            false
        }
    }

    pub fn wake(_: &Path) -> bool {
        false
    }

    pub fn hide(_: &Window) {}

    pub fn reveal(window: &Window) {
        window.activate_window();
    }
}
