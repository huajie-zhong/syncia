//! A trial, as one folder sees it. The real folder is only read; the copy asks once a day what is in it, compares, and
//! tells how that ended. Without a trial the leader asks once a week, and both read again what differs.
use super::*;
use syncia_local::Report;

/// Which end of a trial this is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Trial {
    /// The person's folder. Nothing in it is ever changed.
    Real,
    Copy,
}
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Which {
    /// All that come after this one.
    After(Option<Path>),
    These(Vec<Path>),
}
/// A file and what is in it. `None`: it cannot be read now.
type Found = (Path, Option<Version>);

/// Files and bytes that are read before anything else gets its turn again.
const FILES: usize = 500;
const BYTES: u64 = 32 << 20;
/// A file that differs may just have been saved. It counts if it still does so long after, and nobody changed it since.
const LATER: Time = Duration::from_secs(60);
const TRIES: u32 = 10;
/// So many differences are looked at. More would tell nothing new.
const MOST: usize = 1000;
const NAMED: usize = 50;
/// A comparison of a folder that is synced for real waits so long, for everything else that a start brings.
const SETTLED: Time = Duration::from_secs(600);
/// The other laptop does not answer any more.
const SILENT: Time = Duration::from_secs(600);

/// A comparison on its way.
pub(super) struct Check {
    /// The copy's files that were not compared yet, in order.
    left: VecDeque<Path>,
    files: u64,
    /// What differed, and what the real folder had.
    differ: Vec<(Path, Version)>,
    asked: Option<Which>,
    heard: Time,
    tries: u32,
    sure: Vec<Path>,
}

