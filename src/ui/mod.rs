//! The window. Reads the model's state, sends it commands.

mod files;
mod items;
pub mod folders;
pub mod icons;
pub mod media;
pub mod ops;
pub mod pick;
pub mod previews;
mod search;
mod system;
mod status;
mod text;
pub mod theme;
pub mod topbar;
mod widgets;

use crate::model::explorer::Explorer;
use crate::model::view::Pane;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use theme::*;

/// Where the window starts.
pub struct Start {
    pub folder: PathBuf,
    /// Files in `folder` to select.
    pub select: Vec<PathBuf>,
    /// Where sizes come from (répertoire's socket, retry period).
    pub sources: crate::model::explorer::Sources,
    /// Opens with this search, everywhere (`--search`).
    pub search: Option<String>,
}

impl Start {
    pub fn at(folder: PathBuf) -> Start {
        Start { folder, select: Vec::new(), sources: Default::default(), search: None }
    }
}

impl Start {
    /// `--select FILE` opens FILE's folder (the first one's, with those in it
    /// selected); `--demo` the fixtures; otherwise PATH, or the home folder.
    pub fn resolve(path: Option<PathBuf>, select: Vec<PathBuf>, demo: bool) -> Start {
        if let Some(first) = select.first() {
            let folder = absolute(first).parent().map(Path::to_path_buf).unwrap_or_else(|| "/".into());
            let select = select.iter().map(|f| absolute(f)).filter(|f| f.parent() == Some(&folder)).collect();
            return Start { folder, select, sources: Default::default(), search: None };
        }
        let folder = if demo {
            fixtures_dir()
        } else {
            path.or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(|| "/".into())
        };
        Start { folder: absolute(&folder), select: Vec::new(), sources: Default::default(), search: None }
    }
}

/// An absolute, lexically clean path (`.` and `..` resolved without
/// following symlinks, so a symlinked folder keeps its own path).
pub fn absolute(p: &Path) -> PathBuf {
    let joined = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_else(|_| "/".into()).join(p) };
    let mut out = PathBuf::from("/");
    for c in joined.components() {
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

/// `target/fixtures` of the source tree, built on demand.
pub fn fixtures_dir() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = std::env::var_os("FRACTALE_FIXTURES").map(PathBuf::from).unwrap_or_else(|| root.join("target/fixtures"));
    if !dir.exists() {
        let status = std::process::Command::new(root.join("scripts/fixtures.sh")).arg(&dir).status();
        if !status.is_ok_and(|s| s.success()) {
            eprintln!("fractale: couldn't build fixtures in {}", dir.display());
        }
    }
    dir
}

pub fn run(start: Start, remote: Option<crate::model::remote::Remote>) -> eframe::Result<()> {
    run_with(start, remote, None)
}

/// Another app's file dialog (`--pick`): prints what was picked on stdout
/// (`model::pick::Answer`), nothing if cancelled.
pub fn run_pick(start: Start, req: crate::model::pick::Request) -> eframe::Result<()> {
    run_with(start, None, Some(req))
}

fn run_with(start: Start, remote: Option<crate::model::remote::Remote>, pick: Option<crate::model::pick::Request>) -> eframe::Result<()> {
    let (title, size) = match &pick {
        Some(r) => (r.window_title(), [1180.0, 760.0]),
        None => ("Fractale".to_string(), [1400.0, 900.0]),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_app_id("fractale")
            .with_inner_size(size)
            .with_min_inner_size([720.0, 480.0]),
        renderer: eframe::Renderer::Glow,
        // Ctrl+C/X/V are Fractale's (files); text fields get them back in
        // `raw_input_hook`.
        clipboard_shortcuts: false,
        ..Default::default()
    };
    eframe::run_native(
        "fractale",
        options,
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            let mut window = Window::new(start);
            if let Some(r) = remote {
                window.attach_remote(r);
            }
            if let Some(req) = pick {
                window.set_pick(pick::PickUi::new(req));
            }
            Ok(Box::new(App { window, system: system::System::default(), waiting: Vec::new(), screenshot: std::env::var("FRACTALE_SCREENSHOT").ok().map(|p| (p, false)) }))
        }),
    )
}

