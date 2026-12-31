# Automatic search for counterexamples

A judge that knows the whole history watches Syncia's core (`core/`, the code that ships) run on two simulated laptops, and several searches try to make it lose something.

**State on 29 December, evening.** The core replaced the prototype `protocol.rs`. It passes everything here for ordinary files. The last 2.8 million guided and 1 million random runs found nothing, nor did 1.1 million runs with one fault at every step. Not in the core yet: big files in chunks, git repositories, I/O errors such as a full disk. The tables under *Tools compared*, *Benchmark* and *cargo-mutants* are from the prototype.

The whole program, with its files, watcher and records, is checked in [`whole/`](whole/README.md).

The core is only as good as the answers it gets. [`calls/`](calls/src/main.rs) checks those: `local/` runs through every operation that the core asks for, in 35 situations of one file and the folders above it, with every system error at every single call, and with every such change right before every single call. It looks at the simulated computer itself and not at the answer. `cargo run --release -p calls` does all of it in a minute, because that list ends. It rests on one thing that no code can check: when the system says that a name is missing or taken, that is so.

**What is proved, on which assumptions, and what is left out: [PROOF.md](PROOF.md).** `sh proof/all.sh` runs those proofs.

## Use

| Command (in `verify/`) | Time | What it does |
|---|---|---|
| `cargo test --release` | 12 s | kept cases, 60,000 random runs, every order of events, one fault at every step, both guided searches with a fixed number of runs |
| `cargo run --release -- sweep [mistakes]` | 32 s | one fault at every step of a sync, in 33 situations, each continued in 13 ways |
| `cargo run --release -- quick` | 25 s | the same without the guided searches, but 1 million random runs and more orders |
| `cargo run --release -- guided snapshot 60` (or `feedback`) | as given | the guided searches on the correct protocol, starting from the kept cases |
| `cargo run --release -- mutants 12` | 2 min | looks for every planted mistake again, up to 12 s each |
| `cargo run --release -- bench heldout 8 5` | 15 min | the four searches against each other |
| `cargo run --release -- effective` | 10 s | how many planned faults really happen |
| `TRACE=1 cargo run --release -- replay "<events>"` (or a file, and a mistake) | instant | shows one counterexample: every step with its line in the core, every message, the records |
| `cargo run --release -- refit <case files>` | minutes | moves the faults of a kept case when the steps of the core have changed |
| `cargo mutants --package syncia-core -j 2 --shard 0/8 --timeout 240 -- --release --package verify --test quick` | 1 h for each of 8 parts | automatic changes to the core |
| `sh tla/check.sh` | 40 s | the TLA+ specification with 2 saves and 2 faults, and five rules switched off that must be missed |
| `sh tla/check.sh large` | 15 min | 3 saves and 3 faults |
| `cargo run --release -- pairs correct 60` | as given | every earlier state of one laptop synchronizes with every earlier state of the other, 70,000 pairs a second |
| `sh proof/check.sh` | 2 min | two proofs for any number of events, five rules switched off that they need, and every step of the core in 60,000 runs compared with the rules. Needs `pip install z3-solver` |
| `sh proof/verus.sh` | 10 s, the first time 7 min | proves the marked parts of the code that ships: that flushing misses nothing, for any number of files, runs and power cuts, on Linux (`proof/files.rs`) and on Windows, except what is in a file that nobody can open for writing just then (`proof/windows.rs`), and that messages arrive as they were sent, whatever their number and length (`proof/frames.rs`). `broken`: 29 mistakes put into it, each must break the proof |
| `verify closed calm` | 7 s | every state that one file on two laptops can get into, with the core that ships: over when nothing new comes, so it holds for any number of rounds. Saves, deletions, answers and broken connections, at most one from one round to the next. From each state one round that nothing disturbs is enough, and never do both wait for each other. `FORGET=1`: the list of old versions is emptied. `GAP=1 LOSE=0`: the leader loses its records. `OPEN=0`: a program on the leader keeps the file open, saves into it wherever Syncia moved it, and Syncia may overlook that once; with `SAVES=1`, edits on the other laptop only, it comes to an end after 2 min. While a question names such a save there is no further one. `GAP=1 OLD=0`: the leader's disk goes back to any earlier state; more than 30 million states, not known to come to an end, every week. 1 instead of 0: the follower |
| `STEPS=1 verify closed calm > steps.txt && python3 proof/compare.py steps.txt` | 12 s | every step that the core can take there is one of the rules that `proof/prove.py` proves |
| `OTHERS=1 NOANSWER=1 verify closed calm` | 2 min | the same file among any number of others. What the core learns about those is any answer that is possible, new each time, so it does not matter how many there are and what happens to them. Answers to questions are left out |
| `NOANSWER=1 STEPS=1 verify closed stop > steps.txt && python3 proof/compare.py steps.txt` | 7 min | the same when the leader's program may end before any call; `stop1`: the follower's |
| `NOANSWER=1 verify closed stop` | 1 min | one file, and the leader's program may end before any call. `stop1`: the follower's, 2 min. With answers to questions too many states for a push (15 million and more) |
| `GAP=1 SAVES=0 NOANSWER=1 verify closed cut` | 8 min | one file, edits on the leader, and its power may go before any call, also in a sync with an edit in it. `GAP=1`: one sync without a fault comes after each one with a fault. `SAVES=1` with `cut1`: the same for the follower, 2 min. Without `SAVES`, edits on both: every week, more than 15 million states and not known to come to an end. `STEPS=1` compares the steps with the rules here too: 9,923 so far, all among them, not finished. `damage`: with damaged contents, `during`: with saves at any moment |
| `verify any same > steps.txt && python3 proof/compare.py steps.txt` | up to 5 min each | **several faults together, in any order and number.** It does not go from state to state, which never ends with several faults. It starts from every pair of records that the proved rules allow, whichever faults led there, and lets the core take one synchronization from there: every step must be a rule, and what is left must be one of these pairs again. So it holds for any number of faults and steps. `same`: both know the same last checkpoint. `other`: another one, or records that were lost. `answers`: an answer that was lost. `starts`: the program starts after a stop, a power cut or with a damaged file. `edits`: a save between any two messages. `decisions`: an answer of a person there. `others`: any number of other files. `both`: saves among other files. `lands`: a batch arrives, and the power goes or the program ends at any moment and any number of times, with saves in between; 10 min, so every week, and with `NOSTOP=1`, power cuts only, on every push. After the program has ended it does not end again before all that it did is on the disk. `NOSTOP=1 … elsewhere`: the same for a batch about another file. It says nothing about needless questions (`closed` does), nor about these two in the moment of landing, for which nothing new came for minutes but which did not end: a save (`DURING=1`) and damaged files (`DAMAGE=1`); `SECS` limits them. Of the kinds of steps in 8,000 runs of `follow` 97% are in here, so that random search stays for the rest. The mistakes `cardlost` and `doubt` break this proof |
| `cargo run --release -- deep 28800` | overnight | every order in six themes, then the old random search. A baseline, not a milestone |
| `cargo run --release --example second -- correct 20000000 <seed>` | 10–15 min | the same protocol, searched by Proptest |

