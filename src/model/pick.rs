//! Fractale as the desktop's file dialog: what an app asked for (open
//! files, a folder, save a file or several) and what was picked.
//!
//! The portal backend (`portal`) turns the request into a [`Request`] and
//! starts `fractale --pick JSON`; that window prints the [`Answer`] as JSON
//! on stdout when something is picked, and nothing when it's cancelled.
//! Plain data and logic, no egui and no D-Bus.

use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Pick existing files, or folders with `directory`.
    Open,
    /// Name one file to write.
    Save,
    /// Pick the folder several files (`Request::files`) are written into.
    SaveFiles,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    /// A shell glob on the name, like `*.png` (case doesn't matter).
    Glob(String),
    /// A MIME type, like `image/png` or `image/*`.
    Mime(String),
}

/// A choice of file types: "Images", with its patterns.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<Pattern>,
}

/// An extra option the app shows in its dialog ("Encoding", "Open
/// read-only"). No `options`: a checkbox, `selected` being "true"/"false".
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub options: Vec<(String, String)>,
    pub selected: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub mode: Mode,
    /// The window title the app gave.
    pub title: String,
    /// The accept button's text ("_Open" style mnemonics removed).
    pub accept_label: Option<String>,
    pub multiple: bool,
    /// Folders, not files (Open only).
    pub directory: bool,
    pub filters: Vec<Filter>,
    /// Index into `filters`.
    pub filter: Option<usize>,
    pub choices: Vec<Choice>,
    /// The name to suggest (Save).
    pub name: String,
    /// Where to start.
    pub folder: Option<PathBuf>,
    /// A file to start on, selected (Save: the one being saved again).
    pub select: Option<PathBuf>,
    /// The names to write (SaveFiles).
    pub files: Vec<OsString>,
}

impl Default for Request {
    fn default() -> Self {
        Request {
            mode: Mode::Open,
            title: String::new(),
            accept_label: None,
            multiple: false,
            directory: false,
            filters: Vec::new(),
            filter: None,
            choices: Vec::new(),
            name: String::new(),
            folder: None,
            select: None,
            files: Vec::new(),
        }
    }
}

/// What was picked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub paths: Vec<PathBuf>,
    /// The filter in use, index into the request's.
    pub filter: Option<usize>,
    /// Each choice's id and its value.
    pub choices: Vec<(String, String)>,
}

impl Mode {
    fn key(self) -> &'static str {
        match self {
            Mode::Open => "open",
            Mode::Save => "save",
            Mode::SaveFiles => "save-files",
        }
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl Request {
    /// The accept button: the app's label, or what the mode does.
    pub fn accept_text(&self) -> String {
        if let Some(l) = self.accept_label.as_deref().map(|l| l.replace('_', "")).filter(|l| !l.trim().is_empty()) {
            return l;
        }
        match self.mode {
            Mode::Open if self.directory => "Select".into(),
            Mode::Open => "Open".into(),
            Mode::Save | Mode::SaveFiles => "Save".into(),
        }
    }

    /// The window title: the app's, or what it's for.
    pub fn window_title(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.clone();
        }
        match self.mode {
            Mode::Open if self.directory => "Select a folder".into(),
            Mode::Open if self.multiple => "Open files".into(),
            Mode::Open => "Open a file".into(),
            Mode::Save => "Save a file".into(),
            Mode::SaveFiles => "Save files into a folder".into(),
        }
    }

    pub fn to_json(&self) -> String {
        let filters: Vec<Value> = self
            .filters
            .iter()
            .map(|f| {
                let pats: Vec<Value> = f
                    .patterns
                    .iter()
                    .map(|p| match p {
                        Pattern::Glob(g) => json!([0, g]),
                        Pattern::Mime(m) => json!([1, m]),
                    })
                    .collect();
                json!({ "name": f.name, "patterns": pats })
            })
            .collect();
        let choices: Vec<Value> = self.choices.iter().map(|c| json!({ "id": c.id, "label": c.label, "options": c.options, "selected": c.selected })).collect();
        json!({
            "mode": self.mode.key(),
            "title": self.title,
            "accept_label": self.accept_label,
            "multiple": self.multiple,
            "directory": self.directory,
            "filters": filters,
            "filter": self.filter,
            "choices": choices,
            "name": self.name,
            "folder": self.folder.as_deref().map(path_str),
            "select": self.select.as_deref().map(path_str),
            "files": self.files.iter().map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>(),
        })
        .to_string()
    }

