# What is proved, what it rests on, and what is left out

Written on 31 December 2026, extended on 2 January 2027, for somebody who wants to check this and knows nothing else about it. Please try to break it: the last section says where that is most likely to work.

Syncia keeps a folder on two laptops the same. `core/` decides what is copied, deleted or asked, `local/` reads and writes files for it, `app/` is the program around both.

## The short version

- **Proved:** two promises about the core, for one file on two laptops, for any number of steps and faults, and among any number of other files. *No text is lost silently*, and *a deleted file stays deleted*.
- **Not proved:** that the assumptions below hold on real disks, that a sync ever finishes, that questions are never needless, and the code of `local/` and `app/` except three small parts. These are searched and tested.
- "Proved" means that a program went through all cases, or a prover through all formulas. That the list of assumptions is complete is **not** proved, and cannot be.

## The proof, in three links

| | Claim | How | Run |
|---|---|---|---|
| 1 | Whoever follows the rules in `proof/rules.py` keeps both promises, for any number of steps | Induction, Z3: `proof/prove.py`. A step may start from **any** earlier state of each laptop, which covers old backups and late messages | `python3 proof/prove.py`, 10 s |
| 2 | Every step of the real core is one of these rules | The compiled core runs one synchronization from every pair of records that the invariant allows (`src/closed/any.rs`), and `proof/compare.py` checks each step. What is left must fulfil the invariant again, so this holds for any number of synchronizations and faults | `sh proof/all.sh` |
| 3 | Flushing misses no file, names are split and refused correctly for that, and messages are cut and joined correctly | Verus, on the marked functions of the code that ships: `proof/files.rs` (Linux), `windows.rs`, `paths.rs`, `frames.rs` | `sh proof/verus.sh broken`: also puts 29 mistakes in, and each must break the proof |

**The two promises exactly.** (1) A file is only replaced or removed if the new text was made from it, or a person deleted it, decided against it, or did either with something made from it. Otherwise it stays, or there is a question. (2) A file is not put where there is none if it stands for a text whose deletion the receiver knows, unless somebody made it again or a person decided for it.

**The invariant of link 2** is `World::sound` in `any.rs`: what is true of each pair of records before and after every step. It is checked after every step of every part. `World::took` adds two claims about each repair after a power cut: this laptop has every version of the batch that a question names, unless somebody replaced or deleted it since, and what the batch brought never counts as a change that somebody made here.

| Part (`verify any …`) | Starts from | Cases |
|---|---|---|
| `same` | both know the same last checkpoint | 14.3 million |
| `other` | different last checkpoints, none in common, one laptop put back to an older one, one or both records lost | 10.6 million |
| `answers` | a batch arrived and its answer was lost | 4.3 million |
| `starts` | the program starts after a stop, a power cut, lost records or with a damaged file | 1.5 million |
| `edits`, `decisions` | a save, or a person's answer, between any two messages, also while a batch waits for its answer | 9,107 pairs |
| `others`, `both` | any number of other files in the same messages; `both`: with a save in the middle | 9,107 and 25 pairs |
| `lands` | a batch is put in place, and power cuts, ends of the program and saves come between any two steps, any number of times | 556,882 states |
| `lands` with `OPEN=1` | the same, and during each step a program may hold the file open, so that it cannot be replaced or moved. Once with power cuts (`NOSTOP=1`), once with ends of the program (`NOCUT=1`) | @OPEN@ |
| `lands` with `AMONG=1` | the same, and one more file in the batch, before or after this one, which is put in place, in use or refused. Also once with each | @AMONG@ |
| `elsewhere` | the same for a batch about another file, power cuts only (`NOSTOP=1`) | 302,963 states |

## Assumptions about the world

The core is given these. To see whether each is needed, `verify hostile NAME correct 1 300000` runs the core in a world that may do anything except break this list, and then also breaks NAME. *Needed* is what went wrong then. With all of them kept, 311,842 such runs find nothing.

| Assumption (name) | Needed? | Backed by |
|---|---|---|
| "Not there" means that the file is not there (`absent`) | loss | `calls/`: every listed error of Windows and Linux at every call, simulated. One test on real Windows |
| A rename never replaces a file (`no-replace`) | loss | `same/`: random steps on real Windows and Linux at each push |
| What is read is in the file (`read-true`) | laptops differ silently | measured: 0 mixed reads of 416 during saves |
| A changed file looks changed (`changed`) | laptops differ silently | measured. **Not true for writes through memory mapping** |
| What was flushed twice survives a power cut (`flushed-twice`) | loss | 0 of 360 cuts on NTFS in a virtual machine, and ext4 cuts at each push. **No real SSD was measured** |
| A power cut takes the newest changes, none before them (`order`) | nothing found without it | agrees with those cuts, **not measured on its own** |
| A database change is there whole or not at all, in order (`records-whole`) | laptops differ silently | SQLite's documentation, and the same cuts |
| A flushed batch is there after a cut (`batch-flushed`) | nothing found without it | the same cuts |
| After a power cut the program learns of it (`crash-known`) | loss | tests on the laptop's own disk. **Not true for a drive that is pulled out** |
| A file is called damaged only if a power cut damaged it (`damage`) | loss | simulated only |
| A file is reported as open while a program can write into it (`in-use`) | nothing found without it | measured on NTFS and ext4. **Not on Linux for files of another user** |
| An open file that was moved can be moved back (`move-back`) | needless question | measured on Windows |
| Nobody else changes Syncia's own folder (`own-folder`) | needless question here; old versions could go | **nothing, a guess** |
| Messages arrive as sent or not at all (`message-true`) | needless question here; laptops could differ | encryption library, and link 3 for cutting and joining |
| Random numbers never repeat (`new-number`) | laptops differ silently | mathematics: 128 bits |
| Two contents never have the same hash | not tried | mathematics |

