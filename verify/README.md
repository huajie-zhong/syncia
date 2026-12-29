# Automatic search for counterexamples

A judge that knows the whole history watches the sync protocol run on simulated disks, and several searches try to make it lose something. This is a verification prototype, not the app.

**State on 29 December: not clean yet.** The specification passes up to its limit. The Rust protocol still loses against the random searches about once in several million runs, always with two or more faults close together. Findings not judged yet are in `open/`; when they are, they move to `cases/`.

## Use

| Command (in `verify/`) | Time | What it does |
|---|---|---|
| `cargo run --release -- quick` | 15–30 s | all kept counterexamples, 1 million random runs, every order of events in two themes |
| `sh tla/check.sh` | 40 s | the TLA+ specification with 2 saves and 2 faults, and three rules switched off that must be missed |
| `cargo run --release -- deep 28800` | overnight | every order in six themes, then new random runs until the time is over |
| `cargo run --release --example second -- correct 20000000 <seed>` | 10–15 min | the same protocol, searched by Proptest |
| `cargo run --release -- mutants` | ~20 min | looks for every planted mistake again |
| `sh tla/check.sh large` | ~15 min | 3 saves and 3 faults |
| `cargo mutants --file src/protocol.rs -j 4` | 7 min | 327 automatic changes to the code |
| `cargo run --release -- replay cases/count-1.txt count` | instant | shows one counterexample step by step |

GitHub runs the first two on every push that touches `verify/`, and the rest weekly or by hand (weekly only once the workflow is on the default branch). The overnight run is meant for a laptop: on GitHub it would use up the free minutes.

A finding on the correct protocol is made small and saved in `cases/`. Every case must pass on the correct protocol and must still catch its mistake, so it is a regression test from then on. Same seed, same runs.

## Parts

- **`oracle.rs`, the judge.** Every save, deletion and decision is a version with its own number, its parents, and who has seen it, kept for ever. It judges from the visible files alone and never uses checkpoints, records or packs. The protocol carries the version's tag along, but the number is private to the judge.
- **`sim.rs`, the world.** Two disks with a write cache, databases with unflushed commits, a network, people who save at any moment, disk images from any earlier moment. Before each of the ~40 operations of a sync there can be a broken link, a power cut (which part of the cache survived is chosen, writes can be torn), or a save.
- **`protocol.rs`**: the rules of `design/spec/consistency.md` as code.
- **`hunt.rs`**: random runs and shrinking. **`explore.rs`**: every order of events, breadth first.
- **`tla/Syncia.tla`**: agreement, checkpoints, lost answers, decisions, restores and shortened lists for one file. Safety: nothing is replaced by something that was not made from it, unless a person chose so. Liveness: once saves and faults stop, both are equal or a question is open.
- **`mutations.rs`**: mistakes that can be switched on by name.

## Tools compared

Same protocol, same mistakes, on the same machine (4 cores). "Counter bug": comparing the number of synchronizations.

| Tool | Result | Decision |
|---|---|---|
| TLC 1.7.4 | counter bug in 11–20 s; two holes the Rust search had not reached (`local`, `count`); 3 saves and 3 faults completely in 13 min | used for the specification |
| Apalache 0.52.2 | after 170 s at step 4 of the 8–9 the counter bug needs | not used. The types are in the file. It could prove an invariant for any number of events, if somebody finds one |
| Stateright 0.31 | counter bug in 86 s, one thread; my breadth-first search 8 s, as it stops at the first bad state | not used |
| Proptest 1.12 | same speed per run. Of 27 mistakes, 300,000 runs each, it found 15; `hunt.rs` 18, mostly 5–20 times sooner, because each run uses only some kinds of faults. But Proptest alone found `decided` | kept as a second search |
| cargo-mutants 27.1 | changes the code by itself | used |
| turmoil 0.7, madsim 0.2, loom, shuttle | read, not run. They simulate the network and clock of async code, or threads; turmoil's docs say that rename durability is not covered, and that is where most gaps were | look again when there is async or threaded code |

