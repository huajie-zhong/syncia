use std::{io, net::SocketAddr, process::ExitCode, time::{Duration, Instant}};
use syncia::{
    config::{self, Config, FolderConfig, Pair},
    daemon::{self, Ask, Shown, Status},
    link::PORT,
    pair as pairing, setup,
};

const HELP: &str = "\
syncia setup [undo]            once on Windows: firewall and start at logon
syncia pair                    show a code for the other laptop
syncia pair <code> [address]   type that code here
syncia add <name> <folder>     sync this folder with the one of the same name on the other laptop
syncia remove <name>           stop syncing it; no file is touched
syncia start                   sync until `syncia stop`; `syncia run` does it in this console
syncia status [--json]
syncia now                     sync everything now, and say when it is safe to switch
syncia answer <number> here|there   which version of a file to keep; the other one goes to history
syncia stop

`status` and `now` end with 0: safe to switch, 11: syncing, 12: not connected, 13: a question waits for you, 1: error.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match command(&args.iter().map(|s| s.as_str()).collect::<Vec<_>>()) {
        Ok(code) => code.into(),
        Err(e) => {
            eprintln!("{e}");
            1.into()
        }
    }
}
fn error<T>(what: impl Into<String>) -> io::Result<T> {
    Err(io::Error::other(what.into()))
}

