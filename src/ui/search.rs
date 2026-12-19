//! Search results, shown instead of both panes while there's a query: the
//! same grid or list as the files pane (`items`), with a Folder column.
//! Headers sort them; with none chosen, the best matches come first. They
//! select, drag out, copy, cut and trash like files; Enter opens the
//! cursor's result, Alt+Enter its folder with it selected.

use super::items::{self, Col, Item, Items};
use super::theme::*;
use super::widgets::{pane_header, thousands};
use super::Window;
use crate::model::explorer::Activate;
use crate::model::search::Column;
use crate::model::view::{Pane, Selection};
use eframe::egui::{self, Key, Modifiers, RichText};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub fn show(ui: &mut egui::Ui, w: &mut Window) {
    let Some(view) = w.explorer.search.as_ref() else { return };
    let count = view.hits.len();
    let state = match (view.done, view.partial, view.indexed) {
        (false, _, _) => "searching…",
        (true, true, _) => "partial: the search stopped early, there may be more",
        (true, false, true) => "from répertoire's index",
        (true, false, false) => "searched this folder",
    };
    let scope = if view.everywhere { "everywhere" } else { "here" };
    let shown = match view.more_than_shown {
        Some(total) => format!("the best {} of {}", thousands(count as u64), thousands(total)),
        None => thousands(count as u64),
    };
    let done = view.done;
    pane_header(ui, &format!("Results ({shown}) {scope}"), |ui| {
        items::controls(ui, w, &Results);
        ui.add_space(8.0);
        ui.label(RichText::new(state).font(font(12.0)).color(MUTED));
    });
    if count == 0 {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| ui.label(RichText::new(if done { "Nothing found" } else { "Searching…" }).color(FAINT)));
        return;
    }
    items::show(ui, w, &Results);
    w.search_reveal = false;
    if let Some((path, in_folder)) = w.search_open.take() {
        open(w, &path, in_folder);
    }
}

/// The results as `items` sees them, selected by path.
struct Results;

fn column(col: Col) -> Column {
    match col {
        Col::Name => Column::Name,
        Col::Folder => Column::Folder,
        Col::Size => Column::Size,
        Col::Type => Column::Type,
        Col::Date => Column::Date,
    }
}

impl Items for Results {
    fn salt(&self) -> &'static str {
        "search"
    }

    fn len(&self, w: &Window) -> usize {
        w.explorer.search.as_ref().map_or(0, |v| v.order.len())
    }

    fn item(&self, w: &Window, k: usize) -> Item {
        let v = w.explorer.search.as_ref().expect("searching");
        let hit = v.row(k).expect("a row");
        let entry = hit.shown().into_owned();
        let size = match hit.bytes {
            Some(b) if entry.kind != crate::model::entry::Kind::Symlink => bytes(b as f64),
            None if entry.opens_as_folder() => "folder".into(),
            _ => items::size_label(&entry),
        };
        let key = hit.path.as_os_str();
        Item {
            size,
            folder: Some(folder(&hit.path, &w.explorer.folder)),
            selected: v.selection.is_selected(key),
            cursor: v.selection.is_cursor(Pane::Files, key),
            renamable: false,
            path: hit.path.clone(),
            entry,
        }
    }

    fn key(&self, w: &Window, k: usize) -> OsString {
        w.explorer.search.as_ref().and_then(|v| v.row(k)).map(|h| h.path.clone().into_os_string()).unwrap_or_default()
    }

    fn selection<'a>(&self, w: &'a mut Window) -> Option<&'a mut Selection> {
        let v = w.explorer.search.as_mut()?;
        v.picked = true;
        Some(&mut v.selection)
    }

    fn cursor(&self, w: &Window) -> (Option<usize>, bool) {
        (w.explorer.search.as_ref().and_then(|v| v.cursor_row()), w.search_reveal)
    }

    fn columns(&self) -> &'static [Col] {
        &[Col::Name, Col::Folder, Col::Size, Col::Type, Col::Date]
    }

    fn sorted(&self, w: &Window, col: Col) -> Option<bool> {
        let s = w.explorer.search_sort;
        (s.by == Some(column(col))).then_some(s.reversed)
    }

    fn sort(&self, w: &mut Window, col: Col) {
        w.explorer.sort_search(column(col));
        w.search_reveal = true;
    }

    fn unsorted(&self) -> &'static str {
        "the best matches first"
    }

    fn interact(&self, ui: &egui::Ui, w: &mut Window, k: usize, item: &Item, resp: &egui::Response) {
        let key = item.path.as_os_str();
        let select = |w: &mut Window| {
            if let Some(v) = w.explorer.search.as_mut() {
                if !v.selection.is_selected(key) {
                    v.selection.only(Pane::Files, key);
                    v.picked = true;
                }
            }
        };
        super::ops::drag_source(ui, w, resp, |w| {
            select(w);
            let Some(v) = w.explorer.search.as_ref() else { return Vec::new() };
            v.order.iter().map(|&i| &v.hits[i]).filter(|h| v.selection.is_selected(h.path.as_os_str())).map(|h| (h.path.clone(), h.entry.as_ref().map_or(0, |e| e.dev))).collect()
        });
        resp.context_menu(|ui| menu(ui, w));
        if resp.clicked() {
            let mods = super::widgets::click_mods(ui);
            if let Some(v) = w.explorer.search.as_mut() {
                v.click(k, mods);
            }
        }
        if resp.double_clicked() {
            select(w);
            w.search_open = Some((item.path.clone(), false));
        }
        if resp.secondary_clicked() {
            // The menu is about this one; a selection it's in stays.
            select(w);
            if let Some(v) = w.explorer.search.as_mut() {
                v.selection.cursor = Some((Pane::Files, key.to_owned()));
            }
        }
    }

    fn background_menu(&self, ui: &mut egui::Ui, w: &mut Window) {
        if ui.add(egui::Button::new("Select all").shortcut_text(super::ops::shortcut("A"))).clicked() {
            if let Some(v) = w.explorer.search.as_mut() {
                v.select_all();
            }
            ui.close();
        }
    }
}

