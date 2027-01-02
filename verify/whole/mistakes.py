#!/usr/bin/env python3
"""Puts real mistakes back into a copy of the code, one at a time. The simulator must find each of them by itself.

mistakes.py [SECONDS [NAME ...]]: searches so long for each that no kept case shows. SECONDS 0: only the kept cases.
SEARCH=1: searches for all, as if no case had been kept.
mistakes.py check: only whether each mistake can still be put into the code as it is now."""
import os, pathlib, re, shutil, subprocess, sys, tempfile, time

TOP = pathlib.Path(__file__).resolve().parents[2]
PLACE, FOLDER, LARGE, TRIAL, HISTORY = "local/src/place.rs", "app/src/folder.rs", "local/src/large.rs", "app/src/folder/trial.rs", "local/src/history.rs"
REPOS, STATE, LANDING, HELD, OBJECTS, FETCH, TREES = "app/src/folder/repos.rs", *(f"local/src/git/{f}.rs" for f in ["state", "landing", "held", "objects", "fetch", "worktrees"])
# Name, how it was found the first time, and in which file what stands instead of what.
ALL = [
    ("folder-gone", "by accident: the deletion of the whole folder was sent", [(PLACE, "            Ok(id) if id == self.id => Ok(()),", "            _ => Ok(()),")]),
    ("asked-of-one-that-failed", "simulator: a file waits for ever if the other laptop just failed when it was asked", [(REPOS, "self.out.extend(out.into_iter().map(Talk::Repo));", "if self.on.is_some() {\n            self.out.extend(out.into_iter().map(Talk::Repo))\n        }")]),
    ("one-shut-folder", "by accident: a file that cannot be read stops the whole folder", [(PLACE, "            (Err(e), At::Live(path)) if e.one_file => self", "            (Err(e), At::Live(path)) if false && e.one_file => self")]),
    ("packs-gone", "two real Windows machines: Syncia's own folder was deleted while it ran, and Windows let go of all but the records", [(PLACE, "|_| whole && !another", "|_| !another")]),
    ("elsewhere-is-gone", "by reading: a folder that is a link now, or on another disk", [("local/src/files/linux.rs", "_ if leaves(", "_ if false && leaves("), ("local/src/files/windows.rs", "!= 0 => return Err(Error::elsewhere()),", "!= 0 => return Ok(None),"), ("local/src/files/windows.rs", "        Err(Error::elsewhere())\n    }", "        Ok(None)\n    }")]),
    # Not here: a report of Windows that comes late (`drain` for `drain_all`). It is only acted on later, and all ends well.
    ("same-time", "by accident: two saves within one tick of the clock", [(PLACE, "(self.fine || self.clock.apart(sig.modified)? && self.clock.apart(sig.changed)?).then_some(sig)", "Some(sig)")]),
    ("future-date", "two real Windows machines after a wrong clock: a file with a date in the future is never done", [(PLACE, "(self.fine || self.clock.apart(sig.modified)? && self.clock.apart(sig.changed)?).then_some(sig)", "(self.fine || sig.modified.max(sig.changed) < self.clock.now()?).then_some(sig)")]),
    ("not-watched-again", "by accident: a folder that can be read again is not looked at", [(PLACE, "marks.names.extend(std::mem::take(&mut self.root.unread).into_iter().map(|name| (name, true)));", "")]),
    ("list-too-early", "by accident: lines that leave the list while changes wait", [(PLACE, "self.stale || self.mixed()? || self.rules.len() > 1 && looked &&", "self.stale || self.rules.len() > 1 ||")]),
    ("flush-nothing", "simulator", [("local/src/records.rs", "randomblob(16)", "1")]),
    ("one-bad-read", "simulator: one page that cannot be read just now, and a good database was thrown away", [("local/src/records.rs", 'if found.contains("get the page")', 'if false && found.contains("get the page")'), ("local/src/records.rs", '|| found.contains("failed to get")', "")]),
    ("busy-round", "simulator", [(FOLDER, "        if self.running {\n            return [t.reopen, t.walk]", "        if false {\n            return [t.reopen, t.walk]")]),
    ("seen-by-checkpoint", "simulator", [(FOLDER, "        if place.open_rows() != self.left || check(place.new_rules(&self.left), &mut self.error)? {\n            self.timers.look = Some(now)", "        if false {\n            self.timers.look = Some(now)")]),
    ("denied-for-ever", "simulator", [(PLACE, "for path in std::mem::take(&mut self.denied) {", "for path in std::collections::BTreeSet::<Path>::new() {")]),
    ("list-hides-damage", "simulator", [(PLACE, "if self.stale && !self.crashed {", "if self.stale {")]),
    ("silent-watcher", "simulator", [(PLACE, "        if marks.over {", "        if false {")]),
    ("no-answer", "simulator", [(FOLDER, "                self.out.push(Talk::Sums(want, first, sums.as_ref().map_or(None, |s| s.clone().flatten())));", "                if let Ok(Some(s)) = &sums {\n                    self.out.push(Talk::Sums(want, first, s.clone()))\n                }")]),
    ("old-version-shown", "simulator, twice", [(FOLDER, "left != self.left && (news || left.iter().any(|r| r.1.card.is_some()))", "left != self.left && news")]),
    # Not here any more: an old file that a power cut left empty. It is flushed together with the new one now.
    ("only-copy-removed", "simulator: a power cut on both laptops, one some seconds after the other", [("core/src/land.rs", "row(path).lost.contains(&hash)", "row(path).lost.contains(&hash) && false")]),
    # Not here any more, because the good version goes to history now (`named-but-dropped`) and Syncia only asks once more: a damaged file
    # from the first repair that the second one does not take away, and a new file that is removed before it is written again.
    ("silence-looks-dead", "simulator: it connects again and again", [("app/src/hub.rs", "                    None => return old.ping(now),", "                    None if old.heard + SILENT_BUSY <= now => {}\n                    None => return,")]),
    ("question-for-shut-folder", "simulator", [("core/src/land.rs", "return Ok(if here == slot.base { Swap::Busy } else { Swap::Edited });", "let _ = here;\n                    return Ok(Swap::Edited);")]),
    # Not here: a large file that was received wrong is asked for again at once and not after 30 s. That ends by itself, because
    # the sender hears of every change of its file, so the second try is right.
    ("other-folder-recorded", "simulator", [(PLACE, "noted.and_then(|_| self.still_there()).and_then(|_| self.records.commit(change))", "noted.and_then(|_| self.records.commit(change))")]),
    ("rounds-while-in-use", "simulator", [(FOLDER, "!place.untold(None).is_empty() || place.open_rows() != self.left;", "news(place) || place.open_rows() != self.left;")]),
    ("unread-after-cut", "simulator", [(PLACE, "if let (true, At::Live(path), Err(e)) = (self.crashed, at, &r)", "if let (true, At::Live(path), Err(e)) = (false, at, &r)")]),
    ("closed-then-cut", "simulator", [(PLACE, "            self.root.also(path.bytes())\n", "            let _ = path;\n")]),
    ("killed-then-cut", "simulator, a random run on GitHub: `every` had no second fault yet", [(PLACE, "            if !self.options.read_only {\n                self.root.also(item.path.bytes())\n            }\n            self.side.also(format!(\"work/{no}/{i}.old\").as_bytes())\n", "            let _ = (i, item);\n")]),
    ("unclear-error", "two real Windows machines: the folder is gone, and Syncia only shows what the system said", [(FOLDER, "place.still_there().err().or(error)", "error")]),
    ("large-sent-again", "while looking at another finding", [(PLACE, "if self.kept_for_later(&path)? {", "if false && self.kept_for_later(&path)? {")]),
    ("name-in-another-case", "simulator", [("local/src/files/windows.rs", "Ok(if self.twin(to)?.is_some() { Renamed::Busy } else { Renamed::No })", "Ok(if false && self.twin(to)?.is_some() { Renamed::Busy } else { Renamed::No })")]),
    ("folder-in-another-case", "simulator", [(PLACE, "matches!(r, Ok(Renamed::Busy)) && self.recase(b)?", "false && matches!(r, Ok(Renamed::Busy)) && self.recase(b)?")]),
    ("impossible-for-ever", "simulator", [(FOLDER, "        place.retry();\n", "")]),
    # Nor that a file which is deleted on both laptops in the same moment counts as edited: the next round finds it gone on both.
    ("deleted-while-shut", "simulator", [(PLACE, "                Ok(None) if row.seen.is_none() => {}\n", "                Ok(None) => {}\n                #[allow(unreachable_patterns)]\n")]),
    ("large-in-shut-folder", "simulator", [(LARGE, "            Err(e) if e.one_file => Ok(None),\n            other => other,", "            other => other,")]),
    ("list-in-round", "simulator", [(FOLDER, "if place.open_rows() != self.left || check(place.new_rules(&self.left), &mut self.error)? {", "if place.open_rows() != self.left {")]),
    ("save-in-same-tick", "simulator", [(PLACE, "now.filter(|n| sure && Sig {", "now.filter(|n| (sure || true) && Sig {")]),
    ("pack-not-flushed", "planted: real power cuts showed it", [(PLACE, "self.keep_error(large.and_then(|_| self.packs.flush()))", "self.keep_error(large)")]),
    ("log-not-safe", "simulator: SQLite moves its log into the database after a single flush", [("local/src/records.rs", 'db.pragma_update(None, "wal_autocheckpoint", 0)?;', 'db.pragma_update(None, "wal_autocheckpoint", 8)?;')]),
    ("slow-looks-dead", "simulator", [("app/src/hub.rs", "            open.conn.push(Class::Control, 0, vec![PONG])\n        }\n    }\n    fn proved", "        }\n    }\n    fn proved")]),
    ("looks-once", "simulator: a file that cannot be read stays in the list although it is free again", [(FOLDER, "        self.look_later(now);\n", "")]),
    ("other-folder-for-a-moment", "simulator", [("local/src/watch/linux.rs", "marks.over |= self.names.get(&event.wd())", "marks.over |= false && self.names.get(&event.wd())")]),
    ("clock-back-in-same-tick", "simulator", [(PLACE, "if !self.fine && wall < self.wall.replace(wall) {", "if false {")]),
    ("link-with-files-behind-it", "simulator", [(PLACE, "(true, false) if matches!(to, At::Old(..)) && self.behind(a)? =>", "(true, false) if false =>")]),
    ("deletion-behind-a-link", "simulator", [(PLACE, "(false, true) if matches!(from, At::New(..)) && self.behind(b)? =>", "(false, true) if false =>")]),
    ("gone-while-it-ends", "simulator", [(PLACE, "        self.still_there()?; // or nothing of it was flushed\n", "")]),
    ("replaced-while-it-starts", "simulator", [(PLACE, "if root.id()? != id {", "if false {")]),
    ("folder-in-the-way", "simulator, only by a rare random case: a file becomes a folder", [(PLACE, "Ok(true) => Ok(Renamed::Busy),", "Ok(true) => Ok(Renamed::No),")]),
    ("folder-in-history", "simulator, from the same case: no free name, for ever", [(PLACE, "                day[i] = b'~'\n", "")]),
    ("run-before-not-flushed", "Linux power cuts with a new seed: 34 of 60", [("local/src/files/linux.rs", "                self.files.drop(from);\n                tree.files.add(to);", "                if self.files.0.remove(from) {\n                    tree.files.add(to);\n                }")]),
    ("torn-old-file", "simulator", [("core/src/land.rs", 'if !env.crashed() || planted("torn") {', "if true {")]),
    ("clock-set-before-the-end", "simulator, long run on GitHub", [(PLACE, "self.records.after(self.opened.2 + ago * (Clock::LONG / 120))?", "{ let _ = ago; self.records.after(self.clock.now()? - Clock::LONG)? }")]),
    ("refused-for-ever", "simulator, long run on GitHub", [(FOLDER, "if let (false, 0, Some((place, _))) = (state.busy, state.open, &mut self.on) {", "if let (true, 1, Some((place, _))) = (false, state.open, &mut self.on) {")]),
    ("landed-counts-as-new", "simulator, long run on GitHub", [("core/src/recover.rs", '!planted("landed")', "false")]),
    ("trial-writes", "planted: the real folder of a trial gets what the copy has", [(PLACE, "if self.options.read_only && (matches!", "if false && (matches!")]),
    ("trial-not-told", "planted: only the copy knows how the comparison ended", [(TRIAL, "        self.out.push(Talk::Report(report));\n", "        let _ = report;\n")]),
    ("trial-false-alarm", "simulator", [(TRIAL, "in differ.filter(|(path, _)| !place.may_differ(path))", "in differ"), (TRIAL, "c.differ.extend(differ.filter(|(path, _)| !place.may_differ(path)))", "c.differ.extend(differ)")]),
    ("deletes-newer-ones", "planted: more old versions go than the person was told", [(HISTORY, "if *name <= *last_day && name != now {", "if true {")]),
    ("today-measured-once", "planted: Syncia does not see how much the old versions take", [(HISTORY, "_ if name == now => out.today = bytes(&at),\n                Some(&n) => drop(measured.insert(name, n)),", "Some(&n) => drop(measured.insert(name, n)),")]),
    ("named-but-dropped", "simulator, long run on GitHub", [("core/src/recover.rs", '!planted("unkept")', "false")]),
    # Repositories. Their names begin with `git-`, and they are searched for with `repos`.
    ("git-lock-not-flushed", "`commits`: a power cut empties our lock, and the repository never syncs again", [(LANDING, "        if written {\n", "        if false && written {\n"), (LANDING, "l == MINE || l == [0; MINE.len()]", "l == MINE")]),
    ("git-run-before-not-flushed", "`commits`: the program ends, and a power cut soon after empties HEAD", [(LANDING, ".for_each(|p| self.root.also(p));", ".for_each(|_| ());")]),
    ("git-not-waited-for", "planted: `git commit` read the old index, and writes it after Syncia put the new one in place", [(LANDING, "        if landed {\n            wait_for_git(&self.path_of(dir))\n        }\n", "")]),
    ("git-not-compared", "planted: what a person did since the last look is overwritten", [(LANDING, "if self.repos.get(dir).is_none_or(|r| r.bytes != was || r.trouble.is_some()) {", "let _ = was;\n            if false {")]),
    ("git-lost-tip", "planted: commits that no branch has any more are not kept", [(LANDING, "                self.save_tip(dir, name, id)?\n            }\n        }\n        // First out", "            }\n        }\n        // First out")]),
    ("git-packed-tip", "simulator: two commits of one day get the same name, if git packed the first one", [(LANDING, "match self.there(&at)?.or(there) {", "let _ = there;\n            match self.there(&at)? {")]),
    ("git-gives-way", "simulator: a branch with a question vanishes", [(LANDING, "if row.open() && name.starts_with(b\"refs/heads/\")", "if false && row.open()")]),
    ("git-more-branches", "simulator: a deletion takes branches that the other laptop never had", [(LANDING, "if what == Item::Checkout && self.has_more(dir, &bytes)? {", "if false {")]),
    ("git-not-journaled", "planted: a landing that was interrupted stays half done", [(LANDING, "self.redo(slot, &journal)?", "{ let _ = &journal; }")]),
    ("git-split", "simulator: branches are deleted before the question about their repository is answered", [(STATE, "if what != Item::Checkout && self.splits.contains_key(dir) {", "if false {")]),
    ("git-before-watched", "simulator: a change between the first look and the start of the watch", [(PLACE, "        self.all = true;\n        self.touch_repos();", "        self.all = true;")]),
    ("git-cut-then-merged", "simulator: what a power cut damaged ends a question by itself", [(PLACE, "let r = self.note_cut();", "let r = Ok(());")]),
    ("git-chosen-for-ever", "simulator: both laptops chose their own, again and again", [(HELD, "if held.chosen == Some((here, there)) {", "if false {")]),
    ("git-moot-question", "simulator: a question about a branch that the other laptop has open", [(HELD, "            if open {\n", "            if false && open {\n")]),
    ("git-torn-after-cut", "simulator: a file that came whole is zeros after a power cut", [(PLACE, "crate::large::forget_torn(&place.beside)?", "")]),
    ("git-old-lock", "simulator: a lock of Syncia stays, and git refuses to work", [(STATE, "let mine = self.is_mine(lock)?;", "let mine = false && self.is_mine(lock)?;")]),
    ("git-had-it-before", "simulator: going back on purpose looks like a merge", [(HELD, "        if held.had_it {\n", "        if false {\n")]),
    ("git-tree-open-twice", "simulator: a branch is moved that is open in another checkout", [(TREES, "        let repo = self.repos.get(main)?;\n        let tree =", "        let repo = self.repos.get(b\"/\".as_slice())?;\n        let tree =")]),
    ("git-tree-other-place", "simulator: another worktree came to its place", [(TREES, "matches!(self.dot(dir)?, Dot::Worktree(l) if l.main == main && own.strip_prefix(b\"worktrees/\") == Some(&l.name))", "!matches!(self.dot(dir)?, Dot::Nothing)")]),
    ("git-tree-again", "simulator: a worktree goes and another one comes at once, and its files are never looked at", [(STATE, "filter(|r| moved && (r.0 == path || below(path, r.0)))", "filter(|_| false)")]),
    ("git-tree-made-last", "simulator: a worktree made in the moment in which its repository goes", [(LANDING, "Some(&k) == going.last() {\n                let git", "false {\n                let git")]),
    ("git-tree-made-meanwhile", "simulator: a branch made while the folder of its repository goes", [(LANDING, "                    if self.has_more(dir, &bytes)? {", "                    if false {")]),
]

