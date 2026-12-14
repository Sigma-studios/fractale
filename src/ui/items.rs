//! The grid of tiles and the list with columns, shared by the files pane
//! and search results: previews (in list rows too), hover playback, the
//! headers that sort, the grid/list toggle, rectangle selection, and
//! clicks on empty space. What differs (where items come from, what a click
//! or a right click does, how they sort) is behind [`Items`].
//!
//! Only the visible rows are laid out, so 10 000 items cost the same per
//! frame as a few.

use super::icons;
use super::previews::Previews;
use super::theme::*;
use super::widgets::{column_header, date, scroll_target};
use super::Window;
use crate::model::entry::{Entry, Kind};
use crate::model::explorer::Layout;
use crate::model::view::{Pane, Selection};
use eframe::egui::{self, pos2, vec2, Align2, CornerRadius, Rect, Sense, Stroke, StrokeKind};
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

pub const MIN_TILE: f32 = 64.0;
pub const MAX_TILE: f32 = 256.0;
const ROW_H: f32 = 28.0;
/// The list's icon (or preview) square.
const ROW_ICON: f32 = 22.0;
const SIZE_W: f32 = 90.0;
const TYPE_W: f32 = 110.0;
const DATE_W: f32 = 140.0;
/// Both views scroll as the files pane (they're never shown together).
const SCROLL: usize = 1;

/// A column of the list, and a sort choice above the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Col {
    Name,
    /// The folder an item is in (search results).
    Folder,
    Size,
    Type,
    Date,
}

impl Col {
    fn header(self) -> &'static str {
        match self {
            Col::Name => "Name",
            Col::Folder => "Folder",
            Col::Size => "Size",
            Col::Type => "Type",
            Col::Date => "Modified",
        }
    }

    fn choice(self) -> &'static str {
        match self {
            Col::Name => "name",
            Col::Folder => "folder",
            Col::Size => "size",
            Col::Type => "type",
            Col::Date => "date",
        }
    }
}

/// One item as the grid and the list draw it.
pub struct Item {
    pub entry: Entry,
    pub path: PathBuf,
    /// The size column and the tile's second line.
    pub size: String,
    /// Where it is, for search results ("here", "Projects/socks").
    pub folder: Option<String>,
    pub selected: bool,
    pub cursor: bool,
    /// Its name can be edited in place (F2).
    pub renamable: bool,
}

/// What the grid and the list show, and what clicking does.
pub trait Items {
    /// Tells the scroll areas and widgets of different views apart.
    fn salt(&self) -> &'static str;
    fn len(&self, w: &Window) -> usize;
    fn item(&self, w: &Window, k: usize) -> Item;
    /// What the selection knows item `k` by.
    fn key(&self, w: &Window, k: usize) -> OsString;
    fn selection<'a>(&self, w: &'a mut Window) -> Option<&'a mut Selection>;
    /// The cursor's position, and whether to scroll it into view.
    fn cursor(&self, w: &Window) -> (Option<usize>, bool);
    /// The list's columns, left to right.
    fn columns(&self) -> &'static [Col];
    /// `Some(reversed)` when sorted by `col`.
    fn sorted(&self, w: &Window, col: Col) -> Option<bool>;
    fn sort(&self, w: &mut Window, col: Col);
    /// What a third click on a header goes back to.
    fn unsorted(&self) -> &'static str;
    /// Clicks, double clicks, drags and right clicks on item `k`.
    fn interact(&self, ui: &egui::Ui, w: &mut Window, k: usize, item: &Item, resp: &egui::Response);
    /// Right click on empty space.
    fn background_menu(&self, ui: &mut egui::Ui, w: &mut Window);
}

/// The grid/list toggle and the sort choices, for a pane's title row
/// (laid out right to left).
pub fn controls(ui: &mut egui::Ui, w: &mut Window, items: &dyn Items) {
    layout_toggle(ui, w);
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.x = 2.0;
    for &col in items.columns().iter().rev() {
        let sorted = items.sorted(w, col);
        let color = if sorted.is_some() { TEXT } else { MUTED };
        let galley = ui.fonts_mut(|f| f.layout_no_wrap(col.choice().to_string(), font(12.0), color));
        let extra = if sorted.is_some() { 12.0 } else { 0.0 };
        let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(10.0 + extra, 6.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("sort by {}", col.choice())));
        if resp.hovered() {
            ui.painter().rect_filled(rect, 5.0, SURFACE_HOVER);
        }
        let text_pos = rect.left_center() + vec2(5.0, -galley.size().y / 2.0);
        ui.painter().galley(text_pos, galley.clone(), color);
        if let Some(reversed) = sorted {
            super::widgets::sort_arrow(ui.painter(), pos2(text_pos.x + galley.size().x + 7.0, rect.center().y), reversed, color);
        }
        let tip = match sorted {
            None => format!("Sort by {}", col.choice()),
            Some(false) => "Click to reverse".into(),
            Some(true) => format!("Click for {}", items.unsorted()),
        };
        if resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            items.sort(w, col);
        }
    }
}