GitHub runs all that can be tried one by one on every push, in parallel jobs (`.github/workflows/verify.yml`): the tests, `quick`, the small specification, the proofs, `verify/whole` with every fault before every call, and Linux power cuts. The long random searches and the planted mistakes run weekly or by hand.

A finding on the correct protocol is made small, without turning into a different kind of failure, and saved in `cases/`. Every case must pass on the correct protocol and must still catch its mistake, so it is a regression test from then on. Same seed, same runs.

## Parts

- **`oracle.rs`, the judge.** Every save, deletion and decision is a version with its own number, its parents, and who has seen it, kept for ever. It judges from the visible files alone and never uses checkpoints, records or packs. The protocol carries the version's tag along, but the number is private to the judge.
- **`sim.rs`, the world.** Two disks with a write cache that can lose what was flushed only once, databases with unflushed commits, a network, people who save at any moment, disk images from any earlier moment. Before each of the 10 to 100 steps of a sync there can be a broken link, a power cut (which part of the cache survived is chosen, writes can be torn), the end of the program alone, or a save.
- **`lap.rs`**: what the core sees of that world: one laptop, as an implementation of the core's `Disk`, `Store` and `Env`. Each call is a step at which anything may happen.
- **`sweep.rs`**: one fault at every step.
- **`guide.rs`**: the guided searches, see below. **`hunt.rs`**: the old random search, unchanged as a baseline, and shrinking. **`explore.rs`**: every order of events, breadth first.
- **`tla/Syncia.tla`**: agreement, checkpoints, lost answers, decisions, restores and shortened lists for one file. Safety: nothing is replaced by something that was not made from it, unless a person chose so. Liveness: once saves and faults stop, both are equal or a question is open.
- **`pairs.rs`**: old disk images are the cheapest way to put two states together that nobody thought of.
- **`hostile.rs`**: the real core in a world without a list of accidents. Before every call it may save, delete, open files, end programs, cut the power, put an old disk back or repeat messages, and each answer may be anything that `TRUST` allows. It writes its own stories. `verify hostile - correct 1 5000000` searches; `verify hostile <name>` also breaks that guarantee and shows what goes wrong. Its judge knows only three sentences: no save disappears without a word, nothing deleted comes back, no question without a reason. It notices only 18 of 48 planted mistakes in 25 s each, so it adds to the other searches and does not replace them. Accepted: a save in the moment when recovery moves a damaged file aside, if recovery is interrupted right then, is in history without a word; and of two opposite answers one can win if the connection broke before.
- **`proof/`** and `follow.rs`: the steps of the core for one file as rules (`rules.py`), proved with Z3 for any number of steps: no text is replaced or removed silently, and a deleted file stays deleted. `compare.py` checks that every step the core takes in the simulator is one of these rules. Not covered: damaged contents, a folder that comes back empty.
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

