//! From what `synciad` says to what a person reads. No window here, so that every text can be tested.
use chrono::{Datelike, TimeZone};
use syncia::{
    config::{FolderConfig, Offered},
    daemon::{FolderStatus, Shown, Status},
    say,
    space::Space,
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
    /// What the other laptop is called.
    pub other: Option<String>,
    /// So many files go to the other laptop, and so many come from it.
    pub moving: [u32; 2],
    pub cards: Vec<Card>,
    pub folders: Vec<Row>,
    /// It changes nothing about whether it is safe to switch.
    pub space: Option<Space>,
    /// Folders that only the other laptop has.
    pub offered: Vec<Offered>,
}
/// One question. An answer names the versions that were shown, so it does not count for a file that changed since.
#[derive(Clone, PartialEq, Debug)]
pub struct Card {
    pub folder: String,
    /// What has happened, for somebody who does not see the window.
    pub title: String,
    pub ask: String,
    pub text: String,
    /// This laptop and the other one: what is there, and what the button says that keeps it so.
    pub sides: [(&'static str, &'static str); 2],
    /// What happens to the version that is not kept.
    pub after: String,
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
            return View { look: Look::Stopped, headline: "Syncia is not running".into(), detail, other: None, moving: [0; 2], cards: vec![], folders: vec![], space: None, offered: vec![] };
        }
    };
    let cards: Vec<Card> = say::questions(status).into_iter().map(|(folder, q)| card(folder, &q)).collect();
    let shared = || say::live(status).filter(|f| f.shared || !status.connected);
    let moving = [shared().map(|f| f.here.open).sum(), shared().filter_map(|f| f.there).map(|t| t.open).sum()];
    let (look, headline, detail) = headline(status, &cards, moving, clock);
    View { look, headline, detail, other: status.other.clone(), moving, cards, folders: status.folders.iter().map(|f| row(f, status.connected)).collect(), space: status.space.clone(), offered: status.offered.clone() }
}

