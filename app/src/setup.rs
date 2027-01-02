//! What Windows needs once: rules in its firewall, before anything listens, or its own question could create rules that
//! block; and the start at logon. On Linux nothing is needed.
use crate::folder::Trial;
use std::{io, path::{Path, PathBuf}};

/// The program with the window, or without one: `synciad` is the same as `syncia run`, and has no console.
pub fn program(name: &str) -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name).with_extension(std::env::consts::EXE_EXTENSION))
}
/// Starts Syncia, so that it goes on without this console.
pub fn start() -> io::Result<()> {
    use std::process::{Command, Stdio};
    keep_output();
    let mut c = Command::new(program("synciad")?);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    c.spawn().map(drop)
}

/// There is no such folder, or nothing is in it.
pub fn empty(folder: &Path) -> bool {
    !folder.is_file() && std::fs::read_dir(folder).map_or_else(|e| e.kind() == io::ErrorKind::NotFound, |mut all| all.next().is_none())
}
/// Two programs that sync the same folder undo each other's work. A trial may read a folder that Syncthing syncs, if what
/// Syncia keeps beside it is not synced too.
pub fn apart_from_syncthing(root: &Path, beside: &Path, trial: Option<Trial>) -> io::Result<()> {
    let synced = |at: &Path| at.ancestors().find(|a| a.join(".stfolder").exists()).map(Path::to_path_buf);
    if trial != Some(Trial::Real) {
        return synced(root).map_or(Ok(()), |at| Err(io::Error::other(format!("Syncthing syncs {}. Remove it there first, on both laptops, and then delete the folder `.stfolder` in it", at.display()))));
    }
    let Some(at) = beside.parent().and_then(synced) else { return Ok(()) };
    let list = at.join(".stignore");
    if std::fs::read_to_string(&list).is_ok_and(|t| t.lines().any(|l| matches!(l.trim().trim_start_matches("(?d)"), ".syncia" | "**/.syncia"))) {
        return Ok(());
    }
    Err(io::Error::other(format!("Syncthing would sync Syncia's own files. First add the line `.syncia` to {}", list.display())))
}