fn layout_toggle(ui: &mut egui::Ui, w: &mut Window) {
    for (layout, tip) in [(Layout::List, "List (names, sizes, dates)"), (Layout::Grid, "Grid of previews")] {
        let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        let active = w.explorer.layout == layout;
        if active || resp.hovered() {
            ui.painter().rect_filled(rect, 5.0, if active { RAISED } else { SURFACE_HOVER });
        }
        let c = if active { TEXT } else { MUTED };
        match layout {
            Layout::Grid => icons::grid_glyph(ui.painter(), rect, c),
            Layout::List => icons::list_glyph(ui.painter(), rect, c),
        }
        if resp.on_hover_text(tip).clicked() {
            w.explorer.layout = layout;
        }
    }
}

/// The items as the window's layout says: a grid or a list.
pub fn show(ui: &mut egui::Ui, w: &mut Window, items: &dyn Items) {
    // Ctrl+wheel (egui reports it as zoom) resizes tiles.
    if ui.rect_contains_pointer(ui.max_rect()) {
        let zoom = ui.input(|i| i.zoom_delta());
        if zoom != 1.0 {
            w.tile = (w.tile * zoom).clamp(MIN_TILE, MAX_TILE);
        }
    }
    match w.explorer.layout {
        Layout::Grid => grid(ui, w, items),
        Layout::List => list(ui, w, items),
    }
}

fn tile_size(w: &Window) -> (f32, f32) {
    let icon = w.tile;
    let width = (icon + 28.0).max(108.0);
    let height = icon + 12.0 + 34.0 + 18.0;
    (width, height)
}

fn grid(ui: &mut egui::Ui, w: &mut Window, items: &dyn Items) {
    let (tw, th) = tile_size(w);
    let avail = ui.available_width() - 20.0;
    let columns = ((avail / tw).floor() as usize).max(1);
    let gap = ((avail - columns as f32 * tw) / columns as f32).max(0.0);
    let n = items.len(w);
    let rows = n.div_ceil(columns);
    w.scroll[SCROLL].columns = columns;
    w.scroll[SCROLL].row_height = th;
    let mut area = egui::ScrollArea::vertical().id_salt((items.salt(), "grid")).auto_shrink([false, false]);
    let (cursor, reveal) = items.cursor(w);
    if let Some(y) = scroll_target(&mut w.scroll[SCROLL], cursor, reveal) {
        area = area.vertical_scroll_offset(y);
    }
    let bg = background(ui, w, items);
    let mut on_item = false;
    // show_rows spaces rows by the spacing in effect now; rows touch.
    ui.spacing_mut().item_spacing.y = 0.0;
    let out = area.show_rows(ui, th, rows, |ui, range| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for r in range.clone() {
            let (row_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), th), Sense::hover());
            for c in 0..columns {
                let k = r * columns + c;
                if k >= n {
                    break;
                }
                let x = row_rect.left() + 10.0 + c as f32 * (tw + gap) + gap / 2.0;
                let rect = Rect::from_min_size(pos2(x, row_rect.top()), vec2(tw, th));
                on_item |= tile(ui, w, items, k, rect);
            }
        }
        // A screen ahead (and a row behind), so scrolling finds previews
        // ready.
        let ahead = range.end..(range.end + range.len().max(1)).min(rows);
        let behind = range.start.saturating_sub(1)..range.start;
        let px = w.tile * ui.ctx().pixels_per_point();
        for r in ahead.chain(behind) {
            for k in r * columns..((r + 1) * columns).min(n) {
                want_preview(w, items, k, px);
            }
        }
    });
    background_click(ui, w, items, out.inner_rect, on_item);
    let offset = out.state.clamped_offset().y;
    band(ui, w, items, &bg, out.inner_rect, offset, n, |k| {
        let (r, c) = ((k / columns) as f32, (k % columns) as f32);
        Rect::from_min_size(pos2(10.0 + c * (tw + gap) + gap / 2.0, r * th), vec2(tw, th)).shrink(3.0)
    });
    let s = &mut w.scroll[SCROLL];
    s.offset = offset;
    s.viewport = out.inner_rect.height();
}

