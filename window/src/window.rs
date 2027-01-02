//! The window: puts a `View` into it, and does what its buttons say. Whatever takes time has a thread of its own.
use crate::{
    old::{self, Version},
    run,
    ui::{BarState, FolderData, HalfData, MainWindow, OfferData, Page, QuestionData, RowData, VersionData},
    view::{self, Card, Gone, Look, View},
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};
use syncia::{
    compare::{Compared, Side},
    config::{self, Config, FolderConfig},
    daemon::{self, Ask, Shown, Status},
    say,
};

/// So many files a question lists, and so many rows the list has.
const MOST: usize = 100;
const NOT_RUNNING: &str = "Syncia is not running.";

fn model<T: Clone + 'static>(all: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(all.collect::<Vec<_>>()))
}
fn listed(files: &[String]) -> SharedString {
    let mut text = files[..files.len().min(MOST)].join("\n");
    if files.len() > MOST {
        text += &format!("\nand {} more", files.len() - MOST)
    }
    text.into()
}
/// Shows `view`. What did not change is left alone, so that a list stays where it was while something is synced.
/// `most`: so many files were on the way at once.
pub fn show(ui: &MainWindow, view: &View, before: Option<&View>, most: u32) {
    let other = view.other.as_deref().unwrap_or("The other laptop");
    let [to, from] = view.moving;
    ui.set_running(view.look != Look::Stopped);
    ui.set_safe(view.look == Look::Safe);
    ui.set_away(view.look == Look::Away);
    ui.set_headline(view.headline.as_str().into());
    ui.set_detail(view.detail.as_str().into());
    ui.set_other(other.into());
    ui.set_bar(match view.look {
        Look::Safe => BarState::Joined,
        Look::Busy | Look::Ask if to == 0 && from > 0 => BarState::ToMe,
        Look::Busy | Look::Ask => BarState::ToOther,
        Look::Away => BarState::Away,
        Look::Wrong | Look::Stopped => BarState::Apart,
    });
    ui.set_done(1. - (to + from) as f32 / most.max(to + from).max(1) as f32);
    ui.set_space(view.space.as_ref().map_or("".into(), |s| say::space(s, view::date).into()));
    ui.set_more(view.space.as_ref().map_or("".into(), |s| format!("Allow {}", say::size(s.more).replace(".0", "")).into()));
    ui.set_can_delete(view.space.as_ref().is_some_and(|s| s.until.is_some()));
    if before.is_none_or(|b| b.offered != view.offered) {
        ui.set_offered(model(view.offered.iter().map(|o| OfferData { name: o.name.as_str().into(), trial: o.trial.is_some() })))
    }
    let card = view.cards.first();
    if before.is_none_or(|b| b.cards.first() != card || b.other != view.other) {
        ui.set_kept(0);
        if let Some(card) = card {
            show_question(ui, card, &Compared::default(), other)
        }
        ui.set_asked(card.is_some())
    }
    if before.is_none_or(|b| b.folders != view.folders) {
        if before.is_some_and(|b| b.folders.iter().map(|f| &f.name).ne(view.folders.iter().map(|f| &f.name))) {
            ui.set_folder(-1)
        }
        ui.set_folders(model(view.folders.iter().map(|f| FolderData {
            name: f.name.as_str().into(),
            root: f.root.as_str().into(),
            text: f.text.as_str().into(),
            wrong: f.wrong,
            denied: if f.denied.is_empty() { "".into() } else { format!("Can't be synced now:\n{}", listed(&f.denied)).into() },
        })))
    }
}
/// The question, and what is known of its two versions by now.
pub fn show_question(ui: &MainWindow, card: &Card, seen: &Compared, other: &str) {
    let marks = marks(seen.here.as_ref(), seen.there.as_ref());
    let half = |i: usize, side: &Option<Side>, name: &str, note: &str| {
        let (state, action) = card.sides[i];
        let mut out = HalfData { name: name.into(), note: note.into(), line1: state.into(), action: action.into(), ..HalfData::default() };
        if let Some(side) = side {
            let saved = format!("Saved {}", view::short(side.time, view::now()));
            let more = match side.lines {
                Some(0) => "No line is only here".into(),
                Some(n) => view::count(n, "line is only here", "lines are only here"),
                None => say::size(side.size),
            };
            (out.line1, out.line2) = if state.is_empty() { (saved.into(), more.into()) } else { (state.into(), saved.into()) };
            put(&mut out, &marks[i])
        } else if card.files.len() > 1 {
            out.line2 = view::count(card.files.len(), "file", "files").into()
        }
        out
    };
    let place = if let [one] = &card.files[..] { format!("{}/{one}. ", card.folder) } else { format!("In {}. ", card.folder) };
    ui.set_question(QuestionData {
        left: half(0, &seen.here, &ui.get_me(), "this laptop"),
        right: half(1, &seen.there, other, ""),
        after: (place + &card.after).into(),
        files: if card.files.len() > 1 { listed(&card.files) } else { "".into() },
    })
}
type Marked = [String; 3];
fn put(half: &mut HalfData, [before, differs, behind]: &Marked) {
    (half.before, half.differs, half.behind) = (before.into(), differs.into(), behind.into())
}
/// The first line that is only in one version, for each, and in it what differs. So much of it as there is room for.
fn marks(a: Option<&Side>, b: Option<&Side>) -> [Marked; 2] {
    let first = |s: Option<&Side>| s.and_then(|s| s.first.clone()).unwrap_or_default();
    let (a, b) = (first(a), first(b));
    let cut = |t: &str, most: usize| if t.chars().count() > most { t.chars().take(most - 1).chain(['…']).collect() } else { t.to_string() };
    match view::apart(&a, &b) {
        Some(both) => both.map(|[before, differs, behind]| {
            let skip = before.chars().count().saturating_sub(if before.chars().count() + differs.chars().count() + behind.chars().count() > 20 { 8 } else { 20 });
            let before: String = if skip > 1 { ['…'].into_iter().chain(before.chars().skip(skip)).collect() } else { before.into() };
            let differs = cut(differs, 11);
            let room = 20usize.saturating_sub(before.chars().count() + differs.chars().count()).max(1);
            [before, differs, cut(behind, room)]
        }),
        None => [&a, &b].map(|t| [cut(t, 21), String::new(), String::new()]),
    }
}

