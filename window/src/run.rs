//! Asks `syncia.exe` to do things, as a person would in a console. So there is one way to do each, and Windows'
//! firewall sees only the programs that it knows.
use std::{
    io::{self, BufRead, BufReader, Read},
    path::Path,
    process::{Child, Command, Stdio},
};
use syncia::{config, daemon, setup};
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
/// If this program has a window already, that one comes to the front.
#[cfg(windows)]
pub fn open_already(title: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE},
    };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: the texts live until the calls are over. The mutex is there until this process ends.
    unsafe {
        CreateMutexW(std::ptr::null(), 0, wide("Local\\Syncia window").as_ptr());
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        let window = FindWindowW(wide("Window Class").as_ptr(), wide(title).as_ptr()); // the class that winit gives
        if !window.is_null() {
            ShowWindow(window, SW_RESTORE);
            SetForegroundWindow(window);
        }
        true
    }
}
#[cfg(not(windows))]
pub fn open_already(_title: &str) -> bool {
    false
}
/// The icon beside the clock. If there is one already, the new one ends by itself.
pub fn icon() {
    #[cfg(windows)]
    let _ = setup::program("syncia-tray").and_then(|at| Command::new(at).spawn());
}
/// The window, or if it is open, it comes to the front.
pub fn window() {
    let _ = setup::program("syncia-window").and_then(|at| Command::new(at).spawn());
}
