//! What a repository needs before it can be put in place: many small files, and git's objects.
use super::*;
use syncia_local::{Held, ObjectFiles, BLOCK};

/// Files that are asked for ahead of time, and their bytes.
const FILES: usize = 256;
const BYTES: u64 = 4 << 20;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Repo {
    /// Which objects are in the repository of this path, `X/.git`?
    AskObjects(Path),
    Objects(Path, ObjectFiles),
    /// Files that are not larger than one block, each as a whole.
    AskWhole(Vec<Want>),
    /// `None`: that file is not here any more.
    Whole(Want, Option<Vec<u8>>),
    /// There is a question about this part of a repository: what is in that version?
    AskState(Path, Hash),
    State(Path, Hash, Option<Vec<u8>>),
}

/// What is on its way for repositories, besides the large files.
#[derive(Default)]
pub(super) struct Small {
    left: BTreeMap<Path, Want>,
    asked: BTreeMap<Path, Want>,
    /// Repositories whose objects are fetched. `false`: the other laptop has not said yet which it has.
    repos: BTreeMap<Path, bool>,
    /// Something did not come.
    failed: bool,
    /// Something was asked for, and what comes after that is not done yet.
    pub begun: bool,
}
impl Small {
    pub fn len(&self) -> usize {
        self.left.len() + self.asked.len() + self.repos.len()
    }
    /// A large file did not come.
    pub fn lose(&mut self) {
        self.failed = !self.repos.is_empty() || !self.left.is_empty() || !self.asked.is_empty()
    }
}

