//! Search by name under the open folder (or everywhere): répertoire's
//! `Search` when it runs, otherwise a background walk that streams matches.
//! Both rank the same way (exact name, a word ending the name, prefix, word
//! start, substring; then shorter names, then larger sizes), with
//! `repertoire_core::query::rank`.
//!
//! Every hit is looked at (one `lstat` each, off the UI thread) so it's
//! drawn like a file in a folder: its preview, link badge, dates. répertoire
//! sends dates too, so the list can sort by date before that. When
//! répertoire has more matches than it sends, it's asked for the first by
//! name, size or date among all of them rather than the best ones.

use super::entry::{natural_key, Category, Entry, Kind};
use repertoire_core::Rank;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const LIMIT: usize = 500;
/// From répertoire: as many as it gives (its own maximum). The list only
/// draws the rows in sight, so a long one costs little, and Génie sends its
/// "N more" here to see them all.
const INDEXED_LIMIT: usize = 10_000;
/// The walk stops after this many entries or this long, and says so.
const WALK_ENTRIES: u64 = 400_000;
const WALK_TIME: Duration = Duration::from_secs(4);

#[derive(Clone, Debug)]
pub struct Hit {
    pub path: PathBuf,
    pub kind: Kind,
    /// A file's allocated bytes, or a folder's total (répertoire only).
    pub bytes: Option<u64>,
    pub rank: Rank,
    /// Last modified (seconds since the epoch), once known.
    pub mtime: Option<i64>,
    /// As `lstat` saw it, once it has.
    pub entry: Option<Entry>,
}

impl Hit {
    /// What to draw: its entry, or what's known until it's looked at.
    pub fn shown(&self) -> std::borrow::Cow<'_, Entry> {
        match &self.entry {
            Some(e) => std::borrow::Cow::Borrowed(e),
            None => {
                let name = self.path.file_name().unwrap_or(self.path.as_os_str()).to_owned();
                std::borrow::Cow::Owned(Entry::bare(name, self.kind, self.bytes.unwrap_or(0), self.mtime.unwrap_or(0)))
            }
        }
    }
}

impl Hit {
    fn key(&self) -> (Rank, usize, std::cmp::Reverse<u64>, PathBuf) {
        let len = self.path.file_name().map_or(0, |n| n.len());
        (self.rank, len, std::cmp::Reverse(self.bytes.unwrap_or(0)), self.path.clone())
    }
}

#[derive(Clone, Debug)]
pub struct Query {
    pub text: String,
    /// Where to look; `None`: everywhere.
    pub under: Option<PathBuf>,
    pub show_hidden: bool,
    /// How répertoire picks the hits it sends when there are too many.
    pub sort: ResultSort,
}

#[derive(Clone)]
pub struct Results {
    pub generation: u64,
    pub hits: Vec<Hit>,
    pub done: bool,
    /// The walk stopped early: there may be more.
    pub partial: bool,
    /// Answered by répertoire.
    pub indexed: bool,
    /// How many répertoire found in all, when that's more than it sent.
    pub more_than_shown: Option<u64>,
}

pub struct Searcher {
    tx: Sender<(u64, Query, bool)>,
    pub rx: Receiver<Results>,
    latest: Arc<AtomicU64>,
    generation: u64,
}

impl Searcher {
    pub fn spawn(socket: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) -> Searcher {
        let (tx, jobs) = channel::<(u64, Query, bool)>();
        let (out, rx) = channel();
        let latest = Arc::new(AtomicU64::new(0));
        let l = latest.clone();
        std::thread::Builder::new()
            .name("search".into())
            .spawn(move || {
                while let Ok(mut job) = jobs.recv() {
                    while let Ok(newer) = jobs.try_recv() {
                        job = newer;
                    }
                    let (generation, mut query, daemon) = job;
                    let send = |r: Results| {
                        let _ = out.send(r);
                        wake();
                    };
                    // A whole path: that item, wherever the search looks.
                    // If it's gone, its name under what's left of the path.
                    if let Some(path) = typed_path(&query.text) {
                        let found = exact(&path);
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                        let (Some(name), None) = (name, &found) else {
                            send(Results { generation, hits: found.into_iter().collect(), done: true, partial: false, indexed: false, more_than_shown: None });
                            continue;
                        };
                        // A hidden name typed out is wanted even so.
                        query.show_hidden |= name.starts_with('.');
                        query.text = name;
                        query.under = path.ancestors().skip(1).find(|a| a.is_dir()).map(Path::to_path_buf);
                    }
                    if daemon {
                        if let Some((hits, more_than_shown)) = ask_daemon(&socket, &query) {
                            send_stated(Results { generation, hits, done: true, partial: false, indexed: true, more_than_shown }, &l, &send);
                            continue;
                        }
                    }
                    walk(&query, generation, &l, &send);
                }
            })
            .expect("spawn searcher");
        Searcher { tx, rx, latest, generation: 0 }
    }

