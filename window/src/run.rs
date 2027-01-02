//! Asks `syncia.exe` to do things, as a person would in a console. So there is one way to do each, and Windows'
//! firewall sees only the programs that it knows.
use std::{
    io::{self, BufRead, BufReader, Read},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use syncia::{config, daemon, say, setup};
use crate::view::Gone;

fn command(args: &[&str]) -> io::Result<Command> {
    let mut c = Command::new(setup::program("syncia")?);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no console
    Ok(c)
}
/// Runs it to its end. What it says is for a person.
pub fn syncia(args: &[&str]) -> io::Result<String> {
    let out = command(args)?.output()?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).trim().into());
    }
    Err(io::Error::other(for_window(String::from_utf8_lossy(&out.stderr).trim())))
}
/// The command line names its own commands, which mean nothing in a window.
fn for_window(text: &str) -> String {
    match text {
        t if t.contains("syncia setup") => "Windows' firewall doesn't let the other laptop in yet. Try again and allow it.".into(),
        t if t.contains("type its address too") => "The other laptop was not found. Is it on the same Wi-Fi, and does it show the code? If so, type its address too.".into(),
        t => {
            let mut c = t.chars();
            c.next().map_or("Syncia said nothing about why.".into(), |a| a.to_uppercase().chain(c).collect())
        }
    }
}
/// Stops it if it runs, and starts it.
pub fn restart(home: &Path) -> io::Result<()> {
    if daemon::ask::<()>(home, &daemon::Ask::Stop)?.is_some() {
        config::alone(home)?; // it has ended
    }
    syncia(&["start"]).map(drop)
}
/// Syncs now, and returns when nothing more can happen by itself: as `syncia now`, what it ends with.
pub fn sync_now(home: &Path) -> io::Result<u8> {
    let gone = || io::Error::other("Syncia is not running.");
    daemon::ask::<()>(home, &daemon::Ask::Now)?.ok_or_else(gone)?;
    let start = Instant::now();
    loop {
        let code = say::code(&daemon::ask(home, &daemon::Ask::Status)?.ok_or_else(gone)?);
        match code {
            12 if start.elapsed() < Duration::from_secs(10) => {}
            11 if start.elapsed() < Duration::from_secs(600) => {}
            _ => return Ok(code),
        }
        thread::sleep(Duration::from_millis(200))
    }
}
/// Shows a code. The second part waits until it was typed on the other laptop.
pub struct Code {
    pub code: String,
    child: Child,
}
impl Code {
    pub fn show() -> io::Result<Code> {
        let mut child = command(&["pair"])?.spawn()?;
        let mut line = String::new();
        BufReader::new(child.stdout.as_mut().expect("it is piped")).read_line(&mut line)?;
        match line.trim().rsplit(' ').next() {
            Some(code) if code.len() == 9 => Ok(Code { code: code.into(), child }),
            _ => Err(Code { code: String::new(), child }.end().err().unwrap_or(io::Error::other("Syncia gave no code"))),
        }
    }
    pub fn id(&self) -> u32 {
        self.child.id()
    }
    pub fn end(mut self) -> io::Result<()> {
        let mut text = String::new();
        self.child.stderr.take().expect("it is piped").read_to_string(&mut text)?;
        if self.child.wait()?.success() { Ok(()) } else { Err(io::Error::other(for_window(text.trim()))) }
    }
}
/// Why nothing answers.
pub fn gone(home: &Path) -> Gone {
    match daemon::stopped(home) {
        Some(why) => Gone::Failed(for_window(why.trim())),
        // One that ends as it should takes this file away.
        None if home.join("control").exists() => Gone::Failed("It ended without saying why.".into()),
        None => Gone::Stopped,
    }
}
/// On Windows: the other laptop may reach this one, and Syncia starts at logon.
pub fn allow() -> io::Result<()> {
    if cfg!(windows) && !setup::allowed()? {
        syncia(&["setup"])?;
    }
    Ok(())
}
/// Shows a folder.
pub fn open(at: &Path) {
    let _ = Command::new(if cfg!(windows) { "explorer" } else { "xdg-open" }).arg(at).spawn();
}
/// Ends a process that this program has started and still waits for.
pub fn end(id: u32) {
    #[cfg(windows)]
    // SAFETY: the number stands for that process as long as its `Child` is there.
    unsafe {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE}};
        let process = OpenProcess(PROCESS_TERMINATE, 0, id);
        if !process.is_null() {
            TerminateProcess(process, 1);
            CloseHandle(process);
        }
    }
    #[cfg(unix)]
    let _ = Command::new("kill").arg(id.to_string()).status();
}
/// Windows' own question for a folder.
pub fn choose(_window: &crate::ui::MainWindow) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    return rfd::FileDialog::new().set_title("A folder to sync").pick_folder();
    #[cfg(not(windows))]
    None
}
/// How large the window is.
#[cfg(windows)]
const SIZE: (i32, i32) = (396, 616);
#[cfg(windows)]
mod place {
    use super::SIZE;
    use slint::winit_030::winit::{self, dpi::PhysicalPosition, platform::windows::{CornerPreference, WindowAttributesExtWindows}};
    use std::mem;
    use windows_sys::{core::w, Win32::{
        Foundation::{POINT, RECT},
        Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, PtInRect, MONITORINFO, MONITOR_DEFAULTTOPRIMARY},
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER},
            WindowsAndMessaging::{FindWindowW, GetCursorPos},
        },
    }};
    /// Where the icon beside the clock is, or the arrow that it is behind.
    fn icon() -> Option<RECT> {
        // SAFETY: plain calls with structures that live long enough.
        unsafe {
            let window = FindWindowW(w!("Syncia tray"), std::ptr::null());
            let id = NOTIFYICONIDENTIFIER { cbSize: mem::size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: window, uID: 1, ..mem::zeroed() };
            let mut at = mem::zeroed();
            (!window.is_null() && Shell_NotifyIconGetRect(&id, &mut at) == 0 && at.right > at.left).then_some(at)
        }
    }
    pub fn over_icon() -> bool {
        // SAFETY: as above.
        unsafe {
            let mut p: POINT = mem::zeroed();
            GetCursorPos(&mut p) != 0 && icon().is_some_and(|at| PtInRect(&at, p) != 0)
        }
    }
    /// Above the icon, and never over the edge of what is free on that screen. The bar may be on any side.
    fn corner() -> PhysicalPosition<i32> {
        // SAFETY: as above.
        unsafe {
            let at = icon();
            let p = at.map_or(POINT { x: 0, y: 0 }, |r| POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 });
            let screen = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
            let mut info: MONITORINFO = mem::zeroed();
            info.cbSize = mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(screen, &mut info);
            let (mut dpi, mut same) = (96, 96);
            GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
            let scale = |n: i32| n * dpi as i32 / 96;
            let (free, w, h, gap) = (info.rcWork, scale(SIZE.0), scale(SIZE.1), scale(12));
            let put = |middle: Option<i32>, size: i32, low: i32, high: i32| middle.map_or(high, |m| m - size / 2).min(high - size - gap).max(low + gap);
            PhysicalPosition::new(put(at.map(|_| p.x), w, free.left, free.right), put(at.map(|_| p.y), h, free.top, free.bottom))
        }
    }
    pub fn attributes(a: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
        a.with_position(corner()).with_skip_taskbar(true).with_undecorated_shadow(true).with_corner_preference(CornerPreference::Round)
    }
}
#[cfg(windows)]
pub use place::over_icon;
#[cfg(not(windows))]
pub fn over_icon() -> bool {
    false
}
/// Before there is a window.
pub fn prepare() -> Result<(), slint::PlatformError> {
    // It draws rarely and little, and the graphics card's driver would take more memory than all the rest.
    let backend = slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into());
    #[cfg(windows)]
    let backend = backend.with_winit_window_attributes_hook(place::attributes);
    backend.select()
}
/// Calls `left` when a person goes on with another window.
pub fn when_left(ui: &crate::ui::MainWindow, left: impl Fn() + 'static) {
    use slint::{winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor}, ComponentHandle};
    ui.window().on_winit_window_event(move |_, event| {
        if let WindowEvent::Focused(false) = event {
            left()
        }
        EventResult::Propagate
    });
    #[cfg(windows)]
    {
        let ui = ui.as_weak();
        // The window can only be asked to come to the front when it is there.
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(ui) = ui.upgrade() {
                ui.window().with_winit_window(|w| w.focus_window());
            }
        });
    }
}
/// If this program has a window already, that one closes: a click on the icon opens it, and the next one closes it.
/// But where a person has begun to do something, it comes to the front.
#[cfg(windows)]
pub fn open_already(title: &str) -> bool {
    use windows_sys::{core::w, Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{FindWindowW, GetPropW, PostMessageW, SetForegroundWindow, WM_CLOSE},
    }};
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // SAFETY: the texts live until the calls are over. The mutex is there until this process ends.
    unsafe {
        CreateMutexW(std::ptr::null(), 0, w!("Local\\Syncia window"));
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        let window = FindWindowW(w!("Window Class"), title.as_ptr()); // the class that winit gives
        if window.is_null() {
            // It is just opening or closing.
        } else if GetPropW(window, w!("Syncia stays")).is_null() {
            PostMessageW(window, WM_CLOSE, 0, 0);
        } else {
            SetForegroundWindow(window);
        }
        true
    }
}
#[cfg(not(windows))]
pub fn open_already(_title: &str) -> bool {
    false
}
/// Whether the icon beside the clock closes the window.
pub fn stays(_ui: &crate::ui::MainWindow, _stays: bool) {
    #[cfg(windows)]
    {
        use slint::{winit_030::{winit::raw_window_handle::{HasWindowHandle, RawWindowHandle}, WinitWindowAccessor}, ComponentHandle};
        use windows_sys::{core::w, Win32::UI::WindowsAndMessaging::{RemovePropW, SetPropW}};
        _ui.window().with_winit_window(|w| {
            let Ok(RawWindowHandle::Win32(h)) = w.window_handle().map(|h| h.as_raw()) else { return };
            let h = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
            // SAFETY: the window is there as long as it is borrowed.
            unsafe {
                if _stays {
                    SetPropW(h, w!("Syncia stays"), h);
                } else {
                    RemovePropW(h, w!("Syncia stays"));
                }
            }
        });
    }
}
/// The icon beside the clock. If there is one already, the new one ends by itself.
pub fn icon() {
    #[cfg(windows)]
    let _ = setup::program("syncia-tray").and_then(|at| Command::new(at).spawn());
}
/// The window, or if it is open, it comes to the front.
pub fn window() {
    #[cfg(windows)]
    // SAFETY: a plain call. Windows let this program come to the front because of a click, and so it may pass that on.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY);
    }
    let _ = setup::program("syncia-window").and_then(|at| Command::new(at).spawn());
}
