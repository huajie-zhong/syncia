# Automatic search for counterexamples

A judge that knows the whole history watches the sync protocol run on simulated disks, and several searches try to make it lose something. This is a verification prototype, not the app.

**State on 29 December.** The specification and the Rust protocol pass everything here. The last guided searches ran 8 CPU minutes without a finding; before that they needed about 2 CPU minutes per finding. One assumption (number 1 below) is not true on Windows without a second flush; that is being tested with real power cuts.

## Use

| Command (in `verify/`) | Time | What it does |
|---|---|---|
| `cargo test --release` | 5 s | kept cases, 60,000 random runs, every order of events, both guided searches with a fixed number of runs |
| `cargo run --release -- quick` | 25 s | the same without the guided searches, but 1 million random runs and more orders |
| `cargo run --release -- guided snapshot 60` (or `feedback`) | as given | the guided searches on the correct protocol, starting from the kept cases |
| `cargo run --release -- mutants 12` | 2 min | looks for every planted mistake again, up to 12 s each |
| `cargo run --release -- bench heldout 8 5` | 15 min | the four searches against each other |
| `cargo run --release -- effective` | 10 s | how many planned faults really happen |
| `cargo run --release -- stages <mistake>` | 20 s | how often a mistake is reached, activated, spreads and is noticed |
| `cargo run --release -- replay cases/count-1.txt count` | instant | shows one counterexample step by step |
| `cargo mutants --file src/protocol.rs -j 3 -- --release` | 25 min | 314 automatic changes to the code |
| `sh tla/check.sh` | 40 s | the TLA+ specification with 2 saves and 2 faults, and three rules switched off that must be missed |
| `sh tla/check.sh large` | 15 min | 3 saves and 3 faults |
| `cargo run --release -- deep 28800` | overnight | every order in six themes, then the old random search. A baseline, not a milestone |
| `cargo run --release --example second -- correct 20000000 <seed>` | 10–15 min | the same protocol, searched by Proptest |

GitHub runs the tests, `quick` and the small specification on every push that touches `verify/`, and the rest weekly or by hand (weekly only once the workflow is on the default branch). The overnight run is meant for a laptop: on GitHub it would use up the free minutes.

A finding on the correct protocol is made small, without turning into a different kind of failure, and saved in `cases/`. Every case must pass on the correct protocol and must still catch its mistake, so it is a regression test from then on. Same seed, same runs.

## Parts

- **`oracle.rs`, the judge.** Every save, deletion and decision is a version with its own number, its parents, and who has seen it, kept for ever. It judges from the visible files alone and never uses checkpoints, records or packs. The protocol carries the version's tag along, but the number is private to the judge.
- **`sim.rs`, the world.** Two disks with a write cache, databases with unflushed commits, a network, people who save at any moment, disk images from any earlier moment. Before each of the ~40 operations of a sync there can be a broken link, a power cut (which part of the cache survived is chosen, writes can be torn), the end of the program alone, or a save.
- **`protocol.rs`**: the rules of `design/spec/consistency.md` as code.
- **`guide.rs`**: the guided searches, see below. **`hunt.rs`**: the old random search, unchanged as a baseline, and shrinking. **`explore.rs`**: every order of events, breadth first.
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

## The searches

| | Old random search | Places taken from the real run |
|---|---|---|
| Planned faults inside a sync that happened | 17% | 87% |
| Restores that had an image to restore | 21% | 100% |

- **`aimed`** only plans what can happen: a place that the sync reaches, an image that exists, a card that is open.
- **`feedback`** keeps event lists that passed something new and changes them. "New" means a pair of code places, or a relation between files, records and batches ("newer than the other laptop's", "batch durable but not recorded"). Never version numbers or history.
- **`snapshot`** continues from kept copies of such worlds, rare ones first. The events since the start are kept, so every finding replays from the beginning.

**Benchmark** on the protocol before the simplification: 40 mistakes that were not used for tuning, 5 seeds, 8 s on one thread each. A finding counts only if the correct protocol passes the same events. Median times for a few that differ:

| | random | aimed | feedback | snapshot |
|---|---|---|---|---|
| found, of 200 | 95 | 102 | 109 | **120** |
| the 24 mistakes that random search finds in at most 2 of 5 runs, of 120 | 6 | 12 | 21 | **30** |
| `order` | – | – | 2.3 s | 7.0 s |
| `unsaid` | – | 3.3 s | 4.8 s | 3.4 s |
| `merge` | – | 7.2 s | – | 3.0 s |
| `out` | – | – | 5.4 s | – |

–: found in fewer than 3 of 5 runs. The easy half is found by all four within a second or two.

**On the simpler protocol the advantage is small:** 30 mistakes, 5 seeds, 5 s: 85, 88, 92 and 96 of 150. Five of those come from `stopped`, a fault the random search cannot make; without it 85, 83, 87 and 91 of 145. Fewer deep states are left, and what remains rare is rare for all four. Eight are missed by every search from an empty start; only their kept cases guard against them, and TLA+ for some.

