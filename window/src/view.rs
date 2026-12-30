//! From what `synciad` says to what a person reads. No window here, so that every text can be tested.
use syncia::{
    config::FolderConfig,
    daemon::{FolderStatus, Shown, Status},
    say,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// Green, and only this one. Nothing that is not known may look like this.
    Safe,
    Busy,
    Away,
    /// A person has to do something.
    Ask,
    Wrong,
    /// `synciad` does not run.
    Stopped,
}
#[derive(Clone, PartialEq, Debug)]
pub struct View {
    pub look: Look,
    pub headline: String,
    pub detail: String,
    pub cards: Vec<Card>,
    pub folders: Vec<Row>,
}
/// One question. An answer names the versions that were shown, so it does not count for a file that changed since.
#[derive(Clone, PartialEq, Debug)]
pub struct Card {
    pub folder: String,
    pub title: String,
    pub text: String,
    /// What the two buttons say: keep what is on this laptop, and what is on the other one.
    pub here: &'static str,
    pub there: &'static str,
    pub files: Vec<String>,
    pub shown: Vec<Shown>,
    /// Both laptops have a version. Such a question cannot wait for long: people go on working with one of them.
    pub both: bool,
}
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub name: String,
    pub root: String,
    pub text: String,
    pub wrong: bool,
    pub denied: Vec<String>,
}

/// Why there is no status.
#[derive(Clone, PartialEq, Debug)]
pub enum Gone {
    /// A person stopped it.
    Stopped,
    Failed(String),
}

/// `clock`: how to write a time. Without a status there are no folders, but whoever knows them may add them.
pub fn view(status: Result<&Status, &Gone>, clock: impl Fn(u64) -> String) -> View {
    let status = match status {
        Ok(status) => status,
        Err(gone) => {
            let detail = match gone {
                Gone::Stopped => "Nothing is synced until you start it.".into(),
                Gone::Failed(why) => why.clone(),
            };
            return View { look: Look::Stopped, headline: "Syncia is not running".into(), detail, cards: vec![], folders: vec![] };
        }
    };
    let cards: Vec<Card> = say::questions(status).into_iter().map(|(folder, q)| card(folder, &q)).collect();
    let (look, headline, detail) = headline(status, cards.len(), clock);
    View { look, headline, detail, cards, folders: status.folders.iter().map(|f| row(f, status.connected)).collect() }
}

fn headline(status: &Status, questions: usize, clock: impl Fn(u64) -> String) -> (Look, String, String) {
    let away = || match status.same {
        Some(at) => format!("Both laptops had the same files until about {}. What was done on the other one since then isn't here.", clock(at)),
        None => "Open the other laptop on the same Wi-Fi.".into(),
    };
    if let Some(f) = status.folders.iter().find(|f| f.error.is_some()) {
        return (Look::Wrong, "Something is wrong".into(), format!("{}: {}", f.name, f.error.as_deref().unwrap_or_default()));
    }
    if status.folders.is_empty() {
        return (Look::Ask, "Choose a folder to sync".into(), "Add it here and, with the same name, on the other laptop.".into());
    }
    if questions > 0 {
        let mut detail = count(questions, "question waits", "questions wait");
        if !status.connected {
            detail += &format!(" for you. Not connected: {}", lower(&away()))
        } else {
            detail += " for you. Everything else goes on."
        }
        return (Look::Ask, "Needs you".into(), detail);
    }
    if !status.connected {
        return (Look::Away, "Not connected".into(), away());
    }
    if status.folders.iter().all(|f| f.done) {
        let denied: Vec<_> = status.folders.iter().flat_map(|f| &f.denied).collect();
        return match denied[..] {
            [] => (Look::Safe, "Safe to switch".into(), "Both laptops have the same files.".into()),
            [one] => (Look::Safe, "Safe to switch, except for one file".into(), format!("{one} can't be synced now.")),
            _ => (Look::Safe, format!("Safe to switch, except for {} files", denied.len()), "They can't be synced now. The folder below lists them.".into()),
        };
    }
    // An answer that was given holds a folder up until the other laptop has it too.
    let moving: u32 = status.folders.iter().filter(|f| f.shared).map(open).sum();
    if moving == 0 {
        if let Some(f) = status.folders.iter().find(|f| !f.shared) {
            return (Look::Busy, "Waiting for the other laptop".into(), format!("It has no folder named {} yet. Add it there too.", f.name));
        }
        return (Look::Busy, "Syncing".into(), "Comparing both laptops.".into());
    }
    (Look::Busy, "Syncing".into(), format!("{} on the way.", count(moving as usize, "file is", "files are")))
}
fn open(f: &FolderStatus) -> u32 {
    f.here.open + f.there.map_or(0, |t| t.open)
}
pub fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}
fn lower(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or(String::new(), |first| first.to_lowercase().chain(c).collect())
}

/// A folder of which only this is known.
pub fn silent(f: &FolderConfig) -> Row {
    Row { name: f.name.clone(), root: f.root.display().to_string(), text: String::new(), wrong: false, denied: vec![] }
}
fn row(f: &FolderStatus, connected: bool) -> Row {
    let text = match &f.error {
        Some(e) => e.clone(),
        None if !connected => String::new(),
        None if !f.shared => "Not on the other laptop yet".into(),
        None if f.done => "The same on both".into(),
        None => match (open(f), f.questions.iter().filter(|q| !q.answered).count()) {
            (0, 0) => "Comparing".into(),
            (0, n) => count(n, "file waits for your answer", "files wait for your answer"),
            (n, _) => format!("{} on the way", count(n as usize, "file", "files")),
        },
    };
    Row { name: f.name.clone(), root: f.root.display().to_string(), text, wrong: f.error.is_some(), denied: f.denied.clone() }
}

