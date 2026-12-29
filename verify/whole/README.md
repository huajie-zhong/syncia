# The whole program on two simulated laptops

`verify/` checks the core alone. This runs the code that ships for folders, files, the watcher, the records and the course of a sync (`local/`, `app/src/folder.rs`), as the Windows program and as the Linux program, on simulated computers. Nothing in it depends on the real time, disk or network, so every run can be repeated.

| Command | What it does |
|---|---|
| `cargo run --release -p whole -- cases` | all kept cases, 1 s |
| `cargo run --release -p whole -- random 60 [seed]` | random cases on all processors, about 200 a second. What goes wrong is made small and saved in the folder for temporary files |
| `TALK=1 cargo run --release -p whole -- case <file>` | one case, step by step. `CALLS=1`: also every call to the system |
| `python3 verify/whole/mistakes.py [seconds]` | puts real mistakes back in, one at a time, and says how long the search needs to find each |

## How it works

- `local/src/os.rs` names everything that Syncia asks of the system. The packages `verify/linux` and `verify/windows` compile the same sources a second time with `verify/os` in its place. A call that is missing there does not compile. SQLite runs unchanged on simulated files.
- **`verify/os/src/kernel.rs`** is the computer: files, folders, open handles with sharing, leases, rights, a full disk, change reports that come late or overflow, and what is on the disk itself. A power cut keeps any beginning of the journal and any of the blocks that were not flushed.
- **`world.rs`**: before each call of the programs anything may happen: a person or a program saves, moves, deletes, holds a file open; a call fails; the program ends; the power goes; the connection breaks; the folder is gone or another one.
- **`judge.rs`**: every save has a text of its own. At the end, when all works again and there was time, no save may be lost, both laptops must show the same and the right version, a question needs a reason and an answer must end it, and Syncia must do almost nothing in the hours after that.

## Limits

What the simulated systems do is what was measured or documented about the real ones. Where that is wrong or missing, so is this. Not in it yet: the threads and sockets (`daemon.rs`, `link.rs`), sleep, clock changes, links and programs among the files, other owners.