struct App {
    window: Window,
    system: system::System,
    /// New windows waiting for an activation token (asked of the
    /// compositor), so they come up focused.
    waiting: Vec<(crate::model::remote::Show, Instant)>,
    /// `FRACTALE_SCREENSHOT=out.ppm`: save the window after
    /// `FRACTALE_SCREENSHOT_DELAY` seconds (default 1) and quit.
    screenshot: Option<(String, bool)>,
}

impl App {
    /// Start the windows asked for. Those without a token wait a moment for
    /// one; without it the compositor may open them behind this one.
    fn open_windows(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        use crate::model::remote::open_window;
        let start = |show: &crate::model::remote::Show, token: Option<&str>, w: &mut Window| {
            if let Err(e) = open_window(show, token) {
                w.explorer.notice = Some((format!("Couldn't open a new window: {e}"), Instant::now()));
            }
        };
        for nw in std::mem::take(&mut self.window.new_windows) {
            if nw.token.is_some() || !cfg!(target_os = "linux") {
                start(&nw.show, nw.token.as_deref(), &mut self.window);
            } else {
                frame.request_activation_token();
                self.waiting.push((nw.show, Instant::now()));
            }
        }
        if self.waiting.is_empty() {
            return;
        }
        if let Some(token) = frame.take_activation_token() {
            let (show, _) = self.waiting.remove(0);
            start(&show, Some(&token), &mut self.window);
        }
        while self.waiting.first().is_some_and(|(_, at)| at.elapsed() > Duration::from_millis(500)) {
            let (show, _) = self.waiting.remove(0);
            start(&show, None, &mut self.window);
        }
        if !self.waiting.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }

