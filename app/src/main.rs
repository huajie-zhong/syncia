use std::{io, net::SocketAddr, process::ExitCode, time::{Duration, Instant}};
use syncia::{
    config::{self, Config, FolderConfig, Pair},
    daemon::{self, Ask, Status},
    folder::Trial,
    link::PORT,
    pair as pairing,
    say::{self, code, questions, which},
    setup,
};

const HELP: &str = "\
syncia setup [undo]            once on Windows: firewall and start at logon
syncia pair                    show a code for the other laptop
syncia pair <code> [address]   type that code here
syncia add <name> <folder>     sync this folder with the one of the same name on the other laptop
syncia try <name> <folder>     a trial: a folder with files is only read, and an empty one gets a copy of it
syncia remove <name>           stop syncing or trying it; no file is touched
syncia start                   sync until `syncia stop`; `syncia run` does it in this console
syncia unpair                  the laptops can't reach each other any more: for one that is lost. No file is touched
syncia status [--json]
syncia log                     what happened last
syncia now                     sync everything now, and say when it is safe to switch
syncia answer <number> here|there   which version of a file to keep; the other one goes to history
syncia old delete|more         old versions take too much space: delete the oldest, or allow more
syncia stop

`status` and `now` end with 0: safe to switch, 11: syncing, 12: not connected, 13: a question waits for you, 14: there is only a trial, 1: error.";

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
            let before = pairing::Before { id: config.pair.as_ref().map(|p| p.id), folders: !config.folders.is_empty() };
            let (leader, done) = match rest {
                [] | ["--port", _] => {
                    if rest.is_empty() && !setup::allowed()? {
                        return error("first `syncia setup`");
                    }
                    let port = rest.get(1).map(|p| p.parse().map_err(io::Error::other)).transpose()?;
                    let shown = pairing::Shown::new(port.unwrap_or(PORT))?;
                    println!("On the other laptop: syncia pair {}", shown.code());
                    (true, shown.wait(before)?)
                }
                [code, at @ ..] => {
                    let at = at.first().map(|a| address(a)).transpose()?;
                    (false, pairing::join(code, at, before)?)
                }
            };
            match &mut config.pair {
                Some(pair) if done.again => pair.renew(&done.key)?,
                pair => *pair = Some(Pair::new(leader, &done.key)?),
            }
            config.save(&home)?;
            config::save_address(&home, SocketAddr::new(done.at, PORT))?;
            println!("Connected with the laptop at {}.", done.at)
        }
        ["unpair"] => {
            let Some(pair) = &mut config.pair else { return error("it is not connected with another laptop") };
            if daemon::ask::<()>(&home, &Ask::Stop)?.is_some() {
                config::alone(&home)?; // it has ended
            }
            pair.forget();
            config.save(&home)?;
            println!("This laptop doesn't let the other one in any more, and nothing is synced. Your files and the old versions stay.\n`syncia pair` connects it again. For another laptop, first `syncia remove` the folders.")
        }
        ["log"] => {
            let (at, lines) = syncia::log::last(&home, 50);
            println!("{lines}\n\nAll of it: {}", at.display())
        }
        ["at", at] => {
            config::save_address(&home, address(at)?)?
        }
        [what @ ("add" | "try"), name, folder] => {
            let Some(pair) = &config.pair else { return error("first `syncia pair`") };
            if !config::good_name(name) {
                return error("a name has letters, digits, spaces, dots, - and _");
            }
            let root = std::path::absolute(folder)?;
            if let Some(old) = config.folders.iter().find(|f| f.name == *name || f.root.starts_with(&root) || root.starts_with(&f.root)) {
                return error(format!("`{}` is {} already", old.name, old.root.display()));
            }
            let Some(parent) = root.parent() else { return error("a whole disk cannot be synced") };
            // A folder with files in it never becomes a copy, so nothing can go wrong by naming the wrong one.
            let trial = (*what == "try").then(|| if setup::empty(&root) { Trial::Copy } else { Trial::Real });
            // A new start after the trial: what was learned there is about a copy.
            let beside = parent.join(".syncia");
            let side = if trial.is_some() { beside.join(".trial").join(name) } else { beside.join(name) };
            setup::apart_from_syncthing(&root, &beside, trial)?;
            let new = FolderConfig { name: name.to_string(), side, root, trial };
            daemon::prepare(&new, &pair.key()?)?;
            let root = new.root.display();
            match trial {
                None => println!("{root} is synced with `{name}` on the other laptop, once it has a folder with this name."),
                Some(Trial::Real) => println!("A trial: {root} is only read, and nothing in it is changed. On the other laptop: syncia try {name} <a new folder>"),
                Some(Trial::Copy) => println!("A trial: {root} gets a copy of the folder that the other laptop names with: syncia try {name} <its folder>"),
            }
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
        ["old", what @ ("delete" | "more")] => {
            let Some(space) = needs(running()?)?.space else { return error("the old versions do not take too much space") };
            let ask = match (*what, space.until) {
                ("more", _) => Ask::Allow(space.more),
                (_, Some(day)) => Ask::DeleteOld(day),
                _ => return error("all of them are from today, and those stay"),
            };
            needs(daemon::ask::<()>(&home, &ask)?)?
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
fn show(status: &Status) -> u8 {
    let code = code(status);
    println!("{}", ["Safe to switch.", "Something is wrong."].get(code as usize).copied().unwrap_or(match code {
        11 => "Syncing.",
        14 => "Only a trial: nothing is synced for real.",
        12 => "Not connected with the other laptop.",
        _ => "Waiting for you.",
    }));
    if status.outdated {
        println!("  {}.", say::OUTDATED)
    }
    for o in &status.offered {
        println!("  {:12} only on the other laptop: syncia {} {} <folder>", o.name, if o.trial.is_some() { "try" } else { "add" }, o.name)
    }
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
        if let Some(t) = &f.trial {
            println!("    {}", say::trial(t, f.shared));
            for path in &t.differ {
                println!("    differs: {path}")
            }
        }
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
    if let Some(s) = &status.space {
        println!("{}\n    syncia old delete|more", say::space(s, |day| day.into()))
    }
    code
}