/// A row of the list: where the file is, and how it is.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub folder: String,
    pub path: String,
    pub time: i64,
    /// See `RowData`.
    pub state: i32,
}
/// `within`: all are in this folder, so its name says nothing.
pub fn show_files(ui: &MainWindow, all: &[Line], within: bool) {
    let (now, mut last) = (view::now(), String::new());
    ui.set_gone(all.iter().filter(|l| l.state == 3).count() as i32);
    ui.set_rows(model(all.iter().map(|l| {
        let (day, time) = if l.state == 3 { ("Deleted".into(), String::new()) } else { view::day(l.time, now) };
        let heading = if day == last { "" } else { &day };
        let (dir, name) = l.path.rsplit_once('/').unwrap_or(("", &l.path));
        let row = RowData { heading: heading.into(), time: time.into(), name: name.into(), folder: if within { dir } else { &l.folder }.into(), state: l.state };
        last = day;
        row
    })))
}
pub fn show_versions(ui: &MainWindow, all: &[Version]) {
    let (now, mut last) = (view::now(), String::new());
    ui.set_file_there(all.iter().any(|v| v.compared.there.is_some()));
    ui.set_versions(model(all.iter().map(|v| {
        let (day, time) = view::day(v.time, now);
        let heading = if day == last { "" } else { &day };
        let row = VersionData { heading: heading.into(), time: time.into(), text: differs(v).into(), size: say::size(v.old.size).into() };
        last = day;
        row
    })))
}
fn differs(v: &Version) -> String {
    match v.compared.differ() {
        _ if v.compared.there.is_none() => "Before it was deleted".into(),
        Some(0) => "No line differs".into(),
        Some(n) => view::count(n, "line differs", "lines differ"),
        None => "Another version".into(),
    }
}
/// One old version beside the one now.
pub fn show_version(ui: &MainWindow, v: &Version) {
    let marks = marks(v.compared.here.as_ref(), v.compared.there.as_ref());
    let (day, time) = view::day(v.time, view::now());
    let mut then = HalfData { name: format!("{day} {time}").into(), line1: differs(v).into(), line2: say::size(v.old.size).into(), action: "Bring this one back".into(), ..HalfData::default() };
    put(&mut then, &marks[0]);
    let mut now = HalfData { name: "Now".into(), line1: "Deleted".into(), ..HalfData::default() };
    if let Some(side) = &v.compared.there {
        now.line1 = format!("Saved {}", view::short(side.time, view::now())).into();
        now.line2 = say::size(side.size).into();
        put(&mut now, &marks[1])
    }
    ui.set_then(then);
    ui.set_now(now)
}
/// It ended while it was asked. Windows' words for that mean nothing to a person.
fn ended(e: io::Error) -> io::Error {
    use io::ErrorKind::*;
    if matches!(e.kind(), ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof) { io::Error::other(NOT_RUNNING) } else { e }
}
/// Why the list is asked for again.
enum Again {
    /// Something was synced or saved, maybe many times in a second.
    News,
    Person,
}
/// What the buttons need to know. A question is answered as it was shown.
#[derive(Default)]
struct Seen {
    view: Option<View>,
    /// So many files were on the way at once, since it was not busy last.
    most: u32,
    lines: Vec<Line>,
    /// What the list shows: with this in the name, and only of this folder.
    find: (String, Option<String>),
    /// The question whose versions were asked for last, and whether the other laptop was there.
    asked: Option<(Vec<Shown>, bool)>,
    /// The file whose old versions are shown.
    file: Option<(FolderConfig, String)>,
    versions: Vec<Version>,
    undo: Vec<(FolderConfig, old::Done)>,
    /// The process that shows a code.
    code: Option<u32>,
}
struct App {
    home: PathBuf,
    ui: Weak<MainWindow>,
    seen: Mutex<Seen>,
    list: Sender<Again>,
    /// The file that was opened last. What is found for an older one does not count.
    opened: AtomicU64,
}
impl App {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn ui(&self, f: impl FnOnce(MainWindow) + Send + 'static) {
        let _ = self.ui.upgrade_in_event_loop(f);
    }
    /// Does something that takes time, and shows that, and what went wrong.
    fn work<T: Send + 'static>(self: &Arc<Self>, doing: &str, f: impl FnOnce(&App) -> io::Result<T> + Send + 'static, then: impl FnOnce(&MainWindow, T) + Send + 'static) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_doing(doing.into());
            ui.set_problem("".into())
        }
        let app = self.clone();
        thread::spawn(move || {
            let done = f(&app);
            app.ui(move |ui| {
                ui.set_doing("".into());
                match done {
                    Ok(x) => then(&ui, x),
                    Err(e) => ui.set_problem(e.to_string().into()),
                }
            })
        });
    }
    fn tell(self: &Arc<Self>, now: Result<&Status, &Gone>) {
        let mut new = view::view(now, |at| view::short(at as i64, view::now()));
        if now.is_err() {
            new.folders = Config::load(&self.home).iter().flat_map(|c| &c.folders).map(view::silent).collect();
            new.other = config::other(&self.home)
        }
        let connected = now.is_ok_and(|s| s.connected);
        let _ = self.list.send(Again::News);
        let app = self.clone();
        self.ui(move |ui| {
            if ui.get_problem() == NOT_RUNNING && new.look != Look::Stopped {
                ui.set_problem("".into())
            }
            let mut seen = app.seen();
            seen.most = if new.look == Look::Busy { seen.most.max(new.moving.iter().sum()) } else { 0 };
            show(&ui, &new, seen.view.as_ref(), seen.most);
            let ask = new.cards.first().map(|c| (c.shown.clone(), connected));
            if ask != seen.asked {
                seen.asked = ask;
                if let Some(card) = new.cards.first().filter(|c| c.files.len() == 1) {
                    app.compare(card.clone())
                }
            }
            seen.view = Some(new)
        })
    }
    /// Asks what is in the two versions, which the other laptop has to tell.
    fn compare(self: &Arc<Self>, card: Card) {
        let app = self.clone();
        thread::spawn(move || {
            let Ok(Some(seen)) = daemon::ask::<Compared>(&app.home, &Ask::Compare(card.folder.clone(), card.shown[0].clone())) else { return };
            let app2 = app.clone();
            app.ui(move |ui| {
                if app2.seen().view.as_ref().and_then(|v| v.cards.first()) == Some(&card) {
                    show_question(&ui, &card, &seen, &ui.get_other())
                }
            })
        });
    }
    /// Keeps the list as it should be: at once when a person wants something else, and else at most once a second.
    fn list(self: &Arc<Self>, again: Receiver<Again>) {
        let mut last: Option<Instant> = None;
        while let Ok(mut why) = again.recv() {
            while let (Again::News, Some(wait)) = (&why, last.and_then(|t| Duration::from_secs(1).checked_sub(t.elapsed()))) {
                match again.recv_timeout(wait) {
                    Ok(more) => why = more,
                    Err(_) => break,
                }
            }
            while again.try_recv().is_ok() {}
            let find = self.seen().find.clone();
            let lines = self.lines(&find.0, find.1.as_deref());
            last = Some(Instant::now());
            let app = self.clone();
            self.ui(move |ui| {
                let mut seen = app.seen();
                if seen.find == find && (seen.lines != lines || matches!(why, Again::Person)) {
                    show_files(&ui, &lines, find.1.is_some());
                    seen.lines = lines
                }
            })
        }
    }
    fn lines(&self, find: &str, only: Option<&str>) -> Vec<Line> {
        let asked: BTreeSet<(String, String)> = {
            let seen = self.seen();
            seen.view.iter().flat_map(|v| &v.cards).flat_map(|c| c.files.iter().map(|f| (c.folder.clone(), f.clone()))).collect()
        };
        let files = daemon::ask::<Vec<daemon::File>>(&self.home, &Ask::Recent(find.into(), MOST, only.map(Into::into))).ok().flatten().unwrap_or_default();
        let mut lines: Vec<Line> = files.into_iter().map(|f| {
            let at = (f.folder, f.path);
            let state = if asked.contains(&at) { 2 } else { !f.same as i32 };
            Line { folder: at.0, path: at.1, time: f.time, state }
        }).collect();
        if !find.is_empty() {
            // A person who misses a file looks for it here.
            let known: BTreeSet<(String, String)> = lines.iter().map(|l| (l.folder.clone(), l.path.clone())).collect();
            let mut gone = BTreeSet::new();
            for f in Config::load(&self.home).iter().flat_map(|c| &c.folders).filter(|f| only.is_none_or(|o| o == f.name)) {
                for o in old::list(&f.side, find, MOST).0 {
                    let at = (f.name.clone(), o.path);
                    if !known.contains(&at) && f.root.join(&at.1).symlink_metadata().is_err() {
                        gone.insert(at);
                    }
                }
            }
            lines.extend(gone.into_iter().map(|(folder, path)| Line { folder, path, time: 0, state: 3 }))
        }
        lines
    }
    /// Follows `synciad` for as long as the window is open.
    fn follow(self: &Arc<Self>) {
        loop {
            let mut heard = false;
            let _ = daemon::follow(&self.home, |status| {
                heard = true;
                self.tell(Ok(&status));
                true
            });
            if heard {
                continue; // after sleep a connection may just be too old
            }
            // Whatever it said last may not be true any more.
            self.tell(Err(&run::gone(&self.home)));
            thread::sleep(Duration::from_millis(500))
        }
    }
    fn sync_now(&self) -> io::Result<()> {
        match run::sync_now(&self.home).map_err(ended)? {
            12 => Err(io::Error::other("The other laptop can't be reached. Is it open, on the same Wi-Fi, and does Syncia run there?")),
            _ => Ok(()),
        }
    }
    fn folder(&self, i: i32) -> Option<FolderConfig> {
        let name = self.seen().view.as_ref()?.folders.get(i as usize)?.name.clone();
        Config::load(&self.home).ok()?.folders.into_iter().find(|f| f.name == name)
    }
    fn open(self: &Arc<Self>, folder: FolderConfig, path: String) {
        let me = self.opened.fetch_add(1, Ordering::SeqCst) + 1;
        let app = self.clone();
        self.seen().file = Some((folder.clone(), path.clone()));
        thread::spawn(move || {
            let all = old::versions(&folder.root, &folder.side, &path, MOST);
            let there = folder.root.join(&path).is_file();
            let app2 = app.clone();
            app.ui(move |ui| {
                if app2.opened.load(Ordering::SeqCst) != me {
                    return;
                }
                show_versions(&ui, &all);
                ui.set_file_there(there);
                ui.set_versions_known(true);
                if let Some(v) = all.first() {
                    show_version(&ui, v)
                }
                app2.seen().versions = all
            })
        });
    }
}

