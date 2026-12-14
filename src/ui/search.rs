//! Search results, shown instead of both panes while there's a query: a
//! list with each result's name, the folder it's in (relative to the open
//! folder), size, type and date. Headers sort it; with none chosen, the
//! best matches come first. Enter opens a result; Alt+Enter opens its
//! folder with it selected; right click has both and more.

use super::icons;
use super::theme::*;
use super::widgets::{column_header, date, pane_header, thousands};
use super::Window;
use crate::model::entry::{Category, Kind};
use crate::model::explorer::Activate;
use crate::model::search::{category, Column, Hit};
use eframe::egui::{self, pos2, vec2, Align2, CornerRadius, Rect, RichText, Sense, Stroke, StrokeKind};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

const ROW_H: f32 = 30.0;
const SIZE_W: f32 = 90.0;
const TYPE_W: f32 = 110.0;
const DATE_W: f32 = 140.0;

pub fn show(ui: &mut egui::Ui, w: &mut Window) {
    let Some(view) = w.explorer.search.clone() else { return };
    let count = view.hits.len();
    let state = match (view.done, view.partial, view.indexed) {
        (false, _, _) => "searching…".to_string(),
        (true, true, _) => "partial: the search stopped early, there may be more".to_string(),
        (true, false, true) => "from répertoire's index".to_string(),
        (true, false, false) => "searched this folder".to_string(),
    };
    let scope = if view.everywhere { "everywhere".to_string() } else { "here".to_string() };
    let shown = match view.more_than_shown {
        Some(total) => format!("the best {} of {}", thousands(count as u64), thousands(total)),
        None => thousands(count as u64),
    };
    pane_header(ui, &format!("Results ({shown}) {scope}"), |ui| {
        ui.label(RichText::new(state).font(font(12.0)).color(MUTED));
    });
    if count == 0 {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| ui.label(RichText::new(if view.done { "Nothing found" } else { "Searching…" }).color(FAINT)));
        return;
    }
    // Columns: name and folder share what the others leave.
    let flexible = (ui.available_width() - SIZE_W - TYPE_W - DATE_W - 60.0).max(240.0);
    let (name_w, folder_w) = (flexible * 0.45, flexible * 0.55);
    ui.horizontal(|ui| {
        ui.add_space(8.0 + 40.0);
        let sort = w.explorer.search_sort;
        for (by, wid, label) in [(Column::Name, name_w, "Name"), (Column::Folder, folder_w, "Folder"), (Column::Size, SIZE_W, "Size"), (Column::Type, TYPE_W, "Type"), (Column::Date, DATE_W, "Modified")] {
            if column_header(ui, wid, label, (sort.by == Some(by)).then_some(sort.reversed), by == Column::Size) {
                w.explorer.sort_search(by);
                w.search_reveal = true;
            }
        }
    });
    let view = w.explorer.search.clone().unwrap_or(view);
    let base = w.explorer.folder.clone();
    let mut open: Option<(usize, bool)> = None;
    let cursor_y = view.cursor as f32 * ROW_H;
    let mut area = egui::ScrollArea::vertical().id_salt("search-results").auto_shrink([false, false]);
    if w.search_reveal {
        let s = &w.scroll[1];
        if cursor_y < s.offset {
            area = area.vertical_scroll_offset(cursor_y);
        } else if cursor_y + ROW_H > s.offset + s.viewport {
            area = area.vertical_scroll_offset(cursor_y + ROW_H - s.viewport);
        }
        w.search_reveal = false;
    }
    // show_rows spaces rows by the spacing in effect now; rows touch.
    ui.spacing_mut().item_spacing.y = 0.0;
    let out = area.show_rows(ui, ROW_H, count, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for row in range {
            let Some(hit) = view.row(row) else { continue };
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
            let name = hit.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, row == view.cursor, &name));
            let p = ui.painter().clone();
            let inner = rect.shrink2(vec2(8.0, 1.0));
            if row == view.cursor {
                p.rect_filled(inner, CornerRadius::same(5), SIZE.gamma_multiply(0.22));
                p.rect_stroke(inner, CornerRadius::same(5), Stroke::new(1.0, SIZE.gamma_multiply(0.6)), StrokeKind::Inside);
            } else if resp.hovered() {
                p.rect_filled(inner, CornerRadius::same(5), SURFACE_HOVER);
            }
            let icon = Rect::from_center_size(pos2(inner.left() + 20.0, inner.center().y), vec2(20.0, 20.0));
            let cat = category(hit);
            if hit.kind == Kind::Dir {
                icons::folder(&p, icon.shrink(2.0), icons::tint(Category::Folder));
            } else {
                let ext = hit.path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
                icons::file(&p, icon, cat, &ext, false);
            }
            let y = inner.center().y;
            let mut x = inner.left() + 40.0;
            let g = super::text::one_line(ui, &name, name_w - 12.0, font(13.0), TEXT);
            p.galley(pos2(x, y - g.size().y / 2.0), g, TEXT);
            x += name_w;
            let g = super::text::one_line(ui, &folder(&hit.path, &base), folder_w - 12.0, font(12.0), MUTED);
            p.galley(pos2(x, y - g.size().y / 2.0), g, MUTED);
            x += folder_w;
            let size = match (hit.kind, hit.bytes) {
                (_, Some(b)) => bytes(b as f64),
                (Kind::Dir, None) => "folder".into(),
                _ => String::new(),
            };
            p.text(pos2(x + SIZE_W - 10.0, y), Align2::RIGHT_CENTER, size, font(12.0), TEXT_2);
            x += SIZE_W;
            let g = super::text::one_line(ui, &type_label(hit, cat), TYPE_W - 10.0, font(12.0), MUTED);
            p.galley(pos2(x, y - g.size().y / 2.0), g, MUTED);
            x += TYPE_W;
            if let Some(t) = hit.mtime {
                p.text(pos2(x, y), Align2::LEFT_CENTER, date(t), font(12.0), MUTED);
            }
            let resp = resp.on_hover_text(hit.path.display().to_string());
            if resp.clicked() || resp.secondary_clicked() {
                if let Some(v) = w.explorer.search.as_mut() {
                    v.cursor = row;
                }
            }
            if resp.double_clicked() {
                open = Some((row, false));
            }
            resp.context_menu(|ui| {
                if let Some(o) = menu(ui, w, hit, row) {
                    open = Some(o);
                }
            });
        }
    });
    w.scroll[1].offset = out.state.clamped_offset().y;
    w.scroll[1].viewport = out.inner_rect.height();
    if let Some((row, in_folder)) = open {
        open_result(w, row, in_folder);
    }
}

