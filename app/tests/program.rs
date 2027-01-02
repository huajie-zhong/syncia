//! The program itself, twice on this machine: killed at any moment, its connection cut, and files changed all the time.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

struct Laptop {
    home: PathBuf,
    root: PathBuf,
    port: u16,
    on: Option<Child>,
}
impl Laptop {
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_syncia"));
        c.args(args).env("SYNCIA_HOME", &self.home);
        c
    }
    fn say(&self, args: &[&str]) -> (i32, String) {
        let out = self.command(args).output().unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into())
    }
    fn start(&mut self) {
        self.on = Some(self.command(&["run", "--port", &self.port.to_string()]).stdout(Stdio::null()).spawn().unwrap())
    }
    fn kill(&mut self) {
        if let Some(mut child) = self.on.take() {
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }
    fn files(&self) -> BTreeMap<String, String> {
        tree(&self.root)
    }
    fn anywhere(&self) -> BTreeSet<String> {
        let side = self.root.parent().unwrap().join(".syncia/Coding");
        ["work", "history"].iter().flat_map(|d| tree(&side.join(d)).into_values()).chain(self.files().into_values()).collect()
    }
}
impl Drop for Laptop {
    fn drop(&mut self) {
        self.kill()
    }
}
fn tree(top: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut left = vec![top.to_path_buf()];
    while let Some(dir) = left.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let at = e.path();
            if at.is_dir() {
                left.push(at)
            } else if let Ok(text) = fs::read_to_string(&at) {
                out.insert(at.strip_prefix(top).unwrap().to_string_lossy().replace('\\', "/"), text);
            }
        }
    }
    out
}
fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
}

