//! The window as another app's file dialog (`fractale --pick`, see
//! `model::pick`): the explorer as usual, with a bar at the bottom for the
//! name, the file types, the app's options, and Cancel / the accept button.
//!
//! Opening a file (double-click, Enter, a search result) picks it; opening
//! a folder goes into it. With a folder to pick, the accept button takes
//! the folder you're in, or the folders selected with Ctrl.

use super::theme::*;
use super::Window;
use crate::model::entry::Entry;
use crate::model::pick::{Accept, Answer, Here, Mode, Request};
use crate::model::apps::MimeDb;
use crate::model::view::Pane;
use eframe::egui::{self, vec2, Key, RichText};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct PickUi {
    pub req: Request,
    /// The name field (Save).
    pub name: String,
    pub filter: Option<usize>,
    /// The value of each of the request's choices.
    pub choices: Vec<String>,
    /// Accepting would replace these: asking.
    pub replace: Option<Vec<PathBuf>>,
    /// Picked: the window prints it and closes.
    pub done: Option<Answer>,
    pub cancelled: bool,
    /// Focus the name field, its stem selected (on opening).
    focus_name: bool,
    /// The cursor last frame, to put a clicked file's name in the field.
    last_cursor: Option<(Pane, OsString)>,
    mime: Option<Arc<MimeDb>>,
}

impl PickUi {
    pub fn new(req: Request) -> PickUi {
        // File types from names alone, for filters with MIME types.
        let mime = req.filters.iter().any(|f| f.patterns.iter().any(|p| matches!(p, crate::model::pick::Pattern::Mime(_)))).then(|| Arc::new(MimeDb::from_env()));
        PickUi {
            name: req.name.clone(),
            filter: req.filter,
            choices: req.choices.iter().map(|c| c.selected.clone()).collect(),
            replace: None,
            done: None,
            cancelled: false,
            focus_name: req.mode == Mode::Save,
            last_cursor: None,
            mime,
            req,
        }
    }

    fn answer(&self, paths: Vec<PathBuf>) -> Answer {
        Answer { paths, filter: self.filter, choices: self.req.choices.iter().zip(&self.choices).map(|(c, v)| (c.id.clone(), v.clone())).collect() }
    }

    /// The files pane shows what the filter lets through.
    fn file_filter(&self) -> Option<crate::model::explorer::FileFilter> {
        let f = self.filter.and_then(|i| self.req.filters.get(i))?.clone();
        let db = self.mime.clone();
        Some(Arc::new(move |e: &Entry| {
            let name = e.name.to_string_lossy();
            let mime_of = |n: &str| db.as_ref().and_then(|d| d.type_of_name(n));
            let is_a = |m: &str, p: &str| db.as_ref().is_some_and(|d| d.is_a(m, p));
            f.matches(&name, &mime_of, &is_a)
        }))
    }
}

impl Window {
    /// Make this window a file dialog.
    pub fn set_pick(&mut self, pick: PickUi) {
        self.explorer.file_filter = pick.file_filter();
        self.explorer.rebuild();
        self.pick = Some(pick);
    }
}

/// After the panes: what was done this frame, read as picking.
pub fn frame(w: &mut Window) {
    let Some(p) = &mut w.pick else { return };
    // Files opened are picked (Open), or named (Save).
    let opened = std::mem::take(&mut w.opened);
    if !opened.is_empty() {
        match p.req.mode {
            Mode::Open if !p.req.directory => {
                let mut paths = opened;
                if !p.req.multiple {
                    paths.truncate(1);
                }
                p.done = Some(p.answer(paths));
                return;
            }
            Mode::Save => {
                if let Some(n) = opened[0].file_name() {
                    p.name = n.to_string_lossy().into_owned();
                    accept(w);
                    return;
                }
            }
            _ => {}
        }
    }
    let ex = &mut w.explorer;
    // One at a time unless the app takes several.
    if !p.req.multiple && ex.selection.items.len() > 1 {
        if let Some((pane, name)) = ex.selection.cursor.clone() {
            ex.selection.only(pane, &name);
        }
    }
    // A file clicked while saving: its name, to save over it.
    if p.req.mode == Mode::Save && ex.selection.cursor != p.last_cursor {
        if let Some((Pane::Files, name)) = &ex.selection.cursor {
            if ex.find_file(name).is_some_and(|e| !e.is_folder()) {
                let path = ex.files_folder().join(name);
                let rel = path.strip_prefix(&ex.folder).map(Path::to_path_buf).unwrap_or(path);
                p.name = rel.to_string_lossy().into_owned();
            }
        }
    }
    p.last_cursor = ex.selection.cursor.clone();
}

fn here<'a>(w: &'a Window, name: &'a str, is_dir: &'a dyn Fn(&Path) -> Option<bool>) -> Here<'a> {
    let ex = &w.explorer;
    let folders = ex.folders.iter().map(|&i| ex.entry(i)).filter(|e| ex.selection.is_selected(&e.name)).map(|e| ex.folder.join(&e.name)).collect();
    let files = ex.files.iter().map(|&i| ex.file_entry(i)).filter(|e| ex.selection.is_selected(&e.name) && !e.is_folder()).map(|e| ex.files_folder().join(&e.name)).collect();
    Here { folder: &ex.folder, folders, files, name, is_dir }
}

fn exists(p: &Path) -> Option<bool> {
    std::fs::metadata(p).ok().map(|m| m.is_dir())
}

/// The accept button.
pub fn accept(w: &mut Window) {
    let Some(p) = &w.pick else { return };
    let name = p.name.clone();
    let outcome = p.req.accept(here(w, &name, &exists));
    let p = w.pick.as_mut().unwrap();
    match outcome {
        Accept::Nothing => {}
        Accept::Open(folder) => {
            if p.req.mode == Mode::Save {
                p.name.clear();
                p.focus_name = true;
            }
            w.explorer.open(folder);
        }
        Accept::Replace(paths) => p.replace = Some(paths),
        Accept::Done(paths) => p.done = Some(p.answer(paths)),
    }
}

