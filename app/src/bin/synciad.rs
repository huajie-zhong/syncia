//! `syncia run` without a console: what starts at logon. If it cannot go on, `syncia status` says why.
#![windows_subsystem = "windows"]
use syncia::{config, daemon};

fn main() {
    let Ok(home) = config::home() else { return };
    let _ = daemon::run(&home, None);
}