/// Runs until the window is closed. `stay`: it does not close when a person goes to another window.
pub fn run(home: &Path, stay: bool) -> Result<(), Box<dyn std::error::Error>> {
    run::prepare()?;
    let ui = MainWindow::new()?;
    let (list, again) = mpsc::channel();
    let app = Arc::new(App { home: home.into(), ui: ui.as_weak(), seen: Mutex::default(), list, opened: AtomicU64::new(0) });
    ui.set_me(config::name().into());
    let config = Config::load(home);
    match &config {
        Ok(c) if c.pair.as_ref().is_none_or(|p| p.key().is_err()) => ui.set_page(Page::Connect),
        Ok(_) => {}
        Err(e) => ui.set_problem(e.to_string().into()),
    }
    app.tell(Err(&run::gone(home)));
    connect(&ui, &app);
    run::icon();
    let (follower, lister) = (app.clone(), app.clone());
    thread::spawn(move || follower.follow());
    thread::spawn(move || lister.list(again));
    let weak = ui.as_weak();
    run::when_left(&ui, move || {
        let Some(ui) = weak.upgrade() else { return };
        // Not while a person does something here that needs another window too, or waits for something.
        if !stay && matches!(ui.get_page(), Page::Main | Page::Old) && ui.get_doing().is_empty() && !run::over_icon() {
            let _ = slint::quit_event_loop();
        }
    });
    ui.run()?;
    stop_code(&app);
    Ok(())
}
fn stop_code(app: &App) {
    if let Some(id) = app.seen().code.take() {
        run::end(id)
    }
}
/// Every button.
fn connect(ui: &MainWindow, app: &Arc<App>) {
    let a = app.clone();
    ui.on_sync_now(move || a.work("Looking at both laptops", |a| a.sync_now(), |_, _| ()));
    let a = app.clone();
    ui.on_start_syncia(move || a.work("Starting", |_| run::syncia(&["start"]), |_, _| ()));
    let a = app.clone();
    ui.on_answer(move |here| {
        let Some(card) = a.seen().view.as_ref().and_then(|v| v.cards.first()).cloned() else { return };
        let Some(ui) = a.ui.upgrade() else { return };
        ui.set_kept(if here { 1 } else { 2 });
        let name = card.files.first().map_or("", |f| f.rsplit('/').next().unwrap_or_default());
        let said = match (card.both, card.files.len()) {
            (true, 1) => format!("Both get {name} from {}.", if here { ui.get_me() } else { ui.get_other() }),
            _ => String::new(),
        };
        let weak = a.ui.clone();
        a.work(
            "Passing on your answer",
            move |a| {
                let done = match daemon::ask::<bool>(&a.home, &Ask::Answer(card.folder, card.shown, here)).map_err(ended)? {
                    Some(true) => return Ok(()),
                    Some(false) => "This has changed since the question was shown, so nothing was done. Please look again.",
                    None => "Syncia is not running, so nothing was done.",
                };
                let _ = weak.upgrade_in_event_loop(|ui| ui.set_kept(0));
                Err(io::Error::other(done))
            },
            move |ui, _| ui.set_said(said.into()),
        )
    });
    let a = app.clone();
    ui.on_make_space(move |delete| {
        let Some(space) = a.seen().view.as_ref().and_then(|v| v.space.clone()) else { return };
        let ask = match (delete, space.until) {
            (true, Some(day)) => Ask::DeleteOld(day),
            (true, None) => return,
            (false, _) => Ask::Allow(space.more),
        };
        a.work(if delete { "Deleting old versions" } else { "Allowing more" }, move |a| {
            daemon::ask::<()>(&a.home, &ask).map_err(ended)?.ok_or_else(|| io::Error::other(NOT_RUNNING))
        }, |_, _| ())
    });
    let a = app.clone();
    ui.on_open_folder(move |i| {
        if let Some(f) = a.folder(i) {
            run::open(&f.root)
        }
    });
    let a = app.clone();
    ui.on_look(move || {
        let Some(ui) = a.ui.upgrade() else { return };
        {
            let mut seen = a.seen();
            let only = seen.view.as_ref().and_then(|v| v.folders.get(ui.get_folder() as usize)).map(|f| f.name.clone());
            seen.find = (ui.get_find().trim().into(), only)
        }
        let _ = a.list.send(Again::Person);
    });
    let a = app.clone();
    ui.on_open_row(move |i| {
        let Some(line) = a.seen().lines.get(i as usize).cloned() else { return };
        let Some(folder) = Config::load(&a.home).ok().and_then(|c| c.folders.into_iter().find(|f| f.name == line.folder)) else { return };
        let Some(ui) = a.ui.upgrade() else { return };
        let (dir, name) = line.path.rsplit_once('/').unwrap_or(("", &line.path));
        ui.set_file(name.into());
        ui.set_file_folder(if dir.is_empty() { line.folder.clone() } else { format!("{}/{dir}", line.folder) }.into());
        ui.set_versions(ModelRc::default());
        ui.set_versions_known(false);
        ui.set_version(0);
        ui.set_problem("".into());
        ui.set_page(Page::Old);
        a.open(folder, line.path)
    });
    let a = app.clone();
    ui.on_open_file(move || {
        if let Some((f, path)) = &a.seen().file {
            run::open(&f.root.join(path))
        }
    });
    let a = app.clone();
    ui.on_pick(move |i| {
        if let (Some(v), Some(ui)) = (a.seen().versions.get(i as usize), a.ui.upgrade()) {
            ui.set_version(i);
            show_version(&ui, v)
        }
    });
    let a = app.clone();
    ui.on_restore(move || {
        let Some(ui) = a.ui.upgrade() else { return };
        let (Some((f, _)), Some(v)) = ({
            let seen = a.seen();
            (seen.file.clone(), seen.versions.get(ui.get_version() as usize).cloned())
        }) else { return };
        let b = a.clone();
        a.work("Bringing it back", move |_| old::restore(&f.root, &f.side, &v.old).map(|done| (f, done, v.time)), move |ui, (f, done, time)| {
            let (day, time) = view::day(time, view::now());
            let day = if matches!(&*day, "Today" | "Yesterday") { day.to_lowercase() } else { format!("on {day}") };
            ui.set_said(format!("{} is back as it was {day} at {time}.", ui.get_file()).into());
            ui.set_can_undo(true);
            ui.set_page(Page::Main);
            b.seen().undo = vec![(f, done)]
        })
    });
    let a = app.clone();
    ui.on_restore_all(move || {
        let (find, only) = a.seen().find.clone();
        let b = a.clone();
        a.work("Bringing them back", move |a| {
            let (mut back, mut failed) = (vec![], vec![]);
            for f in Config::load(&a.home)?.folders.into_iter().filter(|f| only.as_ref().is_none_or(|o| *o == f.name)) {
                for old in old::deleted(&f.root, &f.side, &find) {
                    match old::restore(&f.root, &f.side, &old) {
                        Ok(done) => back.push((f.clone(), done)),
                        Err(e) => failed.push(e),
                    }
                }
            }
            Ok((back, failed))
        }, move |ui, (back, failed)| {
            ui.set_said(format!("{} back.", view::count(back.len(), "deleted file is", "deleted files are")).into());
            ui.set_can_undo(!back.is_empty());
            if let Some(e) = failed.first() {
                ui.set_problem(format!("{} could not be brought back: {e}", view::count(failed.len(), "file", "files")).into())
            }
            b.seen().undo = back;
            let _ = b.list.send(Again::Person);
        })
    });
    let a = app.clone();
    ui.on_undo(move || {
        let all = std::mem::take(&mut a.seen().undo);
        if all.is_empty() {
            return;
        }
        if let Some(ui) = a.ui.upgrade() {
            ui.set_can_undo(false);
            ui.set_said("".into())
        }
        a.work("Undoing", move |_| {
            // One that was changed since stays, and the others go.
            let done: Vec<_> = all.iter().map(|(f, done)| old::undo(&f.root, &f.side, done)).collect();
            done.into_iter().collect::<io::Result<Vec<()>>>()
        }, |ui, _| ui.set_said("Undone. It is as before.".into()))
    });
    let weak = ui.as_weak();
    ui.on_stays(move |on| {
        if let Some(ui) = weak.upgrade() {
            run::stays(&ui, on)
        }
    });
    ui.on_hide_window(|| drop(slint::quit_event_loop()));
    let a = app.clone();
    ui.on_remove_folder(move |i| {
        let Some(f) = a.folder(i) else { return };
        a.work("Removing", move |a| run::syncia(&["remove", &f.name]).and_then(|_| run::restart(&a.home)), |_, _| ())
    });
    let a = app.clone();
    ui.on_show_code(move || {
        let b = a.clone();
        a.work("Asking Windows to let the other laptop in", |a| {
            run::allow()?;
            let code = run::Code::show()?;
            a.seen().code = Some(code.id());
            Ok(code)
        }, move |ui, code| {
            ui.set_code(code.code.as_str().into());
            thread::spawn(move || {
                let done = code.end();
                let wanted = b.seen().code.take().is_some(); // or a person has cancelled it
                b.ui(move |ui| {
                    ui.set_code("".into());
                    match done {
                        Ok(()) => connected(&ui),
                        Err(e) if wanted => ui.set_problem(e.to_string().into()),
                        Err(_) => {}
                    }
                })
            });
        })
    });
    let a = app.clone();
    ui.on_cancel_code(move || stop_code(&a));
    let a = app.clone();
    ui.on_join(move |code, address| {
        let b = a.clone();
        a.work("Connecting", move |_| {
            run::allow()?;
            let mut args = vec!["pair", code.trim()];
            args.extend(Some(address.trim()).filter(|a| !a.is_empty()));
            let done = run::syncia(&args);
            if done.as_ref().is_err_and(|e| e.to_string().contains("address")) {
                b.ui(|ui| ui.set_need_address(true))
            }
            done
        }, |ui, _| connected(ui))
    });
    let a = app.clone();
    ui.on_browse(move || {
        let Some(ui) = a.ui.upgrade() else { return };
        let Some(at) = run::choose(&ui) else { return };
        if ui.get_new_name().is_empty() {
            ui.set_new_name(at.file_name().unwrap_or_default().to_string_lossy().as_ref().into())
        }
        ui.set_new_root(at.to_string_lossy().as_ref().into())
    });
    let a = app.clone();
    ui.on_add(move |name, root, trial| {
        a.work("Looking at this folder", move |a| {
            // The command would make a folder that is not there. In a window that is more likely a mistake in typing.
            if !Path::new(root.as_str()).is_dir() {
                return Err(io::Error::other(format!("There is no folder {root}")));
            }
            run::syncia(&[if trial { "try" } else { "add" }, name.trim(), &root])?;
            run::restart(&a.home)
        }, |ui, _| {
            ui.set_new_name("".into());
            ui.set_new_root("".into());
            ui.set_page(Page::Main)
        })
    });
}
fn connected(ui: &MainWindow) {
    ui.set_typed("".into());
    ui.set_page(Page::Add)
}