fn want_preview(w: &mut Window, items: &dyn Items, k: usize, px: f32) {
    let item = items.item(w, k);
    if let Some(key) = preview_key(&item, px) {
        w.previews.want(key, item.entry.size);
    }
}

/// One tile; true if it was clicked.
fn tile(ui: &mut egui::Ui, w: &mut Window, items: &dyn Items, k: usize, rect: Rect) -> bool {
    let item = items.item(w, k);
    let e = &item.entry;
    // By path: a rebuild between press and release (sizes arriving, a
    // refresh) must not lose the click.
    let id = ui.scope_id().with((items.salt(), "tile", &item.path));
    let resp = ui.interact(rect.shrink(3.0), id, Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, item.selected, e.name_lossy()));
    let p = ui.painter().clone();
    let card = rect.shrink(3.0);
    if item.selected {
        p.rect_filled(card, CornerRadius::same(8), SIZE.gamma_multiply(0.22));
    } else if resp.hovered() {
        p.rect_filled(card, CornerRadius::same(8), SURFACE_HOVER);
    }
    if item.cursor {
        p.rect_stroke(card, CornerRadius::same(8), Stroke::new(1.0, SIZE.gamma_multiply(0.7)), StrokeKind::Inside);
    }
    let icon_rect = Rect::from_min_size(pos2(rect.center().x - w.tile / 2.0, rect.top() + 8.0), vec2(w.tile, w.tile));
    let ppp = ui.ctx().pixels_per_point();
    if resp.hovered() && !resp.dragged() && !e.opens_as_folder() {
        w.media.hover(&item.path, (w.tile * ppp) as u32);
    }
    // A playing video covers the preview.
    if !w.media.draw_video(ui.ctx(), &p, &item.path, icon_rect) {
        thumb(ui, w, &p, &item, icon_rect);
        w.media.draw_sound(&p, &item.path, icon_rect);
    }
    // Name on two lines, cut in the middle if needed.
    let color = if e.is_hidden() { MUTED } else { TEXT };
    let text_w = rect.width() - 14.0;
    let g = w.names.layout(ui, &e.name_lossy(), text_w, 2, font(12.5), color);
    let name_top = icon_rect.bottom() + 6.0;
    let name_h = g.size().y;
    let field = Rect::from_min_size(pos2(rect.left() + 4.0, name_top - 2.0), vec2(rect.width() - 8.0, 22.0));
    if !(item.renamable && super::ops::rename_field(ui, w, &e.name, field)) {
        // Centred galleys are laid out around x = 0.
        p.galley(pos2(rect.center().x, name_top), g, color);
        p.text(pos2(rect.center().x, name_top + name_h + 1.0), Align2::CENTER_TOP, &item.size, font(11.5), MUTED);
    }
    let resp = hover(resp, &item);
    items.interact(ui, w, k, &item, &resp);
    resp.clicked() || resp.double_clicked() || resp.secondary_clicked()
}

/// The item's preview fitted into `rect`, or its icon until there is one.
fn thumb(ui: &egui::Ui, w: &mut Window, p: &egui::Painter, item: &Item, rect: Rect) {
    let ppp = ui.ctx().pixels_per_point();
    let shown = preview_key(item, rect.width() * ppp).and_then(|k| w.previews.get(&k, item.entry.size));
    match shown {
        Some(s) => {
            draw_preview(p, rect, s.texture.id(), s.size, ppp, &item.entry);
            if let Some(next) = s.next {
                ui.ctx().request_repaint_after(next);
            }
        }
        None => draw_icon(p, rect, &item.entry),
    }
}

/// Which preview an item shows (files and links to files; not empty
/// ones), for `px` screen pixels.
fn preview_key(item: &Item, px: f32) -> Option<crate::model::thumbs::Key> {
    let e = &item.entry;
    let file = match e.kind {
        Kind::File => true,
        Kind::Symlink => e.link.as_ref().is_some_and(|l| l.resolves_to == Some(Kind::File)),
        _ => false,
    };
    (file && e.size > 0).then(|| Previews::key(&item.path, e.mtime, px))
}