fn headline(status: &Status, cards: &[Card], [to, from]: [u32; 2], clock: impl Fn(u64) -> String) -> (Look, String, String) {
    let other = status.other.as_deref();
    let live = || say::live(status);
    // A trial says nothing about the folders that are synced. Its own row tells how it goes.
    let cards = &cards[..cards.iter().filter(|c| live().next().is_none() || live().any(|f| f.name == c.folder)).count()];
    if let Some(f) = status.folders.iter().filter(|f| f.trial.is_none() || live().next().is_none()).find(|f| f.error.is_some()) {
        return (Look::Wrong, "Something is wrong".into(), format!("{}: {}", f.name, f.error.as_deref().unwrap_or_default()));
    }
    if status.outdated {
        return (Look::Wrong, "Update Syncia".into(), format!("{}.", say::OUTDATED));
    }
    if let (true, Some(o)) = (status.folders.is_empty(), status.offered.first()) {
        return (Look::Ask, format!("Add {} here too?", o.name), format!("{} has it already. Choose where it goes on this laptop.", other.unwrap_or("The other laptop")));
    }
    if status.folders.is_empty() {
        return (Look::Ask, "Choose a folder to sync".into(), "Add it here and, with the same name, on the other laptop.".into());
    }
    if let [first, rest @ ..] = cards {
        let mut detail = first.text.clone();
        if !status.connected {
            detail += &format!(" {} is away and gets your answer later.", other.unwrap_or("The other laptop"))
        }
        if !rest.is_empty() {
            detail += &format!(" {} after this.", count(rest.len(), "more question", "more questions"))
        }
        return (Look::Ask, first.ask.clone(), detail);
    }
    if !status.connected {
        // Only what this laptop knows: what was done on the other one since then may be anything.
        let had = status.same.map(|at| format!("Both had the same files at {}.", clock(at)));
        // It has not looked at everything yet that was saved here.
        let busy = live().any(|f| f.here.busy);
        let detail = match (to, had) {
            _ if busy => "What you changed goes over when it is back.".into(),
            (0, Some(had)) => format!("{had} What was done there since then isn't here."),
            (0, None) => "Open it on the same Wi-Fi.".into(),
            (n, _) => format!("{} over when it is back.", count(n as usize, "file goes", "files go")),
        };
        return (Look::Away, format!("{} is away", other.unwrap_or("The other laptop")), detail);
    }
    if live().next().is_none() {
        return (Look::Away, "Trying it out".into(), "Your real folder is only read. Nothing is synced for real yet.".into());
    }
    if live().all(|f| f.done) {
        let denied: Vec<_> = live().flat_map(|f| &f.denied).collect();
        return match denied[..] {
            [] => (Look::Safe, "Safe to switch".into(), "Both laptops have the same files.".into()),
            [one] => (Look::Safe, "Safe, except for one file".into(), format!("{one} can't be synced now.")),
            _ => (Look::Safe, format!("Safe, except for {} files", denied.len()), "They can't be synced now. Their folder lists them.".into()),
        };
    }
    // An answer that was given holds a folder up until the other laptop has it too.
    if to + from == 0 {
        if let Some(f) = live().find(|f| !f.shared) {
            return (Look::Busy, "Waiting for the other laptop".into(), format!("It has no folder named {} yet. Add it there too.", f.name));
        }
        return (Look::Busy, "Syncing".into(), "Comparing both laptops.".into());
    }
    let title = match (other, to, from) {
        (None, ..) => "Syncing".into(),
        (Some(name), _, 0) => format!("Syncing to {name}"),
        (Some(name), 0, _) => format!("Syncing from {name}"),
        (Some(name), ..) => format!("Syncing with {name}"),
    };
    (Look::Busy, title, format!("{} left. Keep both laptops open.", count((to + from) as usize, "file", "files")))
}
fn open(f: &FolderStatus) -> u32 {
    f.here.open + f.there.map_or(0, |t| t.open)
}
pub fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}
/// A folder of which only this is known.
pub fn silent(f: &FolderConfig) -> Row {
    Row { name: f.name.clone(), root: f.root.display().to_string(), text: String::new(), wrong: false, denied: vec![] }
}
fn row(f: &FolderStatus, connected: bool) -> Row {
    let text = match &f.error {
        Some(e) => e.clone(),
        None if let Some(t) = &f.trial => say::trial(t, f.shared),
        None if !connected => String::new(),
        None if !f.shared => "Not on the other laptop yet".into(),
        None if f.done => match f.compared.and_then(local) {
            Some(at) => format!("The same on both. All files were read and compared on {}", at.format("%-d %B")),
            None => "The same on both".into(),
        },
        None => match (open(f), f.questions.iter().filter(|q| !q.answered).count()) {
            (0, 0) => "Comparing".into(),
            (0, n) => count(n, "file waits for your answer", "files wait for your answer"),
            (n, _) => format!("{} on the way", count(n as usize, "file", "files")),
        },
    };
    let differ = || f.trial.iter().flat_map(|t| &t.differ);
    Row { name: f.name.clone(), root: f.root.display().to_string(), text, wrong: f.error.is_some() || differ().next().is_some(), denied: differ().chain(&f.denied).cloned().collect() }
}

fn card(folder: &str, files: &[&Shown]) -> Card {
    let one = files.len() == 1;
    let path = say::which(files);
    let name = if one && path == files[0].path { path.rsplit('/').next().unwrap_or_default() } else { &path };
    let is = if one { "is" } else { "are" };
    let pick = |a, b| if one { a } else { b };
    let (title, ask, text, sides) = match (&files[0].here, &files[0].there) {
        (None, _) => (
            format!("{path} {is} gone from this laptop"),
            format!("Delete {name}?"),
            pick("It is gone from this laptop.", "They are gone from this laptop."),
            [("Deleted here", pick("Delete it there too", "Delete them there")), (pick("Still has it", "Still has them"), pick("Bring it back", "Bring them back"))],
        ),
        (_, None) => (
            format!("{path} {is} gone from the other laptop"),
            format!("Delete {name}?"),
            pick("It is gone from the other laptop.", "They are gone from the other laptop."),
            [(pick("Still has it", "Still has them"), pick("Keep it on both", "Keep them on both")), ("Deleted there", pick("Delete it here too", "Delete them here"))],
        ),
        _ => (
            format!("{path} changed on both laptops"),
            format!("Which {name}?"),
            pick("It changed on both laptops.", "They changed on both laptops."),
            [("", pick("Keep this one", "Keep these")); 2],
        ),
    };
    let lost: usize = files.iter().map(|q| q.lost).sum();
    let mut after = String::from("What you don't keep stays in the old versions for 30 days.");
    if lost > 0 {
        after += &format!(" {} there already.", count(lost, "more version is", "more versions are"))
    }
    let both = files[0].here.is_some() && files[0].there.is_some();
    Card { folder: folder.into(), title, ask, text: text.into(), sides, after, files: files.iter().map(|q| say::name(&q.path)).collect(), shown: files.iter().map(|&q| q.clone()).collect(), both }
}

