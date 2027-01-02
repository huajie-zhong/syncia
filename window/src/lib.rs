//! What a person sees of Syncia. It decides nothing about files: it shows what `synciad` says, and passes on answers.
pub mod icon;
pub mod old;
pub mod run;
pub mod tray;
pub mod view;
pub mod window;
/// Made from `ui/window.slint`.
pub mod ui {
    slint::include_modules!();
}