    /// A file dialog that's done: what was picked on stdout, and close.
    fn finish_pick(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.window.pick else { return };
        if let Some(answer) = p.done.take() {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{}", answer.to_json());
            let _ = out.flush();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if p.cancelled {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        static DONE: AtomicBool = AtomicBool::new(false);
        let Some((path, asked)) = &mut self.screenshot else { return };
        if DONE.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let delay: f64 = std::env::var("FRACTALE_SCREENSHOT_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
        if !*asked && ctx.input(|i| i.time) >= delay {
            *asked = true;
            let path = path.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
                let mut out = format!("P6\n{} {}\n255\n", img.size[0], img.size[1]).into_bytes();
                for px in &img.pixels {
                    out.extend_from_slice(&[px.r(), px.g(), px.b()]);
                }
                let _ = std::fs::write(&path, out);
                DONE.store(true, Ordering::Relaxed);
            })));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

impl eframe::App for App {
    /// With egui's clipboard shortcuts off, a focused text field gets
    /// copy, cut and paste from here.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.system.input(ctx, raw, &mut self.window);
        if !ctx.egui_wants_keyboard_input() {
            return;
        }
        for ev in raw.events.iter_mut() {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = ev {
                if !modifiers.command_only() {
                    continue;
                }
                match key {
                    egui::Key::C => *ev = egui::Event::Copy,
                    egui::Key::X => *ev = egui::Event::Cut,
                    egui::Key::V => {
                        if let Some(t) = crate::model::platform::clipboard_text() {
                            *ev = egui::Event::Paste(t);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.system.start(&ctx, frame, &mut self.window);
        self.window.ui(ui);
        self.finish_pick(&ctx);
        self.open_windows(&ctx, frame);
        self.system.output(&ctx, &mut self.window);
        self.handle_screenshot(&ctx);
    }
}

/// Everything inside the window, separate from eframe so tests can drive it.
pub struct Window {
    pub explorer: Explorer,
    /// The pane keyboard navigation applies to.
    pub focus: Pane,
    pub topbar: topbar::TopBar,
    /// Icon size of grid tiles (Ctrl+wheel), 64..=256.
    pub tile: f32,
    pub(crate) names: text::NameCache,
    pub scroll: [PaneScroll; 2],
    /// Files activated (opened) — the UI hands them to the platform.
    pub opened: Vec<PathBuf>,
    /// Off in tests: record what would be opened instead of launching apps.
    pub launch: bool,
    ctx: Arc<OnceLock<egui::Context>>,
    pub stats: FrameStats,
    drop_focus: bool,
    /// Top-level folder rows on screen last frame (sized first).
    pub visible_folders: Vec<std::ffi::OsString>,
    /// Scroll the search cursor into view next frame.
    pub search_reveal: bool,
    /// Open this result (true: its folder) once the results are drawn.
    pub search_open: Option<(PathBuf, bool)>,
    /// The query last sent, and when the field last changed (searches
    /// start 100 ms after typing stops).
    search_sent: (String, bool),
    pub search_edited: Option<Instant>,
    pub previews: previews::Previews,
    pub ops: ops::OpsUi,
    /// "Show in folder" requests from other apps.
    remote: Option<crate::model::remote::Remote>,
    /// Windows to open (Ctrl+N, other apps' requests); `App` starts them.
    pub new_windows: Vec<crate::model::remote::NewWindow>,
    pub opener: crate::model::opener::Opener,
    /// The system clipboard is ours to use (Wayland data device running).
    pub system_clipboard: bool,
    /// Items being dragged: start a system drag after this frame.
    pub system_drag: Option<Vec<PathBuf>>,
    /// Paste the system clipboard into this folder.
    pub paste_request: Option<PathBuf>,
    /// Folder rows on screen this frame (drop targets for other apps).
    pub drop_rows: Vec<(egui::Rect, PathBuf)>,
    /// Hover-to-play previews.
    pub media: media::Media,
    /// The folder pane's bar width this frame (see `folders::bar_width`).
    pub bar_w: f32,
    /// A selection rectangle being dragged in the files pane.
    pub band: Option<items::Band>,
    /// Modifiers at the last primary press in the files pane.
    pub press_mods: egui::Modifiers,
    /// Another app's file dialog, when that's what this window is.
    pub pick: Option<pick::PickUi>,
}

/// What a pane's scroll area looked like last frame, to scroll the cursor
/// into view without laying out every row.
#[derive(Clone, Copy, Debug, Default)]
pub struct PaneScroll {
    pub offset: f32,
    pub viewport: f32,
    pub row_height: f32,
    /// Items per row (grid).
    pub columns: usize,
    /// Scroll here next frame.
    pub target: Option<f32>,
}

impl Window {
    pub fn new(start: Start) -> Window {
        let ctx: Arc<OnceLock<egui::Context>> = Arc::new(OnceLock::new());
        let waker = ctx.clone();
        let thumbnails = start.sources.thumbnails.clone();
        let previews = previews::Previews::new(thumbnails, Arc::new(wake(&ctx)));
        let opener = crate::model::opener::Opener::spawn(Arc::new(wake(&ctx)));
        let media = media::Media::new(Arc::new(wake(&ctx)));
        let names: Vec<std::ffi::OsString> = start.select.iter().filter_map(|s| s.file_name()).map(|n| n.to_owned()).collect();
        let mut explorer = Explorer::with_sources(start.folder.clone(), names.first().cloned(), start.sources, wake(&waker));
        if names.len() > 1 {
            explorer.reveal(crate::model::remote::Show { folder: start.folder, select: names });
        }
        let search = start.search;
        let mut window = Window {
            explorer,
            focus: Pane::Folders,
            topbar: topbar::TopBar::default(),
            tile: 96.0,
            names: text::NameCache::default(),
            scroll: [PaneScroll::default(); 2],
            opened: Vec::new(),
            launch: true,
            ctx,
            stats: FrameStats::default(),
            drop_focus: false,
            visible_folders: Vec::new(),
            search_reveal: false,
            search_open: None,
            search_sent: (String::new(), false),
            search_edited: None,
            previews,
            ops: ops::OpsUi::default(),
            remote: None,
            new_windows: Vec::new(),
            opener,
            system_clipboard: false,
            system_drag: None,
            paste_request: None,
            drop_rows: Vec::new(),
            media,
            bar_w: 160.0,
            band: None,
            press_mods: egui::Modifiers::NONE,
            pick: None,
        };
        // Searched right away, not after the usual pause for typing.
        if let Some(text) = search {
            window.topbar.search = text;
            window.topbar.everywhere = true;
            window.search_edited = Some(Instant::now() - Duration::from_secs(1));
        }
        window
    }

    fn poll_opener(&mut self) {
        use crate::model::opener::Reply;
        while let Ok(r) = self.opener.rx.try_recv() {
            match r {
                Reply::AskRun(p) => self.ops.ask_run = Some(p),
                Reply::Apps { files, mime, apps } => {
                    if let Some(ow) = self.ops.open_with.as_mut().filter(|o| o.files == files) {
                        ow.apps = Some(apps);
                        ow.mime = mime;
                    }
                }
                Reply::Failed(e) => self.explorer.notice = Some((format!("Couldn't open: {e}"), Instant::now())),
            }
        }
    }

    /// Take requests from outside (see `model::remote`).
    pub fn attach_remote(&mut self, remote: crate::model::remote::Remote) {
        let _ = remote.wake.set(Arc::new(wake(&self.ctx)));
        self.remote = Some(remote);
    }

    /// Requests open new windows, except the one this Fractale was started
    /// by the bus for.
    fn serve_remote(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.remote else { return };
        for req in r.rx.try_iter() {
            if std::mem::take(&mut r.first_here) {
                self.explorer.reveal(req.show);
                // Wayland doesn't let a window take focus by itself; the
                // compositor may flash it instead.
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else {
                self.new_windows.push(req);
            }
        }
    }

    /// Open the current folder in a new window.
    pub fn new_window(&mut self, folder: PathBuf) {
        self.new_windows.push(crate::model::remote::NewWindow { show: crate::model::remote::Show { folder, select: Vec::new() }, token: None });
    }

    /// A new window on the folder containing `path`, with it selected.
    pub fn show_in_new_window(&mut self, path: &std::path::Path) {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return };
        let show = crate::model::remote::Show { folder: folder.to_path_buf(), select: vec![name.to_owned()] };
        self.new_windows.push(crate::model::remote::NewWindow { show, token: None });
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let started = Instant::now();
        let _ = self.ctx.set(ui.ctx().clone());
        self.explorer.poll();
        self.drop_rows.clear();
        self.serve_remote(ui.ctx());
        self.poll_opener();
        self.ops_frame();
        self.debounce_search(ui.ctx());
        if self.explorer.search.is_some() {
            search::keys(ui, self);
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.topbar.search.clear();
                self.explorer.close_search();
                self.search_sent = (String::new(), false);
            }
        } else {
            self.keys(ui);
        }

        egui::Panel::top("topbar").frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(12, 8))).show(ui, |ui| {
            topbar::show(ui, self);
        });
        if self.pick.is_some() {
            egui::Panel::bottom("pick").frame(egui::Frame::new().fill(SURFACE).inner_margin(egui::Margin::symmetric(14, 10))).show(ui, |ui| {
                pick::bar(ui, self);
            });
        }
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(14, 6))).show(ui, |ui| {
            ops::jobs_strip(ui, self);
            status::show(ui, self);
        });
        if self.explorer.search.is_some() {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(0, 8))).show(ui, |ui| {
                search::show(ui, self);
            });
        } else {
            egui::Panel::left("folders")
                .resizable(true)
                .default_size(460.0)
                .min_size(260.0)
                .frame(egui::Frame::new().fill(SURFACE).inner_margin(egui::Margin::symmetric(0, 8)))
                .show(ui, |ui| folders::show(ui, self));
            egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(0, 8))).show(ui, |ui| {
                files::show(ui, self);
            });
        }
        self.explorer.reveal_cursor = false;
        self.previews.end_frame(ui.ctx());
        self.media.end_frame(ui.ctx());
        ops::dialogs(ui.ctx(), self);
        pick::dialogs(ui.ctx(), self);
        // Fractale moves its own cursor with the keyboard; egui's focus
        // (which Tab and arrows would move between buttons) is only for
        // text fields.
        if !ui.ctx().egui_wants_keyboard_input() || std::mem::take(&mut self.drop_focus) {
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        pick::frame(self);
        if self.launch && !self.opened.is_empty() {
            self.opener.send(crate::model::opener::Req::Open(std::mem::take(&mut self.opened)));
        }
        self.stats.record(started.elapsed());
    }

    /// Start the search 100 ms after the field stops changing.
    fn debounce_search(&mut self, ctx: &egui::Context) {
        let wanted = (self.topbar.search.clone(), self.topbar.everywhere);
        if wanted == self.search_sent {
            return;
        }
        let since = self.search_edited.map_or(Duration::MAX, |t| t.elapsed());
        if since >= Duration::from_millis(100) {
            self.explorer.set_search(&wanted.0, wanted.1);
            self.search_sent = wanted;
        } else {
            ctx.request_repaint_after(Duration::from_millis(100) - since);
        }
    }

    pub(crate) fn pane_index(pane: Pane) -> usize {
        match pane {
            Pane::Folders => 0,
            Pane::Files => 1,
        }
    }

    /// Open the cursor's item: folders in Fractale, files with their app.
    pub fn activate(&mut self, pane: Pane, name: &std::ffi::OsStr) {
        if let crate::model::explorer::Activate::File(path) = self.explorer.activate(pane, name) {
            self.opened.push(path);
        }
    }

    fn keys(&mut self, ui: &egui::Ui) {
        use egui::{Event, Key};
        let editing = ui.ctx().egui_wants_keyboard_input();
        let events = ui.input(|i| i.events.clone());
        let pointer_back = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra1));
        let pointer_forward = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra2));
        if pointer_back {
            self.explorer.back();
        }
        if pointer_forward {
            self.explorer.forward();
        }
        for ev in events {
            match ev {
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    let cmd = m.command;
                    // Shortcuts that work even while typing in a field.
                    match key {
                        Key::L if cmd => {
                            self.topbar.edit_path(&self.explorer.folder);
                            continue;
                        }
                        Key::F if cmd => {
                            self.topbar.focus_search = true;
                            continue;
                        }
                        Key::N if cmd && !m.shift => {
                            let here = self.explorer.folder.clone();
                            self.new_window(here);
                            continue;
                        }
                        Key::Escape if editing => {
                            self.topbar.cancel();
                            continue;
                        }
                        _ => {}
                    }
                    if editing {
                        continue;
                    }
                    if self.ops_key(ui.ctx(), key, m) {
                        continue;
                    }
                    let pane = self.focus;
                    let columns = self.scroll[Self::pane_index(pane)].columns.max(1) as i64;
                    let page = {
                        let s = &self.scroll[Self::pane_index(pane)];
                        ((s.viewport / s.row_height.max(1.0)).floor() as i64).max(1) * if pane == Pane::Files { columns } else { 1 }
                    };
                    let vertical = if pane == Pane::Files { columns } else { 1 };
                    match key {
                        Key::ArrowDown if !m.alt => self.explorer.step(pane, vertical, m.shift),
                        Key::ArrowUp if m.alt => self.explorer.up(),
                        Key::ArrowUp => self.explorer.step(pane, -vertical, m.shift),
                        Key::ArrowLeft if m.alt => self.explorer.back(),
                        Key::ArrowRight if m.alt => self.explorer.forward(),
                        Key::ArrowRight | Key::ArrowLeft if pane == Pane::Folders => {
                            // Expand / collapse the folder under the cursor.
                            if let Some((Pane::Folders, name)) = self.explorer.selection.cursor.clone() {
                                let path = self.explorer.folder.join(&name);
                                if (key == Key::ArrowRight) != self.explorer.is_expanded(&path) {
                                    self.explorer.toggle_expanded(path);
                                }
                            }
                        }
                        Key::ArrowLeft if pane == Pane::Files && columns > 1 => self.explorer.step(pane, -1, m.shift),
                        Key::ArrowRight if pane == Pane::Files && columns > 1 => self.explorer.step(pane, 1, m.shift),
                        Key::Home => self.explorer.step(pane, i64::MIN, m.shift),
                        Key::End => self.explorer.step(pane, i64::MAX, m.shift),
                        Key::PageDown => self.explorer.step(pane, page, m.shift),
                        Key::PageUp => self.explorer.step(pane, -page, m.shift),
                        Key::Tab => {
                            // egui's own Tab navigation focused some widget
                            // this frame; Tab is ours.
                            self.drop_focus = true;
                            self.focus = pane.other();
                            if self.explorer.selection.cursor.as_ref().is_none_or(|(p, _)| *p != self.focus) {
                                self.explorer.step(self.focus, 0, false);
                            }
                        }
                        Key::Enter => {
                            if let Some((p, name)) = self.explorer.selection.cursor.clone() {
                                self.activate(p, &name);
                            }
                        }
                        Key::Backspace => self.explorer.up(),
                        Key::A if cmd => self.explorer.select_all(),
                        Key::H if cmd => self.explorer.toggle_hidden(),
                        Key::F5 => self.explorer.refresh(),
                        Key::Escape if self.explorer.peek.is_some() => self.explorer.close_peek(),
                        Key::Escape if self.explorer.selection.items.is_empty() && self.pick.as_ref().is_some_and(|p| p.replace.is_none()) => {
                            if let Some(p) = &mut self.pick {
                                p.cancelled = true;
                            }
                        }
                        Key::Escape => self.explorer.selection.clear(),
                        // Peek the folder under the cursor.
                        Key::Space if pane == Pane::Folders => {
                            if let Some((Pane::Folders, name)) = self.explorer.selection.cursor.clone() {
                                if self.explorer.find(&name).is_some_and(|e| e.opens_as_folder()) {
                                    self.explorer.peek(self.explorer.folder.join(&name));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Event::Text(t) if !editing && !t.trim().is_empty() => self.explorer.type_ahead(self.focus, &t),
                _ => {}
            }
        }
    }
}

/// Frame times, for the "never blocks a frame" target.
#[derive(Default)]
pub struct FrameStats {
    pub frames: u64,
    pub worst: Duration,
    window_worst: Duration,
    window_start: Option<Instant>,
}

impl FrameStats {
    fn record(&mut self, took: Duration) {
        self.frames += 1;
        self.worst = self.worst.max(took);
        self.window_worst = self.window_worst.max(took);
        let start = *self.window_start.get_or_insert_with(Instant::now);
        if std::env::var_os("FRACTALE_FRAME_STATS").is_some() && start.elapsed() >= Duration::from_secs(1) {
            eprintln!("fractale: worst UI frame in the last second: {:.1?}", self.window_worst);
            self.window_worst = Duration::ZERO;
            self.window_start = Some(Instant::now());
        }
    }
}

/// Repaint from a worker thread, once the window exists.
fn wake(ctx: &Arc<OnceLock<egui::Context>>) -> impl Fn() + Send + Sync + 'static {
    let ctx = ctx.clone();
    move || {
        if let Some(c) = ctx.get() {
            c.request_repaint();
        }
    }
}