/// A preview fitted into the icon square, sitting on its bottom edge like
/// icons do. Small pictures grow by whole factors of screen pixels, so they
/// stay sharp (no blurred pixels); big ones shrink to fit.
fn draw_preview(p: &egui::Painter, rect: Rect, tex: egui::TextureId, texels: egui::Vec2, ppp: f32, e: &Entry) {
    let k = (rect.width() * ppp / texels.x).min(rect.height() * ppp / texels.y);
    let k = if k >= 1.0 { k.floor() } else { k };
    let size = texels * k / ppp;
    let r = Rect::from_min_size(pos2(rect.center().x - size.x / 2.0, rect.bottom() - size.y), size);
    p.image(tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
    if e.kind == Kind::Symlink {
        icons::link_badge(p, rect, false);
    }
}

fn draw_icon(p: &egui::Painter, rect: Rect, e: &Entry) {
    let broken = e.link.as_ref().is_some_and(|l| l.resolves_to.is_none());
    if e.opens_as_folder() {
        icons::folder(p, rect.shrink(rect.width() * 0.12), icons::tint(crate::model::entry::Category::Folder));
    } else {
        let ext = e.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        icons::file(p, rect, e.category, &ext, broken);
    }
    if e.kind == Kind::Symlink {
        icons::link_badge(p, rect, broken);
    }
}

/// A file's size as the grid and the list show it.
pub fn size_label(e: &Entry) -> String {
    match e.kind {
        Kind::Symlink => match &e.link {
            Some(l) if l.resolves_to.is_none() => "broken link".into(),
            _ => "link".into(),
        },
        Kind::Other => "special".into(),
        _ => bytes(e.bytes as f64),
    }
}

fn type_label(e: &Entry) -> String {
    match e.extension().filter(|_| !e.opens_as_folder()) {
        Some(x) => format!("{} {}", e.category.label(), String::from_utf8_lossy(x.as_bytes()).to_uppercase()),
        None => e.category.label().to_string(),
    }
}

fn hover(resp: egui::Response, item: &Item) -> egui::Response {
    let e = &item.entry;
    resp.on_hover_ui(|ui| {
        ui.label(egui::RichText::new(e.name_lossy()).color(TEXT));
        if item.folder.is_some() {
            if let Some(parent) = item.path.parent() {
                ui.label(egui::RichText::new(format!("in {}", parent.display())).color(TEXT_2));
            }
        }
        if let Some(l) = &e.link {
            let state = if l.resolves_to.is_none() { " (missing)" } else { "" };
            ui.label(egui::RichText::new(format!("→ {}{state}", l.target.display())).color(if state.is_empty() { TEXT_2 } else { CRITICAL }));
        } else if e.kind == Kind::Dir {
            ui.label(egui::RichText::new(format!("{} · Folder", item.size)).color(TEXT_2));
        } else {
            let mut line = format!("{} · {}", bytes(e.bytes as f64), e.category.label());
            if e.size != e.bytes && e.kind == Kind::File {
                // Sparse or compressed: what it claims vs what it uses.
                line = format!("{} on disk ({} apparent) · {}", bytes(e.bytes as f64), bytes(e.size as f64), e.category.label());
            }
            ui.label(egui::RichText::new(line).color(TEXT_2));
        }
        if e.mtime != 0 {
            ui.label(egui::RichText::new(format!("Modified {}", date(e.mtime))).color(MUTED));
        }
    })
}

/// Column widths: the name (and the folder) share what the others leave.
fn widths(items: &dyn Items, width: f32) -> Vec<(Col, f32)> {
    let cols = items.columns();
    let fixed: f32 = cols
        .iter()
        .map(|c| match c {
            Col::Size => SIZE_W,
            Col::Type => TYPE_W,
            Col::Date => DATE_W,
            _ => 0.0,
        })
        .sum();
    let flexible = (width - fixed - 60.0).max(120.0);
    let has_folder = cols.contains(&Col::Folder);
    cols.iter()
        .map(|&c| {
            let w = match c {
                Col::Name if has_folder => (flexible * 0.45).max(120.0),
                Col::Name => flexible,
                Col::Folder => (flexible * 0.55).max(100.0),
                Col::Size => SIZE_W,
                Col::Type => TYPE_W,
                Col::Date => DATE_W,
            };
            (c, w)
        })
        .collect()
}

fn list(ui: &mut egui::Ui, w: &mut Window, items: &dyn Items) {
    let n = items.len(w);
    let cols = widths(items, ui.available_width());
    // Header.
    ui.horizontal(|ui| {
        ui.add_space(6.0 + 40.0);
        for &(col, width) in &cols {
            if column_header(ui, width, col.header(), items.sorted(w, col), col == Col::Size) {
                items.sort(w, col);
            }
        }
    });
    w.scroll[SCROLL].columns = 1;
    w.scroll[SCROLL].row_height = ROW_H;
    let mut area = egui::ScrollArea::vertical().id_salt((items.salt(), "list")).auto_shrink([false, false]);
    let (cursor, reveal) = items.cursor(w);
    if let Some(y) = scroll_target(&mut w.scroll[SCROLL], cursor, reveal) {
        area = area.vertical_scroll_offset(y);
    }
    let bg = background(ui, w, items);
    let mut on_item = false;
    // show_rows spaces rows by the spacing in effect now; rows touch.
    ui.spacing_mut().item_spacing.y = 0.0;
    let out = area.show_rows(ui, ROW_H, n, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for k in range.clone() {
            on_item |= row(ui, w, items, k, &cols);
        }
        let ahead = range.end..(range.end + range.len().max(1)).min(n);
        let px = ROW_ICON * ui.ctx().pixels_per_point();
        for k in ahead.chain(range.start.saturating_sub(4)..range.start) {
            want_preview(w, items, k, px);
        }
    });
    background_click(ui, w, items, out.inner_rect, on_item);
    let (offset, width) = (out.state.clamped_offset().y, out.inner_rect.width());
    band(ui, w, items, &bg, out.inner_rect, offset, n, |k| Rect::from_min_size(pos2(6.0, k as f32 * ROW_H + 1.0), vec2(width - 12.0, ROW_H - 2.0)));
    let s = &mut w.scroll[SCROLL];
    s.offset = offset;
    s.viewport = out.inner_rect.height();
}

