//! The window. It runs only while it is open.
#![windows_subsystem = "windows"]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if syncia_window::run::open_already("Syncia") {
        return Ok(());
    }
    // It draws rarely and little, and the graphics card's driver would take more memory than all the rest.
    std::env::set_var("SLINT_BACKEND", "winit-software");
    syncia_window::window::run(&syncia::config::home()?)
}