    pub fn from_json(s: &str) -> Result<Request, String> {
        let v: Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
        let str_of = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let mode = match v["mode"].as_str() {
            Some("open") | None => Mode::Open,
            Some("save") => Mode::Save,
            Some("save-files") => Mode::SaveFiles,
            Some(m) => return Err(format!("unknown mode {m}")),
        };
        let filters: Vec<Filter> = v["filters"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| Filter {
                name: str_of(&f["name"]),
                patterns: f["patterns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| match (p[0].as_u64(), p[1].as_str()) {
                        (Some(0), Some(g)) => Some(Pattern::Glob(g.into())),
                        (Some(1), Some(m)) => Some(Pattern::Mime(m.into())),
                        _ => None,
                    })
                    .collect(),
            })
            .collect();
        let choices = v["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| Choice {
                id: str_of(&c["id"]),
                label: str_of(&c["label"]),
                options: c["options"].as_array().into_iter().flatten().map(|o| (str_of(&o[0]), str_of(&o[1]))).collect(),
                selected: str_of(&c["selected"]),
            })
            .collect();
        let filter = v["filter"].as_u64().map(|i| i as usize).filter(|&i| i < filters.len());
        Ok(Request {
            mode,
            title: str_of(&v["title"]),
            accept_label: v["accept_label"].as_str().map(String::from),
            multiple: v["multiple"].as_bool().unwrap_or(false),
            directory: v["directory"].as_bool().unwrap_or(false) && mode == Mode::Open,
            filter: filter.or(if filters.is_empty() { None } else { Some(0) }),
            filters,
            choices,
            name: str_of(&v["name"]),
            folder: v["folder"].as_str().map(PathBuf::from),
            select: v["select"].as_str().map(PathBuf::from),
            files: v["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(OsString::from).collect(),
        })
    }
}

impl Answer {
    pub fn to_json(&self) -> String {
        let uris: Vec<String> = self.paths.iter().map(|p| super::apps::file_uri(p)).collect();
        json!({ "uris": uris, "filter": self.filter, "choices": self.choices }).to_string()
    }

    pub fn from_json(s: &str) -> Result<Answer, String> {
        let v: Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
        let paths = v["uris"].as_array().into_iter().flatten().filter_map(|u| u.as_str()).filter_map(super::remote::path_of_uri).collect();
        let choices = v["choices"].as_array().into_iter().flatten().map(|c| (c[0].as_str().unwrap_or_default().to_string(), c[1].as_str().unwrap_or_default().to_string())).collect();
        Ok(Answer { paths, filter: v["filter"].as_u64().map(|i| i as usize), choices })
    }
}

impl Filter {
    /// Whether a file named `name` passes. `mime_of` gives the name's MIME
    /// type (from its name alone) and `is_a` its subclasses.
    pub fn matches(&self, name: &str, mime_of: &dyn Fn(&str) -> Option<String>, is_a: &dyn Fn(&str, &str) -> bool) -> bool {
        let mut mime: Option<Option<String>> = None;
        self.patterns.iter().any(|p| match p {
            Pattern::Glob(g) => glob(g, name),
            Pattern::Mime(want) => {
                let Some(m) = mime.get_or_insert_with(|| mime_of(name)).as_deref() else { return false };
                match want.strip_suffix("/*") {
                    Some(major) => want == "*/*" || m.split('/').next() == Some(major),
                    None => m == want || is_a(m, want),
                }
            }
        })
    }
}

/// Shell glob matching (`*`, `?`, `[a-z]`, `[!x]`), ignoring case.
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    glob_at(&p, &n)
}

fn glob_at(p: &[char], n: &[char]) -> bool {
    let Some((&c, rest)) = p.split_first() else { return n.is_empty() };
    match c {
        '*' => (0..=n.len()).any(|i| glob_at(rest, &n[i..])),
        '?' => !n.is_empty() && glob_at(rest, &n[1..]),
        '[' => {
            let Some(close) = rest.iter().skip(1).position(|&x| x == ']').map(|i| i + 1) else {
                return n.first() == Some(&'[') && glob_at(rest, &n[1..]);
            };
            let Some(&ch) = n.first() else { return false };
            let (negate, set) = match rest[0] {
                '!' | '^' => (true, &rest[1..close]),
                _ => (false, &rest[..close]),
            };
            let mut hit = false;
            let mut i = 0;
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == '-' {
                    hit |= set[i] <= ch && ch <= set[i + 2];
                    i += 3;
                } else {
                    hit |= set[i] == ch;
                    i += 1;
                }
            }
            hit != negate && glob_at(&rest[close + 1..], &n[1..])
        }
        _ => n.first() == Some(&c) && glob_at(rest, &n[1..]),
    }
}

