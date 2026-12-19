//! Compress to a zip file, the format every system opens without asking.
//!
//! Like a copy, the archive is written under a hidden part name next to
//! where it goes and renamed into place once complete: a cancelled or
//! failed one leaves nothing behind. Folders keep their permissions and
//! dates, links stay links, and files that are compressed already (photos,
//! videos, archives) are stored as they are, which is as small and faster.

use super::*;
use std::collections::HashSet;
use std::io::{BufWriter, Read, Write};
use zip::write::{SimpleFileOptions, ZipWriter};
use zip::CompressionMethod;

pub fn compress(ctx: &Ctx, spec: &Spec) -> Outcome {
    let mut out = Outcome::default();
    let Some(asked) = spec.dest.clone() else { return out };
    let Some(dir) = asked.parent().map(Path::to_path_buf) else { return out };
    let mut target = asked.clone();
    if fs::symlink_metadata(&target).is_ok() {
        target = free_name(&dir, target.file_name().unwrap_or_default());
    }
    set_dest(ctx, &target);
    let (mut items, mut bytes) = (0, 0);
    for s in &spec.sources {
        let (i, b) = measure(ctx, s);
        items += i;
        bytes += b;
    }
    ctx.progress(|p| {
        p.items_total = items;
        p.bytes_total = bytes;
        p.counting = false;
    });
    let part = part_name(&target);
    let Some(file) = ctx.attempt(&target, "Making the archive", || {
        let _ = fs::remove_file(&part);
        fs::OpenOptions::new().write(true).create_new(true).open(&part)
    }) else {
        return out;
    };
    let mut z = Zip { ctx, zip: ZipWriter::new(BufWriter::new(file)).set_auto_large_file(), skip: [part.clone(), target.clone()], out: Outcome::default() };
    let mut top = HashSet::new();
    for s in &spec.sources {
        if ctx.cancelled() {
            break;
        }
        let Some(name) = s.file_name() else { continue };
        // Search results can come from several folders with one name.
        let name = unique(&mut top, &name.to_string_lossy());
        z.item(s, &name);
    }
    let Zip { zip, out: made, .. } = z;
    out = made;
    if ctx.cancelled() || out.done == 0 {
        let _ = fs::remove_file(&part);
        return out;
    }
    // The end of the archive (its table of contents). Can't be retried.
    if let Err(e) = zip.finish().map_err(io::Error::other).and_then(|w| w.into_inner().map_err(|e| e.into_error())) {
        let _ = fs::remove_file(&part);
        ctx.ask(Question::Error { path: target.clone(), what: "Writing the archive".into(), error: e.to_string() });
        out.skipped += out.done;
        out.done = 0;
        return out;
    }
    // Taken while it was being made: the next free name.
    if fs::symlink_metadata(&target).is_ok() {
        target = free_name(&dir, target.file_name().unwrap_or_default());
        set_dest(ctx, &target);
    }
    match ctx.attempt(&target, "Naming the archive", || fs::rename(&part, &target)) {
        Some(()) => out.created.push(target),
        None => {
            let _ = fs::remove_file(&part);
        }
    }
    out
}

/// The archive's name as the job shows it.
fn set_dest(ctx: &Ctx, target: &Path) {
    if let Some(r) = ctx.state.lock().unwrap().jobs.get_mut(&ctx.id) {
        r.view.spec.dest = Some(target.to_path_buf());
    }
}

/// `name`, or "name (2).ext", … : the first not in `taken`.
fn unique(taken: &mut HashSet<String>, name: &str) -> String {
    let split = name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len());
    let (stem, ext) = name.split_at(split);
    let mut n = name.to_string();
    let mut k = 2;
    while taken.contains(&n) {
        n = format!("{stem} ({k}){ext}");
        k += 1;
    }
    taken.insert(n.clone());
    n
}

struct Zip<'a, 'b> {
    ctx: &'a Ctx<'b>,
    zip: ZipWriter<BufWriter<File>>,
    /// The archive itself, wherever a folder being compressed holds it.
    skip: [PathBuf; 2],
    out: Outcome,
}