/// A result's right-click menu, for the selection (the cursor's result for
/// what takes one).
fn menu(ui: &mut egui::Ui, w: &mut Window) {
    let Some(v) = w.explorer.search.as_ref() else { return };
    let Some(hit) = v.cursor_hit().cloned() else { return };
    let paths = v.selected_or_cursor();
    let single = paths.len() == 1;
    let dir = hit.shown().opens_as_folder();
    if ui.add(egui::Button::new("Open").shortcut_text("Enter")).clicked() {
        w.search_open = Some((hit.path.clone(), false));
        ui.close();
    }
    if !dir && ui.button("Open with…").clicked() {
        w.open_with(paths.clone());
        ui.close();
    }
    if dir && ui.button("Open in new window").clicked() {
        w.new_window(hit.path.clone());
        ui.close();
    }
    ui.separator();
    if ui.add(egui::Button::new("Open containing folder").shortcut_text("Alt+Enter")).clicked() {
        w.search_open = Some((hit.path.clone(), true));
        ui.close();
    }
    if ui.button("Open containing folder in new window").clicked() {
        w.show_in_new_window(&hit.path);
        ui.close();
    }
    if ui.button("Open in terminal").clicked() {
        w.open_terminal(if dir { hit.path.clone() } else { hit.path.parent().unwrap_or(Path::new("/")).to_path_buf() });
        ui.close();
    }
    ui.separator();
    if ui.add(egui::Button::new("Cut").shortcut_text(super::ops::shortcut("X"))).clicked() {
        w.explorer.copy_selection(true);
        ui.close();
    }
    if ui.add(egui::Button::new("Copy").shortcut_text(super::ops::shortcut("C"))).clicked() {
        w.explorer.copy_selection(false);
        ui.close();
    }
    if ui.add(egui::Button::new(if single { "Copy path" } else { "Copy paths" }).shortcut_text(super::ops::shortcut("Shift+C"))).clicked() {
        w.copy_paths_as_text(ui.ctx());
        ui.close();
    }
    if ui.button("Compress to ZIP").clicked() {
        w.compress_selection();
        ui.close();
    }
    ui.separator();
    if ui.add(egui::Button::new("Move to trash").shortcut_text("Delete")).clicked() {
        w.trash_selection();
        ui.close();
    }
    if ui.add(egui::Button::new(RichText::new("Delete permanently…").color(CRITICAL)).shortcut_text("Shift+Delete")).clicked() {
        w.ask_delete();
        ui.close();
    }
}

