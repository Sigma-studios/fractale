//! The results list: every result has its date, headers sort it, and a
//! right click opens a result's folder.

mod common;

use common::*;
use egui::Modifiers;
use egui_kittest::kittest::Queryable;
use std::ffi::OsStr;
use std::time::{Duration, SystemTime};

fn names(h: &H) -> Vec<String> {
    let v = h.state().explorer.search.as_ref().unwrap();
    (0..v.order.len()).map(|r| v.row(r).unwrap().path.file_name().unwrap().to_string_lossy().into_owned()).collect()
}

/// With `FRACTALE_SHOTS=1`, a picture in target/out/.
fn shot(h: &mut H, name: &str) {
    if std::env::var_os("FRACTALE_SHOTS").is_some() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/out");
        std::fs::create_dir_all(&out).unwrap();
        h.render().unwrap().save(out.join(name)).unwrap();
    }
}

/// A real right click at `at`.
fn right_click(h: &mut H, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
}

#[test]
fn dated_sorted_and_a_menu() {
    let s = Scratch::new("search-list");
    let day = |d: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + d * 86_400);
    let set = |p: &std::path::Path, t| std::fs::File::open(p).unwrap().set_modified(t).unwrap();
    set(&s.file("a/old report.txt", 10), day(0));
    set(&s.file("b/new report.txt", 10), day(20));
    set(&s.file("report.md", 10), day(10));
    let folder = s.dir("c/reports");
    set(&folder, day(5));
    let mut h = window(&s.0);
    listed(&mut h);

    h.state_mut().topbar.search = "report".into();
    until(&mut h, Duration::from_secs(10), "dated results", |w| w.explorer.search.as_ref().is_some_and(|v| v.done && v.hits.len() == 4 && v.hits.iter().all(|h| h.mtime.is_some())));
    h.run_steps(2);

    // Newest first, then oldest first; then by folder.
    h.get_by_label("Modified").click();
    h.run_steps(2);
    assert_eq!(names(&h), ["new report.txt", "report.md", "reports", "old report.txt"]);
    shot(&mut h, "search-results.png");
    h.get_by_label("Modified").click();
    h.run_steps(2);
    assert_eq!(names(&h), ["old report.txt", "reports", "report.md", "new report.txt"]);
    h.get_by_label("Folder").click();
    h.run_steps(2);
    assert_eq!(names(&h), ["report.md", "old report.txt", "new report.txt", "reports"]);

    // Right click a result: open the folder it's in, with it selected.
    let at = h.get_by_label("new report.txt").rect().center();
    right_click(&mut h, at);
    shot(&mut h, "search-menu.png");
    h.get_by_label("Open containing folder Alt+Enter").click();
    until(&mut h, Duration::from_secs(10), "the result's folder", |w| {
        w.explorer.search.is_none() && w.explorer.is_current() && w.explorer.folder == s.0.join("b") && w.explorer.selection.is_selected(OsStr::new("new report.txt"))
    });
}
