# Syncia

Keeps folders on two laptops the same, Windows and WSL Ubuntu included. In development: nothing here touches real folders yet.

| | |
|---|---|
| `core/` | decides, puts files in place and recovers after crashes. No threads, no clock, no direct access to files |
| `local/` | this laptop's disk and database for the core, on Linux and Windows. Its tests sync two real folders, end the program at every step, fill the disk, and let other programs save meanwhile |
| `app/` | the program: when to look and when to talk, the encrypted connection, pairing, and the command line. `syncia log` says what happened last. Its tests run it twice, kill it and cut the connection |
| `window/` | what a person sees: the window, and the icon beside the clock that starts Syncia and says how things are. `desktop.ps1` presses its buttons on a real Windows |
| `verify/` | runs the core on two simulated laptops and searches for lost or resurrected files ([README](verify/README.md)) |
| `tools/` | measurements on real disks and virtual machines that the simulator is built on; `two/` runs the program on two laptops that sleep, lose power and lose the network; `compare/` runs it beside Syncthing |

`cargo test --release --workspace` checks everything in about two minutes.
