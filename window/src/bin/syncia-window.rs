//! The window. It runs only while it is open.
#![windows_subsystem = "windows"]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if syncia_window::run::open_already("Syncia") {
        return Ok(());
    }
    syncia_window::window::run(&syncia::config::home()?, std::env::args().any(|a| a == "--stay"))
}
