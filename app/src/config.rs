//! What Syncia remembers besides the folders: `config.json` in its own folder.
use crate::{folder::Trial, link::Key, setup};
use std::{fs, io, net::SocketAddr, path::{Path, PathBuf}, time::{Duration, Instant}};
use syncia_core::{Id, Side};

#[derive(Clone, Default, Debug, serde::Serialize, serde::Deserialize)]
pub struct Config {
    pub pair: Option<Pair>,
    #[serde(default)]
    pub folders: Vec<FolderConfig>,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Pair {
    /// The laptop that showed the code leads. This decides nothing that a person would notice.
    pub leader: bool,
    /// Both laptops know each other by this if they connect again. Not a secret.
    pub id: [u8; 16],
    /// On Windows encrypted for this user. Elsewhere only the rights of the file protect it.
    key: Vec<u8>,
}
impl Pair {
    pub fn new(leader: bool, key: &Key) -> io::Result<Pair> {
        let id = blake3::keyed_hash(key, b"pair").as_bytes()[..16].try_into().unwrap();
        Ok(Pair { leader, id, key: setup::wrap(key)? })
    }
    /// The same two laptops with a new key. Which one leads stays, because the records of the folders name the sides.
    pub fn renew(&mut self, key: &Key) -> io::Result<()> {
        self.key = setup::wrap(key)?;
        Ok(())
    }
    /// Windows cannot decrypt it any more if somebody else reset this user's password.
    pub fn key(&self) -> io::Result<Key> {
        let key = setup::unwrap(&self.key).ok().and_then(|k| k.try_into().ok());
        key.ok_or_else(|| io::Error::other("the key for the other laptop cannot be read any more. Connect both laptops again: `syncia pair`. The folders stay as they are"))
    }
    /// Neither laptop can reach the other any more. Who they were stays, so that the same two can connect again and keep
    /// their folders.
    pub fn forget(&mut self) {
        self.key.clear()
    }
    pub fn side(&self) -> Side {
        if self.leader { Side::Leader } else { Side::Follower }
    }
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FolderConfig {
    /// The same on both laptops.
    pub name: String,
    pub root: PathBuf,
    pub side: PathBuf,
    /// `None`: it is synced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial: Option<Trial>,
}
impl FolderConfig {
    /// The first common checkpoint of a folder. Both laptops compute the same.
    pub fn first(&self, key: &Key) -> Id {
        let hash = blake3::keyed_hash(key, format!("first {}{}", self.name, if self.trial.is_some() { "\n" } else { "" }).as_bytes());
        Id(u128::from_be_bytes(hash.as_bytes()[..16].try_into().unwrap()))
    }
    /// For the other laptop: what must fit there. No name has a line break.
    pub fn wire(&self) -> String {
        match self.trial {
            None => self.name.clone(),
            Some(Trial::Real) => format!("{}\nreal", self.name),
            Some(Trial::Copy) => format!("{}\ncopy", self.name),
        }
    }
}

/// Whether a folder may be called like this.
pub fn good_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "-_ .".contains(c)) && !name.starts_with('.')
}
/// A folder that the other laptop syncs or tries, and this one does not.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Offered {
    pub name: String,
    /// What the other laptop has of a trial.
    pub trial: Option<Trial>,
}
impl Offered {
    /// From `FolderConfig::wire`. A name that could not be added here is not offered.
    pub fn new(wire: &str) -> Option<Self> {
        let (name, trial) = match wire.split_once('\n') {
            None => (wire, None),
            Some((name, "real")) => (name, Some(Trial::Real)),
            Some((name, "copy")) => (name, Some(Trial::Copy)),
            Some(_) => return None,
        };
        (good_name(name) && name.chars().count() <= 100).then(|| Offered { name: name.into(), trial })
    }
}

/// Syncia's own folder on this laptop.
pub fn home() -> io::Result<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let home = if cfg!(windows) { var("LOCALAPPDATA").map(|d| d.join("Syncia")) } else { var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share"))).map(|d| d.join("syncia")) };
    let home = var("SYNCIA_HOME").or(home).ok_or_else(|| io::Error::other("no home folder"))?;
    fs::create_dir_all(&home)?;
    Ok(home)
}
impl Config {
    pub fn load(home: &Path) -> io::Result<Config> {
        match fs::read(home.join("config.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| io::Error::other(format!("config.json: {e}"))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e),
        }
    }
    pub fn save(&self, home: &Path) -> io::Result<()> {
        private(&home.join("config.json"), &serde_json::to_vec_pretty(self)?)
    }
}
/// Where the other laptop was last. Not in `config.json`, which only the command line writes, or one of them could undo
/// what the other has just written.
pub fn address(home: &Path) -> Option<SocketAddr> {
    fs::read_to_string(home.join("address")).ok()?.parse().ok()
}
pub fn save_address(home: &Path, at: SocketAddr) -> io::Result<()> {
    private(&home.join("address"), at.to_string().as_bytes())
}
/// What the other laptop is called.
pub fn other(home: &Path) -> Option<String> {
    fs::read_to_string(home.join("other")).ok()
}
pub fn save_other(home: &Path, name: &str) -> io::Result<()> {
    private(&home.join("other"), name.as_bytes())
}
/// What this one is called.
#[cfg(windows)]
pub fn name() -> String {
    use windows_sys::Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW};
    let mut name = [0; 256];
    let mut len = name.len() as u32;
    // SAFETY: the length is that of the buffer.
    let ok = unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, name.as_mut_ptr(), &mut len) } != 0;
    String::from_utf16_lossy(&name[..if ok { len as usize } else { 0 }])
}
#[cfg(not(windows))]
pub fn name() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().into()
}
/// When both laptops had the same files last, in seconds since 1970.
pub fn same(home: &Path) -> Option<u64> {
    fs::read_to_string(home.join("same")).ok()?.parse().ok()
}
pub fn save_same(home: &Path, at: u64) -> io::Result<()> {
    private(&home.join("same"), at.to_string().as_bytes())
}
/// Only one Syncia runs at a time, until this is closed. Waits for one that is about to end.
pub fn alone(home: &Path) -> io::Result<fs::File> {
    let file = fs::File::create(home.join("running"))?;
    let start = Instant::now();
    while file.try_lock().is_err() {
        if start.elapsed() > Duration::from_secs(60) {
            return Err(io::Error::other("Syncia is running already"));
        }
        std::thread::sleep(Duration::from_millis(20))
    }
    Ok(file)
}
/// Replaces the file as a whole. Only this user may read it.
pub fn private(at: &Path, bytes: &[u8]) -> io::Result<()> {
    use io::Write;
    let new = at.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut options = fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(new, at)
}
