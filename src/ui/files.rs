//! The right pane: everything that isn't a folder, as a grid of tiles or a
//! list (drawn by `items`, like search results).

use super::items::{self, Col, Item, Items};
use super::widgets::{pane_header, Message};
use super::Window;
use crate::model::view::{Pane, Selection, SortBy};
use eframe::egui;
use std::ffi::{OsStr, OsString};

pub fn show(ui: &mut egui::Ui, w: &mut Window) {
    let n = w.explorer.files.len();
    let title = match &w.explorer.peek {
        Some(pk) => format!("Inside {} ({n})", pk.path.file_name().unwrap_or_default().to_string_lossy()),
        None => format!("Files ({n})"),
    };
    pane_header(ui, &title, |ui| {
        if let Some(pk) = w.explorer.peek.clone() {
            // Leave the peek, or go there for real.
            if ui.small_button("Close").on_hover_text("Back to this folder's files (Escape)").clicked() {
                w.explorer.close_peek();
            }
            if ui.small_button("Open").on_hover_text("Open this folder").clicked() {
                w.explorer.open(pk.path.clone());
            }
            ui.add_space(8.0);
        }
        items::controls(ui, w, &Files);
    });
    if let Some(m) = Message::for_pane(&w.explorer, n, if w.explorer.folders.is_empty() { "This folder is empty" } else { "No files here" }) {
        // An empty folder is where a new folder is most wanted.
        let bg = ui.interact(ui.available_rect_before_wrap(), ui.scope_id().with("files-background"), egui::Sense::click());
        bg.context_menu(|ui| Files.background_menu(ui, w));
        m.show(ui);
        return;
    }
    items::show(ui, w, &Files);
}

/// The files pane's items: the open (or peeked) folder's files, selected by
/// name.
struct Files;

fn sort_by(col: Col) -> SortBy {
    match col {
        Col::Name | Col::Folder => SortBy::Name,
        Col::Size => SortBy::Size,
        Col::Type => SortBy::Type,
        Col::Date => SortBy::Date,
    }
}

impl Items for Files {
    fn salt(&self) -> &'static str {
        "files"
    }

    fn len(&self, w: &Window) -> usize {
        w.explorer.files.len()
    }

    fn item(&self, w: &Window, k: usize) -> Item {
        let e = w.explorer.file_entry(w.explorer.files[k]).clone();
        let sel = &w.explorer.selection;
        Item {
            path: w.explorer.files_folder().join(&e.name),
            size: items::size_label(&e),
            folder: None,
            selected: sel.is_selected(&e.name),
            cursor: sel.is_cursor(Pane::Files, &e.name) && w.focus == Pane::Files,
            renamable: true,
            entry: e,
        }
    }

    fn key(&self, w: &Window, k: usize) -> OsString {
        w.explorer.file_entry(w.explorer.files[k]).name.clone()
    }

    fn selection<'a>(&self, w: &'a mut Window) -> Option<&'a mut Selection> {
        Some(&mut w.explorer.selection)
    }

    fn cursor(&self, w: &Window) -> (Option<usize>, bool) {
        let row = w.explorer.selection.cursor.as_ref().filter(|(p, _)| *p == Pane::Files).and_then(|(_, name)| w.explorer.files.iter().position(|&i| &w.explorer.file_entry(i).name == name));
        (row, w.explorer.reveal_cursor)
    }

    fn columns(&self) -> &'static [Col] {
        &[Col::Name, Col::Size, Col::Type, Col::Date]
    }

    fn sorted(&self, w: &Window, col: Col) -> Option<bool> {
        let s = w.explorer.file_sort;
        (s.by == Some(sort_by(col))).then_some(s.reversed)
    }

    fn sort(&self, w: &mut Window, col: Col) {
        w.explorer.file_sort.click(sort_by(col));
        w.explorer.rebuild();
    }

    fn unsorted(&self) -> &'static str {
        "the folder's own order"
    }

    fn interact(&self, ui: &egui::Ui, w: &mut Window, _k: usize, item: &Item, resp: &egui::Response) {
        let name: &OsStr = &item.entry.name;
        super::ops::drag_source(ui, w, resp, |w| {
            if !w.explorer.selection.is_selected(name) {
                w.explorer.selection.only(Pane::Files, name);
            }
            let dev = |p: &std::path::Path| p.file_name().and_then(|n| w.explorer.find_file(n)).map_or(0, |e| e.dev);
            w.explorer.selected_paths().into_iter().map(|p| { let d = dev(&p); (p, d) }).collect()
        });
        resp.context_menu(|ui| super::ops::item_menu(ui, w));
        let mods = super::widgets::click_mods(ui);
        if resp.clicked() {
            w.focus = Pane::Files;
            w.explorer.click(Pane::Files, name, mods);
        }
        if resp.double_clicked() {
            w.focus = Pane::Files;
            w.explorer.selection.only(Pane::Files, name);
            w.activate(Pane::Files, name);
        }
        if resp.secondary_clicked() {
            w.focus = Pane::Files;
            if !w.explorer.selection.is_selected(name) {
                w.explorer.selection.only(Pane::Files, name);
            }
        }
    }

    fn background_menu(&self, ui: &mut egui::Ui, w: &mut Window) {
        let here = w.explorer.files_folder().to_path_buf();
        super::ops::background_menu(ui, w, here);
    }
}