impl Zip<'_, '_> {
    /// Add `src` (and what's in it) as `name`.
    fn item(&mut self, src: &Path, name: &str) {
        let ctx = self.ctx;
        ctx.progress(|p| p.current = src.to_path_buf());
        let Some(md) = ctx.attempt(src, "Reading", || fs::symlink_metadata(src)) else {
            self.skipped();
            return;
        };
        let opts = SimpleFileOptions::default().unix_permissions(md.mode()).last_modified_time(dos_time(md.mtime()));
        let ft = md.file_type();
        let ok = if ft.is_dir() {
            let added = ctx.attempt(src, "Compressing", || self.zip.add_directory(format!("{name}/"), opts).map_err(io::Error::other)).is_some();
            ctx.progress(|p| p.items_done += 1);
            if added {
                self.contents(src, name);
            }
            added
        } else if ft.is_symlink() {
            let ok = ctx.attempt(src, "Compressing the link", || {
                let to = fs::read_link(src)?;
                self.zip.add_symlink(name, to.to_string_lossy(), opts).map_err(io::Error::other)
            });
            ctx.progress(|p| p.items_done += 1);
            ok.is_some()
        } else if ft.is_file() {
            let ok = self.file(src, name, opts.compression_method(method(name)));
            ctx.progress(|p| p.items_done += 1);
            ok
        } else {
            ctx.attempt(src, "Compressing", || Err::<(), _>(io::Error::other("special files (pipes, sockets, devices) aren't compressed")));
            ctx.progress(|p| p.items_done += 1);
            false
        };
        if ok {
            self.out.done += 1;
        } else {
            self.skipped();
        }
    }

    fn skipped(&mut self) {
        if !self.ctx.cancelled() {
            self.out.skipped += 1;
        }
    }

    fn contents(&mut self, src: &Path, name: &str) {
        let Some(rd) = self.ctx.attempt(src, "Reading the folder", || fs::read_dir(src)) else { return };
        let mut names: Vec<_> = rd.flatten().map(|e| e.file_name()).collect();
        names.sort();
        for n in names {
            if self.ctx.cancelled() {
                return;
            }
            let p = src.join(&n);
            if self.skip.contains(&p) {
                continue;
            }
            self.item(&p, &format!("{name}/{}", n.to_string_lossy()));
        }
    }

    fn file(&mut self, src: &Path, name: &str, opts: SimpleFileOptions) -> bool {
        let ctx = self.ctx;
        let mut counted = 0u64;
        ctx.attempt(src, "Compressing", || {
            // A retry starts over.
            let undo = std::mem::take(&mut counted);
            ctx.progress(|p| p.bytes_done -= undo);
            // Only an entry this attempt started is taken back (the
            // writer counts the previous one as open until the next).
            let mut started = false;
            let r = (|| {
                let mut f = File::open(src)?;
                self.zip.start_file(name, opts).map_err(io::Error::other)?;
                started = true;
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    let n = match f.read(&mut buf) {
                        Ok(0) => return Ok(()),
                        Ok(n) => n,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    };
                    self.zip.write_all(&buf[..n])?;
                    counted += n as u64;
                    ctx.progress(|p| p.bytes_done += n as u64);
                    if ctx.cancelled() {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
                    }
                }
            })();
            if r.is_err() && started {
                let _ = self.zip.abort_file();
            }
            r
        })
        .is_some()
    }
}

/// Deflate, except for what's compressed already: storing it is as small,
/// and much faster.
fn method(name: &str) -> CompressionMethod {
    const PACKED: &[&str] = &[
        "jpg", "jpeg", "png", "gif", "webp", "avif", "heic", "heif", "jxl", "mp4", "m4v", "mkv", "webm", "mov", "avi", "mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "zip", "gz", "tgz", "xz",
        "txz", "bz2", "zst", "7z", "rar", "lz4", "jar", "apk", "deb", "rpm", "appimage", "docx", "xlsx", "pptx", "odt", "ods", "odp", "epub", "woff2",
    ];
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if PACKED.contains(&ext.as_str()) {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    }
}

/// A zip date: local time, to two seconds, from 1980 (earlier is 1980).
fn dos_time(mtime: i64) -> zip::DateTime {
    // SAFETY: plain values in, a zeroed `tm` to fill out.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = mtime as libc::time_t;
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return zip::DateTime::default();
    }
    let year = u16::try_from(tm.tm_year + 1900).unwrap_or(0);
    zip::DateTime::from_date_and_time(year, (tm.tm_mon + 1) as u8, tm.tm_mday as u8, tm.tm_hour as u8, tm.tm_min as u8, tm.tm_sec as u8).unwrap_or_default()
}
