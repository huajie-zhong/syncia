# The whole program on two simulated laptops

`verify/` checks the core alone. This runs the code that ships for folders, files, the watcher, the records, the course of a sync and every decision about the connection (`local/`, `app/src/folder.rs`, `app/src/hub.rs`), as the Windows program and as the Linux program, on simulated computers. Nothing in it depends on the real time, disk or network, so every run can be repeated.

| Command | What it does |
|---|---|
| `cargo run --release -p whole -- cases` | all kept cases, 1 s |
| `cargo run --release -p whole -- random 60 [seed]` | random cases on all processors, about 200 a second. What goes wrong is made small and saved in the folder for temporary files |
| `cargo run --release -p whole -- every` | nine small stories, and before every single call of each: the call fails, the program ends, or the power fails in one of six ways; also a power cut after a failed call, a crash or an orderly end. 235,000 cases |
| `… -- twice 120 [seed]` | one of the cases of `every`, and a second fault soon after the first, most of the time in the repair |
| `… -- others` | the same stories, and before every call one of 17 things that a person, a program, the clock or the network does. 900,000 cases |
| `TALK=1 cargo run --release -p whole -- case <file>` | one case, step by step. `CALLS=1`: also every call to the system |
| `python3 verify/whole/mistakes.py [seconds]` | puts real mistakes back in, one at a time, and says how long the search needs to find each |

## How it works

- `local/src/os.rs` names everything that Syncia asks of the system. The packages `verify/linux` and `verify/windows` compile the same sources a second time with `verify/os` in its place. A call that is missing there does not compile. SQLite runs unchanged on simulated files.
- **`verify/os/src/kernel.rs`** is the computer: files, folders, open handles with sharing, leases, rights, a full disk, change reports that come late or overflow, and what is on the disk itself. A power cut keeps any beginning of the journal and any of the blocks that were not flushed.
- **`world.rs`**: before each call of the programs anything may happen: a person or a program saves, moves, deletes, holds a file open; a call fails; the program ends; the power goes; the connection breaks; the folder is gone or another one.
- **`net.rs`** is the network: slow, cut with or without a word, without broadcasts, behind a firewall, with a new address; and a laptop can sleep. On Linux the program's clock then stands still, on Windows it does not.
- **`judge.rs`**: every save has a text of its own. At the end, when all works again and there was time, no save may be lost, both laptops must show the same and the right version, a question needs a reason and an answer must end it, and Syncia must do almost nothing in the hours after that.

## Limits

What the simulated systems do is what was measured or documented about the real ones. Where that is wrong or missing, so is this. `verify/same` compares files, folders, sharing and names with real systems. Not in it: the threads, sockets and encryption around the decisions (`daemon.rs`, `link.rs`; tests with real programs), links and programs among the files, names that differ only in case, other owners.