/// The two parts around what is not the same in two lines. `None`: they have too little in common.
pub fn apart<'a>(a: &'a str, b: &'a str) -> Option<[[&'a str; 3]; 2]> {
    let first = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum::<usize>();
    let last = a[first..].chars().rev().zip(b[first..].chars().rev()).take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum::<usize>();
    // Whole words are easier to read than single letters.
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let first = if word(a[first..].chars().next()) || word(b[first..].chars().next()) { a[..first].trim_end_matches(char::is_alphanumeric).len() } else { first };
    let ends = |t: &str| word(t[..t.len() - last].chars().last());
    let last = if ends(a) || ends(b) { a[a.len() - last..].trim_start_matches(char::is_alphanumeric).len() } else { last };
    let cut = |t: &'a str| [&t[..first], &t[first..t.len() - last], &t[t.len() - last..]];
    (a != b && (first + last) * 2 >= a.len().max(b.len())).then(|| [cut(a), cut(b)])
}
/// The time if it was today, or else the day too.
pub fn short(at: i64, now: i64) -> String {
    match (local(at), local(now)) {
        (Some(at), Some(now)) if at.date_naive() == now.date_naive() => at.format("%H:%M").to_string(),
        (Some(at), _) => at.format("%-d %b, %H:%M").to_string(),
        _ => "an unknown time".into(),
    }
}
/// The day and the time, for a list with a heading for each day.
pub fn day(at: i64, now: i64) -> (String, String) {
    let (Some(at), Some(now)) = (local(at), local(now)) else { return Default::default() };
    let day = match (now.date_naive() - at.date_naive()).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..7 => at.format("%A").to_string(),
        _ if at.year() == now.year() => at.format("%-d %B").to_string(),
        _ => at.format("%-d %B %Y").to_string(),
    };
    (day, at.format("%H:%M").to_string())
}
/// Of an old version: `2026-12-03`.
pub fn date(day: &str) -> String {
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").map_or(day.into(), |d| d.format("%-d %B").to_string())
}
fn local(at: i64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::Local.timestamp_opt(at, 0).single()
}
pub fn now() -> i64 {
    chrono::Local::now().timestamp()
}
/// With the day, because it may be read much later than it was written.
pub fn clock(at: u64) -> String {
    local(at as i64).map_or("an unknown time".into(), |at| at.format("%H:%M on %-d %B").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use syncia::{daemon::TrialStatus, folder::{State, Trial}};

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
                let space = bit(0).then(Space::default);
                let v = at(&Status { connected, same: Some(5), other: None, folders: folders.clone(), space, ..Status::default() });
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
        let mut s = Status { connected: false, same: Some(7), other: None, folders: vec![f.clone()], ..Status::default() };
        assert_eq!(at(&s).headline, "The other laptop is away");
        assert_eq!(at(&s).detail, "Both had the same files at <7>. What was done there since then isn't here.");
        s.other = Some("Aria".into());
        s.folders[0].here.open = 3;
        assert_eq!((&*at(&s).headline, &*at(&s).detail), ("Aria is away", "3 files go over when it is back."));
        s.folders[0].here.busy = true;
        assert_eq!(at(&s).detail, "What you changed goes over when it is back.");
        s.connected = true;
        s.folders[0].denied = vec!["db".into()];
        assert_eq!(at(&s).headline, "Safe, except for one file");
        f.done = false;
        f.here.open = 1;
        s.folders = vec![f.clone()];
        assert_eq!((&*at(&s).headline, &*at(&s).detail), ("Syncing to Aria", "1 file left. Keep both laptops open."));
        s.folders[0].there = Some(State { open: 2, ..State::default() });
        assert_eq!((&*at(&s).headline, at(&s).moving), ("Syncing with Aria", [1, 2]));
        s.folders[0].here.open = 0;
        assert_eq!(at(&s).headline, "Syncing from Aria");
        f.questions = vec![shown("a/b", true, true)];
        f.questions.extend((0..5).map(|i| shown(&format!("old/{i}"), false, true)));
        f.questions.push(shown("n", true, false));
        s.folders = vec![f];
        let v = at(&s);
        assert_eq!((v.look, &*v.headline, &*v.detail), (Look::Ask, "Delete 5 files in old?", "They are gone from this laptop. 2 more questions after this."));
        let titles: Vec<_> = v.cards.iter().map(|c| (&*c.title, &*c.ask, c.sides.map(|s| s.1), c.files.len())).collect();
        assert_eq!(titles, [
            ("5 files in old are gone from this laptop", "Delete 5 files in old?", ["Delete them there", "Bring them back"], 5),
            ("n is gone from the other laptop", "Delete n?", ["Keep it on both", "Delete it here too"], 1),
            ("a/b changed on both laptops", "Which b?", ["Keep this one"; 2], 1),
        ]);
    }
    #[test]
    fn on_the_other_one() {
        let offered = vec![Offered::new("Coding").unwrap()];
        let s = Status { connected: true, other: Some("Aria".into()), offered, ..Status::default() };
        assert_eq!((at(&s).look, &*at(&s).headline), (Look::Ask, "Add Coding here too?"));
        // Who has folders already sees it where a folder is added.
        let s = Status { folders: vec![folder("a")], ..s };
        assert_eq!((at(&s).look, at(&s).offered.len()), (Look::Safe, 1));
        for connected in [false, true] {
            assert_eq!(at(&Status { outdated: true, connected, ..s.clone() }).look, Look::Wrong)
        }
        assert!([".x", "a/b", "a\\b", "", "a\nodd", "a\u{202e}b"].iter().all(|n| Offered::new(n).is_none()))
    }
    /// A trial never makes anything green, nor takes the green away.
    #[test]
    fn trial() {
        let t = |clean, differ: &[&str]| TrialStatus { which: Trial::Real, clean, differ: differ.iter().map(|d| d.to_string()).collect(), git: false };
        let tried = |t| FolderStatus { trial: Some(t), ..folder("Try") };
        let only = at(&Status { connected: true, folders: vec![tried(t(Some(2), &[]))], ..Status::default() });
        assert_eq!((only.look, &*only.headline, &*only.folders[0].text), (Look::Away, "Trying it out", "Trial passed: 2 days without a difference"));
        let mut bad = tried(t(Some(0), &["x"]));
        bad.done = false;
        bad.here.open = 3;
        bad.questions = vec![shown("q", true, true)];
        for error in [None, Some("the disk is full".to_string())] {
            bad.error = error;
            let v = at(&Status { connected: true, folders: vec![bad.clone(), folder("a")], ..Status::default() });
            assert_eq!((v.look, v.moving, v.cards.len(), v.folders[0].wrong), (Look::Safe, [0; 2], 1, true));
            assert_eq!(v.folders[0].denied, ["x"])
        }
        assert_eq!(at(&Status { connected: true, folders: vec![bad], ..Status::default() }).look, Look::Wrong)
    }
    #[test]
    fn too_much() {
        let s = Space { bytes: 5_300_000_000, limit: 5_000_000_000, more: 10_000_000_000, until: Some("2026-12-03".into()), frees: 1_400_000_000 };
        assert_eq!(say::space(&s, date), "Old versions take 5.3 GB, more than 5.0 GB. Deleting those up to 3 December frees 1.4 GB.");
        assert_eq!(say::space(&Space { until: None, ..s }, date), "Old versions take 5.3 GB, more than 5.0 GB. All are from today, and those stay.")
    }
    #[test]
    fn what_differs() {
        assert_eq!(apart("let retry = 8;", "let retry = 13;"), Some([["let retry = ", "8", ";"], ["let retry = ", "13", ";"]]));
        assert_eq!(apart("größe: üb, 1", "größe: äb, 1"), Some([["größe: ", "üb", ", 1"], ["größe: ", "äb", ", 1"]]));
        assert_eq!(apart("a = 13", "a = 183"), Some([["a = ", "13", ""], ["a = ", "183", ""]]));
        assert_eq!(apart("a, b", "a, b, c"), Some([["a, b", "", ""], ["a, b", ", c", ""]]));
        for (a, b) in [("one", "two"), ("a", "a"), ("", "a"), ("mine", "the other one"), ("aa", "aaa")] {
            assert_eq!(apart(a, b), None, "{a} {b}")
        }
    }
    #[test]
    fn days() {
        let noon = local(1_700_000_000).unwrap().date_naive().and_hms_opt(12, 0, 0).unwrap().and_local_timezone(chrono::Local).unwrap().timestamp();
        let ago = |d: i64| day(noon - d * 86400, noon).0;
        assert_eq!([ago(0), ago(1), ago(3)], ["Today", "Yesterday", "Saturday"]);
        assert_eq!([ago(30), ago(330)], ["15 October", "19 December 2022"]);
        assert_eq!((&*short(noon, noon), &*short(noon - 86400, noon)), ("12:00", "13 Nov, 12:00"));
    }
}