/// A result's right-click menu. Returns a row to open (and whether in its
/// folder), done after the list is drawn since it closes the search.
fn menu(ui: &mut egui::Ui, w: &mut Window, hit: &Hit, row: usize) -> Option<(usize, bool)> {
    let mut open = None;
    let dir = hit.kind == Kind::Dir;
    let parent = hit.path.parent().unwrap_or(Path::new("/")).to_path_buf();
    if ui.add(egui::Button::new("Open").shortcut_text("Enter")).clicked() {
        open = Some((row, false));
        ui.close();
    }
    if !dir && ui.button("Open with…").clicked() {
        w.open_with(vec![hit.path.clone()]);
        ui.close();
    }
    if dir && ui.button("Open in new window").clicked() {
        w.new_window(hit.path.clone());
        ui.close();
    }
    ui.separator();
    if ui.add(egui::Button::new("Open containing folder").shortcut_text("Alt+Enter")).clicked() {
        open = Some((row, true));
        ui.close();
    }
    if ui.button("Open containing folder in new window").clicked() {
        w.show_in_new_window(&hit.path);
        ui.close();
    }
    if ui.button("Open in terminal").clicked() {
        w.open_terminal(if dir { hit.path.clone() } else { parent });
        ui.close();
    }
    ui.separator();
    if ui.button("Copy path").clicked() {
        ui.ctx().copy_text(hit.path.to_string_lossy().into_owned());
        ui.close();
    }
    open
}

/// The folder a hit is in: relative to the open folder ("here",
/// "Projects/socks"), otherwise in full, with `~` for home.
fn folder(path: &Path, base: &Path) -> String {
    let parent = path.parent().unwrap_or(path);
    match parent.strip_prefix(base) {
        Ok(r) if r.as_os_str().is_empty() => "here".into(),
        Ok(r) => r.display().to_string(),
        Err(_) => match std::env::var_os("HOME").map(std::path::PathBuf::from).and_then(|h| parent.strip_prefix(&h).ok().map(Path::to_path_buf)) {
            Some(r) if r.as_os_str().is_empty() => "~".into(),
            Some(r) => format!("~/{}", r.display()),
            None => parent.display().to_string(),
        },
    }
}

/// As the files list says it: "Image PNG", "Folder".
fn type_label(hit: &Hit, cat: Category) -> String {
    match hit.path.extension().filter(|_| hit.kind != Kind::Dir) {
        Some(x) => format!("{} {}", cat.label(), String::from_utf8_lossy(x.as_bytes()).to_uppercase()),
        None => cat.label().to_string(),
    }
}

/// Open the result on `row` (or its folder).
pub fn open_result(w: &mut Window, row: usize, in_folder: bool) {
    let Some(hit) = w.explorer.search.as_ref().and_then(|v| v.row(row)).cloned() else { return };
    w.topbar.search.clear();
    if let Activate::File(path) = w.explorer.open_hit(&hit, in_folder) {
        w.opened.push(path);
    }
}

/// Up/Down/Enter while results are shown (even with the search field
/// focused: a one-line field has no use for them).
pub fn keys(ui: &egui::Ui, w: &mut Window) {
    let Some(len) = w.explorer.search.as_ref().map(|v| v.hits.len()) else { return };
    let (down, up, enter, alt, pgdn, pgup) = ui.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            i.key_pressed(egui::Key::Enter),
            i.modifiers.alt,
            i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown),
            i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp),
        )
    });
    let page = ((w.scroll[1].viewport / ROW_H) as usize).max(1);
    if let Some(v) = w.explorer.search.as_mut() {
        let before = v.cursor;
        if down {
            v.cursor = (v.cursor + 1).min(len.saturating_sub(1));
        }
        if up {
            v.cursor = v.cursor.saturating_sub(1);
        }
        if pgdn {
            v.cursor = (v.cursor + page).min(len.saturating_sub(1));
        }
        if pgup {
            v.cursor = v.cursor.saturating_sub(page);
        }
        if v.cursor != before {
            w.search_reveal = true;
        }
    }
    if enter && len > 0 {
        let i = w.explorer.search.as_ref().map_or(0, |v| v.cursor);
        open_result(w, i, alt);
    }
}