    /// Start a search (cancels the one running). Returns its generation.
    pub fn search(&mut self, query: Query, use_daemon: bool) -> u64 {
        self.generation += 1;
        self.latest.store(self.generation, Ordering::Relaxed);
        let _ = self.tx.send((self.generation, query, use_daemon));
        self.generation
    }

    pub fn cancel(&mut self) {
        self.generation += 1;
        self.latest.store(self.generation, Ordering::Relaxed);
    }
}

/// Search text that is a path (`/…`, `~/…`, `file://…`, maybe quoted by a
/// paste), made absolute and lexically clean.
pub fn typed_path(text: &str) -> Option<PathBuf> {
    let t = text.trim().trim_matches(|c| c == '\'' || c == '"').trim();
    let p = if t.starts_with("file://") {
        super::remote::path_of_uri(t)?
    } else if t == "~" || t.starts_with("~/") {
        PathBuf::from(std::env::var_os("HOME")?).join(t[1..].trim_start_matches('/'))
    } else if t.starts_with('/') {
        PathBuf::from(t)
    } else {
        return None;
    };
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
    Some(out)
}

/// The item at `path`, if there is one. A link to a folder counts as a
/// folder, so opening it goes there.
fn exact(path: &Path) -> Option<Hit> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::symlink_metadata(path).ok()?;
    let ft = md.file_type();
    let kind = if ft.is_dir() || ft.is_symlink() && path.is_dir() {
        Kind::Dir
    } else if ft.is_symlink() {
        Kind::Symlink
    } else if ft.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    let bytes = (kind != Kind::Dir).then(|| md.blocks() * 512);
    let entry = Entry::from_metadata(path.file_name().unwrap_or(path.as_os_str()).to_owned(), &md, path.parent().unwrap_or(Path::new("/")));
    Some(Hit { path: path.to_path_buf(), kind, bytes, rank: Rank::Exact, mtime: Some(md.mtime()), entry: Some(entry) })
}

/// Names that are hidden somewhere between `under` and the hit.
fn hidden_below(path: &Path, under: Option<&Path>) -> bool {
    let rest = under.and_then(|u| path.strip_prefix(u).ok()).unwrap_or(path);
    rest.components().any(|c| c.as_os_str().as_bytes().first() == Some(&b'.'))
}

/// The hits, and how many matched in all when répertoire had more than it
/// sent.
fn ask_daemon(socket: &Path, q: &Query) -> Option<(Vec<Hit>, Option<u64>)> {
    let mut c = repertoire_proto::Client::connect_to(socket).ok()?;
    // The daemon knows real paths; map results back under what's shown.
    let real = q.under.as_ref().map(|u| std::fs::canonicalize(u).unwrap_or_else(|_| u.clone()));
    let (by, reversed) = daemon_sort(q.sort).map_or((None, false), |(by, r)| (Some(by), r));
    let (found, total) = c.search_sorted(&q.text, real.as_deref(), INDEXED_LIMIT as u32, &[], by, reversed).ok()?;
    let more_than_shown = (total > found.len() as u64).then_some(total);
    let hits: Vec<Hit> = found
        .into_iter()
        .map(|h| {
            let p = h.path.to_path();
            let path = match (&real, &q.under) {
                (Some(r), Some(u)) => p.strip_prefix(r).map(|rest| u.join(rest)).unwrap_or(p),
                _ => p,
            };
            let kind = match h.kind {
                repertoire_proto::Kind::Dir => Kind::Dir,
                repertoire_proto::Kind::File => Kind::File,
                repertoire_proto::Kind::Symlink => Kind::Symlink,
                repertoire_proto::Kind::Other => Kind::Other,
            };
            let rank = match h.rank {
                repertoire_proto::Rank::Exact => Rank::Exact,
                repertoire_proto::Rank::Suffix => Rank::Suffix,
                repertoire_proto::Rank::Prefix => Rank::Prefix,
                repertoire_proto::Rank::Word => Rank::WordStart,
                repertoire_proto::Rank::Substring => Rank::Substring,
            };
            Hit { path, kind, bytes: Some(h.bytes), rank, mtime: h.mtime, entry: None }
        })
        .filter(|h| q.show_hidden || !hidden_below(&h.path, q.under.as_deref()))
        .collect();
    Some((hits, more_than_shown))
}

