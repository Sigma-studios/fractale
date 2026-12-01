//! The file dialog backend on a private session bus, called with `gdbus`
//! the way xdg-desktop-portal calls it. A script stands in for the
//! `fractale --pick` window: it records the request and prints an answer,
//! or waits to be closed.
#![cfg(target_os = "linux")]

mod common;

use std::io::BufRead;
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Bus {
    child: Child,
    address: String,
}

impl Bus {
    fn start() -> Option<Bus> {
        let mut child = Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take()?).read_line(&mut line).ok()?;
        Some(Bus { child, address: line.trim().to_string() })
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn gdbus(bus: &Bus, path: &str, method: &str, args: &[&str]) -> Command {
    let mut c = Command::new("gdbus");
    c.args(["call", "--session", "--dest", fractale::model::portal::NAME, "--object-path", path, "--method", method])
        .args(args)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn open_file(bus: &Bus, handle: &str, title: &str, options: &str) -> Command {
    gdbus(bus, "/org/freedesktop/portal/desktop", "org.freedesktop.impl.portal.FileChooser.OpenFile", &[handle, "org.example.App", "", title, options])
}

fn text(o: &Output) -> String {
    assert!(o.status.success(), "gdbus: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// A byte string as gdbus should send it. Its own `b'…'` inside a
/// variant goes out as the right length of garbage.
fn bytes(s: &str) -> String {
    let b: Vec<String> = s.bytes().chain([0]).map(|b| format!("byte {b:#04x}")).collect();
    format!("[{}]", b.join(", "))
}

fn script(s: &common::Scratch, name: &str, body: &str) -> std::path::PathBuf {
    let p = s.0.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[test]
fn dialogs_answer_and_close() {
    let Some(bus) = Bus::start() else {
        eprintln!("no dbus-daemon: portal not checked");
        return;
    };
    if Command::new("gdbus").arg("help").output().is_err() {
        eprintln!("no gdbus: portal not checked");
        return;
    }
    let s = common::Scratch::new("portal");
    // Where the last dialog's folder is remembered.
    std::env::set_var("XDG_STATE_HOME", s.0.join("state"));
    let record = s.0.join("request.json");
    // "$2" is the --pick JSON. A title with "slow" waits to be closed.
    let dialog = script(
        &s,
        "dialog",
        &format!(
            r#"case "$2" in *slow*) exec sleep 30;; esac
printf '%s' "$2" > '{}'
echo '{{"uris":["file://{}/picked%20one.txt"],"filter":null,"choices":[]}}'"#,
            record.display(),
            s.0.display()
        ),
    );
    let _conn = fractale::model::portal::serve_with(Some(&bus.address), dialog).expect("serve");

    // A dialog that waits, then one answered while it's still open.
    let started = Instant::now();
    let slow = open_file(&bus, "/org/example/slow", "slow", "{}").spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let out = text(&open_file(&bus, "/org/example/one", "Pick it", &format!("{{'multiple': <true>, 'directory': <false>, 'current_folder': <{}>, 'filters': <[('Images', [(uint32 1, 'image/*'), (0, '*.xcf')])]>, 'choices': <[('ro', 'Read-only', @a(ss) [], 'true')]>}}", bytes("/tmp/somewhere"))).output().unwrap());
    assert!(out.starts_with("(uint32 0,"), "{out}");
    assert!(out.contains(&format!("file://{}/picked%20one.txt", s.0.display())), "{out}");
    let req = fractale::model::pick::Request::from_json(&std::fs::read_to_string(&record).unwrap()).unwrap();
    assert_eq!(req.title, "Pick it");
    assert!(req.multiple);
    assert_eq!(req.folder.as_deref(), Some(std::path::Path::new("/tmp/somewhere")));
    assert_eq!(req.filters[0].patterns, [fractale::model::pick::Pattern::Mime("image/*".into()), fractale::model::pick::Pattern::Glob("*.xcf".into())]);
    assert_eq!((req.choices[0].id.as_str(), req.choices[0].selected.as_str()), ("ro", "true"));
    assert_eq!(std::fs::read_to_string(s.0.join("state/fractale/last-dialog-folder")).unwrap(), s.0.to_string_lossy());

    // The app gives up on the slow one: its window closes, it's cancelled.
    text(&gdbus(&bus, "/org/example/slow", "org.freedesktop.impl.portal.Request.Close", &[]).output().unwrap());
    let out = text(&slow.wait_with_output().unwrap());
    assert!(out.starts_with("(uint32 1,"), "{out}");
    assert!(started.elapsed() < Duration::from_secs(10), "closed, not waited out");

    // The next dialog without a folder starts in the last one.
    let out = text(&gdbus(&bus, "/org/freedesktop/portal/desktop", "org.freedesktop.impl.portal.FileChooser.SaveFile", &["/org/example/two", "", "", "Save", &format!("{{'current_name': <'x.txt'>, 'current_file': <{}>}}", bytes("/tmp/elsewhere/x.txt"))]).output().unwrap());
    assert!(out.starts_with("(uint32 0,"), "{out}");
    let req = fractale::model::pick::Request::from_json(&std::fs::read_to_string(&record).unwrap()).unwrap();
    assert_eq!(req.mode, fractale::model::pick::Mode::Save);
    assert_eq!((req.name.as_str(), req.select.as_deref()), ("x.txt", Some(std::path::Path::new("/tmp/elsewhere/x.txt"))));

    // SaveFiles: the names to write, as byte strings.
    let out = text(&gdbus(&bus, "/org/freedesktop/portal/desktop", "org.freedesktop.impl.portal.FileChooser.SaveFiles", &["/org/example/three", "", "", "", &format!("{{'files': <[{}, {}]>}}", bytes("a.txt"), bytes("b c.txt"))]).output().unwrap());
    assert!(out.starts_with("(uint32 0,"), "{out}");
    let req = fractale::model::pick::Request::from_json(&std::fs::read_to_string(&record).unwrap()).unwrap();
    assert_eq!(req.files, ["a.txt", "b c.txt"].map(std::ffi::OsString::from));
    // No folder given: the last dialog's.
    assert_eq!(req.folder.as_deref(), Some(s.0.as_path()));
}