/// Passes on what comes, until it is cut.
struct Relay {
    port: u16,
    open: Arc<Mutex<Vec<TcpStream>>>,
}
impl Relay {
    /// `taken`: nobody listens there yet, but a laptop will.
    fn new(to: u16, taken: u16) -> Self {
        let (listener, port) = loop {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            if port != to && port != taken {
                break (listener, port);
            }
        };
        let open: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
        let all = open.clone();
        std::thread::spawn(move || {
            for a in listener.incoming().flatten() {
                let Ok(b) = TcpStream::connect(("127.0.0.1", to)) else { continue };
                for (mut from, mut to) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b.try_clone().unwrap(), a.try_clone().unwrap())] {
                    std::thread::spawn(move || {
                        let _ = io::copy(&mut from, &mut to);
                        let _ = to.shutdown(std::net::Shutdown::Both);
                    });
                }
                all.lock().unwrap().extend([a, b])
            }
        });
        Relay { port, open }
    }
    fn cut(&self) {
        for s in self.open.lock().unwrap().drain(..) {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// `v` shows the code, and it is typed on `a`.
fn connect(v: &Laptop, a: &Laptop) {
    let (port, mut shows, line) = loop {
        let port = free_port();
        let mut shows = v.command(&["pair", "--port", &port.to_string()]).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        io::BufRead::read_line(&mut io::BufReader::new(shows.stdout.as_mut().unwrap()), &mut line).unwrap();
        if !line.is_empty() {
            break (port, shows, line);
        }
        shows.wait().unwrap(); // another test took the port meanwhile
    };
    let code = line.trim().rsplit(' ').next().unwrap();
    let said = a.say(&["pair", code, &format!("127.0.0.1:{port}")]);
    assert_eq!(said.0, 0, "{}", said.1);
    assert!(shows.wait().unwrap().success());
}
fn pair(dir: &Path) -> ([Laptop; 2], Relay) {
    let (laptops, relay) = laptops(dir);
    for l in &laptops {
        let said = l.say(&["add", "Coding", l.root.to_str().unwrap()]);
        assert_eq!(said.0, 0, "{}", said.1)
    }
    (laptops, relay)
}
/// Connected, but without a folder.
fn laptops(dir: &Path) -> ([Laptop; 2], Relay) {
    let laptop = |name: &str| {
        let top = dir.join(name);
        fs::create_dir_all(top.join("Coding")).unwrap();
        Laptop { home: top.join("home"), root: top.join("Coding"), port: free_port(), on: None }
    };
    let (v, a) = (laptop("valeria"), laptop("aria"));
    connect(&v, &a);
    let relay = Relay::new(a.port, v.port);
    assert_eq!(v.say(&["at", &format!("127.0.0.1:{}", relay.port)]).0, 0);
    assert_eq!(a.say(&["at", "127.0.0.1:1"]).0, 0);
    ([v, a], relay)
}
fn settle(laptops: &mut [Laptop; 2]) {
    settle_with(laptops, "here")
}
/// `now` until it is safe to switch, answering every question.
fn settle_with(laptops: &mut [Laptop; 2], answer: &str) {
    let start = Instant::now();
    loop {
        for l in laptops.iter_mut() {
            if l.on.is_none() {
                l.start()
            }
        }
        let (code, text) = laptops[0].say(&["now"]);
        match code {
            0 => return,
            13 => drop(laptops[0].say(&["answer", "1", answer])),
            _ => {}
        }
        assert!(start.elapsed() < Duration::from_secs(60), "{text}\n{:?}", laptops[1].say(&["status"]));
        std::thread::sleep(Duration::from_millis(50))
    }
}

/// A trial from the command line: the real folder is only read, the copy follows, and it is never "safe to switch".
#[test]
fn trial() {
    let dir = tempfile::tempdir().unwrap();
    let ([mut v, mut a], relay) = laptops(dir.path());
    fs::write(v.root.join("a"), "1").unwrap();
    // An empty folder becomes a copy, and one with files never does.
    let root = |l: &Laptop| l.root.to_str().unwrap().to_string();
    for (l, says) in [(&v, "is only read"), (&a, "gets a copy")] {
        let (code, text) = l.say(&["try", "Coding", &root(l)]);
        assert!(code == 0 && text.contains(says), "{text}")
    }
    v.start();
    a.start();
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(60), "{what}: {:?} {:?}", v.say(&["status"]), a.say(&["status"]));
            std::thread::sleep(Duration::from_millis(100))
        }
    };
    let good = "day 1 of 2: no difference";
    wait("compared", &|| [&v, &a].iter().all(|l| l.say(&["status"]).1.contains(good)));
    assert_eq!(a.files(), v.files());
    let (code, text) = v.say(&["now"]);
    assert!(code == 14 && !text.contains("Safe"), "{text}");
    fs::write(a.root.join("b"), "only in the copy").unwrap();
    wait("told", &|| a.say(&["now"]).1.contains("cannot be synced now: b"));
    fs::write(v.root.join("a"), "2").unwrap();
    wait("follows", &|| a.files().get("a").is_some_and(|t| t == "2")); // for a moment there is none
    assert_eq!(v.files(), BTreeMap::from([("a".into(), "2".into())]));
    // The other laptop has it for real by mistake: these two do not go together, and nothing comes over.
    relay.cut();
    for l in [&v, &a] {
        assert_eq!(l.say(&["stop"]).0, 0)
    }
    assert_eq!(a.say(&["remove", "Coding"]).0, 0);
    assert_eq!(a.say(&["add", "Coding", &root(&a)]).0, 0);
    drop((v.on.take().unwrap().wait(), a.on.take().unwrap().wait()));
    v.start();
    a.start();
    let start = Instant::now();
    while !v.say(&["status", "--json"]).1.contains("\"connected\": true") {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(100))
    }
    fs::write(a.root.join("c"), "for real").unwrap();
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(v.files().len(), 1);
    let (code, text) = a.say(&["status"]);
    assert!(code == 11 && text.contains("no folder with this name"), "{text}")
}

struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(0x5851F42D4C957F2D).wrapping_add(0x14057B7EF767814F);
        (self.0 >> 33) % n
    }
}

