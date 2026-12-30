pub mod oracle; pub mod lap; pub mod sim; pub mod events; pub mod mutations; pub mod hunt; pub mod pairs; pub mod explore; pub mod guide; pub mod sweep; pub mod follow; pub mod hostile; pub mod closed;
pub mod cases;
/// Half of the time goes into copying worlds; this allocator makes that cheap.
#[global_allocator] static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;
