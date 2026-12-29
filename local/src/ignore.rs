//! Names that are never synced. They hold what programs make again by themselves, or belong to one laptop only.
//! Not yet: the person's own list, and what git tracks in spite of its name.

const NAMES: &[&str] = &[
    "node_modules", "target", ".venv", "__pycache__", ".mypy_cache", ".pytest_cache", ".ruff_cache", ".tox", ".nox", ".gradle", ".next", ".turbo",
    ".parcel-cache", ".DS_Store", "Thumbs.db", "desktop.ini", ".syncia", ".stfolder", ".stversions",
    // Copying this file by file would mix two states of a repository.
    ".git",
];

/// The name of one file or folder.
pub fn ignored(name: &[u8]) -> bool {
    NAMES.iter().any(|n| n.as_bytes() == name) || name.starts_with(b"~$") || name.starts_with(b".syncthing.") || name.ends_with(b".swp")
}
pub fn ignored_path(path: &[u8]) -> bool {
    path.split(|&b| b == b'/').any(ignored)
}