impl Folder {
    /// These are to be fetched. What is on its way already goes on, if it is still the same version.
    pub(super) fn want(&mut self, wants: Vec<Want>) {
        for want in wants {
            if want.len > BLOCK as u64 || want.path.bytes().ends_with(b"/.git") {
                self.fetch.entry(want.path.clone()).and_modify(|f| if f.want != want { *f = Fetch::new(&want) }).or_insert_with(|| Fetch::new(&want));
            } else if self.small.asked.get(&want.path) != Some(&want) {
                self.small.begun = true;
                self.small.left.insert(want.path.clone(), want);
            }
        }
    }
    pub(super) fn ask_objects(&mut self, repos: Vec<Path>) {
        for repo in repos {
            if !self.small.repos.contains_key(&repo) {
                self.small.begun = true;
                self.small.repos.insert(repo.clone(), false);
                self.out.push(Talk::Repo(Repo::AskObjects(repo)))
            }
        }
    }
    /// The other laptop asks. It always gets an answer, or it would wait for ever.
    pub(super) fn tell_repo(&mut self, ask: Repo) -> Res<()> {
        let mut failed = Ok(());
        let mut look = |f: &mut dyn FnMut(&mut Place) -> Result<(), syncia_local::Error>| match &mut self.on {
            Some((place, _)) if failed.is_ok() => failed = check(f(place), &mut self.error),
            _ => {}
        };
        let mut out = vec![];
        match ask {
            Repo::AskObjects(repo) => {
                let mut files = ObjectFiles::default();
                look(&mut |place| Ok(files = place.object_files(&repo)?));
                out.push(Repo::Objects(repo, files))
            }
            Repo::AskWhole(wants) => for want in wants {
                let mut bytes = None;
                look(&mut |place| Ok(bytes = place.whole(&want)?));
                out.push(Repo::Whole(want, bytes))
            },
            Repo::AskState(path, version) => {
                let mut state = None;
                look(&mut |place| Ok(state = place.state(&path, version)?));
                out.push(Repo::State(path, version, state))
            }
            _ => {}
        }
        self.out.extend(out.into_iter().map(Talk::Repo));
        failed
    }
    /// After a round. The other laptop's side of a question is fetched, so that git can merge it; and once that has been done,
    /// the question is over.
    pub(super) fn hold(&mut self) -> Res<()> {
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        check(place.release(), &mut self.error)?;
        let held = check(place.held(), &mut self.error)?;
        self.held.retain(|path, h| held.iter().any(|(p, there)| p == path && h.0 == *there));
        let mut asks = vec![];
        for (path, there) in held {
            match self.held.get(&path) {
                None => {
                    self.held.insert(path.clone(), (there, None));
                    self.out.push(Talk::Repo(Repo::AskState(path, there)))
                }
                Some((_, None)) => {}
                Some((_, Some(theirs))) => match check(place.hold(&path, theirs, &self.peer), &mut self.error)? {
                    Held::Fetch => asks.push(place.objects_of(&path)),
                    Held::Ask => {}
                    Held::Mine => {
                        let row = place.row(&path);
                        if row.choice.is_none() && check(place.choose_once(&path, there), &mut self.error)? {
                            self.answers.push((vec![Question { here: row.here(), there: Some(there), lost: 0, answered: false, path }], Keep::Mine))
                        }
                    }
                },
            }
        }
        // Which branch is open there may be known only since now.
        check(place.end_moot(), &mut self.error)?;
        self.ask_objects(asks);
        Ok(())
    }
    pub(super) fn hear_repo(&mut self, talk: Repo) -> Res<()> {
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        match talk {
            Repo::Objects(repo, files) if self.small.repos.get(&repo) == Some(&false) => {
                let wants = check(place.told_objects(&repo, files), &mut self.error)?;
                // Nothing there would help. It is asked again later, not at once.
                self.small.failed |= wants.is_empty();
                self.small.repos.insert(repo, true);
                self.want(wants)
            }
            Repo::Whole(want, bytes) => {
                if self.small.asked.get(&want.path) != Some(&want) {
                    return Ok(());
                }
                self.small.asked.remove(&want.path);
                let right = match bytes {
                    Some(bytes) => check(place.add_whole(&want, &bytes), &mut self.error)?,
                    None => false,
                };
                self.small.failed |= !right
            }
            Repo::State(path, version, state) => {
                if self.held.get(&path).is_none_or(|held| held.0 != version) {
                    return Ok(());
                }
                let Some(state) = state else {
                    self.held.remove(&path); // asked again after the next round
                    return Ok(());
                };
                self.held.insert(path, (version, Some(state)));
                if !self.running {
                    self.hold()?
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// Asks for the next ones. When nothing is on its way any more, all is offered again, and now it is here.
    pub(super) fn fetch_small(&mut self, now: Time) -> Res<()> {
        let s = &mut self.small;
        let mut bytes: u64 = s.asked.values().map(|w| w.len).sum();
        let mut ask = vec![];
        // Not a few at a time.
        while s.asked.len() + ask.len() < FILES && bytes < BYTES && (s.asked.len() < FILES / 2 || !ask.is_empty()) {
            let Some((_, want)) = s.left.pop_first() else { break };
            bytes += want.len;
            ask.push(want)
        }
        if !ask.is_empty() {
            s.asked.extend(ask.iter().map(|w| (w.path.clone(), w.clone())));
            self.out.push(Talk::Repo(Repo::AskWhole(ask)))
        }
        if !self.small.left.is_empty() || !self.small.asked.is_empty() || !self.fetch.is_empty() {
            return Ok(());
        }
        // All that was asked for is here, which may tell what else is needed.
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        let failed = std::mem::take(&mut self.small.failed);
        if failed {
            place.forget_told();
            self.small.repos.clear();
            self.small.begun = false;
            self.timers.retry = Some(now + RETRY);
            return Ok(());
        }
        let mut wants = vec![];
        for (repo, told) in std::mem::take(&mut self.small.repos) {
            if !told {
                self.small.repos.insert(repo, false);
                continue;
            }
            let more = check(place.next_objects(&repo), &mut self.error)?;
            if !more.is_empty() {
                self.small.repos.insert(repo, true);
                wants.extend(more)
            }
        }
        if !wants.is_empty() {
            self.want(wants);
            return self.fetch_small(now);
        }
        self.small.begun = !self.small.repos.is_empty();
        self.again |= !self.small.begun;
        Ok(())
    }
}
