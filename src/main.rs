use std::path::PathBuf;

const HELP: &str = "fractale — a file explorer for finding what uses disk space

USAGE: fractale [OPTIONS] [PATH | URI]

A file opens its folder with it selected. Every launch opens a window.

OPTIONS:
    --select <FILE>   Open FILE's folder with FILE selected (repeatable:
                      files in the same folder)
    --search <TEXT>   Open searching everywhere for TEXT
    --pick <JSON>     Be another app's file dialog (see model::pick); prints
                      what was picked as JSON, nothing if cancelled
    --portal          Serve the desktop's file dialogs (xdg-desktop-portal's
                      FileChooser backend, started by the bus)
    --demo            Open the test fixtures (built by scripts/fixtures.sh)
    -h, --help        Show this help";

fn main() {
    let mut path: Option<PathBuf> = None;
    let mut select: Vec<PathBuf> = Vec::new();
    let mut search: Option<String> = None;
    let mut demo = false;
    // Started by the bus for a "show in folder" (see dist/).
    let mut activated = false;
    let mut pick: Option<String> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--select") => select.push(args.next().map(PathBuf::from).unwrap_or_else(|| usage_error("--select needs a file"))),
            Some("--search") => search = Some(args.next().and_then(|t| t.into_string().ok()).unwrap_or_else(|| usage_error("--search needs text"))),
            Some("--demo") => demo = true,
            Some("--activated") => activated = true,
            Some("--pick") => pick = Some(args.next().and_then(|t| t.into_string().ok()).unwrap_or_else(|| usage_error("--pick needs a request"))),
            Some("--portal") => return portal(),
            Some("-h" | "--help") => {
                println!("{HELP}");
                return;
            }
            Some(s) if s.starts_with('-') => usage_error(&format!("unknown option {s}")),
            Some(s) if s.starts_with("file://") => path = Some(fractale::model::remote::path_of_uri(s).unwrap_or_else(|| usage_error(&format!("bad URI {s}")))),
            _ => path = Some(PathBuf::from(a)),
        }
    }
    if let Some(json) = pick {
        let req = fractale::model::pick::Request::from_json(&json).unwrap_or_else(|e| usage_error(&format!("bad --pick request: {e}")));
        let start = match &req.select {
            Some(file) if file.exists() => fractale::ui::Start::resolve(None, vec![file.clone()], false),
            _ => fractale::ui::Start::resolve(req.folder.clone().filter(|f| f.is_dir()), Vec::new(), false),
        };
        if let Err(e) = fractale::ui::run_pick(start, req) {
            eprintln!("fractale: {e}");
            std::process::exit(1);
        }
        return;
    }
    // A file given as the path: its folder, with it selected.
    if select.is_empty() && path.as_ref().is_some_and(|p| p.exists() && !p.is_dir()) {
        select.extend(path.take());
    }
    let mut start = fractale::ui::Start::resolve(path, select, demo);
    start.search = search.filter(|t| !t.trim().is_empty());
    let remote = file_manager(activated);
    if let Err(e) = fractale::ui::run(start, remote) {
        eprintln!("fractale: {e}");
        std::process::exit(1);
    }
}

/// Take "show in folder" requests from other apps, when this Fractale gets
/// the desktop's file manager name. Without a session bus Fractale just runs.
#[cfg(target_os = "linux")]
fn file_manager(activated: bool) -> Option<fractale::model::remote::Remote> {
    match fractale::model::dbus::serve(None, activated) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("fractale: no session bus ({e}); \"show in folder\" from other apps won't reach it");
            None
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn file_manager(_: bool) -> Option<fractale::model::remote::Remote> {
    None
}

#[cfg(target_os = "linux")]
fn portal() {
    if let Err(e) = fractale::model::portal::serve() {
        eprintln!("fractale --portal: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn portal() {
    usage_error("--portal is Linux only");
}

fn usage_error(msg: &str) -> ! {
    eprintln!("fractale: {msg}\n\n{HELP}");
    std::process::exit(2);
}