/// The folder is removed, Syncia dies, and a person connects a new folder with the same name, again and again.
#[test]
fn added_again() {
    let number = |name: &str, usual| std::env::var(name).map_or(usual, |s| s.parse().unwrap());
    let (rounds, files) = (number("AGAIN", 4), number("FILES", 300));
    std::thread::scope(|s| {
        for seed in 1..=2 {
            s.spawn(move || {
                let dir = tempfile::tempdir().unwrap();
                let (mut laptops, _relay) = pair(dir.path());
                let mut dice = Dice(seed);
                for i in 0..files {
                    let at = laptops[1].root.join(format!("{}/{i}", i % 50));
                    fs::create_dir_all(at.parent().unwrap()).unwrap();
                    fs::write(at, format!("{i}")).unwrap()
                }
                for round in 0..rounds {
                    settle_with(&mut laptops, "there");
                    assert_eq!(laptops[0].files().len() as u64, files, "seed {seed}, round {round}");
                    for i in 0..dice.roll(200) {
                        let _ = fs::write(laptops[0].root.join(format!("{}/{i}", i % 50)), format!("{round}.{i}"));
                    }
                    std::thread::sleep(Duration::from_millis(dice.roll(1500)));
                    if dice.roll(3) > 0 {
                        while fs::remove_dir_all(&laptops[0].root).is_err() {
                            std::thread::sleep(Duration::from_millis(20))
                        }
                        std::thread::sleep(Duration::from_millis(dice.roll(1500)))
                    }
                    laptops[0].kill();
                    assert!(!fs::exists(dir.path().join("valeria/.syncia/Coding/records.broken")).unwrap(), "seed {seed}, round {round}");
                    assert_eq!(laptops[0].say(&["remove", "Coding"]).0, 0);
                    let said = laptops[0].say(&["add", "Coding", laptops[0].root.to_str().unwrap()]);
                    assert_eq!(said.0, 0, "seed {seed}, round {round}: {}", said.1)
                }
            });
        }
    })
}

/// Windows cannot read the key any more, for example after a new password. Both connect again and go on as before.
#[test]
fn connected_again() {
    let dir = tempfile::tempdir().unwrap();
    let (mut laptops, _relay) = pair(dir.path());
    for name in ["stays", "deleted", "changed"] {
        fs::write(laptops[0].root.join(name), name).unwrap()
    }
    settle(&mut laptops);
    let addresses = laptops.each_ref().map(|l| fs::read(l.home.join("address")).unwrap());
    laptops.iter_mut().for_each(Laptop::kill);
    fs::remove_file(laptops[0].root.join("deleted")).unwrap();
    fs::write(laptops[1].root.join("changed"), "again").unwrap();
    let at = laptops[0].home.join("config.json");
    let mut config: serde_json::Value = serde_json::from_slice(&fs::read(&at).unwrap()).unwrap();
    config["pair"]["key"] = serde_json::json!([1, 2, 3]);
    fs::write(&at, config.to_string()).unwrap();
    let (code, text) = laptops[0].say(&["run", "--port", "0"]);
    assert!(code == 1 && text.contains("syncia pair"), "{text}");
    // The other one shows the code this time, and still it does not lead now.
    connect(&laptops[1], &laptops[0]);
    for (l, address) in laptops.iter().zip(addresses) {
        fs::write(l.home.join("address"), address).unwrap()
    }
    laptops.iter_mut().for_each(Laptop::start);
    let start = Instant::now();
    while laptops[0].say(&["now"]).0 != 0 {
        assert!(start.elapsed() < Duration::from_secs(60), "{:?}", laptops[0].say(&["status"])); // and nothing is asked
    }
    let files = BTreeMap::from([("stays", "stays"), ("changed", "again")].map(|(a, b)| (a.to_string(), b.to_string())));
    assert_eq!([laptops[0].files(), laptops[1].files()], [files.clone(), files])
}

/// Whatever broke the database, both laptops compare their files again, and nothing is lost.
#[test]
fn broken_database() {
    let dir = tempfile::tempdir().unwrap();
    let (mut laptops, _relay) = pair(dir.path());
    for i in 0..2000 {
        fs::write(laptops[1].root.join(format!("{i}")), format!("{i}")).unwrap()
    }
    let mut dice = Dice(3);
    for round in 0..12 {
        settle_with(&mut laptops, "there");
        assert_eq!((laptops[0].files().len(), laptops[0].files() == laptops[1].files()), (2000, true), "round {round}");
        let side = dir.path().join("valeria/.syncia/Coding");
        if round % 2 == 0 {
            laptops[0].kill();
        } else {
            assert_eq!(laptops[0].say(&["stop"]).0, 0);
            laptops[0].on.take().unwrap().wait().unwrap();
        }
        fs::write(laptops[1].root.join("7"), format!("new {round}")).unwrap();
        for name in ["records.db", "records.db-wal"] {
            let mut bytes = fs::read(side.join(name)).unwrap();
            // A clean end is trusted, so then the damage is where every start looks.
            let from = if round % 2 == 0 { dice.roll(bytes.len().max(1) as u64) as usize } else { 0 };
            for b in bytes.iter_mut().skip(from).take(20_000) {
                *b = dice.roll(256) as u8
            }
            fs::write(side.join(name), bytes).unwrap()
        }
    }
    settle_with(&mut laptops, "there");
    assert_eq!(laptops[0].files(), laptops[1].files());
    assert_eq!(laptops[0].files()["7"], "new 11");
    assert!(fs::exists(dir.path().join("valeria/.syncia/Coding/records.broken")).unwrap());
    let all = laptops[0].anywhere(); // what the other one gave it was replaced here, and is kept
    assert!((0..12).all(|i| all.contains(&format!("new {i}"))))
}