/// What the accept button does with what's on screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Accept {
    /// Nothing to accept yet.
    Nothing,
    /// Go into this folder instead (a folder selected, or typed as the name).
    Open(PathBuf),
    /// Done, but these would be replaced: ask first.
    Replace(Vec<PathBuf>),
    Done(Vec<PathBuf>),
}

/// What's on screen when accepting.
pub struct Here<'a> {
    /// The open folder.
    pub folder: &'a Path,
    /// Selected folders and files, in display order.
    pub folders: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
    /// The name field (Save).
    pub name: &'a str,
    /// Whether a path exists, and is a folder (`Some(true)`).
    pub is_dir: &'a dyn Fn(&Path) -> Option<bool>,
}

impl Request {
    pub fn accept(&self, here: Here) -> Accept {
        match self.mode {
            Mode::Open if self.directory => {
                // Selected folders, else the open one.
                let mut picked = if here.folders.is_empty() { vec![here.folder.to_path_buf()] } else { here.folders };
                if !self.multiple {
                    picked.truncate(1);
                }
                Accept::Done(picked)
            }
            Mode::Open => {
                if !here.files.is_empty() {
                    let mut picked = here.files;
                    if !self.multiple {
                        picked.truncate(1);
                    }
                    return Accept::Done(picked);
                }
                match here.folders.into_iter().next() {
                    Some(f) => Accept::Open(f),
                    None => Accept::Nothing,
                }
            }
            Mode::Save => {
                let name = here.name.trim_end_matches('/');
                if name.trim().is_empty() {
                    return Accept::Nothing;
                }
                // A name may be a path: "~/x.txt", "../y", "/tmp/z".
                let typed = expand_tilde(name);
                let path = clean(&here.folder.join(typed));
                match (here.is_dir)(&path) {
                    Some(true) => Accept::Open(path),
                    Some(false) => Accept::Replace(vec![path]),
                    None => Accept::Done(vec![path]),
                }
            }
            Mode::SaveFiles => {
                let folder = here.folders.into_iter().next().unwrap_or_else(|| here.folder.to_path_buf());
                let paths: Vec<PathBuf> = self.files.iter().map(|f| folder.join(f)).collect();
                let existing: Vec<PathBuf> = paths.iter().filter(|p| (here.is_dir)(p).is_some()).cloned().collect();
                if existing.is_empty() {
                    Accept::Done(paths)
                } else {
                    Accept::Replace(paths)
                }
            }
        }
    }
}

/// `..` and `.` resolved without following symlinks.
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::Normal(n) => out.push(n),
            _ => {}
        }
    }
    out
}

fn expand_tilde(s: &str) -> PathBuf {
    match (s.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => PathBuf::from(home).join(rest.trim_start_matches('/')),
        _ => PathBuf::from(s),
    }
}

