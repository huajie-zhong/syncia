//! Mistakes that are built in on purpose. Each one must be found, or a clean result means nothing.
pub const ALL: &[(&str, &str)] = &[
    ("count", "compares the number of synchronizations instead of a unique checkpoint (found by review, 28 December, and again by this search and by TLC)"), ("blind", "does not notice that records do not fit together"),
    ("reuse", "offers a batch again under the same number"), ("nodup", "a batch whose answer was lost is not recognised"), ("choice", "a decision on a card gets no checkpoint of its own"),
    ("pending", "ignores a deletion that was not sent yet"), ("content", "looks for deleted contents instead of deleted paths"), ("copy", "always copies a file only one laptop has"), ("pruned", "trusts a shortened list"), ("autodelete", "deletes without asking"),
    ("nocheck", "replaces without looking at the file"), ("gap", "an ordinary rename, which replaces a file created in the gap"),
    ("noflush", "confirms before the pack is on disk"), ("early", "gives packs up before the second flush"), ("forget", "recovery gives packs up before flushing"),
    ("noprep", "recovery cannot tell a refused swap from a finished one"),
    ("spare", "the prepared file stays when the receiver already had the same: after a power cut that looks like an unfinished landing (found by this search)"),
    ("setback", "a power cut set a file back and the other laptop came from an old image: the newer version is not mentioned (found by this search)"),
    ("noask", "a file that came back older after a power cut is taken for an edit"),
    ("missing", "recovery puts a file back that was deleted after the power cut (written in safety.md 20 until this search)"),
    ("base", "a comparison that was offered but not recorded is not used to judge a file that a power cut set back (found by this search)"),
    ("out", "recovery does not look at what a swap had taken out"),
    ("order", "a batch from the other side becomes durable before the record of what this side sent (found by this search)"),
    ("cardlost", "an open question is forgotten when records do not fit together (found by this search)"),
    ("unsaid", "a confirmed version that both laptops lost in power cuts is dropped without a word (found by this search)"),
    ("trust", "the receiver replaces its own agreed version, whatever version the batch names"), ("count+trust", ""), ("reuse+trust", ""), ("choice+trust", ""), ("open+teach", ""),
    ("local", "a new file that was deleted before it was sent leaves no trace, so a restored disk brings it back (found by TLC)"),
    ("doubt", "a file that a power cut set back or damaged is copied as new when records do not fit together (found by this search)"),
    ("merge", "each laptop keeps only its own memory of deleted files when records do not fit, so a second restore brings one back (found by this search)"),
    ("open", "a laptop that never got the answer to its last batch trusts its own memory of deleted files (found by this search)"),
    ("decided", "the laptop whose version lost a decision does not remember that, so it copies the version back after a restore (found by Proptest)"),
    ("teach", "a deletion learned from the other laptop is not flushed, so a power cut forgets it (found by this search)"),
    ("absent", "a new file that a power cut took away counts as deleted, because the last comparison said \"agreed: none\" (found by Proptest)"),
    ("tell", "a deletion that changes no file on the other laptop is not told, so a restore brings the file back (found by this search)"),
    ("vanished", "a file that power cuts took from both laptops counts as agreed to be gone (found by this search)"),
    ("twopacks", "a second batch starts before the first one is finished on disk"),
    ("stale", "an offer that never arrived is still used to judge files after a power cut"),
    ("asked", "recovery finishes a file that already has an open question (found by the guided search)"),
    ("unflushed", "after the program ended in the middle of a batch, recovery builds on records and packs that are not on disk yet (found by the guided search)"),
    ("stopped", "after the program alone ended, an unfinished batch is recorded without finishing it (found by cargo-mutants)"),
    ("oneflush", "a pack is given up after a single flush, which NTFS can still lose (found by real power cuts in a VM; the simulated disk was too kind)"),
    ("busy", "a file that another program has open counts as changed on both laptops, so it is asked about instead of tried again"),
    ("soon", "the slots of a batch are emptied before it is sure that it was given up, so recovery makes a deleted file again (found by the guided search)"),
    ("sender", "the sender's records are flushed only once, so a power cut can make it forget a deletion (found by the guided search)"),
    ("quietly", "a deletion learned from a late answer gets no checkpoint, so a restored disk brings the file back (found by the guided search)"),
    ("claim", "the old file goes to history while a program still has it open"),
    ("slot", "a save into the old file, by a program that had it open, is not mentioned"),
    ("body", "a file is sent while a program is writing it, without looking whether it still is what was offered"),
    ("session", "a message from an earlier connection is still accepted, after a laptop was frozen"),
    ("unask", "a late answer clears the doubt about a file that a power cut set back (found by this search)"),
];

/// Changes by cargo-mutants in recovery that the tests did not notice at first. `stages gaps` shows how far each gets.
pub const GAPS: &[&str] = &["stopped", "aside"];

/// Not found by the guided searches in 12 s each, and why. `mutants` fails if any other mistake is missed.
pub const SURVIVE: &[(&str, &str)] = &[
    ("open", "learned deletions are flushed at once now; without that, open+teach is found"),
    ("choice", "the next synchronization makes a checkpoint anyway, and until then the outcome is the decision or a card"),
    ("setback", "rare: a power cut on one laptop and an old image on the other; cases/setback-*.txt keep it"),
    ("unflushed", "rare: found in 16 s once; cases/unflushed-*.txt keep it"),
];
