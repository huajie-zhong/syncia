//! Which disks Syncia can work on. How they behave when the power fails, what they say about changes and which times
//! files have was measured for NTFS and ext4 only. A network drive, or Windows' disks seen from Ubuntu, tell nobody
//! about changes at all.
use crate::{Error, Result};
use std::path::Path;

/// An error says why the folder cannot be synced. Its disk must be there.
pub fn fits(folder: &Path) -> Result<()> {
    let (kind, good) = kind(folder)?;
    if good { Ok(()) } else { Err(Error::new(format!("{} is on {kind}. Syncia works on {}", folder.display(), if cfg!(windows) { "this laptop's own disks with NTFS" } else { "ext4, as Ubuntu has it, and not on Windows' disks" }))) }
}
#[cfg(target_os = "linux")]
fn kind(folder: &Path) -> Result<(String, bool)> {
    let kind = rustix::fs::statfs(folder)?.f_type as u32;
    let name = match kind {
        0xEF53 => "ext4",
        0x0102_1997 => "a Windows disk",
        0x6969 | 0xFF53_4D42 | 0xFE53_4D42 | 0x517B => "a network drive",
        _ => "a disk of another kind",
    };
    Ok((name.into(), kind == 0xEF53))
}
#[cfg(windows)]
fn kind(folder: &Path) -> Result<(String, bool)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW, GetVolumePathNameW};
    const DRIVE_REMOTE: u32 = 4;
    let name: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let (mut disk, mut kind) = (vec![0u16; name.len() + 300], [0u16; 64]);
    let last = |ok: i32| if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) };
    // SAFETY: the names end with a zero, and the lengths are those of the buffers.
    unsafe {
        last(GetVolumePathNameW(name.as_ptr(), disk.as_mut_ptr(), disk.len() as u32))?;
        if GetDriveTypeW(disk.as_ptr()) == DRIVE_REMOTE {
            return Ok(("a network drive".into(), false));
        }
        last(GetVolumeInformationW(disk.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), kind.as_mut_ptr(), kind.len() as u32))?
    }
    let kind = String::from_utf16_lossy(&kind).trim_end_matches('\0').to_string();
    let good = kind == "NTFS";
    Ok((format!("a disk with {kind}"), good))
}
#[test]
fn here() {
    fits(&std::env::temp_dir()).unwrap()
}
#[cfg(target_os = "linux")]
#[test]
fn elsewhere() {
    assert!(fits(Path::new("/proc")).is_err())
}
