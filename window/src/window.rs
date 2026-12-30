//! The window: puts a `View` into it, and does what its buttons say. Whatever takes time has a thread of its own.
use crate::{
    icon,
    old::{self, Old},
    run,
    ui::{CardData, FolderData, MainWindow, OldData, Page},
    view::{self, Gone, Look, View},
};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel, Weak};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};
use syncia::{
    config::{Config, FolderConfig},
    daemon::{self, Ask, Status},
    say,
};

/// So many files a question lists, and so many old versions are shown at once.
const MOST: usize = 200;

pub fn image(look: Look, size: u32) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&icon::draw(look, size), size, size))
}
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
/// Shows `view`. What did not change is left alone, so that an open list stays open while something else is synced.
pub fn show(ui: &MainWindow, view: &View, before: Option<&View>) {
    ui.set_running(view.look != Look::Stopped);
    ui.set_headline(view.headline.as_str().into());
    ui.set_detail(view.detail.as_str().into());
    if before.is_none_or(|b| b.look != view.look) {
        ui.set_sign(image(view.look, 144));
    }
    if before.is_none_or(|b| b.cards != view.cards) {
        ui.set_cards(model(view.cards.iter().map(|c| CardData {
            folder: c.folder.as_str().into(),
            title: c.title.as_str().into(),
            text: c.text.as_str().into(),
            here: c.here.into(),
            there: c.there.into(),
            files: listed(&c.files),
            many: c.files.len() > 1,
        })))
    }
    if before.is_none_or(|b| b.folders != view.folders) {
        ui.set_folders(model(view.folders.iter().map(|f| FolderData {
            name: f.name.as_str().into(),
            root: f.root.as_str().into(),
            text: f.text.as_str().into(),
            wrong: f.wrong,
            denied: if f.denied.is_empty() { "".into() } else { format!("Can't be synced now:\n{}", listed(&f.denied)).into() },
        })))
    }
}
pub fn show_old(ui: &MainWindow, (all, more): &(Vec<Old>, bool)) {
    ui.set_old_more(*more);
    ui.set_old(model(all.iter().map(|o| OldData { day: o.day.as_str().into(), path: o.path.as_str().into(), size: size(o.size).into() })))
}
fn size(bytes: u64) -> String {
    match bytes {
        0..1000 => view::count(bytes as usize, "byte", "bytes"),
        1000..1_000_000 => format!("{:.0} KB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// What the buttons need to know. A question is answered as it was shown.
#[derive(Default)]
struct Seen {
    view: Option<View>,
    folder: Option<FolderConfig>,
    old: Vec<Old>,
    /// The process that shows a code.
    code: Option<u32>,
}
struct App {
    home: PathBuf,
    ui: Weak<MainWindow>,
    seen: Mutex<Seen>,
    /// The newest search. What an older one finds does not count.
    search: AtomicU64,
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
        let mut new = view::view(now, view::clock);
        if now.is_err() {
            new.folders = Config::load(&self.home).iter().flat_map(|c| &c.folders).map(view::silent).collect()
        }
        let app = self.clone();
        self.ui(move |ui| {
            let mut seen = app.seen();
            show(&ui, &new, seen.view.as_ref());
            seen.view = Some(new)
        })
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
        let gone = || io::Error::other("Syncia is not running.");
        daemon::ask::<()>(&self.home, &Ask::Now)?.ok_or_else(gone)?;
        let start = Instant::now();
        loop {
            // As `syncia now`: it goes on as long as something can still happen by itself.
            let code = say::code(&daemon::ask(&self.home, &Ask::Status)?.ok_or_else(gone)?);
            match code {
                12 if start.elapsed() > Duration::from_secs(10) => return Err(io::Error::other("The other laptop can't be reached. Is it open, on the same Wi-Fi, and does Syncia run there?")),
                11 | 12 if start.elapsed() < Duration::from_secs(600) => thread::sleep(Duration::from_millis(200)),
                _ => return Ok(()),
            }
        }
    }
    fn folder(&self, i: i32) -> Option<FolderConfig> {
        let name = self.seen().view.as_ref()?.folders.get(i as usize)?.name.clone();
        Config::load(&self.home).ok()?.folders.into_iter().find(|f| f.name == name)
    }
    fn find(self: &Arc<Self>, with: String) {
        let Some(side) = self.seen().folder.as_ref().map(|f| f.side.clone()) else { return };
        let me = self.search.fetch_add(1, Ordering::SeqCst) + 1;
        let app = self.clone();
        thread::spawn(move || {
            let found = old::list(&side, &with, MOST);
            let app2 = app.clone();
            app.ui(move |ui| {
                if app2.search.load(Ordering::SeqCst) == me {
                    show_old(&ui, &found);
                    app2.seen().old = found.0
                }
            })
        });
    }
}

/// Runs until the window is closed.
pub fn run(home: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let ui = MainWindow::new()?;
    let app = Arc::new(App { home: home.into(), ui: ui.as_weak(), seen: Mutex::default(), search: AtomicU64::new(0) });
    let config = Config::load(home);
    match &config {
        Ok(c) if c.pair.is_none() => ui.set_page(Page::Connect),
        Ok(_) => {}
        Err(e) => ui.set_problem(e.to_string().into()),
    }
    app.tell(Err(&run::gone(home)));
    connect(&ui, &app);
    run::icon();
    let follower = app.clone();
    thread::spawn(move || follower.follow());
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
    ui.on_sync_now(move || a.work("Syncing with the other laptop", |a| a.sync_now(), |_, _| ()));
    let a = app.clone();
    ui.on_start_syncia(move || a.work("Starting", |_| run::syncia(&["start"]), |_, _| ()));
    let a = app.clone();
    ui.on_answer(move |i, here| {
        let Some((folder, shown)) = a.seen().view.as_ref().and_then(|v| v.cards.get(i as usize)).map(|c| (c.folder.clone(), c.shown.clone())) else { return };
        a.work(
            "Passing on your answer",
            move |a| match daemon::ask::<bool>(&a.home, &Ask::Answer(folder, shown, here))? {
                Some(true) => Ok(()),
                Some(false) => Err(io::Error::other("This has changed since the question was shown, so nothing was done. Please look again.")),
                None => Err(io::Error::other("Syncia is not running, so nothing was done.")),
            },
            |_, _| (),
        )
    });
    let a = app.clone();
    ui.on_show_folder(move |i| {
        if let Some(f) = a.folder(i) {
            run::open(&f.root)
        }
    });
    let a = app.clone();
    ui.on_show_old(move |i| {
        let (Some(f), Some(ui)) = (a.folder(i), a.ui.upgrade()) else { return };
        ui.set_old_folder(f.name.as_str().into());
        ui.set_old_with("".into());
        ui.set_old_done("".into());
        ui.set_problem("".into());
        show_old(&ui, &(vec![], false));
        {
            let mut seen = a.seen();
            seen.old = vec![];
            seen.folder = Some(f)
        }
        ui.set_page(Page::Old);
        a.find(String::new())
    });
    let a = app.clone();
    ui.on_find_old(move |with| a.find(with.into()));
    let a = app.clone();
    ui.on_restore(move |i| {
        let (f, old) = {
            let seen = a.seen();
            (seen.folder.clone(), seen.old.get(i as usize).cloned())
        };
        let (Some(f), Some(old)) = (f, old) else { return };
        let again = a.clone();
        a.work("Restoring", move |_| old::restore(&f.root, &f.side, &old).map(|_| old.path), move |ui, path| {
            ui.set_old_done(format!("{path} is restored.").into());
            again.find(ui.get_old_with().into())
        })
    });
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
    ui.on_add(move |name, root| {
        a.work("Looking at this folder", move |a| {
            // The command would make a folder that is not there. In a window that is more likely a mistake in typing.
            if !Path::new(root.as_str()).is_dir() {
                return Err(io::Error::other(format!("There is no folder {root}")));
            }
            run::syncia(&["add", name.trim(), &root])?;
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