Link 3 has its own: what each marked system call does (`requires` and `ensures` in `proof/files.rs` and `windows.rs`), that nobody else changes these files meanwhile, that both folders are on one disk, and that TCP, Noise and lz4 do their work.

## Assumptions inside the proof

These are simplifications of mine. A mistake here would not be noticed by the proof itself.

| Simplification | Why it should be right | Checked by |
|---|---|---|
| Versions only count as equal or different, so two or three of each kind are enough | the core never orders hashes, see `decide.rs` | reading |
| Each version that a person saves is a new text (only promise 2) | typing back exactly the deleted text makes a file that is meant to be there | reading |
| Lists of checkpoints have at most 2 entries, of lost versions 1, of old versions 1 | the core only asks whether something is in them, and which common one is there | reading, and random runs with long lists |
| Fields that the core does not look at in a case are left out | see the comments with `FULL` in `any.rs` | `FULL=1 verify any answers`: all 131 million cases, 16 min. `FULL=1 EVERY=53 verify any other`: a sample, 3.4 of 175 million. All follow the rules |
| A batch that lands meets a file without a question, doubt or lost version | otherwise the leader sends a question and no file | `same` tries all of these, without faults |
| After the program has ended, it does not end again before what it did is on the disk | without this the list of what a cut can take never ends | **only random runs** |
| Other files matter only through any answer that the core could get about them | `others` in `closed.rs` | `whole/` with real other files |
| An error of the disk is like an end of the program at that call | the core stops there, `types.rs` | reading, and `calls/` |
| The simulated disk in `closed.rs` does what the first table says | written from the measurements in `tools/powercut` | reading. `sim.rs` and `hostile.rs` are separate models, but the same author wrote all of them |

Trusted tools: Z3, Verus, the Rust compiler, SQLite, and about 150 lines of Python (`rules.py`, `compare.py`) that say what a rule is.

## Left out

**Searched, and nothing found, but not proved**
- a save in the very moment in which a received file is put in place (`NOSTOP=1 DURING=1 SECS=600 verify any lands`: ends as "not finished")
- damaged files while a batch is put in place (`DAMAGE=1`, the same)
- a program that opens or closes the file within one step, or saves into it while a batch is put in place (`OPEN=0 … verify closed`: proved for some combinations only, see `README.md`)
- Git repositories. To the core a whole checkout is one file, and that much is proved. How `local/src/git` puts it in place, with git's own locks, is not: `whole commits` puts every fault before every call of eight small stories, 532,000 cases, and `whole repos` and `trees` are random
- two files that depend on each other: a rename, a folder in the place of a file, names that differ only in case (`whole/`)
- the program ends while a batch about another file is put in place

**Not promised by the proof**
- that a sync finishes, how fast, and that no question is needless (`closed` checks the last for one fault at a time)
- "safe to switch", the window, pairing and rights

**Outside of what Syncia supports**
- more than two laptops, Windows together with Ubuntu, drives that are not NTFS or ext4
- rights, owners, dates and the extra streams of Windows, which are not copied

**Known to be able to go wrong**
- a deleted file can come back if it was deleted in the last seconds before a power cut, or if both disks go back to an older state
- a save can go to history without a word if a power cut damaged the file, a program opens it during the repair, and the repair is interrupted right then
- of two opposite answers on the two laptops one can win if the connection breaks in between
- on Windows, a file that another program locks in the seconds after it arrived is not flushed. A cut right then loses it here, and the other laptop still has it

## How I looked for assumptions that are missing

1. The core reaches the world only through `core/src/env.rs`. Each of its functions was compared with the first table.
2. The hostile world needs no list of accidents: it may do anything that the table does not forbid. A forgotten assumption would show there as a loss.
3. Each part of `any.rs` was compared with the steps of random runs (`follow`): 97% of the kinds of steps in a sample were in it. The other 3% are why the random runs stay.
4. `sound` checks that everything the core sends is in the list of batches that the proof starts from (`offers`).
5. This list was compared with the code once more on 31 December. **That found two kinds of cases which the proof had left out:** a laptop put back to a checkpoint that the other one still knows, and a person's answer in the middle of a sync. Both are in now, and the core needed no change. So there may be others.
6. On 2 January the core had changed after a random search found three mistakes with files in use and interrupted batches. Put back in, two of them were **not** noticed by this proof, as no file was ever in use in it. `OPEN` and `AMONG` close that. They found two more mistakes, both after power cuts in a row, and both are fixed. Three steps also fitted none of the rules. The rules were too narrow there, and `prove.py` proves the wider ones.

**Where I would look first:** the starting pairs (`FITS`, `rows`, `offers` in `any.rs`), the "reading" rows in the second table, whether `compare.py` is too generous (it allows more questions, more notes and fewer checkpoints than a rule says), and `flushed-twice` on a real SSD.

## Run it

Linux, 4 cores, 16 GB, a current stable Rust, Python 3, and `sh`:

```
git clone https://github.com/huajie-zhong/syncia && cd syncia
git checkout claude/project-thread-51dzye
pip install z3-solver==5.5.0.0        # in a venv if the system asks for one
cd verify
sh proof/all.sh quick                 # 5 minutes
sh proof/all.sh                       # everything of links 1 and 2, 20 to 30 minutes
sh proof/verus.sh broken              # link 3; builds Verus once, 7 minutes. Needs rustup, git, python3-venv
```

`compare.py` ends with "N different steps are among the rules, 0 are not". Any line with `NOT A RULE`, or a sentence instead of numbers from `verify any`, is a failure. The other checks and their commands are in [README.md](README.md), and `.github/workflows/verify.yml` runs them on every push.