**60 by hand** (`planted("name")` in the core, a few in the simulator; listed in `mutations.rs`). 52 have a kept case that catches them. The search that starts from the kept cases finds 50 again within 5 s each. Of the other 8, `trust` is harmless; `setback`, `again`, `decided`, `stale`, `asked`, `unflushed` and `quietly` were never found on the core. Either another rule covers them or they need more than was tried, so nothing here proves that those rules are needed.

**383 by cargo-mutants** on the prototype, in the version with late saves, of which 58 do not compile. The quick tests notice 285 of 325, 20 s of guided search per change 10 more. The other 30, read one by one:

| Number | What they change | Meaning |
|---|---|---|
| 7 | code of planted mistakes, a counter nothing uses, or what only the judge is told | no effect |
| 10 | what is refused, recorded or prepared, where a second check decides the same later | harmless |
| 3 | a flush or a leftover that a rare planted mistake already covers (`unflushed`, `spare`) | rare |
| 3 | which lost version a card names after a power cut | rare (`setback`) |
| 2 | shortening the list of versions | harmless: it is only shortened later |
| 5 | recovery no longer repairs a damaged or half-landed file by itself, but asks | **a real gap: no test minded a needless question here.** Now `a_cut_alone_asks_nothing` and `a_second_cut_asks_nothing` try 88,000 cuts. They found that the new rule for late saves asked about every file it had just repaired |

In the round before, `stopped` had shown that the simulator could not end the program alone.

## Fewer rules

Most findings came from recovery, which guessed from leftover files what had happened. It now finishes only what is certain and doubts everything else, and there is never more than one unfinished batch. 17 special rules went (the last two because 170 s of search never missed them; one of them is also in the TLA+ specification, and none of its 46.7 million states missed it), recovery is a third shorter, and 92 of the 93 cases kept until then passed at once.

## What a clean result means

| Claim | Status |
|---|---|
| Any claim for unlimited events | **Not proven.** Nothing here is a proof |
| Agreement, checkpoints, decisions, lost answers, restores, pruning, power cuts, files in use: no silent loss | **Checked completely up to a limit:** one file, 3 saves or decisions, 3 faults, 46,701,920 states |
| It comes to rest | **Checked completely up to a limit:** 2 saves, 2 faults, 108,294 states |
| Power cuts, races and restores at each operation | **Checked completely up to a limit:** one file, 3–8 events per theme, a few cache outcomes |
| Longer mixtures, two files | **Tested:** random and guided runs of up to 16 events |
| Real NTFS and ext4 behave like the simulated disk | **Tested** separately with real power cuts in virtual machines (`tools/powercut`); it did not hold at first, see below. Real SSDs are not tested |
| Folders, renames, worktrees, history size, large files, access rights | **Not covered here.** Small Python models exist in `tools/model` |

## Assumptions, against what was measured

On 29 December real power cuts in a VM found a failure that everything here had missed. The simulated disk believed each confirmed flush, so no search could have found it. After that every assumption was compared with the measurements.

