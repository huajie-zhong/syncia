//! Pictures of the window without a screen, to look at: `pictures <folder>` writes one PPM file for each state.
use slint::{
    platform::{software_renderer::{MinimalSoftwareWindow, RepaintBufferType}, Platform, WindowAdapter},
    ComponentHandle, PhysicalSize, Rgb8Pixel, SharedPixelBuffer,
};
use std::rc::Rc;
use syncia::{daemon::{FolderStatus, Shown, Status}, folder::State};
use syncia_window::{icon, old::Old, ui::{MainWindow, Page}, view::{self, Gone, Look}, window};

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
    let size = PhysicalSize::new(1240, 1280);
    screen.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2. });
    screen.set_size(size);
    let save = |name: &str| {
        slint::platform::update_timers_and_animations();
        let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(size.width, size.height);
        screen.request_redraw();
        screen.draw_if_needed(|r| drop(r.render(buffer.make_mut_slice(), size.width as usize)));
        std::fs::write(to.join(format!("{name}.ppm")), [format!("P6 {} {} 255\n", size.width, size.height).as_bytes(), buffer.as_bytes()].concat())
    };
    let folder = |name: &str| FolderStatus { name: name.into(), root: format!("C:\\Coding\\{name}").into(), shared: true, there: Some(State::default()), done: true, ..FolderStatus::default() };
    let shown = |path: &str, here: bool, there: bool| Shown { path: path.into(), here: here.then(|| "aa".into()), there: there.then(|| "bb".into()), lost: 0, answered: false };
    let show = |s: &Status| window::show(&ui, &view::view(Ok(s), |_| "14:02".into()), None);

    let mut s = Status { connected: true, same: None, other: None, folders: vec![folder("notes"), folder("website")] };
    show(&s);
    save("safe")?;
    s.folders[0].done = false;
    s.folders[0].here.open = 212;
    show(&s);
    ui.set_doing("Syncing with the other laptop".into());
    save("syncing")?;
    ui.set_doing("".into());
    s.folders[0].questions = vec![shown("src/net.rs", true, true)];
    s.folders[0].questions.extend((0..214).map(|i| shown(&format!("old/page {i}.html"), false, true)));
    s.folders[1].denied = vec!["app.db".into()];
    show(&s);
    save("asks")?;
    s.folders.truncate(1);
    s.folders[0].questions.clear();
    (s.connected, s.same) = (false, Some(0));
    show(&s);
    save("away")?;
    s.folders[0].error = Some("the disk is full".into());
    show(&s);
    save("wrong")?;
    window::show(&ui, &view::view(Err(&Gone::Failed("The key cannot be read, so connect the laptops again.".into())), |_| String::new()), None);
    save("stopped")?;
    ui.set_page(Page::Connect);
    ui.set_need_address(true);
    save("connect")?;
    ui.set_code("K7QF-2M9P".into());
    save("code")?;
    ui.set_page(Page::Add);
    ui.set_problem("There is no folder C:\\Codign".into());
    save("add")?;
    ui.set_problem("".into());
    ui.set_page(Page::Old);
    ui.set_old_folder("notes".into());
    let old = |path: &str, size| Old { day: "2026-12-30".into(), path: path.into(), at: "".into(), size };
    window::show_old(&ui, &(vec![old("src/net.rs", 18_400), old("todo.txt", 1), old("pictures/a very long name of a file that does not fit into one line of this window.png", 3_400_000)], true));
    save("old")?;

    // All icons, at the sizes that Windows uses for 100% to 300%.
    let looks = [Look::Safe, Look::Busy, Look::Ask, Look::Wrong, Look::Away, Look::Stopped];
    let (w, h) = (6 * 60, 6 * 60);
    let mut sheet = vec![240u8; w * h * 3];
    for (row, look) in looks.into_iter().enumerate() {
        for (column, n) in [16usize, 20, 24, 32, 48].into_iter().enumerate() {
            for (i, p) in icon::draw(look, n as u32).chunks(4).enumerate() {
                let at = ((row * 60 + 6 + i / n) * w + column * 60 + 6 + i % n) * 3;
                for c in 0..3 {
                    sheet[at + c] = ((p[c] as u32 * p[3] as u32 + 240 * (255 - p[3] as u32)) / 255) as u8
                }
            }
        }
    }
    std::fs::write(to.join("icons.ppm"), [format!("P6 {w} {h} 255\n").as_bytes(), &sheet[..]].concat())?;
    Ok(())
}
