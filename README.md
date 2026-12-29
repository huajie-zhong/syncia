# Syncia

Keeps folders on two laptops the same, Windows and WSL Ubuntu included. In development: nothing here touches real folders yet.

| | |
|---|---|
| `core/` | decides, puts files in place and recovers after crashes. No threads, no clock, no direct access to files |
| `local/` | this laptop's disk and database for the core. Linux so far; its tests sync two real folders, end the program at every step, and let other programs save meanwhile |
| `verify/` | runs the core on two simulated laptops and searches for lost or resurrected files ([README](verify/README.md)) |
| `tools/` | measurements on real disks and virtual machines that the simulator is built on |

`cargo test --release --workspace` checks everything in about 30 seconds.
