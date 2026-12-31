//! Repositories. To the core a checkout is one path, `X/.git`, whose content says how everything in it is, and each branch
//! that is not open is another one. See `git-as-built.md` in the design.
pub mod format;
pub mod ignored;
pub mod objects;
#[cfg(test)]
mod tests;