#[test]
fn killed_and_cut() {
    let steps = std::env::var("STEPS").map_or(150, |s| s.parse().unwrap());
    std::thread::scope(|s| {
        for seed in 1..=2 {
            s.spawn(move || killed(seed, steps));
        }
    })
}
fn killed(seed: u64, steps: u64) {
    let dir = tempfile::tempdir().unwrap();
    let (mut laptops, relay) = pair(dir.path());
    let mut dice = Dice(seed);
    settle(&mut laptops);
    let mut held: [BTreeSet<String>; 2] = Default::default();
    let (mut kills, mut cuts) = (0, 0);
    for i in 0..steps {
        let l = dice.roll(2) as usize;
        let path = ["a", "b/c", "b/d", "e/f/g"][dice.roll(4) as usize];
        match dice.roll(9) {
            0..5 => {
                let at = laptops[l].root.join(path);
                // As an editor does: the old text is known, so only what the person overwrites is given up.
                let old = fs::read_to_string(&at).ok();
                let text = if dice.roll(12) == 0 { format!("{seed}.{i}{}", ".".repeat(3_000_000)) } else { format!("{seed}.{i}") };
                let _ = fs::create_dir_all(at.parent().unwrap());
                if fs::write(&at, &text).is_ok() {
                    if let Some(old) = old {
                        held[l].remove(&old);
                    }
                    if fs::read_to_string(&at).is_ok_and(|t| t == text) {
                        held[l].insert(text);
                    }
                }
            }
            5 => {
                laptops[l].kill();
                kills += 1;
                laptops[l].start()
            }
            6 => {
                relay.cut();
                cuts += 1
            }
            7 => drop(laptops[l].say(&["now"])),
            _ => std::thread::sleep(Duration::from_millis(dice.roll(600))),
        }
        if i % 25 == 24 {
            settle(&mut laptops);
            for l in &laptops {
                assert!(!fs::exists(l.root.join("../.syncia/Coding/records.broken")).unwrap(), "seed {seed}, step {i}")
            }
            assert_eq!(laptops[0].files(), laptops[1].files(), "seed {seed}, step {i}");
            for l in 0..2 {
                let all = laptops[l].anywhere();
                let lost: Vec<_> = held[l].iter().filter(|t| !all.contains(*t)).map(|t| &t[..t.len().min(12)]).collect();
                assert!(lost.is_empty(), "seed {seed}, step {i}: {lost:?} not on laptop {l}")
            }
        }
    }
    println!("{kills} kills, {cuts} cuts");
    // A second one says no, and the first goes on. After `stop` it has ended, and can start again at once.
    assert_eq!(laptops[1].say(&["run", "--port", "0"]).0, 1);
    for _ in 0..3 {
        assert_eq!(laptops[1].say(&["stop"]).0, 0);
        assert!(laptops[1].on.take().unwrap().wait().unwrap().success());
        laptops[1].start();
        settle(&mut laptops)
    }
    let (code, text) = laptops[1].say(&["stop"]);
    assert_eq!(code, 0, "{text}");
    assert!(laptops[1].on.take().unwrap().wait().unwrap().success())
}

