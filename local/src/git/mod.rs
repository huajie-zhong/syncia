//! Repositories. To the core a checkout is one path, `X/.git`, whose content says how everything in it is, and each branch
//! that is not open is another one. See `git-as-built.md` in the design.
pub mod fetch;
pub mod format;
pub mod held;
pub mod ignored;
pub mod landing;
pub mod objects;
pub mod state;
pub mod worktrees;
#[cfg(test)]
mod place_tests;
#[cfg(test)]
mod tests;
