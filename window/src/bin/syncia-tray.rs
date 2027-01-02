//! The icon beside the clock. It starts at logon, starts `synciad`, and shows how things are, also when `synciad` has
//! failed: a program that is not there cannot say so.
#![windows_subsystem = "windows"]

#[cfg(not(windows))]
fn main() {
    eprintln!("only Windows has this")
}
#[cfg(windows)]
fn main() -> std::io::Result<()> {
    icon::run()
}

#[cfg(windows)]
mod icon {
    use std::{
        io, mem, ptr,
        cell::Cell,
        sync::{
            atomic::{AtomicU32, Ordering},
            Mutex, MutexGuard, OnceLock,
        },
        thread,
        time::{Duration, Instant},
    };
    use syncia::{
        config::{self, Config},
        daemon::{self, Ask},
        setup,
    };
    use syncia_window::{
        icon, run,
        tray::{Again, Tray},
        view::{self, Gone, Look, View},
    };
    use windows_sys::{
        core::w,
        Win32::{
            Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM},
            System::{LibraryLoader::GetModuleHandleW, Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD}, Threading::CreateMutexW},
            UI::{
                HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE},
                Shell::{Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4},
                WindowsAndMessaging::*,
            },
        },
    };

    /// From the icon, and from the thread that follows `synciad`.
    const ICON: u32 = WM_APP + 1;
    const NEWS: u32 = WM_APP + 2;
    /// `NIN_SELECT` with the keyboard.
    const KEY_SELECT: u32 = NIN_SELECT | 1;
    const OPEN: usize = 1;
    const NOW: usize = 2;
    const STOP: usize = 3;
    const START: usize = 4;
    const QUIT: usize = 5;

    struct State {
        start: Instant,
        tray: Tray,
        view: View,
        /// The icon that is shown, for Windows and for people.
        icon: HICON,
        look: Option<(Look, bool)>,
    }
    // SAFETY: a handle is only a number, and any thread of the process may use an icon.
    unsafe impl Send for State {}
    /// Windows' message that the bar at the bottom is a new one.
    static NEW_BAR: AtomicU32 = AtomicU32::new(0);
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    /// Never while Windows is asked for something: it may send this thread a message first, which needs the state too.
    fn state() -> MutexGuard<'static, State> {
        STATE.get().expect("it is set before the window is there").lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn run() -> io::Result<()> {
        // SAFETY: plain calls with texts and structures that live long enough. The window lives until the process ends.
        unsafe {
            CreateMutexW(ptr::null(), 0, w!("Local\\Syncia tray"));
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return Ok(());
            }
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE); // or the icon would be blurred
            let home = config::home()?;
            NEW_BAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
            let view = view::view(Err(&Gone::Stopped), view::clock);
            let _ = STATE.set(Mutex::new(State { start: Instant::now(), tray: Tray::default(), view, icon: ptr::null_mut(), look: None }));
            let module = GetModuleHandleW(ptr::null());
            let class = WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: module, lpszClassName: w!("Syncia tray"), ..mem::zeroed() };
            RegisterClassW(&class);
            // Not a window for messages only: those do not hear that the bar is new or that the person logs off.
            let window = CreateWindowExW(0, w!("Syncia tray"), w!("Syncia tray"), WS_OVERLAPPED, 0, 0, 0, 0, ptr::null_mut(), ptr::null_mut(), module, ptr::null());
            if window.is_null() {
                return Err(io::Error::last_os_error());
            }
            refresh(window);
            let to = window as usize;
            thread::spawn(move || follow(&home, to));
            let mut m = mem::zeroed();
            while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        Ok(())
    }

    /// Keeps `synciad` running, and passes on what it says.
    fn follow(home: &std::path::Path, window: usize) {
        let start = Instant::now();
        let mut again = Again::default();
        let news = |view: View| {
            state().view = view;
            // SAFETY: the window lives as long as the process.
            unsafe { PostMessageW(window as HWND, NEWS, 0, 0) };
        };
        // Before two laptops are connected there is nothing to run.
        let useful = || Config::load(home).is_ok_and(|c| c.pair.is_some_and(|p| p.key().is_ok()));
        let running = || matches!(daemon::ask::<daemon::Status>(home, &Ask::Status), Ok(Some(_)));
        let begin = || {
            if let Err(e) = setup::start() {
                eprintln!("{e}")
            }
            // It may take a moment until it can answer.
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(10) && !running() && daemon::stopped(home).is_none() {
                thread::sleep(Duration::from_millis(100))
            }
        };
        if useful() && !running() {
            begin()
        }
        let mut wait: Option<Instant> = None;
        loop {
            let heard = Cell::new(false);
            let _ = daemon::follow(home, |status| {
                heard.set(true);
                again.runs(start.elapsed());
                news(view::view(Ok(&status), view::clock));
                true
            });
            if heard.get() {
                wait = None;
                continue; // after sleep a connection may just be too old
            }
            let gone = run::gone(home);
            let mut now = view::view(Err(&gone), view::clock);
            if gone == Gone::Stopped || !useful() {
                wait = None
            } else {
                let at = *wait.get_or_insert_with(|| Instant::now() + again.wait(start.elapsed()));
                now.detail += " It is started again soon.";
                if Instant::now() >= at {
                    wait = None;
                    begin();
                    continue;
                }
            }
            if state().view != now {
                news(now)
            }
            thread::sleep(Duration::from_secs(1))
        }
    }

    fn wide<const N: usize>(text: &str) -> [u16; N] {
        let mut out = [0; N];
        for (to, c) in out[..N - 1].iter_mut().zip(text.encode_utf16()) {
            *to = c
        }
        out
    }
    unsafe fn data(window: HWND) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..mem::zeroed() }
    }
    /// Whether the bar at the bottom is light.
    unsafe fn light() -> bool {
        let (mut on, mut size) = (0u32, 4);
        let at = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        RegGetValueW(HKEY_CURRENT_USER, at, w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, ptr::null_mut(), (&raw mut on).cast(), &mut size) == 0 && on == 1
    }
    unsafe fn make(look: Look, light: bool) -> HICON {
        let n = GetSystemMetrics(SM_CXSMICON).max(16);
        let mut points = icon::draw(look, n as u32, light);
        points.chunks_mut(4).for_each(|p| p.swap(0, 2)); // Windows wants blue first
        let mask = vec![0u8; ((n + 15) / 16 * 2 * n) as usize];
        CreateIcon(ptr::null_mut(), n, n, 1, 32, mask.as_ptr(), points.as_ptr())
    }
    /// Shows what the state says now.
    unsafe fn refresh(window: HWND) {
        let light = light();
        let (shown, tip, icon, old, next, fine) = {
            let mut guard = state();
            let s = &mut *guard;
            let shown = s.tray.show(s.start.elapsed(), &s.view);
            let old = s.icon;
            if s.look != Some((shown.look, light)) {
                s.icon = make(shown.look, light);
                s.look = Some((shown.look, light))
            }
            let next = shown.next.map(|at| at.saturating_sub(s.start.elapsed()));
            (shown, wide(&format!("Syncia: {}\n{}", s.view.headline, s.view.detail)), s.icon, old, next, s.view.look == Look::Safe)
        };
        let mut d = data(window);
        d.uFlags = NIF_TIP | NIF_SHOWTIP | NIF_MESSAGE | NIF_ICON;
        d.uCallbackMessage = ICON;
        d.szTip = tip;
        d.hIcon = icon;
        if let Some((title, text)) = &shown.notice {
            d.uFlags |= NIF_INFO;
            d.dwInfoFlags = if fine { NIIF_INFO } else { NIIF_WARNING } | NIIF_RESPECT_QUIET_TIME;
            d.szInfoTitle = wide(title);
            d.szInfo = wide(text)
        }
        if Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
            // It is not there yet, or the bar is a new one. While there is no bar, this fails, and then comes `NEW_BAR`.
            Shell_NotifyIconW(NIM_ADD, &d);
            let mut version = data(window);
            version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &version);
        }
        if icon != old && !old.is_null() {
            DestroyIcon(old);
        }
        match next {
            Some(wait) => SetTimer(window, 1, (wait.as_millis() as u32).max(100), None),
            None => KillTimer(window, 1) as usize,
        };
    }
    unsafe fn menu(window: HWND, x: i32, y: i32) {
        let (headline, stopped) = {
            let s = state();
            (s.view.headline.clone(), s.view.look == Look::Stopped)
        };
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide::<128>(&headline.replace('&', "&&")).as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(menu, MF_STRING, OPEN, w!("Open Syncia"));
        if stopped {
            AppendMenuW(menu, MF_STRING, START, w!("Start syncing"));
        } else {
            AppendMenuW(menu, MF_STRING, NOW, w!("Sync now"));
            AppendMenuW(menu, MF_STRING, STOP, w!("Stop syncing"));
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(menu, MF_STRING, QUIT, w!("Quit Syncia"));
        SetMenuDefaultItem(menu, OPEN as u32, 0);
        SetForegroundWindow(window); // or it stays open when the person clicks somewhere else
        TrackPopupMenu(menu, TPM_RIGHTBUTTON, x, y, 0, window, ptr::null());
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }
    /// Nobody sees the menu any more when it is done, so a notice says how it ended.
    fn sync_now(window: usize) {
        thread::spawn(move || {
            let done = config::home().and_then(|home| {
                run::sync_now(&home)?;
                daemon::ask::<daemon::Status>(&home, &Ask::Status)
            });
            let Ok(Some(status)) = done else { return };
            {
                let now = view::view(Ok(&status), view::clock);
                let mut s = state();
                s.tray.answers(&now);
                s.view = now
            }
            // SAFETY: the window lives as long as the process.
            unsafe { PostMessageW(window as HWND, NEWS, 0, 0) };
        });
    }
    /// Talking to `synciad` may take a moment, and the icon must not hang.
    fn ask(what: Ask, window: Option<usize>) {
        thread::spawn(move || {
            if let Err(e) = config::home().and_then(|home| daemon::ask::<()>(&home, &what)) {
                eprintln!("{e}")
            }
            if let Some(window) = window {
                // SAFETY: the window lives as long as the process.
                unsafe { PostMessageW(window as HWND, WM_CLOSE, 0, 0) };
            }
        });
    }
    unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match message {
            ICON => match l as u32 & 0xffff {
                NIN_SELECT | KEY_SELECT | NIN_BALLOONUSERCLICK => run::window(),
                WM_CONTEXTMENU => {
                    let mut p = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut p);
                    menu(window, p.x, p.y)
                }
                _ => {}
            },
            NEWS | WM_TIMER | WM_SETTINGCHANGE => refresh(window), // the last: maybe the bar is dark now
            WM_COMMAND => match w & 0xffff {
                OPEN => run::window(),
                NOW => sync_now(window as usize),
                STOP => ask(Ask::Stop, None),
                START => drop(setup::start()),
                QUIT => ask(Ask::Stop, Some(window as usize)),
                _ => {}
            },
            // The person logs off. What ends now has not failed.
            WM_ENDSESSION if w != 0 => std::process::exit(0),
            WM_DESTROY => {
                Shell_NotifyIconW(NIM_DELETE, &data(window));
                PostQuitMessage(0)
            }
            m if m == NEW_BAR.load(Ordering::Relaxed) => refresh(window),
            _ => return DefWindowProcW(window, message, w, l),
        }
        0
    }
}