/// Old versions take more than they may: a person is told, and the oldest go only when the person says so.
#[test]
fn old_versions() {
    let dir = tempfile::tempdir().unwrap();
    let ([mut v, a], _relay) = laptops(dir.path());
    for l in [&v, &a] {
        assert_eq!(l.say(&["add", "Coding", l.root.to_str().unwrap()]).0, 0)
    }
    let history = v.root.parent().unwrap().join(".syncia/Coding/history");
    let days = ["2020-01-01", "2020-01-02", "2020-01-03"].map(|d| history.join(d));
    for d in &days {
        fs::create_dir_all(d.join("d")).unwrap();
        fs::write(d.join("d/f"), [0; 1000]).unwrap()
    }
    fs::write(v.home.join("limit"), "2500").unwrap();
    v.start();
    let start = Instant::now();
    let text = loop {
        let (code, text) = v.say(&["status"]);
        if text.contains("Old versions") {
            assert_eq!(code, 12); // the other laptop is away, and nothing else
            break text;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "{text}");
        std::thread::sleep(Duration::from_millis(100))
    };
    assert!(text.contains("Old versions take 3 KB, more than 2 KB. Deleting those up to 2020-01-01 frees 1 KB."), "{text}");
    assert!(days.iter().all(|d| d.exists()));
    assert_eq!(v.say(&["old", "delete"]).0, 0);
    assert_eq!(days.each_ref().map(|d| d.exists()), [false, true, true]);
    assert!(!v.say(&["status"]).1.contains("Old versions"));
    let (code, text) = v.say(&["old", "more"]);
    assert!(code == 1 && text.contains("not take too much"), "{text}")
}

/// What only one laptop has is offered on the other one. A Syncia that is another version is named. And after `unpair`
/// nobody gets in, until the same two laptops are connected again.
#[test]
fn strangers_and_friends() {
    let dir = tempfile::tempdir().unwrap();
    let (mut laptops, _relay) = laptops(dir.path());
    assert_eq!(laptops[0].say(&["add", "Coding", laptops[0].root.to_str().unwrap()]).0, 0);
    fs::write(laptops[0].root.join("a"), "1").unwrap();
    laptops.iter_mut().for_each(|l| l.start());
    let until = |l: &Laptop, what: &str| {
        let start = Instant::now();
        loop {
            let (code, text) = l.say(&["status"]);
            if text.contains(what) {
                return code;
            }
            assert!(start.elapsed() < Duration::from_secs(40), "no `{what}`: {text}");
            std::thread::sleep(Duration::from_millis(50))
        }
    };
    until(&laptops[1], "syncia add Coding <folder>");
    let a = &mut laptops[1];
    assert_eq!(a.say(&["stop"]).0, 0);
    a.on.take().unwrap().wait().unwrap();
    assert_eq!(a.say(&["add", "Coding", a.root.to_str().unwrap()]).0, 0);
    settle(&mut laptops);
    assert_eq!(laptops[0].files(), laptops[1].files());

    let [v, a] = &mut laptops;
    for l in [&mut *v, &mut *a] {
        let said = l.say(&["unpair"]);
        assert_eq!(said.0, 0, "{}", said.1);
        assert!(l.on.take().unwrap().wait().unwrap().success());
        let said = l.say(&["run", "--port", "0"]);
        assert!(said.0 == 1 && said.1.contains("Connect both laptops again"), "{}", said.1);
        let log = l.say(&["log"]).1;
        assert!(["starts, with", "connected", "the connection is gone", "asked to stop"].iter().all(|t| log.contains(t)), "{log}")
    }
    let at = [v.home.join("address"), a.home.join("address")].map(|p| (fs::read(&p).unwrap(), p));
    connect(v, a);
    at.iter().for_each(|(text, p)| fs::write(p, text).unwrap());
    fs::write(a.root.join("b"), "2").unwrap();
    settle(&mut laptops);
    assert_eq!(laptops[0].files().len(), 2);

    // Somebody answers where the other laptop was, in a newer version.
    let [v, a] = &mut laptops;
    a.kill();
    v.kill();
    let newer = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    v.say(&["at", &newer.local_addr().unwrap().to_string()]);
    std::thread::spawn(move || {
        for mut s in newer.incoming().flatten() {
            let _ = io::Write::write_all(&mut s, b"synci\x02\0\0\0");
            let _ = io::Read::read(&mut s, &mut [0; 9]);
        }
    });
    v.start();
    assert_eq!(until(v, "different versions of Syncia"), 1);
}