/// What the accept button would take, in words, and whether it can.
fn summary(w: &Window) -> (String, bool) {
    let p = w.pick.as_ref().unwrap();
    let never = |_: &Path| None;
    let name_of = |path: &Path| path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let several = |paths: &[PathBuf]| match paths {
        [] => String::new(),
        [one] => format!("“{}”", name_of(one)),
        [first, rest @ ..] => format!("“{}” and {} more", name_of(first), rest.len()),
    };
    match p.req.mode {
        Mode::Save => (String::new(), !p.name.trim().is_empty()),
        Mode::SaveFiles => {
            let into = match p.req.accept(here(w, "", &never)) {
                Accept::Done(paths) | Accept::Replace(paths) => paths.first().and_then(|f| f.parent()).map(name_of).unwrap_or_default(),
                _ => String::new(),
            };
            let n = p.req.files.len();
            (format!("{n} file{} into “{into}”", if n == 1 { "" } else { "s" }), true)
        }
        Mode::Open => match p.req.accept(here(w, "", &never)) {
            Accept::Done(paths) => (several(&paths), true),
            Accept::Open(f) => (format!("Opens “{}”", name_of(&f)), true),
            _ => (if p.req.multiple { "Pick files: double-click one, or select several" } else { "Pick a file: double-click it, or select it" }.into(), false),
        },
    }
}

/// The bar at the bottom.
pub fn bar(ui: &mut egui::Ui, w: &mut Window) {
    let (summary, can) = summary(w);
    let mut do_accept = false;
    let p = w.pick.as_mut().unwrap();
    // The buttons first, from the right, so they keep their room; the rest
    // wraps in what is left.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let primary = egui::Button::new(RichText::new(p.req.accept_text()).color(if can { TEXT } else { MUTED }).strong()).fill(if can { LOAD } else { RAISED }).min_size(vec2(88.0, 28.0));
            if ui.add_enabled(can, primary).clicked() {
                do_accept = true;
            }
            if ui.add(egui::Button::new("Cancel").min_size(vec2(80.0, 28.0))).clicked() {
                p.cancelled = true;
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true), |ui| {
                if p.req.mode == Mode::Save {
                    ui.label(RichText::new("Name").color(TEXT_2));
                    let out = egui::TextEdit::singleline(&mut p.name).desired_width(ui.available_width().clamp(160.0, 340.0)).font(font(13.0)).margin(egui::Margin::symmetric(8, 5)).id(egui::Id::unique("pick-name")).show(ui);
                    let resp = out.response;
                    if std::mem::take(&mut p.focus_name) {
                        resp.request_focus();
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
                            let stem = crate::model::pick::stem_len(&p.name);
                            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem))));
                            state.store(ui.ctx(), resp.id);
                        }
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        do_accept = true;
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                        p.cancelled = true;
                    }
                } else if !summary.is_empty() {
                    ui.label(RichText::new(&summary).color(if can { TEXT_2 } else { MUTED }));
                }
                if !p.req.filters.is_empty() {
                    let current = p.filter.and_then(|i| p.req.filters.get(i)).map_or("All files".to_string(), |f| f.name.clone());
                    let mut chosen = p.filter;
                    egui::ComboBox::from_id_salt("pick-filter").selected_text(current).width(180.0).show_ui(ui, |ui| {
                        for (i, f) in p.req.filters.iter().enumerate() {
                            ui.selectable_value(&mut chosen, Some(i), &f.name);
                        }
                    });
                    if chosen != p.filter {
                        p.filter = chosen;
                        w.explorer.file_filter = p.file_filter();
                        w.explorer.rebuild();
                    }
                }
                for (c, value) in p.req.choices.iter().zip(p.choices.iter_mut()) {
                    if c.options.is_empty() {
                        let mut on = value == "true";
                        if ui.checkbox(&mut on, &c.label).changed() {
                            *value = on.to_string();
                        }
                    } else {
                        ui.label(RichText::new(&c.label).color(TEXT_2));
                        let shown = c.options.iter().find(|(id, _)| id == value).map_or(value.clone(), |(_, l)| l.clone());
                        egui::ComboBox::from_id_salt(("pick-choice", &c.id)).selected_text(shown).show_ui(ui, |ui| {
                            for (id, label) in &c.options {
                                ui.selectable_value(value, id.clone(), label);
                            }
                        });
                    }
                }
            });
        });
    });
    if do_accept || ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter)) {
        accept(w);
    }
}

/// "Replace?" before saving over files.
pub fn dialogs(ctx: &egui::Context, w: &mut Window) {
    let Some(p) = &mut w.pick else { return };
    let Some(paths) = p.replace.clone() else { return };
    let existing: Vec<&PathBuf> = paths.iter().filter(|f| exists(f).is_some()).collect();
    let mut close = None;
    egui::Modal::new(egui::Id::unique("pick-replace")).show(ctx, |ui| {
        ui.set_width(380.0);
        let what = match existing.as_slice() {
            [one] => format!("“{}” already exists. Replace it?", one.file_name().unwrap_or_default().to_string_lossy()),
            many => format!("{} of these files already exist. Replace them?", many.len()),
        };
        ui.label(RichText::new(what).strong().color(TEXT));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                close = Some(false);
            }
            if ui.button("Replace").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                close = Some(true);
            }
        });
    });
    match close {
        Some(true) => {
            p.replace = None;
            p.done = Some(p.answer(paths));
        }
        Some(false) => p.replace = None,
        None => {}
    }
}
