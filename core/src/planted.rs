//! Mistakes that the simulator switches on by name, to show that it would notice them. In the app this is `false`.
#[cfg(feature = "planted")]
mod on {
    thread_local! { static NAMES: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") }; }
    pub fn set(names: &'static str) {
        NAMES.set(names)
    }
    pub fn planted(name: &str) -> bool {
        let names = NAMES.get();
        !names.is_empty() && names.split('+').any(|n| n == name)
    }
}
#[cfg(not(feature = "planted"))]
mod on {
    pub fn set(_: &'static str) {}
    #[inline(always)]
    pub const fn planted(_: &str) -> bool {
        false
    }
}
pub(crate) use on::planted;
pub use on::set;