#[cfg(unix)]
mod system {
    use super::*;
    pub fn keep_output() {}
    pub fn allowed() -> io::Result<bool> {
        Ok(true)
    }
    pub fn firewall(_: bool) -> io::Result<()> {
        Ok(())
    }
    pub fn setup() -> io::Result<()> {
        Err(io::Error::other("only Windows needs this"))
    }
    pub fn undo() -> io::Result<()> {
        setup()
    }
    pub fn wrap(key: &[u8]) -> io::Result<Vec<u8>> {
        Ok(key.into())
    }
    pub fn unwrap(key: &[u8]) -> io::Result<Vec<u8>> {
        Ok(key.into())
    }
}
#[cfg(windows)]
mod system {
    use super::*;
    use std::process::Command;
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
    use windows_sys::Win32::{
        Foundation::{LocalFree, SetHandleInformation, HANDLE_FLAG_INHERIT},
        Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB},
        System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
    };

    /// A new program would get these too, and whoever reads the output of this one would wait until that one ends.
    pub fn keep_output() {
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: it fails if there is no such handle.
            unsafe { SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0) };
        }
    }

    const RULES: &str = r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Home and office networks, addresses that laptops give themselves, and those of providers and campus networks.
    const NEAR: &str = "remoteip=localsubnet,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,100.64.0.0/10";

    fn programs() -> io::Result<[PathBuf; 2]> {
        Ok([program("syncia")?, program("synciad")?])
    }
    /// Both programs may be reached, and no rule says otherwise. Every user may read these rules.
    pub fn allowed() -> io::Result<bool> {
        let rules: Vec<String> = LOCAL_MACHINE.open(RULES).and_then(|k| Ok(k.values()?.filter_map(|(_, v)| String::try_from(v).ok()).collect())).map_err(io::Error::other)?;
        let rules: Vec<String> = rules.into_iter().map(|r| r.to_lowercase()).filter(|r| r.contains("|active=true|") && r.contains("|dir=in|")).collect();
        Ok(programs()?.iter().all(|at| {
            let app = format!("|app={}|", at.display()).to_lowercase();
            let has = |what: &str| rules.iter().any(|r| r.contains(&app) && r.contains(what));
            has("|protocol=6|") && has("|protocol=17|") && !has("action=block|")
        }))
    }
    /// Only an administrator may do this. `false` takes the rules away.
    pub fn firewall(on: bool) -> io::Result<()> {
        for at in programs()? {
            let program = format!("program={}", at.display());
            let netsh = |args: &[&str]| Command::new("netsh").args(["advfirewall", "firewall"]).args(args).arg(&program).output();
            netsh(&["delete", "rule", "name=all"])?; // it fails if there is none
            for protocol in ["protocol=TCP", "protocol=UDP"].iter().filter(|_| on) {
                let out = netsh(&["add", "rule", "name=Syncia", "dir=in", "action=allow", "profile=private,public", protocol, NEAR])?;
                if !out.status.success() {
                    return Err(io::Error::other(String::from_utf8_lossy(&out.stdout).trim().to_string()));
                }
            }
        }
        Ok(())
    }
    /// The same program again, after Windows has asked the person.
    fn as_administrator(what: &str) -> io::Result<()> {
        let at = program("syncia")?.display().to_string().replace('\'', "''");
        let line = format!("Start-Process -FilePath '{at}' -ArgumentList 'setup','{what}' -Verb RunAs -Wait -WindowStyle Hidden");
        Command::new("powershell").args(["-NoProfile", "-Command", &line]).status().map(drop)
    }
    pub fn setup() -> io::Result<()> {
        if !allowed()? && (firewall(true).is_err() || !allowed()?) {
            as_administrator("firewall")?;
            if !allowed()? {
                return Err(io::Error::other("Windows' firewall has no rule for Syncia, so the other laptop could not reach this one"));
            }
        }
        // The icon starts the rest, and again if it fails.
        let icon = program("syncia-tray")?;
        let start = format!("\"{}\"", if icon.exists() { icon } else { program("synciad")? }.display());
        CURRENT_USER.create(RUN).and_then(|k| k.set_string("Syncia", &start)).map_err(io::Error::other)
    }
    pub fn undo() -> io::Result<()> {
        if let Ok(key) = CURRENT_USER.create(RUN) {
            let _ = key.remove_value("Syncia"); // it may not be there
        }
        if firewall(false).is_err() || allowed()? {
            as_administrator("nofirewall")?
        }
        Ok(())
    }

    type Crypt = unsafe extern "system" fn(*const CRYPT_INTEGER_BLOB, *mut CRYPT_INTEGER_BLOB) -> i32;
    fn crypt(bytes: &[u8], f: Crypt) -> io::Result<Vec<u8>> {
        let from = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as _ };
        let mut to = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // SAFETY: both structures live until the call is over, and Windows allocates what it returns.
        unsafe {
            if f(&from, &mut to) == 0 {
                return Err(io::Error::last_os_error());
            }
            let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
            LocalFree(to.pbData as _);
            Ok(out)
        }
    }
    unsafe extern "system" fn protect(from: *const CRYPT_INTEGER_BLOB, to: *mut CRYPT_INTEGER_BLOB) -> i32 {
        CryptProtectData(from, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, to)
    }
    unsafe extern "system" fn unprotect(from: *const CRYPT_INTEGER_BLOB, to: *mut CRYPT_INTEGER_BLOB) -> i32 {
        CryptUnprotectData(from, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, to)
    }
    /// Only this user on this laptop can read it again.
    pub fn wrap(key: &[u8]) -> io::Result<Vec<u8>> {
        crypt(key, protect)
    }
    pub fn unwrap(key: &[u8]) -> io::Result<Vec<u8>> {
        crypt(key, unprotect)
    }
}
pub use system::*;

#[test]
fn beside_syncthing() {
    let dir = tempfile::tempdir().unwrap();
    let (top, folder) = (dir.path(), dir.path().join("work/notes"));
    std::fs::create_dir_all(&folder).unwrap();
    assert!(empty(&folder) && empty(&folder.join("new")) && !empty(top));
    let may = |trial| apart_from_syncthing(&folder, &top.join("work/.syncia"), trial).is_ok();
    assert!(may(None) && may(Some(Trial::Real)) && may(Some(Trial::Copy)));
    // Only what is above Syncia's own files matters for a folder that is only read.
    std::fs::create_dir(folder.join(".stfolder")).unwrap();
    assert!(!may(None) && may(Some(Trial::Real)) && !may(Some(Trial::Copy)));
    std::fs::rename(folder.join(".stfolder"), top.join(".stfolder")).unwrap();
    assert!(!may(None) && !may(Some(Trial::Real)) && !may(Some(Trial::Copy)));
    std::fs::write(top.join(".stignore"), "*.tmp\n.syncia\n").unwrap();
    assert!(!may(None) && may(Some(Trial::Real)) && !may(Some(Trial::Copy)))
}