| Assumption | Measured | Simulator |
|---|---|---|
| A confirmed flush survives a power cut | NTFS lost renames confirmed once in 2 of 48 cuts; with a second flush, 0 of 360 | **changed:** only the next flush makes it sure. The guided searches then found the failure themselves, 5 of 5 times in under 0.1 s |
| The same for the database | not seen to fail, not measured on purpose | **changed:** it can lose its last flush. SQLite counts on one flush when it moves its log into the database, so Syncia does that itself, between two hardened flushes |
| A file can always be moved | refused while some programs have it open | **changed:** a file can be in use for a whole sync |
| Damage can be recognised | about 1 in 5 of the damaged files looked normal | **changed:** half of it looks normal |
| A folder does not lose its files | 2 to 3 of 720 cuts came back with an empty or broken folder | **changed:** all files of one laptop can be gone |
| Only power cuts interrupt a batch | a program can crash or be ended | **changed** |
| Renames are kept in order, a cut keeps a first part | agrees with the cuts so far | as before |
| A changed file is seen as changed | true but for memory-mapped writes, which nothing shows | not simulated: a stated limit |
| Reading a file gives one state of it | 116 mixtures in 453 snapshots with the first rule, 0 in 416 with the present one | **changed:** a file can change between comparing and sending (`body`); the reading itself: `tools/snapshot` |
| A program saves in one step | many write in place; one that opened the file before a landing can write into the old one | **changed:** a program can open a file at any moment and save into it later, wherever it is by then. A half-finished save is a version like any other: Syncia may send it, and the whole one follows |
| A restore brings back a whole disk | not measured; single files that a person restores are ordinary saves | as before |
| One connection at a time | two VMs, also frozen and cut off | **changed:** the last unread message of a connection can arrive at any step of a later one (`session`) |
| The clock | NTFS and ext4 file times are coarse | no times in the simulator |
| Checkpoint numbers never repeat | random, 128 bits | as before |
| Syncia can tell that a program has a file open | yes, for writing or mapped, on NTFS (1.4 ms a file) and ext4 (12 µs) (`tools/inuse`). Whoever opens it during the swap is refused on Windows, and on Linux waits and then writes into the old file | in use for a whole sync, or opened unnoticed |
| Real SSDs behave like the VM's disks | **not measured** | open |

The new faults showed **ten holes in the protocol**, all closed: when records and batches count as safe (4), files in use (3), a prepared file left behind (1), a damaged file taken for a new one (1), and what a late answer teaches (1). Each is a planted mistake now where the searches can find it again (`oneflush`, `soon`, `sender`, `busy`, `quietly`).

Programs that keep a file open showed four more. The main one: a program that opened the file just before a landing could save after the last look, and that save went to history without a word (`slot`, `claim`). Syncia now looks into a slot again before emptying it. That rule also covers lost records in the middle of a swap, so the special rule for those is gone. The other three: a card must name such a save even if the file was agreed again since, recovery notes it before it moves anything, and the list of versions is not shortened while a power cut could still bring back a slot.

What nobody could tell, and what the judge therefore accepts:
- an old text saved again, or a file deleted that Syncia never saw, while Syncia was not running after a crash or restore;
- a file created and deleted within the gap of one swap;
- a save that was torn by the power cut before it was flushed;
- a deletion that is undone, from the third power cut on;
- a file that comes back after old disk images took both laptops to before they had compared it.

After a restore, lost records or pruning, in one case of a second power cut during recovery, and from the third power cut on, the judge also accepts questions that were not strictly needed.

## What the core changed

The core is a library without threads, clock or direct access to files. The app and this simulator each implement its interfaces `Disk`, `Store` and `Env`; messages are what its functions take and return. One connection is many identical rounds, and each round is exactly what runs here. Outside stay the real `Disk` (the power-cut VMs test that it does what the simulated one promises) and threads, which exist only around the core.

Running the real code found holes that the prototype had or could not show. All need at least two accidents, or one at an unlucky moment, and each is a planted mistake now:

| | What went wrong |
|---|---|
| `odd` | the leader guessed the other laptop's record of a file with a question or a doubt |
| `behind` | recovery wrote a batch on top of records that had lost the batch before |
| `chosen` | a power cut took the version that a person had decided for, and that counted as a deletion |
| `waits` | a file in use that had to go back stayed in its slot |
| `outdated` | an answer to a question stayed, although the file was edited after it |
| `fleeting` | the cut took the record of a new file's arrival; deleted right after, the file came back or vanished without a word |
| `number` | after lost records a batch got a number whose leftovers a cut could bring back |
| `list` | a damaged list of paths was not written again, so a save into an old file had no name |
| `unask`, again | a late answer cleared a doubt that named another missing version |

About as many findings were errors of the simulator or the judge: an old message with a new connection's number, a deletion that a question had already shown, an answer lost with the power.