/// Walk breadth-first, keep the best `LIMIT`, report every ~100 ms.
fn walk(q: &Query, generation: u64, latest: &AtomicU64, send: &dyn Fn(Results)) {
    let root = q.under.clone().unwrap_or_else(|| "/".into());
    let start = Instant::now();
    let mut last_report = Instant::now();
    let mut best: Vec<Hit> = Vec::new();
    let mut queue = std::collections::VecDeque::from([root.clone()]);
    let mut seen = 0u64;
    let mut partial = false;
    let skip: &[&str] = &["/proc", "/sys", "/dev", "/run"];
    'outer: while let Some(dir) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if latest.load(Ordering::Relaxed) != generation {
                return;
            }
            seen += 1;
            if seen >= WALK_ENTRIES || start.elapsed() >= WALK_TIME {
                partial = true;
                break 'outer;
            }
            let name = e.file_name();
            let hidden = name.as_bytes().first() == Some(&b'.');
            if hidden && !q.show_hidden {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() && !skip.iter().any(|s| path == Path::new(s)) {
                queue.push_back(path.clone());
            }
            let Some(rank) = repertoire_core::query::rank(&q.text, name.as_bytes()) else { continue };
            let (kind, bytes, mtime, entry) = if ft.is_dir() {
                (Kind::Dir, None, None, None)
            } else {
                use std::os::unix::fs::MetadataExt;
                let md = std::fs::symlink_metadata(&path).ok();
                let kind = if ft.is_symlink() {
                    Kind::Symlink
                } else if ft.is_file() {
                    Kind::File
                } else {
                    Kind::Other
                };
                let entry = md.as_ref().map(|m| Entry::from_metadata(name.clone(), m, &dir));
                (kind, md.as_ref().map(|m| m.blocks() * 512), md.as_ref().map(|m| m.mtime()), entry)
            };
            best.push(Hit { path, kind, bytes, rank, mtime, entry });
            if best.len() > LIMIT * 2 {
                best.sort_by_key(Hit::key);
                best.truncate(LIMIT);
            }
            if last_report.elapsed() > Duration::from_millis(100) {
                last_report = Instant::now();
                best.sort_by_key(Hit::key);
                best.truncate(LIMIT);
                send(Results { generation, hits: best.clone(), done: false, partial: false, indexed: false, more_than_shown: None });
            }
        }
    }
    best.sort_by_key(Hit::key);
    best.truncate(LIMIT);
    send_stated(Results { generation, hits: best, done: true, partial, indexed: false, more_than_shown: None }, latest, send);
}

/// Send `r` with every hit looked at. On a cold disk that can take a
/// while, so past `WAIT` the hits go out as they are first, and again once
/// all are done.
fn send_stated(mut r: Results, latest: &AtomicU64, send: &dyn Fn(Results)) {
    use std::os::unix::fs::MetadataExt;
    const WAIT: Duration = Duration::from_millis(100);
    let start = Instant::now();
    let mut sent = false;
    for i in 0..r.hits.len() {
        if r.hits[i].entry.is_some() {
            continue;
        }
        if i % 64 == 0 && latest.load(Ordering::Relaxed) != r.generation {
            return;
        }
        if !sent && start.elapsed() > WAIT {
            send(r.clone());
            sent = true;
        }
        let h = &mut r.hits[i];
        let (Some(name), Some(dir)) = (h.path.file_name(), h.path.parent()) else { continue };
        if let Ok(md) = std::fs::symlink_metadata(&h.path) {
            h.mtime.get_or_insert(md.mtime());
            h.entry = Some(Entry::from_metadata(name.to_owned(), &md, dir));
        }
    }
    send(r);
}

/// A column of the results list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    /// The folder a hit is in.
    Folder,
    Size,
    Type,
    Date,
}

/// How the results are ordered. Clicking a header cycles natural →
/// reversed → best matches first (`by: None`), like the panes' headers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResultSort {
    pub by: Option<Column>,
    pub reversed: bool,
}

impl ResultSort {
    pub fn click(&mut self, by: Column) {
        *self = match (self.by, self.reversed) {
            (Some(b), false) if b == by => ResultSort { by: Some(by), reversed: true },
            (Some(b), true) if b == by => ResultSort::default(),
            _ => ResultSort { by: Some(by), reversed: false },
        };
    }
}