impl Folder {
    pub fn trial(mut self, trial: Option<Trial>) -> Self {
        self.trial = trial;
        self.options.read_only = trial == Some(Trial::Real);
        self
    }
    /// How the last comparison ended.
    pub fn last_report(&self) -> Option<Report> {
        self.on.as_ref()?.0.report().ok().flatten()
    }
    /// The same, if all files were really read: not for the mark that only says when that begins.
    pub fn compared(&self) -> Option<Report> {
        self.last_report().filter(|r| r.files > 0 || !r.differ.is_empty())
    }
    /// Nothing is on its way, as far as both know.
    pub(super) fn calm(&self) -> bool {
        self.link.is_some() && !self.state().busy && !self.waiting() && self.theirs.is_some_and(|s| !s.busy)
    }
    /// This laptop asks, and the other one answers.
    fn asks(&self) -> bool {
        self.trial == Some(Trial::Copy) || self.trial.is_none() && self.me == Side::Leader
    }
    pub(super) fn answers(&self) -> bool {
        self.trial == Some(Trial::Real) || self.trial.is_none() && self.me == Side::Follower
    }
    /// The other laptop has compared.
    pub(super) fn take_report(&mut self, now: Time, report: Report) -> Res<()> {
        let (true, Some((place, _))) = (self.answers(), &mut self.on) else { return Ok(()) };
        check(place.set_report(&report), &mut self.error)?;
        if self.trial.is_none() {
            self.read_again(now, &report.differ)?
        }
        Ok(())
    }
    fn read_again(&mut self, now: Time, paths: &[Path]) -> Res<()> {
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        check(place.read_again(paths), &mut self.error)?;
        if !paths.is_empty() {
            self.timers.look = Some(now)
        }
        Ok(())
    }
    /// Once an hour, and after a start: is it time to compare?
    pub(super) fn plan_check(&mut self, now: Time) -> Res<()> {
        let Some((place, _)) = &self.on else { return Ok(()) };
        if self.check.as_ref().is_some_and(|c| c.asked.is_none() || c.heard + SILENT > now) {
            return Ok(());
        }
        let live = self.trial.is_none();
        if self.asks() && !(live && (self.saves_power)()) && check(place.comparison_due(live), &mut self.error)? {
            self.check = None;
            self.timers.check = Some(if live { now + SETTLED } else { now })
        }
        Ok(())
    }
    pub(super) fn stop_check(&mut self, now: Time) {
        if self.check.take().is_some() {
            self.timers.check = Some(now)
        }
    }
    /// Its time has come, and all is calm.
    pub(super) fn go_on_check(&mut self, now: Time) -> Res<()> {
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        let which = match &self.check {
            Some(c) => Which::These(c.differ.iter().map(|d| d.0.clone()).collect()),
            None => {
                let left = check(place.all_files(), &mut self.error)?.into();
                self.check = Some(Check { left, files: 0, differ: vec![], asked: None, heard: now, tries: 0, sure: vec![] });
                Which::After(None)
            }
        };
        self.ask_files(now, which);
        Ok(())
    }
    fn ask_files(&mut self, now: Time, which: Which) {
        let Some(c) = &mut self.check else { return };
        (c.asked, c.heard) = (Some(which.clone()), now);
        self.out.push(Talk::AskFiles(which))
    }
    /// The real folder: what is in these files?
    pub(super) fn tell_files(&mut self, which: Which) -> Res<()> {
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        let paths = match &which {
            Which::These(paths) => paths.clone(),
            Which::After(after) => {
                if after.is_none() || self.listed.is_empty() {
                    self.listed = check(place.all_files(), &mut self.error)?
                }
                let from = after.as_ref().map_or(0, |a| self.listed.partition_point(|p| p <= a));
                self.listed[from..].iter().take(FILES).cloned().collect()
            }
        };
        let most = if matches!(which, Which::These(_)) { u64::MAX } else { BYTES };
        let found = check(place.contents(&paths, most), &mut self.error)?;
        let found: Vec<Found> = paths.into_iter().zip(found).collect();
        let more = found.last().is_some_and(|f| matches!(which, Which::After(_)) && self.listed.last() != Some(&f.0));
        if !more {
            self.listed = vec![]
        }
        self.out.push(Talk::Files(which, found, more));
        Ok(())
    }
    /// The copy: this is in the real ones.
    pub(super) fn compare_files(&mut self, now: Time, which: Which, found: Vec<Found>, more: bool) -> Res<()> {
        let (Some((place, _)), Some(c)) = (&mut self.on, &mut self.check) else { return Ok(()) };
        if c.asked.take_if(|a| *a == which).is_none() {
            return Ok(());
        }
        let mut there: BTreeMap<Path, Option<Version>> = found.into_iter().collect();
        let last = there.keys().next_back().cloned().filter(|_| more);
        if let Which::After(_) = which {
            c.files += there.values().filter(|v| matches!(v, Some(Some(_)))).count() as u64;
            // Those that only the copy has.
            while let Some(path) = c.left.pop_front_if(|p| last.as_ref().is_none_or(|l| *p <= *l)) {
                there.entry(path).or_insert(Some(None));
            }
        }
        let paths: Vec<Path> = there.keys().cloned().collect();
        let here = check(place.contents(&paths, u64::MAX), &mut self.error)?;
        let differ = there.into_iter().zip(here).filter_map(|((path, there), here)| there.zip(here).filter(|(a, b)| a != b).map(|(there, _)| (path, there)));
        if let Which::After(_) = which {
            // What has a known reason must not take the place of what has none.
            c.differ.extend(differ.filter(|(path, _)| !place.may_differ(path)));
            c.differ.truncate(MOST);
            if last.is_some() {
                self.ask_files(now, Which::After(last));
                return Ok(());
            }
        } else {
            let before: BTreeMap<Path, Version> = std::mem::take(&mut c.differ).into_iter().collect();
            // What waits for something is no surprise: `syncia status` says so.
            for (path, there) in differ.filter(|(path, _)| !place.may_differ(path)) {
                if before.get(&path) == Some(&there) { c.sure.push(path) } else { c.differ.push((path, there)) }
            }
        }
        c.tries += 1;
        if !c.differ.is_empty() && c.tries < TRIES {
            self.timers.check = Some(now + LATER);
            return Ok(());
        }
        let Some(Check { files, mut sure, .. }) = self.check.take() else { return Ok(()) };
        sure.sort();
        if self.trial.is_none() {
            let report = check(place.compared(files, sure.clone()), &mut self.error)?;
            self.out.push(Talk::Report(report));
            return self.read_again(now, &sure);
        }
        sure.truncate(NAMED);
        if !sure.is_empty() {
            place.look_at_all();
            self.timers.look = Some(now)
        }
        let report = check(place.compared(files, sure), &mut self.error)?;
        self.out.push(Talk::Report(report));
        Ok(())
    }
}
