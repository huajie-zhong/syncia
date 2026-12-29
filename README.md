# Syncia

Keeps folders on two laptops the same, Windows and WSL Ubuntu included. In development: nothing here touches real folders yet.

| | |
|---|---|
| `core/` | decides, puts files in place and recovers after crashes. No threads, no clock, no direct access to files |
| `verify/` | runs the core on two simulated laptops and searches for lost or resurrected files ([README](verify/README.md)) |
| `tools/` | measurements on real disks and virtual machines that the simulator is built on |

`cargo test --release` in `verify/` checks everything in about 12 seconds.