/// The order répertoire can pick hits in among all its matches (for the
/// columns it knows; folders and types sort the best matches it sent).
pub fn daemon_sort(sort: ResultSort) -> Option<(repertoire_proto::Sort, bool)> {
    let by = match sort.by? {
        Column::Name => repertoire_proto::Sort::Name,
        Column::Size => repertoire_proto::Sort::Size,
        Column::Date => repertoire_proto::Sort::Mtime,
        Column::Folder | Column::Type => return None,
    };
    Some((by, sort.reversed))
}

/// The hits' indices in `sort`'s order. Names, folders and types go A→Z
/// first, sizes and dates largest and newest first; unknown sizes and dates
/// go last either way. Ties keep the best match first.
pub fn order(hits: &[Hit], sort: ResultSort) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..hits.len()).collect();
    let Some(by) = sort.by else { return idx };
    let name = |h: &Hit| natural_key(h.path.file_name().unwrap_or_default().as_bytes());
    let descending = matches!(by, Column::Size | Column::Date) != sort.reversed;
    match by {
        Column::Name => by_key(&mut idx, hits.iter().map(|h| Some(name(h))).collect(), descending),
        Column::Folder => by_key(&mut idx, hits.iter().map(|h| Some((natural_key(h.path.parent().unwrap_or(&h.path).as_os_str().as_bytes()), name(h)))).collect(), descending),
        Column::Size => by_key(&mut idx, hits.iter().map(|h| h.bytes).collect(), descending),
        Column::Type => by_key(&mut idx, hits.iter().map(|h| Some(type_key(h))).collect(), descending),
        Column::Date => by_key(&mut idx, hits.iter().map(|h| h.mtime).collect(), descending),
    }
    idx
}

fn by_key<K: Ord>(idx: &mut [usize], keys: Vec<Option<K>>, descending: bool) {
    idx.sort_by(|&a, &b| match (&keys[a], &keys[b]) {
        (Some(x), Some(y)) if descending => y.cmp(x),
        (Some(x), Some(y)) => x.cmp(y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

/// A hit's type, as the Type column shows it.
pub fn category(h: &Hit) -> Category {
    Category::of(h.path.file_name().unwrap_or_default(), h.kind, 0o644, None)
}

fn type_key(h: &Hit) -> (Category, Vec<u8>) {
    let ext = h.path.extension().map(|e| e.as_bytes().to_ascii_lowercase()).unwrap_or_default();
    (category(h), ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(path: &str, kind: Kind, bytes: Option<u64>, mtime: Option<i64>) -> Hit {
        Hit { path: path.into(), kind, bytes, rank: Rank::Substring, mtime, entry: None }
    }

    fn names(hits: &[Hit], sort: ResultSort) -> Vec<&str> {
        order(hits, sort).into_iter().map(|i| hits[i].path.file_name().unwrap().to_str().unwrap()).collect()
    }

    #[test]
    fn sorting_results() {
        let hits = vec![
            hit("/b/report10.txt", Kind::File, Some(10), Some(300)),
            hit("/a/report2.png", Kind::File, Some(30), None),
            hit("/c/Reports", Kind::Dir, None, Some(100)),
            hit("/a/report1.txt", Kind::File, Some(20), Some(200)),
        ];
        let mut s = ResultSort::default();
        assert_eq!(names(&hits, s), ["report10.txt", "report2.png", "Reports", "report1.txt"]);
        s.click(Column::Name);
        assert_eq!(names(&hits, s), ["report1.txt", "report2.png", "report10.txt", "Reports"]);
        s.click(Column::Name);
        assert_eq!(names(&hits, s), ["Reports", "report10.txt", "report2.png", "report1.txt"]);
        s.click(Column::Name);
        assert_eq!(s, ResultSort::default());
        // Newest first; unknown last, reversed too.
        s.click(Column::Date);
        assert_eq!(names(&hits, s), ["report10.txt", "report1.txt", "Reports", "report2.png"]);
        s.click(Column::Date);
        assert_eq!(names(&hits, s), ["Reports", "report1.txt", "report10.txt", "report2.png"]);
        s.click(Column::Size);
        assert_eq!(names(&hits, s), ["report2.png", "report1.txt", "report10.txt", "Reports"]);
        s.click(Column::Folder);
        assert_eq!(names(&hits, s), ["report1.txt", "report2.png", "report10.txt", "Reports"]);
        // Folders, then images, then documents; ties keep the best match.
        s.click(Column::Type);
        assert_eq!(names(&hits, s), ["Reports", "report2.png", "report10.txt", "report1.txt"]);
    }
}