## Mistakes made on purpose

**47 by hand** (`mutations.rs`). Starting from the kept cases, 42 of 46 are found within 12 s each. Many kept cases already come close to their mistake, so this is a regression check, not a measure of the search; the benchmark is that. `SURVIVE` says why the other four are missed.

**314 by cargo-mutants**, of which 42 do not compile. The 4-second tests catch 243 of 272, 20 s of guided search per change 17 more. The other 12, read one by one:

| Number | What they change | Meaning |
|---|---|---|
| 4 | code of planted mistakes, or a starting value that the first look repeats | no effect |
| 4 | what is sent, refused or recorded, where a second check decides the same later | harmless |
| 1 | an offer is also void when the records do not fit | harmless; then the offer is not used anyway |
| 1 | `again`: recovery finishes a batch that was already released | harmless: finishing twice changes nothing |
| 1 | `aside`: a refused file stays in its slot | harmless: it goes to history from there |
| 1 | `stopped`: an unfinished batch is recorded without finishing it, if only the program ended | **a real gap: the simulator could not end the program alone.** Now it can, and the searches then found three holes in the protocol |

| Recovery gap | Search, 20 s | Runs | Reached | Activated | Spread | Noticed |
|---|---|---|---|---|---|---|
| `stopped` | random | 614,539 | 100 | 100 | 15 | 0 |
| | directed | 151,413 | 76,606 | 76,606 | 46,200 | 17,890 |
| `again` | random | 640,649 | 11,918 | 1,192 | 75 | 0 |
| | directed | 118,172 | 60,617 | 59,267 | 1,330 | 0 |
| `aside` | random | 659,684 | 436 | 436 | 90 | 0 |
| | directed | 132,576 | 68,109 | 68,109 | 82 | 0 |

The five gaps of the protocol before are gone with their code.

## Fewer rules

Most findings came from recovery, which guessed from leftover files what had happened. It now finishes only what is certain and doubts everything else, and there is never more than one unfinished batch. 15 special rules went, recovery is a third shorter, and 92 of the 93 cases kept until then passed at once.

## What a clean result means

| Claim | Status |
|---|---|
| Any claim for unlimited events | **Not proven.** Nothing here is a proof |
| Agreement, checkpoints, decisions, lost answers, restores, pruning: no silent loss | **Checked completely up to a limit:** one file, 3 saves or decisions, 3 faults, 35,965,108 states |
| It comes to rest | **Checked completely up to a limit:** 2 saves, 2 faults, 87,840 states |
| Power cuts, races and restores at each operation | **Checked completely up to a limit:** one file, 3–8 events per theme, a few cache outcomes |
| Longer mixtures, two files | **Tested:** random and guided runs of up to 16 events |
| Real NTFS and ext4 behave like the simulated disk | **Tested** separately with real power cuts in virtual machines (`tools/powercut`) |
| Folders, renames, worktrees, history size, large files, access rights | **Not covered here.** Small Python models exist in `tools/model` |

## Assumptions

1. What a flush reported as done survives a power cut. **NTFS broke this in 2 of 48 cuts,** both with an earlier write torn and a later one kept: it copies its newest journal pages once more, and if that copy tears, renames confirmed before are gone. `tools/powercut` tests a second flush after a few unimportant renames. Renames and removals are applied in order; a cut keeps a first part of them.
2. The database loses only its last commits, and never keeps half of one.
3. Checkpoint numbers never repeat, also after a restore.
4. Rename-if-free is one indivisible step.
5. A changed file is seen as changed. `tools/watch` shows the known exception, writes through a memory mapping.
6. A restore brings back a whole disk, not single files of Syncia's folder.
7. Two laptops, one connection at a time, no attacker.

What nobody could tell, and what the judge therefore accepts:
- an old text saved again, or a file deleted that Syncia never saw, while Syncia was not running after a crash or restore;
- a file created and deleted within the gap of one swap;
- a save that was torn by the power cut before it was flushed;
- a file that comes back after old disk images took both laptops to before they had compared it.

After a restore, lost records or pruning, in one case of a second power cut during recovery, and from the third power cut on, the judge also accepts questions that were not strictly needed.

## From here to the app

The core of Syncia is a library without threads, clock or direct access to files. It gets four interfaces, and the app and this simulator each implement them:

- `Disk`: read, write, rename-if-free, remove, list, flush, identity and times of a file;
- `Store`: commit and flush the database and the packs;
- `Link`: send and receive, either may fail;
- `Clock`: time and random numbers.

Each call is one operation at which the simulator can cut the power, break the link, or let another program save. So the code that ships is the code that is searched, and `protocol.rs` is replaced by it. Two things stay outside: that the real implementation of `Disk` does what the simulated one promises (the power-cut VMs test that), and threads, which exist only around the core.
