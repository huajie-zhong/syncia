//! What the icon beside the clock shows, and when it speaks up. It asks for as little attention as it can.
use crate::view::{Look, View};
use std::{collections::BTreeMap, time::Duration};

/// Since the program started.
pub type Time = Duration;

/// An agent that saves all the time would turn the icon green and blue for hours. So if it was green just now, it
/// turns green again only after this time.
const CALM: Time = Duration::from_secs(30);
const JUST_NOW: Time = Duration::from_secs(300);
/// A question that both laptops have a version for is told at once. Everything else may be over before anybody looks.
const PATIENT: Time = Duration::from_secs(600);
const WRONG: Time = Duration::from_secs(60);
/// If `synciad` fails it is started again, after so many seconds, and later every time after the last of these.
const AGAIN: [u64; 4] = [5, 30, 120, 600];

#[derive(Default)]
pub struct Tray {
    /// When the icon was green last, and since when it could be.
    green: Option<Time>,
    could: Option<Time>,
    is_green: bool,
    /// What a person might have to know, since when, and whether it was told.
    news: BTreeMap<String, (Time, bool)>,
    /// A person asked from the menu, where nothing else shows the answer.
    answer: Option<(String, String)>,
}
#[derive(PartialEq, Debug)]
pub struct Shown {
    pub look: Look,
    /// Title and text of a notice.
    pub notice: Option<(String, String)>,
    /// When something changes even if there is no new status.
    pub next: Option<Time>,
}
impl Tray {
    /// What a person asked for has ended like this. It is told once.
    pub fn answers(&mut self, view: &View) {
        self.answer = Some((view.headline.clone(), view.detail.clone()))
    }
    pub fn show(&mut self, now: Time, view: &View) -> Shown {
        let mut next = vec![];
        let look = if view.look == Look::Safe {
            let could = *self.could.get_or_insert(now);
            let calm = could + CALM;
            if self.is_green || now >= calm || self.green.is_none_or(|t| now > t + JUST_NOW) {
                self.is_green = true;
                Look::Safe
            } else {
                next.push(calm);
                Look::Busy
            }
        } else {
            if std::mem::take(&mut self.is_green) {
                self.green = Some(now)
            }
            self.could = None;
            view.look
        };
        let notice = self.notice(now, view, &mut next);
        let notice = self.answer.take().or(notice);
        Shown { look, notice, next: next.into_iter().min() }
    }
    fn notice(&mut self, now: Time, view: &View, next: &mut Vec<Time>) -> Option<(String, String)> {
        // While nobody knows, nothing is over. It would be told twice.
        if view.look == Look::Stopped {
            return None;
        }
        let mut all: Vec<_> = view.cards.iter().map(|c| (format!("{}: {}", c.folder, c.title), if c.both { Time::ZERO } else { PATIENT })).collect();
        all.extend(view.folders.iter().filter(|f| f.wrong).map(|f| (format!("{}: {}", f.name, f.text), WRONG)));
        self.news.retain(|text, _| all.iter().any(|a| a.0 == *text));
        let mut due = vec![];
        for (text, wait) in all {
            let (since, told) = self.news.entry(text.clone()).or_insert((now, false));
            if *told {
                continue;
            }
            if now >= *since + wait {
                *told = true;
                due.push(text)
            } else {
                next.push(*since + wait)
            }
        }
        match &due[..] {
            [] => None,
            [one] => Some((view.headline.clone(), one.clone())),
            [first, rest @ ..] => Some((view.headline.clone(), format!("{first}, and {} more", rest.len()))),
        }
    }
}

/// When to start `synciad` again.
#[derive(Default)]
pub struct Again {
    failed: usize,
    ran_since: Option<Time>,
}
impl Again {
    pub fn runs(&mut self, now: Time) {
        self.ran_since.get_or_insert(now);
    }
    /// It has failed. Returns how long to wait.
    pub fn wait(&mut self, now: Time) -> Time {
        if self.ran_since.take().is_some_and(|t| now >= t + PATIENT) {
            self.failed = 0
        }
        self.failed += 1;
        Duration::from_secs(AGAIN[self.failed.min(AGAIN.len()) - 1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Card;
    fn view(look: Look, cards: &[(&str, bool)]) -> View {
        let card = |&(title, both): &(&str, bool)| Card { folder: "a".into(), title: title.into(), ask: String::new(), text: String::new(), sides: [("", ""); 2], after: String::new(), files: vec![], shown: vec![], both };
        View { look, headline: "h".into(), detail: String::new(), other: None, moving: [0; 2], cards: cards.iter().map(card).collect(), folders: vec![], space: None, offered: vec![] }
    }
    const S: fn(u64) -> Time = Duration::from_secs;
    #[test]
    fn calm() {
        let (mut t, safe, busy) = (Tray::default(), view(Look::Safe, &[]), view(Look::Busy, &[]));
        assert_eq!(t.show(S(0), &safe).look, Look::Safe);
        assert_eq!(t.show(S(10), &busy).look, Look::Busy); // never green for too long
        let s = t.show(S(12), &safe);
        assert_eq!((s.look, s.next), (Look::Busy, Some(S(42))));
        assert_eq!(t.show(S(20), &busy).look, Look::Busy);
        assert_eq!(t.show(S(42), &safe).look, Look::Busy);
        assert_eq!(t.show(S(72), &safe), Shown { look: Look::Safe, notice: None, next: None });
        // After a long time away, at once.
        t.show(S(80), &view(Look::Away, &[]));
        assert_eq!(t.show(S(9000), &safe).look, Look::Safe)
    }
    #[test]
    fn told_once() {
        let mut t = Tray::default();
        let both = view(Look::Ask, &[("x", true), ("gone", false)]);
        let s = t.show(S(0), &both);
        assert_eq!((s.notice, s.next), (Some(("h".into(), "a: x".into())), Some(S(600))));
        assert_eq!(t.show(S(599), &both).notice, None);
        assert_eq!(t.show(S(600), &both).notice, Some(("h".into(), "a: gone".into())));
        t.show(S(601), &view(Look::Stopped, &[]));
        assert_eq!(t.show(S(602), &both), Shown { look: Look::Ask, notice: None, next: None });
        // Answered, and later the same again.
        t.show(S(700), &view(Look::Busy, &[]));
        assert!(t.show(S(800), &both).notice.is_some())
    }
    #[test]
    fn an_answer() {
        let (mut t, mut safe) = (Tray::default(), view(Look::Safe, &[]));
        safe.detail = "d".into();
        assert_eq!(t.show(S(0), &safe).notice, None);
        t.answers(&safe);
        assert_eq!(t.show(S(1), &safe).notice, Some(("h".into(), "d".into())));
        assert_eq!(t.show(S(2), &safe).notice, None)
    }
    #[test]
    fn again() {
        let mut a = Again::default();
        assert_eq!([0, 1, 2, 3, 4].map(|i| a.wait(S(i)).as_secs()), [5, 30, 120, 600, 600]);
        a.runs(S(10));
        assert_eq!(a.wait(S(20)).as_secs(), 600);
        a.runs(S(30));
        a.runs(S(700));
        assert_eq!(a.wait(S(701)).as_secs(), 5)
    }
}