/// One list row; true if it was clicked.
fn row(ui: &mut egui::Ui, w: &mut Window, items: &dyn Items, k: usize, cols: &[(Col, f32)]) -> bool {
    let item = items.item(w, k);
    let e = &item.entry;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let id = ui.scope_id().with((items.salt(), "row", &item.path));
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, item.selected, e.name_lossy()));
    let p = ui.painter().clone();
    let inner = rect.shrink2(vec2(6.0, 1.0));
    if item.selected {
        p.rect_filled(inner, CornerRadius::same(5), SIZE.gamma_multiply(0.22));
    } else if resp.hovered() {
        p.rect_filled(inner, CornerRadius::same(5), SURFACE_HOVER);
    }
    if item.cursor {
        p.rect_stroke(inner, CornerRadius::same(5), Stroke::new(1.0, SIZE.gamma_multiply(0.7)), StrokeKind::Inside);
    }
    let y = inner.center().y;
    thumb(ui, w, &p, &item, Rect::from_center_size(pos2(inner.left() + 20.0, y), vec2(ROW_ICON, ROW_ICON)));
    let mut x = inner.left() + 40.0;
    for &(col, width) in cols {
        match col {
            Col::Name => {
                let color = if e.is_hidden() { MUTED } else { TEXT };
                let field = Rect::from_min_size(pos2(x - 4.0, inner.top()), vec2(width - 8.0, inner.height()));
                if !(item.renamable && super::ops::rename_field(ui, w, &e.name, field)) {
                    let g = super::text::one_line(ui, &e.name_lossy(), width - 12.0, font(13.0), color);
                    p.galley(pos2(x, y - g.size().y / 2.0), g, color);
                }
            }
            Col::Folder => {
                let g = super::text::one_line(ui, item.folder.as_deref().unwrap_or(""), width - 12.0, font(12.0), MUTED);
                p.galley(pos2(x, y - g.size().y / 2.0), g, MUTED);
            }
            Col::Size => {
                p.text(pos2(x + width - 10.0, y), Align2::RIGHT_CENTER, &item.size, font(12.0), TEXT_2);
            }
            Col::Type => {
                let g = super::text::one_line(ui, &type_label(e), width - 10.0, font(12.0), MUTED);
                p.galley(pos2(x, y - g.size().y / 2.0), g, MUTED);
            }
            Col::Date => {
                if e.mtime != 0 {
                    p.text(pos2(x, y), Align2::LEFT_CENTER, date(e.mtime), font(12.0), MUTED);
                }
            }
        }
        x += width;
    }
    let resp = hover(resp, &item);
    items.interact(ui, w, k, &item, &resp);
    resp.clicked() || resp.double_clicked() || resp.secondary_clicked()
}