## Mistakes made on purpose

**49 entries by hand** (`mutations.rs`). Of the first 46, 36 were found by a fresh search within 3 million runs each. The other 10:

| Not found | Why |
|---|---|
| `count`, `decided`, `teach`, `open+teach` | Real holes that the random search reaches rarely or never. TLC found the first, Proptest the second, runs of 10 to 20 million the others; a kept case catches each now |
| `open` | A second rule stops the damage: learned deletions are flushed at once |
| `reuse`, `trust` | A second check stops the damage. With both checks off, `count+trust` and `reuse+trust` are found |
| `choice`, `choice+trust` | The next sync makes a checkpoint anyway; until then the result is the decision or a card |
| `putback` | Found once by an earlier version. Since recovery records every durable batch, no way to it is known |

**327 by cargo-mutants** (before the last five rules were added), of which 35 do not compile. The 2-second tests catch 259 of 292, a search of 2 million runs 9 more. The remaining 24:

| Number | What they change | Meaning |
|---|---|---|
| 9 | only more questions, code of planted mistakes, or a check that is done again later | harmless |
| 4 | the `putback` rule | see above |
| 4 | what a card stores, or where a refused version goes at first | the next sync or the release corrects it |
| 2 | the shared memory of deleted files, in rare places | checked by the TLA+ specification |
| 5 | details of recovery: torn files in a slot, a deletion while recovery runs, refused items | **a real coverage gap:** the search does not reach them often enough |

## What a clean result means

| Claim | Status |
|---|---|
| Any claim for unlimited events | **Not proven.** Nothing here is a proof |
| Agreement, checkpoints, decisions, lost answers, restores, pruning: no silent loss | **Checked completely up to a limit:** one file, 3 saves or decisions, 3 faults, 35,965,108 states |
| It comes to rest | **Checked completely up to a limit:** 2 saves, 2 faults, 87,840 states |
| Power cuts, races and restores at each operation | **Checked completely up to a limit:** one file, 3–8 events per theme, a few cache outcomes |
| Longer mixtures, two files | **Tested:** random runs of up to 12 events |
| Real NTFS and ext4 behave like the simulated disk | **Tested** separately with real power cuts in virtual machines (`tools/powercut`) |
| Folders, renames, worktrees, history size, large files, access rights | **Not covered here.** Small Python models exist in `tools/model` |

## Assumptions

1. What a flush reported as done survives a power cut. Renames and removals are applied in order; a cut keeps a first part of them.
2. The database loses only its last commits, and never keeps half of one.
3. Checkpoint numbers never repeat, also after a restore.
4. Rename-if-free is one indivisible step.
5. A changed file is seen as changed. `tools/watch` shows the known exception, writes through a memory mapping.
6. A restore brings back a whole disk, not single files of Syncia's folder.
7. Two laptops, one connection at a time, no attacker.

What nobody could tell, and what the judge therefore accepts:
- an old text saved again, or a file deleted that Syncia never saw, while Syncia was not running after a crash or restore;
- a file created and deleted within the gap of one swap;
- a save that was torn by the power cut before it was flushed.

After a restore, lost records or pruning, in one case of a second power cut during recovery, and from the third power cut on, the judge also accepts questions that were not strictly needed.

## From here to the app

The core of Syncia is a library without threads, clock or direct access to files. It gets four interfaces, and the app and this simulator each implement them:

- `Disk`: read, write, rename-if-free, remove, list, flush, identity and times of a file;
- `Store`: commit and flush the database and the packs;
- `Link`: send and receive, either may fail;
- `Clock`: time and random numbers.

Each call is one operation at which the simulator can cut the power, break the link, or let another program save. So the code that ships is the code that is searched, and `protocol.rs` is replaced by it. Two things stay outside: that the real implementation of `Disk` does what the simulated one promises (the power-cut VMs test that), and threads, which exist only around the core.