def main():
    for name, _, changes in ALL:
        for file, old, _ in changes:
            assert (n := (TOP / file).read_text().count(old)) == 1, f"{name}: this is {n} times in {file}, not once: {old!r}"
    if sys.argv[1:] == ["check"]:
        return
    seconds = sys.argv[1] if len(sys.argv) > 1 else "60"
    chosen = [m for m in ALL if not sys.argv[2:] or m[0] in sys.argv[2:]]
    copy = pathlib.Path(tempfile.gettempdir()) / "syncia-mistakes"
    copy.mkdir(exist_ok=True)
    for name in ["Cargo.toml", "Cargo.lock", "app", "core", "local", "verify", "window"]:
        src, dst = TOP / name, copy / name
        if src.is_dir():
            shutil.rmtree(dst, ignore_errors=True)
            shutil.copytree(src, dst, ignore=shutil.ignore_patterns("target", "bad"), copy_function=shutil.copy)      # new times, or cargo takes what an earlier run left
        else:
            shutil.copy(src, dst)
    build = ["cargo", "build", "--release", "-q", "-p", "whole"]
    subprocess.run(build, cwd=copy / "verify", check=True)
    correct = shutil.copy2(copy / "target/release/whole", copy / "correct")
    left, only_kept = [], []
    for name, _, changes in chosen:
        before = {}
        for file, old, new in changes:
            at = copy / file
            text = before.setdefault(at, at.read_text())
            now = at.read_text()
            assert now.count(old) == 1, f"{name}: this is {now.count(old)} times in {file}, not once: {old!r}"
            at.write_text(now.replace(old, new))
        built = subprocess.run(build, cwd=copy / "verify", capture_output=True, text=True, env={**os.environ, "RUSTFLAGS": "-Awarnings"})
        if built.returncode:
            print(f"{name}: does not compile\n{built.stderr}")
            left.append(name)
        else:
            kept = subprocess.run([copy / "target/release/whole", "cases"], cwd=copy, capture_output=True, text=True).stdout
            kept = re.findall(r"cases/([\w-]+)\.ron: ", kept)
            if kept and not os.environ.get("SEARCH"):
                print(f"{name:26} shown by {', '.join(kept)}", flush=True)
                for at, text in before.items():
                    at.write_text(text)
                continue
            start = time.time()
            for old in pathlib.Path(tempfile.gettempdir()).glob("whole-*.ron"):
                if re.match(r"whole-(near|7|every|others|repos|trees)-", old.name):
                    old.unlink()
            for how in [["trees" if "tree" in name else "repos", seconds, "7"]] if name.startswith("git-") else [["near", "1"], ["find", seconds]]:
                run = subprocess.run([copy / "target/release/whole", *how], cwd=copy, capture_output=True, text=True)
                if run.returncode:
                    break
            here = False
            for new in pathlib.Path(tempfile.gettempdir()).glob("whole-*-*.ron"):
                if run.returncode and re.match(r"whole-(near|7|every|others|repos|trees)-", new.name):
                    shutil.copy2(new, copy / f"{name}.ron")
                    if subprocess.run([correct, "case", new], capture_output=True).returncode:
                        print(f"NOT THIS MISTAKE: {new.name} goes wrong without it too", flush=True)
                    else:
                        here = True
            lines = run.stdout.strip().splitlines()
            shown = ', '.join(kept) or 'none'
            found = ' | '.join(l.strip() for l in lines)[:330] if here else f'NOT FOUND: {lines[-1]}'
            print(f"{name:26} {time.time() - start:5.1f} s  {found}; kept cases that show it: {shown}", flush=True)
            if not here:
                (only_kept if kept else left).append(name)
        for at, text in before.items():
            at.write_text(text)
    print(f"{len(chosen) - len(left)} of {len(chosen)} mistakes found. Only by a kept case, too rare for this search: {only_kept}. Not found: {left}")
    sys.exit(bool(left))
main()