/// The part of a name to select for retyping: up to the extension.
pub fn stem_len(name: &str) -> usize {
    match name.rfind('.') {
        Some(0) | None => name.chars().count(),
        Some(i) => name[..i].chars().count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob("*.png", "a.PNG"));
        assert!(glob("*.[pj]pg", "x.jpg"));
        assert!(!glob("*.[!j]pg", "x.jpg"));
        assert!(glob("img-??.*", "img-01.webp"));
        assert!(!glob("*.png", "a.png.txt"));
        assert!(glob("*", ""));
        assert!(glob("[a-c]*", "beta"));
    }

    #[test]
    fn filters() {
        let mime = |n: &str| if n.ends_with(".png") { Some("image/png".to_string()) } else if n.ends_with(".svg") { Some("image/svg+xml".to_string()) } else { None };
        let is_a = |m: &str, p: &str| m == "image/svg+xml" && p == "application/xml";
        let f = Filter { name: "Images".into(), patterns: vec![Pattern::Mime("image/*".into())] };
        assert!(f.matches("a.png", &mime, &is_a));
        assert!(!f.matches("a.txt", &mime, &is_a));
        let x = Filter { name: "XML".into(), patterns: vec![Pattern::Mime("application/xml".into()), Pattern::Glob("*.xml".into())] };
        assert!(x.matches("a.svg", &mime, &is_a));
        assert!(x.matches("b.XML", &mime, &is_a));
        assert!(!x.matches("a.png", &mime, &is_a));
    }

    #[test]
    fn json_round_trip() {
        let r = Request {
            mode: Mode::Save,
            title: "Export".into(),
            accept_label: Some("_Export".into()),
            filters: vec![Filter { name: "PNG".into(), patterns: vec![Pattern::Glob("*.png".into()), Pattern::Mime("image/png".into())] }],
            filter: Some(0),
            choices: vec![Choice { id: "enc".into(), label: "Encoding".into(), options: vec![("utf8".into(), "UTF-8".into())], selected: "utf8".into() }],
            name: "a b.png".into(),
            folder: Some("/tmp/x".into()),
            files: vec!["one".into()],
            ..Default::default()
        };
        assert_eq!(Request::from_json(&r.to_json()).unwrap(), r);
        assert_eq!(r.accept_text(), "Export");
        let a = Answer { paths: vec!["/tmp/a b/é.png".into()], filter: Some(0), choices: vec![("enc".into(), "utf8".into())] };
        let j = a.to_json();
        assert!(j.contains("file:///tmp/a%20b/"), "{j}");
        assert_eq!(Answer::from_json(&j).unwrap(), a);
    }

    #[test]
    fn accepting() {
        fn here<'a>(folders: Vec<&str>, files: Vec<&str>, name: &'a str, is_dir: &'a dyn Fn(&Path) -> Option<bool>) -> Here<'a> {
            Here {
                folder: Path::new("/home/me"),
                folders: folders.into_iter().map(PathBuf::from).collect(),
                files: files.into_iter().map(PathBuf::from).collect(),
                name,
                is_dir,
            }
        }
        let none = |_: &Path| None;
        let open = Request::default();
        assert_eq!(open.accept(here(vec![], vec![], "", &none)), Accept::Nothing);
        assert_eq!(open.accept(here(vec!["/home/me/d"], vec![], "", &none)), Accept::Open("/home/me/d".into()));
        assert_eq!(open.accept(here(vec![], vec!["/home/me/a", "/home/me/b"], "", &none)), Accept::Done(vec!["/home/me/a".into()]));
        let many = Request { multiple: true, ..Default::default() };
        assert_eq!(many.accept(here(vec![], vec!["/home/me/a", "/home/me/b"], "", &none)), Accept::Done(vec!["/home/me/a".into(), "/home/me/b".into()]));
        let dir = Request { directory: true, ..Default::default() };
        assert_eq!(dir.accept(here(vec![], vec!["/home/me/a"], "", &none)), Accept::Done(vec!["/home/me".into()]));
        assert_eq!(dir.accept(here(vec!["/home/me/d"], vec![], "", &none)), Accept::Done(vec!["/home/me/d".into()]));

        let save = Request { mode: Mode::Save, ..Default::default() };
        assert_eq!(save.accept(here(vec![], vec![], "  ", &none)), Accept::Nothing);
        assert_eq!(save.accept(here(vec![], vec![], "new.txt", &none)), Accept::Done(vec!["/home/me/new.txt".into()]));
        assert_eq!(save.accept(here(vec![], vec![], "../x.txt", &none)), Accept::Done(vec!["/home/x.txt".into()]));
        let file = |p: &Path| (p == Path::new("/home/me/old.txt")).then_some(false);
        assert_eq!(save.accept(here(vec![], vec![], "old.txt", &file)), Accept::Replace(vec!["/home/me/old.txt".into()]));
        let folder = |p: &Path| (p == Path::new("/home/me/docs")).then_some(true);
        assert_eq!(save.accept(here(vec![], vec![], "docs/", &folder)), Accept::Open("/home/me/docs".into()));

        let files = Request { mode: Mode::SaveFiles, files: vec!["a".into(), "old.txt".into()], ..Default::default() };
        assert_eq!(files.accept(here(vec![], vec![], "", &none)), Accept::Done(vec!["/home/me/a".into(), "/home/me/old.txt".into()]));
        assert_eq!(files.accept(here(vec![], vec![], "", &file)), Accept::Replace(vec!["/home/me/a".into(), "/home/me/old.txt".into()]));
    }

    #[test]
    fn stems() {
        assert_eq!(stem_len("photo.final.png"), 11);
        assert_eq!(stem_len(".bashrc"), 7);
        assert_eq!(stem_len("README"), 6);
        assert_eq!(stem_len("été.txt"), 3);
    }
}