fn card(folder: &str, files: &[&Shown]) -> Card {
    let one = files.len() == 1;
    let what = say::which(files);
    let is = if one { "is" } else { "are" };
    let (them, versions) = if one { ("it", "version") } else { ("them", "versions") };
    let (title, mut text, here, there) = match (&files[0].here, &files[0].there) {
        (None, _) => (
            format!("{what} {is} gone from this laptop"),
            format!("The other laptop still has {them}. What is deleted stays in the old versions for 30 days."),
            if one { "Delete it there too" } else { "Delete them there too" },
            if one { "Bring it back" } else { "Bring them back" },
        ),
        (_, None) => (
            format!("{what} {is} gone from the other laptop"),
            format!("This laptop still has {them}. What is deleted stays in the old versions for 30 days."),
            if one { "Keep it on both" } else { "Keep them on both" },
            if one { "Delete it here too" } else { "Delete them here too" },
        ),
        _ => (
            format!("{what} changed on both laptops"),
            format!("Which {versions} should both have? The other {} the old versions for 30 days.", if one { "one stays in" } else { "ones stay in" }),
            "Keep this laptop's",
            "Keep the other laptop's",
        ),
    };
    let lost: usize = files.iter().map(|q| q.lost).sum();
    if lost > 0 {
        text += &format!(" {} there already.", count(lost, "more version is", "more versions are"))
    }
    let both = files[0].here.is_some() && files[0].there.is_some();
    Card { folder: folder.into(), title, text, here, there, files: files.iter().map(|q| q.path.clone()).collect(), shown: files.iter().map(|&q| q.clone()).collect(), both }
}

/// With the day, because it may be read much later than it was written.
pub fn clock(at: u64) -> String {
    use chrono::{Local, TimeZone};
    Local.timestamp_opt(at as i64, 0).single().map_or("an unknown time".into(), |at| at.format("%H:%M on %-d %B").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use syncia::folder::State;

    fn folder(name: &str) -> FolderStatus {
        FolderStatus { name: name.into(), root: "/x".into(), shared: true, there: Some(State::default()), done: true, ..FolderStatus::default() }
    }
    fn at(status: &Status) -> View {
        view(Ok(status), |t| format!("<{t}>"))
    }
    fn shown(path: &str, here: bool, there: bool) -> Shown {
        Shown { path: path.into(), here: here.then(|| "aa".into()), there: there.then(|| "bb".into()), lost: 0, answered: false }
    }
    /// Every combination: green says that all is known to be the same, and nothing else is green.
    #[test]
    fn never_green_by_mistake() {
        let mut green = 0;
        for bits in 0..1u32 << 7 {
            let bit = |i: u32| bits >> i & 1 == 1;
            let mut f = folder("a");
            f.shared = bit(0);
            f.error = bit(1).then(|| "broken".into());
            // As `Folder::done` is: not with an open question, nor without the other laptop.
            f.done = bit(2) && !bit(3) && f.shared;
            if bit(3) {
                f.questions = vec![Shown { answered: bit(4), ..shown("x", true, true) }]
            }
            let folders = match (bit(5), bit(6)) {
                (false, _) => vec![f.clone()],
                (true, false) => vec![folder("b"), f.clone()],
                (true, true) => vec![],
            };
            for connected in [false, true] {
                let v = at(&Status { connected, same: Some(5), other: None, folders: folders.clone() });
                let truth = connected && !folders.is_empty() && f.done && f.error.is_none();
                assert_eq!(v.look == Look::Safe, truth, "{folders:?}");
                assert_eq!(v.headline.starts_with("Safe"), truth);
                assert!(!v.detail.is_empty());
                green += truth as u32
            }
        }
        assert!(green > 0);
        for gone in [Gone::Stopped, Gone::Failed("the disk is full".into())] {
            assert_eq!(view(Err(&gone), |_| String::new()).look, Look::Stopped)
        }
    }
    #[test]
    fn texts() {
        let mut f = folder("Coding");
        let mut s = Status { connected: false, same: Some(7), other: None, folders: vec![f.clone()] };
        assert_eq!(at(&s).detail, "Both laptops had the same files until about <7>. What was done on the other one since then isn't here.");
        s.connected = true;
        s.folders[0].denied = vec!["db".into()];
        assert_eq!(at(&s).headline, "Safe to switch, except for one file");
        f.done = false;
        f.here.open = 1;
        s.folders = vec![f.clone()];
        assert_eq!(at(&s).detail, "1 file is on the way.");
        f.questions = vec![shown("a/b", true, true)];
        f.questions.extend((0..5).map(|i| shown(&format!("old/{i}"), false, true)));
        f.questions.push(shown("n", true, false));
        s.folders = vec![f];
        let v = at(&s);
        assert_eq!((v.look, v.detail.as_str()), (Look::Ask, "3 questions wait for you. Everything else goes on."));
        let titles: Vec<_> = v.cards.iter().map(|c| (c.title.as_str(), c.here, c.there, c.files.len())).collect();
        assert_eq!(titles, [
            ("5 files in old are gone from this laptop", "Delete them there too", "Bring them back", 5),
            ("n is gone from the other laptop", "Keep it on both", "Delete it here too", 1),
            ("a/b changed on both laptops", "Keep this laptop's", "Keep the other laptop's", 1),
        ]);
    }
}
