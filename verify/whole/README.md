# The whole program on two simulated laptops

`verify/` checks the core alone. This runs the code that ships for folders, files, the watcher, the records, the course of a sync and every decision about the connection (`local/`, `app/src/folder.rs`, `app/src/hub.rs`), as the Windows program and as the Linux program, on simulated computers. Nothing in it depends on the real time, disk or network, so every run can be repeated.

| Command | What it does |
|---|---|
| `cargo run --release -p whole -- cases` | all kept cases, 1 s. Each once showed a mistake, real or planted |
| `cargo run --release -p whole -- random 60 [seed]` | random cases on all processors, about 200 a second. What goes wrong is made small and saved in the folder for temporary files |
| `cargo run --release -p whole -- every` | nine small stories on two Windows and on two Linux laptops, and before every single call of each: the call fails, the program ends, or the power fails in one of six ways; also a power cut after a failed call, a crash or an orderly end. 87,000 cases, 4 min. `every 0/2`: the first half, for several machines |
| `cargo run --release -p whole -- near [most]` | every kept case again, with each of its steps up to 60 calls earlier or later. 6,000 cases, 12 s |
| `… -- twice 120 [seed]` | one of the cases of `every`, and a second fault soon after the first, most of the time in the repair |
| `… -- others` | the same stories, and before every call one of 18 things that a person, a program, the clock or the network does. 145,000 cases, 6 min. Also in parts |
| `… -- repos 60 [seed]` | random cases with git repositories: commits, branches, merges and the like, by a small simulated git that locks and writes as the real one does |
| `… -- trees 60 [seed]` | the same with a worktree beside the repository |
| `… -- commits 0/40 540` | what `every` does, for eight small stories with a repository: a first commit, a branch, commits on both, a deleted repository, a worktree. 532,000 cases, which take hours, so this runs one part of 40. Each push runs another part, and all of them run weekly |
| `… -- alike 60 [seed]` | `every` and `others` leave out 465,000 cases that cannot differ from one they run: a person's save matters again only once Syncia looked at the folder, a power cut only if the disk after it is another one. This compares pairs of them, call by call |
| `TALK=1 cargo run --release -p whole -- case <file>` | one case, step by step. `CALLS=1`: also every call to the system |
| `python3 verify/whole/mistakes.py [seconds]` | puts 78 real mistakes back in, one at a time. Most are shown by a kept case at once; for the others, how long the search needs |

## How it works

- `local/src/os.rs` names everything that Syncia asks of the system. The packages `verify/linux` and `verify/windows` compile the same sources a second time with `verify/os` in its place. A call that is missing there does not compile. SQLite runs unchanged on simulated files.
- **`verify/os/src/kernel.rs`** is the computer: files, folders, open handles with sharing, leases, rights, a full disk, change reports that come late or overflow, and what is on the disk itself. A power cut keeps any beginning of the journal and any of the blocks that were not flushed.
- **`world.rs`**: before each call of the programs anything may happen: a person or a program saves, moves, deletes, holds a file open; a call fails; the program ends; the power goes; the connection breaks; the folder is gone or another one.
- **`net.rs`** is the network: slow, cut with or without a word, without broadcasts, behind a firewall, with a new address; and a laptop can sleep. On Linux the program's clock then stands still, on Windows it does not.
- **`git.rs`** is git: commands that take steps like any program, and what the judge knows about repositories: nothing committed or saved may be lost, git must work with what is there, and no lock may be left.
- **`judge.rs`**: every save has a text of its own. At the end, when all works again and there was time, no save may be lost, both laptops must show the same and the right version, a question needs a reason and an answer must end it, and Syncia must do almost nothing in the hours after that.

## Limits

What the simulated systems do is what was measured or documented about the real ones. Where that is wrong or missing, so is this. `verify/same` compares files, folders, sharing and names with real systems. Not in it: the threads, sockets and encryption around the decisions (`daemon.rs`, `link.rs`; tests with real programs).
