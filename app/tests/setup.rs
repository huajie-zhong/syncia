//! What Windows remembers about Syncia. It changes this computer, so it runs only on GitHub.
#[cfg(windows)]
use std::process::Command;
use std::{fs, path::Path};
use syncia::config::{Config, Pair};

#[cfg(windows)]
fn say(home: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_syncia")).args(args).env("SYNCIA_HOME", home).output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into())
}
fn paired(home: &Path) -> Config {
    let config = Config { pair: Some(Pair::new(true, &[77; 32]).unwrap()), folders: vec![] };
    config.save(home).unwrap();
    config
}

/// The key comes back, and on Windows nobody can read it from the file.
#[test]
fn key() {
    let home = tempfile::tempdir().unwrap();
    paired(home.path());
    assert_eq!(Config::load(home.path()).unwrap().pair.unwrap().key().unwrap(), [77; 32]);
    let text = fs::read_to_string(home.path().join("config.json")).unwrap().replace(char::is_whitespace, "");
    assert_eq!(text.contains("77,77,77,77"), cfg!(unix))
}

#[test]
#[cfg(windows)]
#[ignore = "changes the firewall and the programs that start at logon"]
fn setup() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    paired(home);
    let logon = || {
        let out = Command::new("reg").args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "Syncia"]).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.contains("synciad.exe") || text.contains("syncia-tray.exe")
    };
    let _ = say(home, &["setup", "undo"]);
    let (code, text) = say(home, &["start"]);
    assert!(code == 1 && text.contains("syncia setup"), "{code} {text}");
    // A rule that blocks, as Windows makes one if a person says no.
    let program = format!("program={}", env!("CARGO_BIN_EXE_synciad"));
    assert!(Command::new("netsh").args(["advfirewall", "firewall", "add", "rule", "name=x", "dir=in", "action=block", &program]).status().unwrap().success());
    for _ in 0..2 {
        assert_eq!(say(home, &["setup"]).0, 0);
        assert!(logon())
    }
    let (code, text) = say(home, &["start"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(say(home, &["start"]).0, 0); // it is running
    assert_eq!(say(home, &["status"]).0, 12);
    assert_eq!(say(home, &["stop"]).0, 0);
    assert_eq!(say(home, &["setup", "undo"]).0, 0);
    assert!(!logon());
    assert_eq!(say(home, &["run"]).0, 1)
}
