//! Fractale as the desktop's file dialog: a backend for xdg-desktop-portal's
//! `org.freedesktop.impl.portal.FileChooser`, which browsers, Electron apps,
//! GTK 4 and Flatpaks use for "Open…" and "Save as…".
//!
//! `fractale --portal` (started by the bus, see `dist/`) owns
//! [`NAME`]. Each request starts a `fractale --pick JSON` window and waits
//! for it: its stdout carries what was picked (`pick::Answer`), nothing
//! when it was cancelled. Requests run side by side; the portal's
//! `Request.Close` (the app gave up) closes that window.

use super::pick::{Answer, Choice, Filter, Mode, Pattern, Request};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub const NAME: &str = "org.freedesktop.impl.portal.desktop.fractale";
const PATH: &str = "/org/freedesktop/portal/desktop";

/// The portal's answers.
const SUCCESS: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;

type Vardict = HashMap<String, OwnedValue>;

struct FileChooser {
    /// The `fractale` to start for each dialog.
    exe: PathBuf,
}

/// One dialog, at the handle the portal gave, so it can close it.
struct Pending {
    pid: Arc<Mutex<Option<u32>>>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Pending {
    fn close(&self) {
        if let Some(pid) = *self.pid.lock().unwrap() {
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    async fn open_file(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Vardict) {
        self.pick(conn, handle, request(Mode::Open, title, options)).await
    }

    async fn save_file(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Vardict) {
        self.pick(conn, handle, request(Mode::Save, title, options)).await
    }

    async fn save_files(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Vardict) {
        self.pick(conn, handle, request(Mode::SaveFiles, title, options)).await
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        4
    }
}

impl FileChooser {
    async fn pick(&self, conn: &zbus::Connection, handle: OwnedObjectPath, mut req: Request) -> (u32, Vardict) {
        if req.folder.is_none() && req.select.is_none() {
            req.folder = last_folder();
        }
        let pid = Arc::new(Mutex::new(None));
        let _ = conn.object_server().at(&handle, Pending { pid: pid.clone() }).await;
        let out = async {
            let child = async_process::Command::new(&self.exe)
                .arg("--pick")
                .arg(req.to_json())
                .stdin(async_process::Stdio::null())
                .stdout(async_process::Stdio::piped())
                .env_remove("XDG_ACTIVATION_TOKEN")
                .spawn()?;
            *pid.lock().unwrap() = Some(child.id());
            child.output().await
        }
        .await;
        let _ = conn.object_server().remove::<Pending, _>(&handle).await;
        let out = match out {
            Ok(o) => o,
            Err(e) => {
                eprintln!("fractale --portal: couldn't start the dialog: {e}");
                return (FAILED, Vardict::new());
            }
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let Some(answer) = text.lines().rev().find(|l| !l.trim().is_empty()).and_then(|l| Answer::from_json(l).ok()).filter(|a| !a.paths.is_empty()) else {
            return (CANCELLED, Vardict::new());
        };
        remember_folder(&req, &answer.paths[0]);
        (SUCCESS, results(&req, &answer))
    }
}

/// Take the bus name and answer requests until killed.
pub fn serve() -> Result<(), String> {
    let exe = std::env::current_exe().ok().filter(|e| e.exists()).unwrap_or_else(|| "fractale".into());
    let _conn = serve_with(None, exe)?;
    loop {
        std::thread::park();
    }
}

/// The backend on `address` (tests; else the session bus), starting `exe
/// --pick JSON` for each dialog. Serves until the connection is dropped.
pub fn serve_with(address: Option<&str>, exe: PathBuf) -> Result<zbus::blocking::Connection, String> {
    let builder = match address {
        Some(a) => zbus::blocking::connection::Builder::address(a),
        None => zbus::blocking::connection::Builder::session(),
    };
    builder
        .and_then(|b| b.name(NAME))
        .and_then(|b| b.serve_at(PATH, FileChooser { exe }))
        .and_then(|b| b.build())
        .map_err(|e| e.to_string())
}

/// The options of the three methods (unknown ones, like `modal`, are
/// skipped). Paths come as NUL-terminated byte strings.
#[derive(zbus::zvariant::DeserializeDict, zbus::zvariant::Type, Debug, Default)]
#[zvariant(signature = "dict")]
pub struct Options {
    pub accept_label: Option<String>,
    pub multiple: Option<bool>,
    pub directory: Option<bool>,
    pub filters: Option<Vec<RawFilter>>,
    pub current_filter: Option<RawFilter>,
    pub choices: Option<Vec<RawChoice>>,
    pub current_name: Option<String>,
    pub current_folder: Option<Vec<u8>>,
    pub current_file: Option<Vec<u8>>,
    pub files: Option<Vec<Vec<u8>>>,
}

/// A path the portal sends as bytes, NUL-terminated.
fn path_of(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let b: Vec<u8> = bytes.into_iter().take_while(|&c| c != 0).collect();
    (!b.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(b)))
}

pub type RawFilter = (String, Vec<(u32, String)>);
/// id, label, options (id, label), selected.
pub type RawChoice = (String, String, Vec<(String, String)>, String);

fn filter_of((name, pats): RawFilter) -> Filter {
    let patterns = pats
        .into_iter()
        .filter_map(|(kind, p)| match kind {
            0 => Some(Pattern::Glob(p)),
            1 => Some(Pattern::Mime(p)),
            _ => None,
        })
        .collect();
    Filter { name, patterns }
}

fn raw_filter(f: &Filter) -> RawFilter {
    let pats = f
        .patterns
        .iter()
        .map(|p| match p {
            Pattern::Glob(g) => (0, g.clone()),
            Pattern::Mime(m) => (1, m.clone()),
        })
        .collect();
    (f.name.clone(), pats)
}

/// The portal's options as a `Request`.
pub fn request(mode: Mode, title: String, o: Options) -> Request {
    let mut filters: Vec<Filter> = o.filters.unwrap_or_default().into_iter().map(filter_of).collect();
    // The current filter may be one of the list, or one of its own.
    let filter = o.current_filter.map(filter_of).map(|cur| match filters.iter().position(|f| *f == cur) {
        Some(i) => i,
        None => {
            filters.push(cur);
            filters.len() - 1
        }
    });
    let choices = o.choices.unwrap_or_default().into_iter().map(|(id, label, options, selected)| Choice { id, label, options, selected }).collect();
    let select = o.current_file.and_then(path_of);
    let folder = o.current_folder.and_then(path_of).or_else(|| select.as_ref().and_then(|s| s.parent()).map(Path::to_path_buf));
    let name = o
        .current_name
        .filter(|n| !n.is_empty())
        .or_else(|| select.as_ref().and_then(|s| s.file_name()).map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let files = o.files.unwrap_or_default().into_iter().filter_map(path_of).filter_map(|p| p.file_name().map(|n| n.to_owned())).collect();
    Request {
        mode,
        title,
        accept_label: o.accept_label,
        multiple: o.multiple.unwrap_or(false),
        directory: mode == Mode::Open && o.directory.unwrap_or(false),
        filter: filter.or(if filters.is_empty() { None } else { Some(0) }),
        filters,
        choices,
        name,
        folder,
        select,
        files,
    }
}

fn owned(v: Value) -> OwnedValue {
    OwnedValue::try_from(v).expect("no file descriptors in here")
}

/// The answer as the portal wants it.
pub fn results(req: &Request, a: &Answer) -> Vardict {
    let mut r = Vardict::new();
    let uris: Vec<String> = a.paths.iter().map(|p| super::apps::file_uri(p)).collect();
    r.insert("uris".into(), owned(Value::from(uris)));
    if !a.choices.is_empty() {
        r.insert("choices".into(), owned(Value::from(a.choices.clone())));
    }
    if let Some(f) = a.filter.and_then(|i| req.filters.get(i)) {
        r.insert("current_filter".into(), owned(Value::from(raw_filter(f))));
    }
    r
}

/// Where the last dialog ended up: the next one without a folder of its
/// own starts there.
fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("fractale/last-dialog-folder"))
}

fn last_folder() -> Option<PathBuf> {
    let p = PathBuf::from(std::fs::read_to_string(state_file()?).ok()?.trim_end_matches('\n'));
    p.is_dir().then_some(p)
}

fn remember_folder(req: &Request, first: &Path) {
    let folder = if req.mode == Mode::Open && req.directory { first } else { first.parent().unwrap_or(first) };
    if let Some(f) = state_file() {
        let _ = f.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(f, folder.as_os_str().as_encoded_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<T: TryFrom<OwnedValue>>(o: &Vardict, key: &str) -> Option<T> {
        T::try_from(o.get(key)?.try_clone().ok()?).ok()
    }

    #[test]
    fn options_and_results() {
        let o = Options {
            filters: Some(vec![("Images".into(), vec![(1, "image/*".into())]), ("Text".into(), vec![(0, "*.txt".into())])]),
            current_filter: Some(("Text".into(), vec![(0, "*.txt".into())])),
            current_name: Some("notes.txt".into()),
            current_folder: Some(b"/tmp/x\0".to_vec()),
            accept_label: Some("_Export".into()),
            multiple: Some(true),
            choices: Some(vec![("ro".into(), "Read-only".into(), vec![], "false".into())]),
            ..Default::default()
        };
        let r = request(Mode::Save, "Save notes".into(), o);
        assert_eq!(r.filters.len(), 2);
        assert_eq!(r.filter, Some(1));
        assert_eq!(r.name, "notes.txt");
        assert_eq!(r.folder, Some(PathBuf::from("/tmp/x")));
        assert_eq!(r.accept_text(), "Export");
        assert!(r.multiple && !r.directory);
        assert_eq!(r.choices[0].id, "ro");

        let a = Answer { paths: vec!["/tmp/x/notes.txt".into()], filter: Some(1), choices: vec![("ro".into(), "true".into())] };
        let res = results(&r, &a);
        assert_eq!(get::<Vec<String>>(&res, "uris").unwrap(), ["file:///tmp/x/notes.txt"]);
        assert_eq!(get::<RawFilter>(&res, "current_filter").unwrap().0, "Text");
        assert_eq!(get::<Vec<(String, String)>>(&res, "choices").unwrap(), [("ro".to_string(), "true".to_string())]);
    }

    #[test]
    fn a_current_file_gives_folder_and_name() {
        let o = Options { current_file: Some(b"/home/me/draft.odt\0".to_vec()), ..Default::default() };
        let r = request(Mode::Save, String::new(), o);
        assert_eq!(r.folder, Some(PathBuf::from("/home/me")));
        assert_eq!(r.name, "draft.odt");
        assert_eq!(r.select, Some(PathBuf::from("/home/me/draft.odt")));
        assert_eq!(r.filter, None);
    }
}