/// The folder a hit is in: relative to the open folder ("here",
/// "Projects/socks"), otherwise in full, with `~` for home.
fn folder(path: &Path, base: &Path) -> String {
    let parent = path.parent().unwrap_or(path);
    match parent.strip_prefix(base) {
        Ok(r) if r.as_os_str().is_empty() => "here".into(),
        Ok(r) => r.display().to_string(),
        Err(_) => match std::env::var_os("HOME").map(PathBuf::from).and_then(|h| parent.strip_prefix(&h).ok().map(Path::to_path_buf)) {
            Some(r) if r.as_os_str().is_empty() => "~".into(),
            Some(r) => format!("~/{}", r.display()),
            None => parent.display().to_string(),
        },
    }
}

/// Open the cursor's result (or its folder, with it selected).
fn open_cursor(w: &mut Window, in_folder: bool) {
    if let Some(path) = w.explorer.search.as_ref().and_then(|v| v.cursor_hit()).map(|h| h.path.clone()) {
        open(w, &path, in_folder);
    }
}

/// Open the result at `path` (or its folder, with it selected).
fn open(w: &mut Window, path: &Path, in_folder: bool) {
    let Some(hit) = w.explorer.search.as_ref().and_then(|v| v.hits.iter().find(|h| h.path == path)).cloned() else { return };
    w.topbar.search.clear();
    if let Activate::File(path) = w.explorer.open_hit(&hit, in_folder) {
        w.opened.push(path);
    }
}

/// Keys while results are shown. Up/Down (and Page Up/Down) work even with
/// the search field focused: a one-line field has no use for them. The
/// rest only when it isn't (Left/Right, Home/End and Ctrl+C are the
/// field's then).
pub fn keys(ui: &egui::Ui, w: &mut Window) {
    let Some(len) = w.explorer.search.as_ref().map(|v| v.order.len()) else { return };
    let editing = ui.ctx().egui_wants_keyboard_input();
    let s = &w.scroll[1];
    let columns = s.columns.max(1) as i64;
    let page = ((s.viewport / s.row_height.max(1.0)).floor() as i64).max(1) * columns;
    let mut moves: Vec<(i64, bool)> = Vec::new();
    let mut keys = vec![(Key::ArrowDown, columns), (Key::ArrowUp, -columns), (Key::PageDown, page), (Key::PageUp, -page)];
    if !editing {
        keys.extend([(Key::Home, i64::MIN), (Key::End, i64::MAX)]);
        if columns > 1 {
            keys.extend([(Key::ArrowRight, 1), (Key::ArrowLeft, -1)]);
        }
    }
    let (enter, alt) = ui.input_mut(|i| {
        for &(key, delta) in &keys {
            for mods in [Modifiers::SHIFT, Modifiers::NONE] {
                if i.consume_key(mods, key) {
                    moves.push((delta, mods.shift || i.modifiers.shift));
                }
            }
        }
        (i.key_pressed(Key::Enter), i.modifiers.alt)
    });
    if let Some(v) = w.explorer.search.as_mut() {
        for &(delta, extend) in &moves {
            v.step(delta, extend);
        }
    }
    if !moves.is_empty() {
        w.search_reveal = true;
    }
    if enter && len > 0 {
        open_cursor(w, alt);
        return;
    }
    if editing {
        return;
    }
    let events = ui.input(|i| i.events.clone());
    for ev in events {
        let egui::Event::Key { key, pressed: true, modifiers: m, .. } = ev else { continue };
        match key {
            Key::Delete if m.shift => w.ask_delete(),
            Key::Delete => w.trash_selection(),
            Key::C if m.command && m.shift => w.copy_paths_as_text(ui.ctx()),
            Key::C if m.command => w.explorer.copy_selection(false),
            Key::X if m.command => w.explorer.copy_selection(true),
            Key::A if m.command => {
                if let Some(v) = w.explorer.search.as_mut() {
                    v.select_all();
                }
            }
            _ => {}
        }
    }
}
