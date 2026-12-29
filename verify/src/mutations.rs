//! Mistakes that are built in on purpose. Each one must be found, or a clean result means nothing.
pub const ALL: &[(&str, &str)] = &[
    ("count", "compares the number of synchronizations instead of a unique checkpoint (found by review, 28 December, and again by this search and by TLC)"), ("blind", "does not notice that records do not fit together"),
    ("reuse", "offers a batch again under the same number"), ("nodup", "a batch whose answer was lost is not recognised"), ("choice", "a decision on a card gets no checkpoint of its own"),
    ("pending", "ignores a deletion that was not sent yet"), ("content", "looks for deleted contents instead of deleted paths"), ("copy", "always copies a file only one laptop has"), ("pruned", "trusts a shortened list"), ("autodelete", "deletes without asking"),
    ("nocheck", "replaces without looking at the file"), ("gap", "an ordinary rename, which replaces a file created in the gap"),
    ("noflush", "confirms before the pack is on disk"), ("early", "gives packs up before the second flush"), ("forget", "recovery gives packs up before flushing"),
    ("overwrite", "recovery overwrites whatever it finds"),("noprep", "recovery cannot tell a refused swap from a finished one"),
    ("spare", "the prepared file stays when the receiver already had the same: after a power cut that looks like an unfinished landing (found by this search)"),
    ("setback", "a power cut set a file back and the other laptop came from an old image: the newer version is not mentioned (found by this search)"),
    ("noask", "a file that came back older after a power cut is taken for an edit"), ("oldpack", "recovery follows a pack although the records are newer"),
    ("missing", "recovery puts a file back that was deleted after the power cut (written in safety.md 20 until this search)"),
    ("base", "a comparison that was offered but not recorded is not used to judge a file that a power cut set back (found by this search)"),
    ("out", "recovery does not look at what a swap had taken out"),
    ("order", "a batch from the other side becomes durable before the record of what this side sent (found by this search)"),
    ("cardlost", "an open question is forgotten when records do not fit together (found by this search)"),
    ("unsaid", "a confirmed version that both laptops lost in power cuts is dropped without a word (found by this search)"),
    ("putback", "a file put back to the agreed content after something else was offered counts as unchanged (found by this search)"),
    ("trust", "the receiver replaces its own agreed version, whatever version the batch names"), ("count+trust", ""), ("reuse+trust", ""), ("choice+trust", ""), ("open+teach", ""),
    ("slots", "after the records are lost, a file that an interrupted swap had taken out is not mentioned (found by this search)"),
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
    ("stopped", "a start after a mere stop goes through a recorded batch again"),
    ("quiet", "a refused file is not flushed to the records, and the disk cannot show it (found by the guided search)"),
    ("unask", "a late answer clears the doubt about a file that a power cut set back (found by this search)"),
];

/// Changes by cargo-mutants in recovery that the tests did not notice.
pub const GAPS: &[&str] = &["prep-refused", "torn-any", "torn-other", "taken-and", "gone-late", "hold-gone"];

/// Not found by a fresh search of 2 million runs, and why. `mutants` fails if any other mistake is missed.
pub const SURVIVE: &[(&str, &str)] = &[
    ("count", "a real hole that needs about 12 events; TLC finds it in seconds, and cases/count-1.txt keeps it"),
    ("open", "learned deletions are flushed at once now; without that, cases/open-1.txt shows it"),
    ("open+teach", "a real hole, about one in 10 million random runs; cases/open-1.txt keeps it"),
    ("teach", "a real hole, about one in 10 million random runs; cases/teach-1.txt keeps it"),
    ("decided", "a real hole that Proptest finds in seconds, hunt.rs rarely; cases/decided-1.txt keeps it"),
    ("reuse", "the receiver still compares its file with the version the batch names; without that, reuse+trust is found"),
    ("trust", "checkpoints already tell that the agreed versions are equal; without them, count+trust is found"),
    ("choice", "the next synchronization makes a checkpoint anyway, and until then the outcome is the decision or a card"),
    ("choice+trust", "the same"),
    ("putback", "found once by an earlier version; since recovery finishes and records every durable batch, no way to it is known"),
];
