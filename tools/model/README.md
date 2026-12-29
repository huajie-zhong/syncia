# Checking the rules

**Superseded by `verify/`** for agreement, recovery and restores. Still needed here: `worktrees.py`, `moves.py` (6 actions still bring a deleted file back: open), `closing.py`.

Small models that try every order of events within a bound. The rules are in design/spec/consistency.md.

    rustc -O transaction.rs && ./transaction        about a minute; `v` also prints how each violation comes about
    ./transaction 2 1 2 1 20000000                  one larger case: edits on S, edits on R, power cuts, link cuts, most states
    python3 reconcile.py 6                          a second; 8 takes half a minute

Every planted mistake must be found, or a clean result means nothing.

## transaction.rs: one batch from S to R, and recovery

**Invariants**

| | Checked | Text of a violation |
|---|---|---|
| T1 | at every step of Syncia: a content written by Anson on R that was visible is still in the file, a slot or history | `edit … dropped` |
| T2 | at every replacement on S or R: the new content was made from the one it replaces | `lost update` |
| T3 | at every "both changed": neither content was made from the other. Exception: after a power cut, for an edit Syncia had not recorded | `false conflict` |
| T4 | whenever R is idle: every confirmed content, or one made from it, is in place, or R has marked the file as to be asked about | `rolled back … without a word` |
| T5 | R never offers a content it once received as an edit of its own | `offers old content` |
| T6 | when nothing is left to do: both files are equal or a card is open | `nobody says so` |
| T7 | when nothing is left to do: no file whose name is on disk but whose content is not | `is damaged` |

**Bounds.** Two files, two laptops, one unanswered batch per direction, up to 5 batches in a run. Up to 2 edits on S, 2 on R, 3 power cuts, 1 cut link, not all at their maximum together: the six cases printed, plus 2 1 2 1 and 2 2 1 0. Within each of them every reachable state was visited.

**Atomic steps, and what makes them so**

| In the model one step | In the real program |
|---|---|
| a rename | one call; NTFS and ext4 keep each rename whole or not at all |
| write a pack; it is valid or does not exist | checksum over head, contents and plan |
| flush a pack | one flush of one file whose name, size and blocks were on disk long before. A *new* file is not enough on NTFS: tools/powercut found that |
| commit rows | one SQLite transaction |
| take the old file out and judge it | rename first, then look: opened with no writer allowed, hashed. tools/handles/swap.py |
| read a local file with its version | the snapshot rule. tools/handles/aba.py |
| judge a batch, or an answer | the engine's one loop thread; nothing else changes its records |

**Assumptions about faults**

| Assumed | Basis | If wrong |
|---|---|---|
| A power cut keeps a first part of the renames, in order | file system journals; tools/powercut: 720 cuts of the final design on NTFS, 120 on ext4 | NTFS broke it in 3 of 720 cuts of the final design: damaged folders, an empty disk. Not modelled: such a folder stops (consistency.md 4) |
| ... a first part of the database commits, independent of the renames | SQLite's log | database is unusable: treated as lost |
| ... any part of the contents since the last flush | worst case | - |
| A finished flush is on the disk | the drive's promise | a lying drive looks like a restored disk: reconcile |
| Messages arrive in order or the link ends; after that nothing old arrives | TLS over TCP, session numbers (net.md 15-17) | - |
| Every edit makes a new content | simplification | going back to an older content is in reconcile.py |
| S does not lose power in this model | R's side is the interesting one | both sides crash in m5.rs |
| A mapping can change a file unseen | not modelled | consistency.md 2 and 6 |

**Planted mistakes, all found**

| Name | Mistake |
|---|---|
| noflush | confirms without the first flush |
| early | gives packs up before the second flush |
| forget | recovery gives packs up before flushing |
| blind | recovery overwrites whatever it finds |
| nobase | an edit of the old version is taken for one of the new |
| nocheck | replaces without looking at the file that came out |
| noprep, clean | recovery cannot tell a refused swap from a finished one (two ways) |
| nodup | a batch that comes twice is not recognised |
| nooffer | versions already offered are not remembered |
| noask | a file that came back older after a power cut is ignored |
| noknown | an older version is not recognised as old |
| guess | an edit after a power cut is assumed to be based on the newest version |

## reconcile.py: records that go back in time

One path, two laptops: edit, return to the first content, delete, sync, take a disk image, restore it with Syncia's database, lose the database, drop the oldest entries of the list of past versions.
**Invariant:** without a card, a laptop's file (or its absence) is replaced only by something made from it.
**Bound:** 8 events, 3,418,586 states. **Atomic:** a sync; its inner steps are transaction.rs's subject.
**Planted, all found:** `pending` ignores a deletion not yet sent; `content` compares contents instead of paths; `blind` does not notice the restored disk; `copy` always copies a one-sided file; `pruned` trusts a shortened list; `autodelete` deletes without asking; `wiped` trusts the list after losing the database.

## How the program will keep to this

1. Decisions and recovery are plain functions in `core`, without files, clocks or threads; the build refuses those there. Only `Disk` touches files.
2. The simulator (step 2) runs that real code, not a copy, stops it before and after every call of `Disk`, and checks T1 to T7 after every step.
3. Each planted mistake above becomes a switch in test builds; a night in which one is not found fails.
4. The runs of these models are replayed against the real code: same events, same result.
5. Assumptions about disks are tested on real file systems (tools/powercut, tools/handles), on every release.