/// Empty space: its right-click menu, and where rectangles start. Added
/// before the items, so they're on top of it.
fn background(ui: &mut egui::Ui, w: &mut Window, items: &dyn Items) -> egui::Response {
    let bg = ui.interact(ui.available_rect_before_wrap(), ui.scope_id().with((items.salt(), "background")), Sense::click_and_drag());
    bg.context_menu(|ui| items.background_menu(ui, w));
    bg
}

/// A click on empty space clears the selection (not one on a menu over
/// it).
fn background_click(ui: &egui::Ui, w: &mut Window, items: &dyn Items, area: Rect, on_item: bool) {
    let at = ui.input(|i| i.pointer.primary_clicked().then(|| i.pointer.interact_pos()).flatten());
    let clicked = at.is_some_and(|p| area.contains(p) && ui.ctx().layer_id_at(p) == Some(ui.layer_id()));
    if clicked && !on_item {
        w.focus = Pane::Files;
        let mods = ui.input(|i| i.modifiers.command || i.modifiers.shift);
        if !mods {
            if let Some(s) = items.selection(w) {
                s.clear();
            }
        }
    }
}

/// A rectangle being dragged from empty space.
pub struct Band {
    /// Where it started, in content coordinates.
    anchor: egui::Pos2,
    /// What stays selected (dragged with Ctrl or Shift).
    base: std::collections::HashSet<OsString>,
}

/// A selection rectangle dragged from empty space: everything it touches
/// is selected (Ctrl or Shift: added to what was). `item(k)` is the k-th
/// item's rect in content coordinates (relative to the top of the
/// scrolled content), so items scrolled out of view count too.
#[allow(clippy::too_many_arguments)]
fn band(ui: &egui::Ui, w: &mut Window, items: &dyn Items, bg: &egui::Response, view: Rect, offset: f32, n: usize, item: impl Fn(usize) -> Rect) {
    let to_content = |p: egui::Pos2| pos2(p.x - view.left(), p.y - view.top() + offset);
    // Ctrl/Shift as they were at the press (the drag starts frames later).
    if let Some(m) = ui.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: true, modifiers, .. } => Some(*modifiers),
            _ => None,
        })
    }) {
        w.press_mods = m;
    }
    if bg.drag_started_by(egui::PointerButton::Primary) {
        if let Some(p) = bg.interact_pointer_pos() {
            let held = ui.input(|i| i.modifiers);
            let additive = w.press_mods.command || w.press_mods.shift || held.command || held.shift;
            let base = match items.selection(w) {
                Some(s) if additive => s.items.clone(),
                _ => Default::default(),
            };
            w.band = Some(Band { anchor: to_content(p), base });
            w.focus = Pane::Files;
        }
    }
    let Some(b) = &w.band else { return };
    if !bg.dragged() {
        w.band = None;
        return;
    }
    let Some(pointer) = ui.ctx().pointer_latest_pos() else { return };
    let rect = Rect::from_two_pos(b.anchor, to_content(pointer));
    let mut picked = b.base.clone();
    let mut first = None;
    for k in 0..n {
        if item(k).intersects(rect) {
            let key = items.key(w, k);
            first.get_or_insert_with(|| key.clone());
            picked.insert(key);
        }
    }
    if let Some(s) = items.selection(w) {
        s.items = picked;
        if let Some(f) = first {
            s.cursor = Some((Pane::Files, f));
        }
    }
    // Past the top or bottom edge: scroll that way.
    let edge = if pointer.y < view.top() + 8.0 {
        pointer.y - view.top() - 8.0
    } else if pointer.y > view.bottom() - 8.0 {
        pointer.y - view.bottom() + 8.0
    } else {
        0.0
    };
    if edge != 0.0 {
        w.scroll[SCROLL].target = Some((offset + edge.clamp(-40.0, 40.0)).max(0.0));
        ui.ctx().request_repaint();
    }
    // Drawn over the pane, in screen coordinates.
    let screen = Rect::from_min_max(pos2(rect.left() + view.left(), rect.top() - offset + view.top()), pos2(rect.right() + view.left(), rect.bottom() - offset + view.top())).intersect(view);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("band")));
    painter.rect_filled(screen, CornerRadius::same(3), SIZE.gamma_multiply(0.15));
    painter.rect_stroke(screen, CornerRadius::same(3), Stroke::new(1.0, SIZE.gamma_multiply(0.8)), StrokeKind::Inside);
}
