//! Following the running program, as the window does.
use std::{fs, net::TcpListener, process::{Child, Command, Stdio}, sync::mpsc, time::{Duration, Instant}};
use syncia::{compare::{self, Compared}, config::{self, Config, FolderConfig, Pair}, daemon::{self, Ask, Status}};

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn follow() {
    let dir = tempfile::tempdir().unwrap();
    let port = || TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let ports = [port(), port()];
    let start = |i: usize| {
        let home = dir.path().join(format!("home{i}"));
        Kill(Command::new(env!("CARGO_BIN_EXE_syncia")).args(["run", "--port", &ports[i].to_string()]).env("SYNCIA_HOME", home).stdout(Stdio::null()).spawn().unwrap())
    };
    for i in 0..2 {
        let (home, top) = (dir.path().join(format!("home{i}")), dir.path().join(format!("laptop{i}")));
        fs::create_dir_all(&home).unwrap();
        let folder = FolderConfig { name: "a".into(), root: top.join("a"), side: top.join(".syncia/a"), trial: None };
        daemon::prepare(&folder, &[7; 32]).unwrap();
        Config { pair: Some(Pair::new(i == 0, &[7; 32]).unwrap()), folders: vec![folder] }.save(&home).unwrap();
        config::save_address(&home, ([127, 0, 0, 1], ports[1 - i]).into()).unwrap()
    }
    let home = dir.path().join("home0");
    assert!(daemon::follow(&home, |_| panic!("nobody is there")).is_ok());
    let _one = start(0);
    let begin = Instant::now();
    while !matches!(daemon::ask::<Status>(&home, &Ask::Status), Ok(Some(_))) {
        assert!(begin.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20))
    }
    let (tell, told) = mpsc::channel();
    let at = home.clone();
    let follower = std::thread::spawn(move || daemon::follow(&at, |s| tell.send(s).is_ok()));
    let until = |what: &str, is: &dyn Fn(&Status) -> bool| loop {
        let s = told.recv_timeout(Duration::from_secs(30)).unwrap_or_else(|_| panic!("never: {what}"));
        if is(&s) {
            return s;
        }
    };
    let done = |s: &Status| s.connected && s.folders.iter().all(|f| f.done);
    until("alone", &|s| !s.connected && s.same.is_none());
    let two = start(1);
    let s = until("the same", &done);
    assert_eq!(s.same, None);
    // Nothing happens, so nothing is said, and the program can do other things meanwhile.
    std::thread::sleep(Duration::from_secs(4));
    while told.try_recv().is_ok() {}
    assert!(told.recv_timeout(Duration::from_secs(3)).is_err());
    fs::write(dir.path().join("laptop0/a/f"), "x").unwrap();
    until("a save", &|s| !done(s));
    until("the same again", &done);
    assert_eq!(fs::read(dir.path().join("laptop1/a/f")).unwrap(), b"x");
    let s = daemon::ask::<Status>(&home, &Ask::Status).unwrap().unwrap();
    assert_eq!(s.other, Some(config::name()));
    assert_eq!(config::other(&home), s.other);
    let recent = |only: Option<&str>| daemon::ask::<Vec<daemon::File>>(&home, &Ask::Recent("F".into(), 5, only.map(Into::into))).unwrap().unwrap();
    let files = recent(None);
    assert!(recent(Some("a")) == files && recent(Some("b")).is_empty());
    assert_eq!(files.iter().map(|f| (&*f.folder, &*f.path, f.size, f.same)).collect::<Vec<_>>(), [("a", "f", 1, true)]);
    drop(two);
    let s = until("away", &|s| !s.connected);
    assert!(s.same.is_some());
    // Both changed the same file while they were apart.
    for i in 0..2 {
        fs::write(dir.path().join(format!("laptop{i}/a/f")), format!("same\nfrom {i}\n")).unwrap()
    }
    // Without the other laptop files are looked at only for a person who wants to see them.
    let begin = Instant::now();
    while recent(None)[0].same {
        assert!(begin.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(50))
    }
    // Also what is saved after that, although nobody asks again.
    fs::write(dir.path().join("laptop0/a/f"), "same\nfrom 0").unwrap();
    fs::write(dir.path().join("laptop0/a/f"), "same\nfrom 0\n").unwrap();
    let state = || daemon::ask::<Status>(&home, &Ask::Status).unwrap().unwrap().folders.remove(0).here;
    std::thread::sleep(Duration::from_millis(500));
    while state().busy || state().open != 1 {
        assert!(begin.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(50))
    }
    let two = start(1);
    let s = until("a question", &|s| s.connected && !s.folders[0].questions.is_empty() && !s.folders[0].here.busy);
    let ask = || daemon::ask::<Compared>(&home, &Ask::Compare("a".into(), s.folders[0].questions[0].clone())).unwrap().unwrap();
    let seen = ask();
    let only = |s: &Option<compare::Side>| s.as_ref().and_then(|s| Some((s.lines?, s.first.clone()?)));
    assert_eq!([only(&seen.here), only(&seen.there)], [Some((1, "from 0".into())), Some((1, "from 1".into()))]);
    drop(two);
    let same = until("away again", &|s| !s.connected).same;
    let begin = Instant::now();
    let seen = ask();
    assert!(seen.here.is_some() && seen.there.is_none() && begin.elapsed() < Duration::from_secs(2));

    daemon::ask::<()>(&home, &Ask::Stop).unwrap().unwrap();
    follower.join().unwrap().unwrap();
    // For the next start.
    drop(config::alone(&home).unwrap());
    assert_eq!(config::same(&home), same)
}
