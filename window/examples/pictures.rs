//! Pictures of the window without a screen, to look at: `pictures <folder>` writes one PPM file for each state.
use slint::{
    platform::{software_renderer::{MinimalSoftwareWindow, RepaintBufferType}, Platform, WindowAdapter},
    ComponentHandle, PhysicalSize, Rgb8Pixel, SharedPixelBuffer,
};
use std::rc::Rc;
use syncia::{compare::{compare, Saved}, daemon::{FolderStatus, Shown, Status}, folder::State, space::Space};
use syncia_window::{icon, old::{Old, Version}, ui::{Look, MainWindow, Page}, view::{self, Gone}, window};

struct Screen(Rc<MinimalSoftwareWindow>);
impl Platform for Screen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let to = std::path::PathBuf::from(std::env::args().nth(1).ok_or("where to?")?);
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Screen(screen.clone())))?;
    let ui = MainWindow::new()?;
    ui.show()?;
    ui.global::<Look>().set_dark(std::env::args().nth(2).as_deref() != Some("light"));
    if cfg!(not(windows)) {
        ui.global::<Look>().set_face("Inter".into());
        ui.global::<Look>().set_lines("DejaVu Sans Mono".into())
    }
    let size = PhysicalSize::new(792, 1232);
    screen.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2. });
    screen.set_size(size);
    let save = |name: &str| {
        // What moves has arrived.
        for _ in 0..2 {
            slint::platform::update_timers_and_animations();
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        slint::platform::update_timers_and_animations();
        let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(size.width, size.height);
        screen.request_redraw();
        screen.draw_if_needed(|r| drop(r.render(buffer.make_mut_slice(), size.width as usize)));
        std::fs::write(to.join(format!("{name}.ppm")), [format!("P6 {} {} 255\n", size.width, size.height).as_bytes(), buffer.as_bytes()].concat())
    };
    let folder = |name: &str| FolderStatus { name: name.into(), root: format!("C:\\Coding\\{name}").into(), shared: true, there: Some(State::default()), done: true, ..FolderStatus::default() };
    let shown = |path: &str, here: bool, there: bool| Shown { path: path.into(), here: here.then(|| "aa".into()), there: there.then(|| "bb".into()), lost: 0, answered: false };
    let show = |s: &Status, most| {
        let v = view::view(Ok(s), |_| "14:02 on 30 December".into());
        window::show(&ui, &v, None, most);
        v
    };
    let files = |off: usize, state: i32| {
        let all = [("website", "src/net.rs", 0), ("notes", "todo.txt", 0), ("website", "index.html", 0), ("notes", "plan.md", 0), ("website", "style.css", 0), ("notes", "a long name of a file that does not fit into one line.md", 0), ("website", "logo.svg", 1), ("notes", "trip.md", 1), ("website", "src/main.rs", 1), ("notes", "ideas.md", 1), ("website", "form.html", 3), ("notes", "books.md", 3), ("website", "db.rs", 3), ("notes", "rent.csv", 40)];
        let lines: Vec<_> = all.iter().enumerate().map(|(i, &(folder, path, days))| window::Line { folder: folder.into(), path: path.into(), time: view::now() - days * 86400 - i as i64 * 60, state: if i < off { state } else { 0 } }).collect();
        window::show_files(&ui, &lines, false)
    };
    let text = |time: i64, text: &str| Some(Saved { time: view::now() - time, size: text.len() as u64, bytes: Some(text.into()) });
    ui.set_me("Valeria".into());

    let mut s = Status { connected: true, same: None, other: Some("Aria".into()), folders: vec![folder("notes"), folder("website")], ..Status::default() };
    show(&s, 0);
    files(0, 0);
    save("safe")?;
    s.folders[0].done = false;
    s.folders[0].here.open = 73;
    show(&s, 212);
    files(5, 1);
    save("syncing")?;
    s.folders[0].there = Some(State { open: 40, ..State::default() });
    s.folders[0].here.open = 0;
    show(&s, 212);
    save("from")?;
    s.folders[1].questions = vec![shown("src/net.rs", true, true)];
    let card = &show(&s, 212).cards[0];
    files(1, 2);
    window::show_question(&ui, card, &compare(text(400, "a\nlet retry = 8;\n"), text(5000, "a\nlet retry = 3;\nb\n")), "Aria");
    save("question")?;
    window::show_files(&ui, &[window::Line { folder: "website".into(), path: "src/net.rs".into(), time: view::now(), state: 2 }], false);
    ui.set_problem("Syncia is not running.".into());
    save("few")?;
    ui.set_problem("".into());
    s.folders[1].questions = (0..214).map(|i| shown(&format!("old/page {i}.html"), false, true)).collect();
    show(&s, 0);
    save("deleted")?;
    s.folders[1].questions.clear();
    s.folders[0].here.open = 3;
    (s.connected, s.same) = (false, Some(0));
    show(&s, 0);
    files(3, 1);
    save("away")?;
    s.folders[0].here.open = 0;
    s.folders[0].denied = vec!["app.db".into()];
    show(&s, 0);
    ui.set_folder(0);
    save("folder")?;
    ui.set_folder(-1);
    s.folders[0].error = Some("the disk is full".into());
    show(&s, 0);
    ui.set_problem("The other laptop can't be reached. Is it open, on the same Wi-Fi, and does Syncia run there?".into());
    save("wrong")?;
    ui.set_problem("".into());
    let mut v = view::view(Err(&Gone::Failed("The key cannot be read, so connect the laptops again.".into())), |_| String::new());
    v.other = Some("Aria".into());
    window::show(&ui, &v, None, 0);
    save("stopped")?;
    let old = |days: i64, was: &str| {
        let compared = compare(text(days * 86400 + 5000, was), text(300, "a\nlet retry = 8;\nb\n"));
        Version { old: Old { day: String::new(), path: "src/net.rs".into(), at: "".into(), size: 18_400 }, time: view::now() - days * 86400 - 5000, compared }
    };
    let all = [old(0, "a\nb\n"), old(1, "a\nlet retry = 5;\nb\n"), old(1, "a\n"), old(4, "\0")];
    window::show_versions(&ui, &all);
    window::show_version(&ui, &all[1]);
    ui.set_version(1);
    ui.set_file("net.rs".into());
    ui.set_file_folder("website/src".into());
    ui.set_page(Page::Old);
    save("old")?;
    ui.set_page(Page::Connect);
    ui.set_need_address(true);
    save("connect")?;
    ui.set_code("K7QF-2M9P".into());
    save("code")?;
    let space = Space { bytes: 5_340_000_000, limit: 5_000_000_000, more: 10_000_000_000, until: Some("2026-12-03".into()), frees: 1_410_000_000 };
    ui.set_page(Page::Main);
    show(&Status { connected: true, folders: vec![folder("notes"), folder("website")], space: Some(space), ..Status::default() }, 0);
    save("space")?;
    ui.set_page(Page::Add);
    ui.set_problem("There is no folder C:\\Codign".into());
    save("add")?;
    let offered = ["Coding", "notes"].map(|n| syncia::config::Offered::new(n).expect("a good name")).to_vec();
    show(&Status { connected: true, other: Some("Aria".into()), offered, ..Status::default() }, 0);
    ui.set_problem("".into());
    save("offered")?;
    ui.set_page(Page::Main);
    save("offer")?;
    show(&Status { connected: true, folders: vec![folder("notes"), folder("website")], ..Status::default() }, 0);
    ui.set_finding(true);
    ui.set_find("db".into());
    window::show_files(&ui, &["a/db.rs", "db.rs", "old/db.sql"].map(|p| window::Line { folder: "website".into(), path: p.into(), time: 0, state: 3 }), false);
    save("gone")?;
    ui.set_finding(false);
    ui.set_find("".into());
    show(&Status { connected: true, ..Status::default() }, 0);
    ui.set_page(Page::Main);
    save("first")?;

    // All icons, at the sizes that Windows uses for 100% to 300%.
    use view::Look as L;
    let looks = [L::Safe, L::Busy, L::Ask, L::Wrong, L::Away, L::Stopped];
    let (w, h) = (12 * 60, 6 * 60);
    let ground = |x: usize| if x < 360 { 32 } else { 233 };
    let mut sheet: Vec<u8> = (0..w * h * 3).map(|i| ground(i / 3 % w) as u8).collect();
    for (row, look) in looks.into_iter().enumerate() {
        for (column, n) in [16usize, 20, 24, 32, 48, 48, 16, 20, 24, 32, 48].into_iter().enumerate().filter(|c| c.0 != 5) {
            for (i, p) in icon::draw(look, n as u32, column > 5).chunks(4).enumerate() {
                let at = ((row * 60 + 6 + i / n) * w + column * 60 + 6 + i % n) * 3;
                for c in 0..3 {
                    sheet[at + c] = ((p[c] as u32 * p[3] as u32 + ground(column * 60) * (255 - p[3] as u32)) / 255) as u8
                }
            }
        }
    }
    std::fs::write(to.join("icons.ppm"), [format!("P6 {w} {h} 255\n").as_bytes(), &sheet[..]].concat())?;
    Ok(())
}
