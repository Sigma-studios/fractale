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

    // The grid, like the files pane's: its sort choices.
    assert_eq!(h.state().explorer.layout, fractale::model::explorer::Layout::Grid);
    h.get_by_label("sort by date").click();
    h.run_steps(2);
    assert_eq!(names(&h), ["new report.txt", "report.md", "reports", "old report.txt"]);
    shot(&mut h, "search-grid.png");
    h.get_by_label("sort by date").click();
    h.run_steps(2);
    h.get_by_label("sort by date").click();
    h.run_steps(2);
    assert_eq!(h.state().explorer.search_sort, Default::default());

    // The list: newest first, then oldest first; then by folder.
    h.get_by_label("List (names, sizes, dates)").click();
    h.run_steps(2);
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

    // Select like files: Ctrl adds, Ctrl+A takes all; copying carries them.
    h.get_by_label("report.md").click();
    h.get_by_label("reports").click_modifiers(Modifiers::COMMAND);
    h.run_steps(2);
    let selected = |h: &H| h.state().explorer.search.as_ref().unwrap().selected_paths();
    assert_eq!(selected(&h), [s.0.join("report.md"), s.0.join("c/reports")]);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::C);
    h.run_steps(1);
    assert_eq!(h.state().explorer.clipboard.as_ref().map(|c| c.paths.clone()), Some(selected(&h)));
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    assert_eq!(selected(&h).len(), 4);

    // Right click a result: open the folder it's in, with it selected.
    let at = h.get_by_label("new report.txt").rect().center();
    right_click(&mut h, at);
    shot(&mut h, "search-menu.png");
    h.get_by_label("Open containing folder Alt+Enter").click();
    until(&mut h, Duration::from_secs(10), "the result's folder", |w| {
        w.explorer.search.is_none() && w.explorer.is_current() && w.explorer.folder == s.0.join("b") && w.explorer.selection.is_selected(OsStr::new("new report.txt"))
    });
}

/// List rows show previews, in the files pane and in search results.
#[test]
fn previews_in_lists() {
    let s = Scratch::new("list-previews");
    let pics: Vec<std::path::PathBuf> = (0..3)
        .map(|i| {
            let path = s.0.join(format!("photo {i}.png"));
            let img = image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([(x * 4) as u8, (y * 5) as u8, 80 * i as u8]));
            img.save(&path).unwrap();
            path
        })
        .collect();
    let mut h = window(&s.0);
    listed(&mut h);
    h.get_by_label("List (names, sizes, dates)").click();
    let ready = |w: &fractale::ui::Window| pics.iter().all(|p| matches!(w.previews.status(p), fractale::ui::previews::Status::Ready { .. }));
    until(&mut h, Duration::from_secs(10), "previews in the files list", ready);
    h.run_steps(2);
    shot(&mut h, "files-list.png");

    h.state_mut().topbar.search = "photo".into();
    until(&mut h, Duration::from_secs(10), "results", |w| w.explorer.search.as_ref().is_some_and(|v| v.done && v.hits.len() == 3 && v.hits.iter().all(|h| h.entry.is_some())));
    h.run_steps(3);
    assert!(ready(h.state()));
    shot(&mut h, "search-list.png");
    h.get_by_label("Grid of previews").click();
    h.run_steps(3);
    shot(&mut h, "search-grid-previews.png");
}