fn command(args: &[&str]) -> io::Result<u8> {
    let home = config::home()?;
    let mut config = Config::load(&home)?;
    let running = || daemon::ask::<Status>(&home, &Ask::Status);
    match args {
        ["run"] | ["run", "--port", _] => {
            let port = args.get(2).map(|p| p.parse().map_err(io::Error::other)).transpose()?;
            daemon::run(&home, port)?
        }
        ["start"] => {
            if running()?.is_none() {
                setup::start()?;
                let start = Instant::now();
                while running()?.is_none() {
                    if start.elapsed() > Duration::from_secs(10) {
                        return error(daemon::stopped(&home).unwrap_or("Syncia did not start".into()));
                    }
                    std::thread::sleep(Duration::from_millis(100))
                }
            }
        }
        ["setup"] => {
            setup::setup()?;
            println!("The other laptop can reach this one, and Syncia starts when you log on.")
        }
        ["setup", "undo"] => setup::undo()?,
        ["setup", what @ ("firewall" | "nofirewall")] => setup::firewall(*what == "firewall")?,
        ["pair", rest @ ..] => {
            if running()?.is_some() {
                return error("first `syncia stop`");
            }
            if config.pair.is_some() && !config.folders.is_empty() {
                return error("connected with another laptop already. To connect with a new one, remove the folders first");
            }
            let (leader, (key, at)) = match rest {
                [] | ["--port", _] => {
                    if rest.is_empty() && !setup::allowed()? {
                        return error("first `syncia setup`");
                    }
                    let port = rest.get(1).map(|p| p.parse().map_err(io::Error::other)).transpose()?;
                    let shown = pairing::Shown::new(port.unwrap_or(PORT))?;
                    println!("On the other laptop: syncia pair {}", shown.code());
                    (true, shown.wait()?)
                }
                [code, at @ ..] => {
                    let at = at.first().map(|a| address(a)).transpose()?;
                    (false, pairing::join(code, at)?)
                }
            };
            config.pair = Some(Pair { leader, key });
            config.save(&home)?;
            config::save_address(&home, SocketAddr::new(at, PORT))?;
            println!("Connected with the laptop at {at}.")
        }
        ["at", at] => {
            config::save_address(&home, address(at)?)?
        }
        ["add", name, folder] => {
            let Some(pair) = &config.pair else { return error("first `syncia pair`") };
            if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || "-_ .".contains(c)) || name.starts_with('.') {
                return error("a name has letters, digits, spaces, dots, - and _");
            }
            let root = std::path::absolute(folder)?;
            if let Some(old) = config.folders.iter().find(|f| f.name == *name || f.root.starts_with(&root) || root.starts_with(&f.root)) {
                return error(format!("`{}` is {} already", old.name, old.root.display()));
            }
            let Some(parent) = root.parent() else { return error("a whole disk cannot be synced") };
            let new = FolderConfig { name: name.to_string(), side: parent.join(".syncia").join(name), root };
            daemon::prepare(&new, &pair.key)?;
            println!("{} is synced with `{name}` on the other laptop, once it has a folder with this name.", new.root.display());
            config.folders.push(new);
            config.save(&home)?;
            restart(&running()?)
        }
        ["remove", name] => {
            let before = config.folders.len();
            config.folders.retain(|f| f.name != *name);
            if config.folders.len() == before {
                return error(format!("there is no folder `{name}`"));
            }
            config.save(&home)?;
            restart(&running()?)
        }
        ["status"] => return Ok(show(&needs(running()?)?)),
        ["status", "--json"] => {
            let status = needs(running()?)?;
            println!("{}", serde_json::to_string_pretty(&status)?);
            return Ok(code(&status));
        }
        ["now"] => {
            needs(daemon::ask::<()>(&home, &Ask::Now)?)?;
            let start = Instant::now();
            loop {
                let status = needs(running()?)?;
                // It keeps going as long as something can still happen by itself.
                let code = code(&status);
                if code != 11 && (code != 12 || start.elapsed() > Duration::from_secs(10)) || start.elapsed() > Duration::from_secs(600) {
                    return Ok(show(&status));
                }
                std::thread::sleep(Duration::from_millis(100))
            }
        }
        ["answer", number, which @ ("here" | "there")] => {
            let status = needs(running()?)?;
            let all: Vec<_> = questions(&status);
            let Some((folder, question)) = number.parse::<usize>().ok().and_then(|n| all.get(n.checked_sub(1)?)) else { return error("there is no such question: `syncia status`") };
            if !needs(daemon::ask::<bool>(&home, &Ask::Answer(folder.to_string(), question.iter().map(|&q| q.clone()).collect(), *which == "here"))?)? {
                return error("the file has changed since: `syncia status`");
            }
        }
        ["stop"] => {
            needs(daemon::ask::<()>(&home, &Ask::Stop)?)?;
            config::alone(&home)?; // it has ended
        }
        _ => println!("{HELP}"),
    }
    Ok(0)
}
fn address(text: &str) -> io::Result<SocketAddr> {
    match text.parse::<SocketAddr>() {
        Ok(at) => Ok(at),
        Err(_) => text.parse().map(|ip| SocketAddr::new(ip, PORT)).map_err(|_| io::Error::other("an address looks like 192.168.1.20")),
    }
}
fn needs<T>(answer: Option<T>) -> io::Result<T> {
    answer.ok_or_else(|| {
        let why = config::home().ok().and_then(|home| daemon::stopped(&home)).map_or(String::new(), |why| format!(" It stopped: {why}"));
        io::Error::other(format!("Syncia is not running: `syncia start`.{why}"))
    })
}
fn restart(running: &Option<Status>) {
    if running.is_some() {
        println!("This counts after `syncia stop` and `syncia start`.")
    }
}
/// Files that only one laptop has are one question if there are several: a folder that was deleted, for example.
fn questions(status: &Status) -> Vec<(&str, Vec<&Shown>)> {
    let mut out = vec![];
    for f in &status.folders {
        let kind = |q: &Shown| if q.here.is_none() { 0 } else if q.there.is_none() { 1 } else { 2 };
        for (k, single) in [(0, 3), (1, 3), (2, 20)] {
            let all: Vec<_> = f.questions.iter().filter(|q| !q.answered && kind(q) == k).collect();
            let size = if all.len() <= single { 1 } else { all.len() };
            out.extend(all.chunks(size).map(|q| (f.name.as_str(), q.to_vec())))
        }
    }
    out
}
/// The path of a file, or how many there are and in which folder.
fn which(files: &[&Shown]) -> String {
    let [first, rest @ ..] = files else { return String::new() };
    if rest.is_empty() {
        return first.path.clone();
    }
    let mut top = first.path.rsplit_once('/').map_or("", |x| x.0);
    while !top.is_empty() && !rest.iter().all(|q| q.path.strip_prefix(top).is_some_and(|x| x.starts_with('/'))) {
        top = top.rsplit_once('/').map_or("", |x| x.0)
    }
    format!("{} files{}{top}", files.len(), if top.is_empty() { "" } else { " in " })
}
fn code(status: &Status) -> u8 {
    if status.folders.iter().any(|f| f.error.is_some()) {
        1
    } else if !questions(status).is_empty() {
        13
    } else if !status.connected {
        12
    } else if status.folders.iter().all(|f| f.done) {
        0
    } else {
        11
    }
}
fn show(status: &Status) -> u8 {
    let code = code(status);
    println!("{}", ["Safe to switch.", "Something is wrong."].get(code as usize).copied().unwrap_or(match code {
        11 => "Syncing.",
        12 => "Not connected with the other laptop.",
        _ => "Waiting for you.",
    }));
    for f in &status.folders {
        let mut line = format!("  {:12} {}", f.name, f.root.display());
        match (&f.error, f.shared) {
            (Some(e), _) => line += &format!(": {e}"),
            (None, false) if status.connected => line += ": the other laptop has no folder with this name",
            _ => {
                let (here, there) = (f.here.open, f.there.map_or(0, |t| t.open));
                if here + there > 0 {
                    line += &format!(": {} files on their way", here + there)
                }
            }
        }
        println!("{line}");
        for path in &f.denied {
            println!("    cannot be synced now: {path}")
        }
    }
    for (n, (folder, q)) in questions(status).into_iter().enumerate() {
        let what = match (&q[0].here, &q[0].there) {
            (None, _) => "gone here, but not on the other laptop. `here` deletes, `there` brings back",
            (_, None) => "gone on the other laptop, but not here. `there` deletes, `here` brings back",
            _ => "changed on both laptops. Which one stays?",
        };
        let lost: usize = q.iter().map(|q| q.lost).sum();
        let more = if lost == 0 { String::new() } else { format!(" ({lost} more in the history)") };
        println!("{:3}. {folder}: {}{more} {what}: syncia answer {} here|there", n + 1, which(&q), n + 1)
    }
    code
}
