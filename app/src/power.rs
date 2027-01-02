//! Whether this laptop runs on its battery. Then work that can wait does.

#[cfg(windows)]
pub fn on_battery() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: a plain structure of numbers, which the call fills.
    unsafe {
        let mut now: SYSTEM_POWER_STATUS = std::mem::zeroed();
        GetSystemPowerStatus(&mut now) != 0 && now.ACLineStatus == 0
    }
}
/// Only if there is a battery that is being used: a computer without one always has power.
#[cfg(not(windows))]
pub fn on_battery() -> bool {
    std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten().any(|d| std::fs::read_to_string(d.path().join("status")).is_ok_and(|s| s.trim() == "Discharging"))
}
