//! How often does Windows let another open read a file that is held open with share mode 0? `rustc -O exclusive.rs && exclusive SECONDS`
use std::{fs, os::windows::fs::OpenOptionsExt, time::*};
fn main() {
    let seconds = std::env::args().nth(1).map_or(20, |s| s.parse().unwrap());
    let dir = std::env::temp_dir().join("exclusive");
    fs::create_dir_all(&dir).unwrap();
    // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, as Syncia opens files
    let read = |at: &std::path::Path, flags: u32| fs::File::options().read(true).share_mode(7).custom_flags(flags).open(at);
    for (how, flags) in [("saved just before, backup and link", 0x0220_0000), ("saved just before, backup", 0x0200_0000), ("saved just before, link", 0x0020_0000), ("not touched before, backup and link", 0x0220_0000)] {
        let (mut rounds, mut through, mut first) = (0, 0, vec![]);
        let end = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < end {
            let at = dir.join(format!("{}", rounds % 50));
            if how.starts_with("saved") || rounds < 50 { fs::write(&at, format!("{rounds}")).unwrap() }
            if how.starts_with("opened") { drop(fs::File::options().read(true).write(true).open(&at)) }
            let Ok(held) = fs::File::options().read(true).share_mode(0).open(&at) else { continue };
            let began = Instant::now();
            for _ in 0..20 { if read(&at, flags).is_ok() { through += 1; if first.len() < 5 { first.push(began.elapsed()) } } }
            drop(held);
            rounds += 1
        }
        println!("{how}: {rounds} files held, {} reads tried, {through} went through, the first ones after {first:?}", rounds * 20)
    }
}
