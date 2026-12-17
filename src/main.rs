#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod nvsharpen;
mod discovery;
mod preview;
mod shell;
mod sys;
mod ui;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Id, Layout, Margin, Order, Pos2, Rect, Sense, Stroke,
    StrokeKind, TextureHandle, Vec2, ViewportCommand,
};
use engine::{EngineHandle, Profile, Request, Status};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, fs, path::PathBuf, sync::mpsc::{self, Receiver}, time::{Duration, Instant}};
use ui::*;

const APP_TITLE: &str = "GPlus";
const VERSION: &str = "1.0";

// ============================================================================ settings

#[derive(Serialize, Deserialize)]
struct Settings {
    profiles: Vec<Profile>,
    auto_switch: bool,
    live_preview: bool,
    /// GDI device names of monitors the user excluded.
    #[serde(default)]
    monitors_off: Vec<String>,
    #[serde(default = "yes")]
    close_to_tray: bool,
    #[serde(default)]
    start_minimized: bool,
    #[serde(default)]
    tray_hint_shown: bool,
    #[serde(default)]
    accent_theme: u8,
    /// Driver sharpening GPlus has written for each game (.exe in lower case -> 1..100).
    #[serde(default)]
    nv_sharpen: HashMap<String, i32>,
}

fn yes() -> bool { true }

impl Default for Settings {
    fn default() -> Self {
        Self { profiles: vec![Profile::desktop(), Profile::tarkov()], auto_switch: true, live_preview: true,
            monitors_off: Vec::new(), close_to_tray: true, start_minimized: false, tray_hint_shown: false, accent_theme: 0,
            nv_sharpen: HashMap::new() }
    }
}

fn settings_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
        .join("GameColorProfiles")
}

fn load_settings() -> Settings {
    let dir = settings_dir();
    if let Ok(data) = fs::read_to_string(dir.join("profiles.json")) {
        if let Ok(mut s) = serde_json::from_str::<Settings>(&data) { normalize(&mut s); return s; }
    }
    // One-time import from the original C# version.
    if let Ok(xml) = fs::read_to_string(dir.join("profiles.xml")) {
        let mut s = Settings { profiles: Vec::new(), auto_switch: xml_bool(&xml, "AutoSwitch", true),
            live_preview: xml_bool(&xml, "LivePreview", true), ..Settings::default() };
        let mut rest = xml.as_str();
        while let Some(start) = rest.find("<Profile>") {
            rest = &rest[start + 9..];
            let Some(end) = rest.find("</Profile>") else { break };
            let b = &rest[..end];
            let mut p = Profile::new_game();
            p.name = xml_value(b, "Name").unwrap_or_else(|| "New game".into());
            p.exe = xml_value(b, "Exe").unwrap_or_default();
            p.gamma = xml_value(b, "Gamma").and_then(|v| v.parse().ok()).unwrap_or(1.0);
            p.brightness = xml_value(b, "Brightness").and_then(|v| v.parse().ok()).unwrap_or(0);
            p.vibrance = xml_value(b, "Vibrance").and_then(|v| v.parse().ok()).unwrap_or(50);
            p.colorblind_mode = xml_value(b, "ColorblindMode").and_then(|v| v.parse().ok()).unwrap_or(0);
            p.colorblind_strength = xml_value(b, "ColorblindStrength").and_then(|v| v.parse().ok()).unwrap_or(100);
            s.profiles.push(p);
            rest = &rest[end + 10..];
        }
        if !s.profiles.is_empty() { normalize(&mut s); save_settings(&s); return s; }
    }
    Settings::default()
}

fn xml_value(block: &str, tag: &str) -> Option<String> {
    let v = block.split_once(&format!("<{tag}>"))?.1.split_once(&format!("</{tag}>"))?.0;
    Some(v.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}
fn xml_bool(xml: &str, tag: &str, fallback: bool) -> bool { xml_value(xml, tag).and_then(|s| s.parse().ok()).unwrap_or(fallback) }

fn normalize(s: &mut Settings) {
    s.accent_theme = s.accent_theme.min((ACCENT_THEMES.len() - 1) as u8);
    if s.profiles.is_empty() || !s.profiles[0].exe.is_empty() { s.profiles.insert(0, Profile::desktop()); }
    s.profiles[0].exe.clear();
    for p in &mut s.profiles {
        p.gamma = if p.gamma.is_finite() { p.gamma.clamp(0.30, 3.0) } else { 1.0 };
        p.brightness = p.brightness.clamp(-50, 50);
        p.contrast = p.contrast.clamp(-50, 50);
        p.vibrance = p.vibrance.clamp(0, 100);
        p.hue = p.hue.clamp(-180, 180);
        p.sharpen = p.sharpen.clamp(0, 100);
        p.colorblind_mode = p.colorblind_mode.min(4);
        p.colorblind_strength = p.colorblind_strength.clamp(0, 100);
        p.colorblind_severity = p.colorblind_severity.clamp(10, 100);
    }
}

fn save_settings(s: &Settings) {
    let dir = settings_dir();
    if fs::create_dir_all(&dir).is_err() { return; }
    let Ok(json) = serde_json::to_vec_pretty(s) else { return };
    let tmp = dir.join("profiles.json.tmp");
    let dst = dir.join("profiles.json");
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::remove_file(&dst);
        let _ = fs::rename(tmp, dst);
    }
}

// ============================================================================ presets

struct Preset { name: &'static str, hint: &'static str, gamma: f32, brightness: i32, contrast: i32, vibrance: i32 }
const PRESETS: [Preset; 4] = [
    Preset { name: "Balanced", hint: "Natural picture", gamma: 1.0, brightness: 0, contrast: 0, vibrance: 50 },
    Preset { name: "Shadow lift", hint: "See into dark corners", gamma: 1.2, brightness: 6, contrast: 0, vibrance: 52 },
    Preset { name: "Color boost", hint: "Punchier color", gamma: 1.03, brightness: 1, contrast: 8, vibrance: 72 },
    Preset { name: "Soft light", hint: "Gentle highlights", gamma: 1.08, brightness: -2, contrast: -8, vibrance: 46 },
];
const PRESET_COLORS: [[Color32; 3]; 4] = [
    [Color32::from_rgb(120, 91, 160), Color32::from_rgb(66, 52, 90), Color32::from_rgb(35, 29, 48)],
    [Color32::from_rgb(158, 106, 241), Color32::from_rgb(91, 57, 145), Color32::from_rgb(42, 31, 63)],
    [Color32::from_rgb(103, 89, 221), Color32::from_rgb(57, 55, 136), Color32::from_rgb(32, 31, 72)],
    [Color32::from_rgb(174, 103, 177), Color32::from_rgb(102, 55, 111), Color32::from_rgb(46, 31, 53)],
];
const FILTERS: [&str; 5] = ["Off", "Protan", "Deutan", "Tritan", "Mono"];
const FILTER_HELP: [&str; 5] = [
    "No colour-vision filter.",
    "Protan · red-weak vision (reds look dark and blend with greens).",
    "Deutan · green-weak vision, the most common type (reds and greens blend).",
    "Tritan · blue-weak vision (blues and yellows are hard to tell apart).",
    "Monochrome (achromatopsia) · removes colour; strength blends toward gray.",
];
const MODES: [&str; 2] = ["Correct", "Simulate"];
const MODE_HELP: [&str; 2] = [
    "Shifts colours you can't tell apart into ones you can.",
    "Shows how this vision type sees the game, for testing or videos.",
];
const TABS: [&str; 3] = ["Profile", "Visualize", "Settings"];

/// Visualize-tab state. Textures are dropped when the tab is closed to keep memory low.
struct Viz {
    source: usize,
    scene: Option<preview::Source>,
    art: Option<preview::Source>,
    shot: Option<preview::Source>,
    shot_name: String,
    shot_gen: u32,
    before: Option<TextureHandle>,
    after: Option<TextureHandle>,
    before_key: String,
    after_key: String,
    view: usize,
    split: f32,
    error: Option<String>,
}

impl Viz {
    fn new() -> Self {
        Self { source: 0, scene: None, art: None, shot: None, shot_name: String::new(), shot_gen: 0, before: None, after: None,
            before_key: String::new(), after_key: String::new(), view: 0, split: 0.5, error: None }
    }
    fn release(&mut self) {
        self.before = None;
        self.after = None;
        self.before_key.clear();
        self.after_key.clear();
        self.scene = None;
        self.art = None;
    }
}

/// Smoothly glides a profile's values when a Quick Look is picked (the screen fades with it).
struct Tween { index: usize, from: (f32, f32, f32, f32), to: (f32, i32, i32, i32), start: f64 }

struct Picker { items: Vec<(String, String)>, query: String, focus_pending: bool }

// ============================================================================ app

struct App {
    settings: Settings,
    selected: usize,
    hwnd: isize,
    tab: usize,
    viz: Viz,
    monitors: Vec<shell::MonitorInfo>,
    autostart: bool,
    hidden: bool,
    hidden_start: bool,
    frame: u64,
    engine: EngineHandle,
    status: Status,
    own_exe: String,
    sched: sys::SchedInfo,
    gfx: Gfx,
    logo: TextureHandle,
    banner: TextureHandle,
    save_at: Option<Instant>,
    tween: Option<Tween>,
    picker: Option<Picker>,
    picker_open: bool,
    confirm_remove: bool,
    remove_name: String,
    page_start: f64,
    switch_start: f64,
    seen_switches: u64,
    focused: Option<bool>,
    minimized: bool,
    profile_banners: HashMap<String, TextureHandle>,
    banner_attempted: HashSet<String>,
    discovery_open: bool,
    discovery_loading: bool,
    discovery_games: Vec<discovery::InstalledGame>,
    discovery_rx: Option<Receiver<Vec<discovery::InstalledGame>>>,
    intro_start: Option<f64>,
    /// Driver sharpening: values already tried for each .exe, the per-game result, the running
    /// background job, and when to next compare (debounced so dragging doesn't spam the driver).
    sharpen_tried: HashMap<String, i32>,
    sharpen_state: HashMap<String, SharpenState>,
    sharpen_rx: Option<Receiver<Vec<(String, i32, nvsharpen::Outcome)>>>,
    sharpen_check_at: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq)]
enum SharpenState { Saving, Done(nvsharpen::Outcome) }

/// How the driver knows a game: its .exe name, lower case, with the extension.
fn sharpen_key(exe: &str) -> Option<String> {
    let exe = exe.trim().to_ascii_lowercase();
    if exe.is_empty() { return None; }
    Some(if exe.ends_with(".exe") { exe } else { format!("{exe}.exe") })
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, settings: Settings, start_hidden: bool, logo_small: egui::ColorImage, sched: sys::SchedInfo) -> Self {
        install_fonts(&cc.egui_ctx);
        set_accent_theme(settings.accent_theme);
        apply_theme(&cc.egui_ctx);

        #[allow(unused_mut)]
        let mut hwnd: isize = 0;
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = cc.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() { hwnd = w.hwnd.get(); }
            }
        }
        sys::style_window(hwnd, window_border_rgb());
        shell::set_window_icons(hwnd);
        if start_hidden { shell::prepare_hidden_start(hwnd); }
        shell::refresh_autostart_path();

        let ctx = cc.egui_ctx.clone();
        let engine = EngineHandle::start(
            Request { profiles: settings.profiles.clone(), auto_switch: settings.auto_switch, live_preview: settings.live_preview,
                selected: 0, monitors_off: settings.monitors_off.clone(), visualizing: false },
            hwnd,
            move || ctx.request_repaint(),
        );
        let logo = cc.egui_ctx.load_texture("logo", logo_small, egui::TextureOptions::LINEAR);
        let banner = cc.egui_ctx.load_texture("banner", decode_png(include_bytes!("../assets/tarkov-banner.png")), egui::TextureOptions::LINEAR);
        let own_exe = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
        let sharpen_tried = settings.nv_sharpen.clone();
        Self {
            settings, selected: 0, hwnd, tab: 0, viz: Viz::new(), monitors: shell::list_monitors(), autostart: shell::autostart_enabled(),
            hidden: false, hidden_start: start_hidden, frame: 0, engine, status: Status { gamma_ok: true, ..Default::default() }, own_exe, sched,
            gfx: Gfx::new(&cc.egui_ctx, PRESET_COLORS), logo, banner, save_at: None, tween: None,
            picker: None, picker_open: false, confirm_remove: false, remove_name: String::new(),
            page_start: 0.0, switch_start: -10.0, seen_switches: 0, focused: None, minimized: false,
            profile_banners: HashMap::new(), banner_attempted: HashSet::new(), discovery_open: false,
            discovery_loading: false, discovery_games: Vec::new(), discovery_rx: None,
            intro_start: if start_hidden { None } else { Some(0.0) },
            // Compare once shortly after start, so sharpening set before this version (when it
            // was preview-only) reaches the driver too.
            sharpen_tried, sharpen_state: HashMap::new(), sharpen_rx: None,
            sharpen_check_at: Some(Instant::now() + Duration::from_secs(2)),
        }
    }

    /// Pushes the current state to the engine (no save).
    fn push(&mut self) {
        let profiles = self.settings.profiles.clone();
        let off = self.settings.monitors_off.clone();
        let (auto_switch, live_preview, selected, visualizing) = (self.settings.auto_switch, self.settings.live_preview, self.selected, self.tab == 1);
        self.engine.update(|r| {
            r.profiles = profiles; r.auto_switch = auto_switch; r.live_preview = live_preview; r.selected = selected;
            r.monitors_off = off; r.visualizing = visualizing;
        });
    }

    /// Pushes settings to the engine and schedules a save.
    fn commit(&mut self) {
        self.push();
        self.save_at = Some(Instant::now() + Duration::from_millis(500));
        self.sharpen_check_at = Some(Instant::now() + Duration::from_millis(700));
    }

    /// Game .exe -> (sharpening the profiles ask for, profile name). The Desktop profile is
    /// left out: driver sharpening only exists inside games.
    fn wanted_sharpen(&self) -> HashMap<String, (i32, String)> {
        let mut out = HashMap::new();
        for p in self.settings.profiles.iter().skip(1) {
            if let Some(key) = sharpen_key(&p.exe) { out.insert(key, (p.sharpen, p.name.clone())); }
        }
        out
    }

    /// Starts a background driver update for every game whose sharpening changed (including
    /// games that were removed or re-linked, which get theirs cleared).
    fn sync_sharpen(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.sharpen_rx {
            match rx.try_recv() {
                Ok(results) => {
                    self.sharpen_rx = None;
                    for (key, amount, outcome) in results {
                        if let nvsharpen::Outcome::Applied(v) = outcome {
                            if v > 0 { self.settings.nv_sharpen.insert(key.clone(), v); } else { self.settings.nv_sharpen.remove(&key); }
                        }
                        self.sharpen_tried.insert(key.clone(), amount);
                        self.sharpen_state.insert(key, SharpenState::Done(outcome));
                    }
                    self.save_at = Some(Instant::now());
                    self.sharpen_check_at = Some(Instant::now());
                }
                Err(mpsc::TryRecvError::Empty) => { ctx.request_repaint_after(Duration::from_millis(100)); return; }
                Err(mpsc::TryRecvError::Disconnected) => { self.sharpen_rx = None; }
            }
        }
        let Some(at) = self.sharpen_check_at else { return };
        let now = Instant::now();
        if now < at { ctx.request_repaint_after(at - now); return; }
        self.sharpen_check_at = None;
        let wanted = self.wanted_sharpen();
        let mut jobs: Vec<(String, String, i32)> = Vec::new();
        for (key, (amount, name)) in &wanted {
            if self.sharpen_tried.get(key).copied().unwrap_or(0) != *amount { jobs.push((key.clone(), name.clone(), *amount)); }
        }
        for (key, tried) in &self.sharpen_tried {
            if *tried > 0 && !wanted.contains_key(key) { jobs.push((key.clone(), String::new(), 0)); }
        }
        if jobs.is_empty() { return; }
        for (key, _, _) in &jobs { self.sharpen_state.insert(key.clone(), SharpenState::Saving); }
        let (tx, rx) = mpsc::channel();
        self.sharpen_rx = Some(rx);
        let waker = ctx.clone();
        std::thread::Builder::new().name("gplus-sharpen".into()).spawn(move || {
            let results = jobs.into_iter().map(|(key, name, amount)| {
                let outcome = nvsharpen::apply(&key, &name, amount);
                (key, amount, outcome)
            }).collect::<Vec<_>>();
            let _ = tx.send(results);
            waker.request_repaint();
        }).ok();
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn save_now(&mut self) {
        self.save_at = None;
        save_settings(&self.settings);
    }

    fn set_tab(&mut self, ctx: &egui::Context, tab: usize) {
        if tab == self.tab { return; }
        if self.tab == 1 { self.viz.release(); }
        self.tab = tab;
        if tab == 2 { self.monitors = shell::list_monitors(); self.autostart = shell::autostart_enabled(); }
        self.page_start = ctx.input(|i| i.time);
        self.push();
    }

    fn tray_ready(&self) -> bool { self.status.tray == Some(true) }

    /// Close button / Alt+F4: hide to the tray (keeps profiles switching) or quit.
    fn close_window(&mut self, ctx: &egui::Context) {
        if self.settings.close_to_tray && self.tray_ready() { self.hide_to_tray(); }
        else { shell::request_exit(); ctx.send_viewport_cmd(ViewportCommand::Close); }
    }

    fn hide_to_tray(&mut self) {
        self.confirm_remove = false;
        self.picker_open = false;
        self.discovery_open = false;
        if self.discovery_rx.is_none() { self.release_discovery(); }
        if self.tab == 1 { self.set_tab_quiet(0); }
        if !self.settings.tray_hint_shown {
            self.settings.tray_hint_shown = true;
            shell::tray_notify("GPlus is still running", "Your profiles keep switching. Click the tray icon to open it again.");
        }
        self.save_now();
        shell::hide_window(self.hwnd);
        self.hidden = true;
        self.engine.set_ui_visible(false);
        self.focused = Some(false);
        sys::set_efficiency_mode(true);
        sys::trim_memory();
    }

    /// Leaves the Visualize tab without animation (used when hiding).
    fn set_tab_quiet(&mut self, tab: usize) {
        if self.tab == 1 { self.viz.release(); }
        self.tab = tab;
        self.push();
    }

    fn select(&mut self, ctx: &egui::Context, index: usize) {
        if index == self.selected { return; }
        self.selected = index.min(self.settings.profiles.len() - 1);
        self.tween = None;
        self.page_start = ctx.input(|i| i.time);
        let s = self.selected;
        self.engine.update(|r| r.selected = s);
    }

    fn add_profile(&mut self, ctx: &egui::Context) {
        self.settings.profiles.push(Profile::new_game());
        self.commit();
        self.select(ctx, self.settings.profiles.len() - 1);
        ctx.memory_mut(|m| m.request_focus(Id::new(("field", "name"))));
    }

    fn remove_selected(&mut self, ctx: &egui::Context) {
        if self.selected == 0 || self.selected >= self.settings.profiles.len() { return; }
        self.settings.profiles.remove(self.selected);
        let next = self.selected - 1;
        self.selected = usize::MAX; // force select() to run
        self.select(ctx, next);
        self.commit();
    }

    fn link_exe(&mut self, exe: String) {
        let Some(p) = self.settings.profiles.get_mut(self.selected) else { return };
        if self.selected == 0 { return; }
        if p.name == "New game" || p.name.trim().is_empty() {
            p.name = std::path::Path::new(&exe).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        p.exe = exe;
        self.commit();
    }

    fn start_game_scan(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.discovery_rx = Some(rx);
        self.discovery_loading = true;
        self.discovery_games.clear();
        std::thread::spawn(move || { let _ = tx.send(discovery::scan()); });
    }

    fn poll_game_scan(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.discovery_rx else { return };
        match rx.try_recv() {
            Ok(games) => {
                self.discovery_games = games;
                self.discovery_loading = false;
                self.discovery_rx = None;
                self.load_banners(ctx);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.discovery_loading = false;
                self.discovery_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(120)),
        }
    }

    fn load_banners(&mut self, ctx: &egui::Context) {
        // Cheap check first (no allocations): this runs every frame.
        let pending = self.settings.profiles.iter().filter_map(|p| p.banner_path.as_ref())
            .chain(self.discovery_games.iter().filter_map(|g| g.banner.as_ref()))
            .any(|p| !self.banner_attempted.contains(p));
        if !pending { return; }
        let paths: Vec<String> = self.settings.profiles.iter().filter_map(|p| p.banner_path.clone())
            .chain(self.discovery_games.iter().filter_map(|g| g.banner.clone())).collect();
        for path in paths {
            if !self.banner_attempted.insert(path.clone()) { continue; }
            let Some(img) = preview::load_thumb(std::path::Path::new(&path)) else { continue };
            let texture = ctx.load_texture(format!("game-banner-{path}"), img, egui::TextureOptions::LINEAR);
            self.profile_banners.insert(path, texture);
        }
    }

    /// Once the Find window has closed, frees the scan results and any artwork no profile uses.
    fn release_discovery(&mut self) {
        if self.discovery_games.is_empty() { return; }
        self.discovery_games = Vec::new();
        let keep: HashSet<String> = self.settings.profiles.iter().filter_map(|p| p.banner_path.clone()).collect();
        self.profile_banners.retain(|path, _| keep.contains(path));
        self.banner_attempted.retain(|path| keep.contains(path));
    }

    fn add_discovered(&mut self, ctx: &egui::Context, exes: &[String]) {
        let first_new = self.settings.profiles.len();
        for exe in exes {
            let Some(game) = self.discovery_games.iter().find(|g| &g.exe == exe) else { continue };
            if self.settings.profiles.iter().any(|p| p.exe.eq_ignore_ascii_case(&game.exe)) { continue; }
            let mut profile = Profile::new_game();
            profile.name = game.name.clone();
            profile.exe = game.exe.clone();
            profile.banner_path = game.banner.clone();
            self.settings.profiles.push(profile);
        }
        if self.settings.profiles.len() > first_new { self.select(ctx, first_new); }
        self.commit();
    }

    fn open_picker(&mut self) {
        let mut items: Vec<(String, String)> = sys::list_app_windows().into_iter()
            .filter(|(e, _)| !e.eq_ignore_ascii_case(&self.own_exe))
            .collect();
        items.sort_by_key(|(e, _)| e.to_lowercase());
        self.picker = Some(Picker { items, query: String::new(), focus_pending: true });
        self.picker_open = true;
    }

    fn run_tween(&mut self, ctx: &egui::Context) {
        let Some(tw) = &self.tween else { return };
        let t = one_shot(ctx, tw.start, 0.35);
        let e = egui::emath::easing::cubic_in_out(t);
        let Some(p) = self.settings.profiles.get_mut(tw.index) else { self.tween = None; return };
        p.gamma = tw.from.0 + (tw.to.0 - tw.from.0) * e;
        p.brightness = (tw.from.1 + (tw.to.1 as f32 - tw.from.1) * e).round() as i32;
        p.vibrance = (tw.from.2 + (tw.to.2 as f32 - tw.from.2) * e).round() as i32;
        p.contrast = (tw.from.3 + (tw.to.3 as f32 - tw.from.3) * e).round() as i32;
        if t >= 1.0 {
            p.gamma = tw.to.0;
            p.brightness = tw.to.1;
            p.vibrance = tw.to.2;
            p.contrast = tw.to.3;
            self.tween = None;
        }
        self.commit();
    }

    // ------------------------------------------------------------------ window state & efficiency

    fn track_window(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        // Starting minimized: eframe shows the window after frame 1, so hide it on frame 2+.
        if self.hidden_start {
            if self.frame < 2 { ctx.request_repaint(); return; }
            match self.status.tray {
                Some(true) => { self.hidden_start = false; shell::finish_hidden_start(self.hwnd, true); self.hide_to_tray(); return; }
                Some(false) => { self.hidden_start = false; shell::finish_hidden_start(self.hwnd, false); }
                None => { ctx.request_repaint_after(Duration::from_millis(30)); return; }
            }
        }
        // Shown again from the tray (or a second launch).
        if self.hidden && shell::window_visible(self.hwnd) {
            self.hidden = false;
            self.engine.set_ui_visible(true);
            self.page_start = ctx.input(|i| i.time);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !shell::exit_requested() && self.settings.close_to_tray && self.tray_ready() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.hide_to_tray();
            return;
        }
        let (focused, minimized) = ctx.input(|i| (i.viewport().focused.unwrap_or(true), i.viewport().minimized.unwrap_or(false)));
        let in_use = focused && !minimized;
        if self.focused != Some(in_use) {
            self.focused = Some(in_use);
            sys::set_efficiency_mode(!in_use);
        }
        if minimized != self.minimized {
            self.minimized = minimized;
            self.engine.set_ui_visible(!minimized);
            if minimized {
                if self.save_at.is_some() { self.save_now(); }
                sys::trim_memory();
            }
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] { egui::Rgba::from(bg()).to_array() }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_game_scan(ctx);
        self.load_banners(ctx);
        self.track_window(ctx);
        self.status = self.engine.status();
        if self.status.switches != self.seen_switches {
            if self.seen_switches != 0 { self.switch_start = ctx.input(|i| i.time); }
            self.seen_switches = self.status.switches;
        }
        if theme_tick(ctx) {
            apply_theme(ctx);
            self.gfx.refresh();
            sys::style_window(self.hwnd, window_border_rgb());
        }
        self.run_tween(ctx);
        self.sync_sharpen(ctx);
        if let Some(at) = self.save_at {
            let now = Instant::now();
            if now >= at { save_settings(&self.settings); self.save_at = None; }
            else { ctx.request_repaint_after(at - now); }
        }
        if self.selected >= self.settings.profiles.len() { self.selected = 0; }

        let modal_open = self.confirm_remove || self.picker_open || self.discovery_open;
        if modal_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.confirm_remove = false;
            self.picker_open = false;
            self.discovery_open = false;
        }

        self.title_bar(ctx);
        self.sidebar(ctx);
        self.main_panel(ctx);
        self.remove_modal(ctx);
        self.picker_modal(ctx);
        self.discovery_modal(ctx);
        resize_grips(ctx);
        self.intro_overlay(ctx);
    }

    /// Moving or resizing a borderless window hands the mouse to Windows' own move/size loop,
    /// which swallows the button release. Without this, GPlus would think the button is still
    /// held afterwards: the resize cursor sticks and the next click is misread.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let (held, pos) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
        if !held || sys::primary_mouse_down() != Some(false) { return; }
        let already_released = raw_input.events.iter().any(|e| matches!(e,
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. }));
        if already_released { return; }
        if let Some(pos) = pos {
            raw_input.events.push(egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed: false, modifiers: raw_input.modifiers,
            });
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        save_settings(&self.settings);
        self.engine.stop();
    }
}

/// What the Sharpen card should say and whether it can be used, for the selected profile.
struct SharpenUi { enabled: bool, note: String, note_color: Color32 }

fn picture_control(ui: &mut egui::Ui, gfx: &Gfx, p: &mut Profile, index: usize, hue_available: bool, sharpen: &SharpenUi, changed: &mut bool) {
    card(ui, 18, |ui| {
        let (title, hint, value, raw, spec, lo, hi, current, enabled) = match index {
            0 => ("Gamma", "Lifts or deepens shadows", format!("{:.2}", p.gamma), format!("{:.2}", p.gamma),
                SliderSpec { min: 0.30, max: 3.0, step: 0.01, default: 1.0 }, "Darker", "Lighter", p.gamma, true),
            1 => ("Brightness", "Overall light level", format!("{:+}", p.brightness), p.brightness.to_string(),
                SliderSpec { min: -50.0, max: 50.0, step: 1.0, default: 0.0 }, "\u{2212}50", "+50", p.brightness as f32, true),
            2 => ("Contrast", "Separates darks from lights", format!("{:+}", p.contrast), p.contrast.to_string(),
                SliderSpec { min: -50.0, max: 50.0, step: 1.0, default: 0.0 }, "Flatter", "Punchier", p.contrast as f32, true),
            3 => ("Vibrance", "Colour intensity", format!("{}%", p.vibrance), p.vibrance.to_string(),
                SliderSpec { min: 0.0, max: 100.0, step: 1.0, default: 50.0 }, "Muted", "Vivid", p.vibrance as f32, true),
            4 => ("Hue Color", if hue_available { "Rotate colours on every display." } else { "Windows did not accept the screen colour effect." },
                format!("{:+}\u{b0}", p.hue), p.hue.to_string(),
                SliderSpec { min: -180.0, max: 180.0, step: 1.0, default: 0.0 }, "\u{2212}180\u{b0}", "+180\u{b0}", p.hue as f32, true),
            _ => ("Sharpen", "NVIDIA driver sharpening for this game", format!("{}%", p.sharpen), p.sharpen.to_string(),
                SliderSpec { min: 0.0, max: 100.0, step: 1.0, default: 0.0 }, "Off", "Strong", p.sharpen as f32, sharpen.enabled),
        };
        let mut typed = None;
        ui.horizontal(|ui| {
            label(ui, title, semi(14.0), text_color());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let color = if enabled { accent_color() } else { faint() };
                typed = value_field(ui, &format!("pic{index}"), &value, &raw, color, &spec, enabled);
            });
        });
        label(ui, hint, regular(12.0), muted());
        ui.add_space(S3);
        let slid = slider(ui, gfx, &format!("pic{index}"), current, &spec, enabled);
        if let Some(value) = typed.or(slid) {
            match index {
                0 => p.gamma = (value * 100.0).round() / 100.0,
                1 => p.brightness = value.round() as i32,
                2 => p.contrast = value.round() as i32,
                3 => p.vibrance = value.round() as i32,
                4 => p.hue = value.round() as i32,
                _ => p.sharpen = value.round() as i32,
            }
            *changed = true;
        }
        ui.horizontal(|ui| {
            label(ui, lo, regular(11.0), faint());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { label(ui, hi, regular(11.0), faint()); });
        });
        if index == 5 {
            ui.add_space(S1);
            let w = ui.available_width();
            ui.allocate_ui(Vec2::new(w, 0.0), |ui| {
                ui.set_width(w);
                ui.add(egui::Label::new(egui::RichText::new(&sharpen.note).font(regular(11.5)).color(sharpen.note_color)).wrap());
            });
        }
    });
}

// ============================================================================ panels

impl App {
    fn intro_overlay(&mut self, ctx: &egui::Context) {
        let Some(start) = self.intro_start else { return };
        let progress = one_shot(ctx, start, 2.65);
        let smooth = |t: f32| { let t = t.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) };
        let fade = smooth((progress - 0.80) / 0.20);
        let shade = 0.975 * (1.0 - fade);
        let screen = ctx.screen_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::new("gplus-intro")));
        painter.rect_filled(screen, CornerRadius::ZERO, alpha(bg(), shade));

        let center = screen.center() - Vec2::new(0.0, 56.0);
        let logo_reveal = smooth((progress - 0.06) / 0.42);
        let pop = (progress * 2.2).min(1.0);
        let settle = (progress * 1.55).min(1.0);
        let bounce = 1.0 + 0.055 * (pop * std::f32::consts::PI).sin() * (1.0 - settle);
        let logo_height = 148.0 * (0.56 + 0.44 * egui::emath::easing::cubic_out(logo_reveal)) * bounce;
        let logo_size = Vec2::new(logo_height * self.logo.size_vec2().x / self.logo.size_vec2().y, logo_height);
        let logo = Rect::from_center_size(center, logo_size);

        // A pair of soft expanding rings and orbiting sparks frame the logo reveal.
        let ring_t = smooth((progress - 0.04) / 0.68);
        let ring_alpha = (1.0 - ring_t) * (1.0 - fade);
        for (offset, radius, opacity) in [(0.0, 142.0, 0.34), (0.18, 118.0, 0.22)] {
            let t = smooth((progress - offset) / 0.64);
            painter.circle_stroke(center, radius + 30.0 * t, Stroke::new(1.2_f32, alpha(accent_color(), opacity * (1.0 - t) * (1.0 - fade))));
        }
        for i in 0..8 {
            let angle = i as f32 * std::f32::consts::TAU / 8.0 + progress * 1.8;
            let radius = 144.0 + ring_t * 12.0;
            let point = center + Vec2::new(angle.cos(), angle.sin()) * radius;
            painter.circle_filled(point, if i % 2 == 0 { 2.2 } else { 1.4 }, alpha(accent_color(), ring_alpha * if i % 2 == 0 { 0.82 } else { 0.48 }));
        }

        let clip_bottom = logo.bottom() - logo.height() * logo_reveal;
        let clip = Rect::from_min_max(Pos2::new(logo.left(), clip_bottom.min(logo.bottom())), logo.max);
        let opacity = ((1.0 - fade) * 255.0).round() as u8;
        painter.with_clip_rect(clip).image(self.logo.id(), logo,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_white_alpha(opacity));

        let title_reveal = smooth((progress - 0.38) / 0.28);
        let text_alpha = ((title_reveal * (1.0 - fade) * 255.0).round() as u8).max(1);
        painter.text(screen.center() + Vec2::new(0.0, 43.0), Align2::CENTER_CENTER, "GPlus", semi(34.0),
            Color32::from_rgba_unmultiplied(text_color().r(), text_color().g(), text_color().b(), text_alpha));
        let subtitle_alpha = (smooth((progress - 0.57) / 0.20) * (1.0 - fade) * 220.0).round() as u8;
        painter.text(screen.center() + Vec2::new(0.0, 74.0), Align2::CENTER_CENTER, "PER-GAME COLOUR PROFILES", regular(10.5),
            Color32::from_rgba_unmultiplied(accent_color().r(), accent_color().g(), accent_color().b(), subtitle_alpha));
        let line_t = smooth((progress - 0.52) / 0.28);
        let line_width = 182.0 * line_t;
        let line_y = screen.center().y + 94.0;
        painter.line_segment([Pos2::new(screen.center().x - line_width / 2.0, line_y), Pos2::new(screen.center().x + line_width / 2.0, line_y)],
            Stroke::new(1.0_f32, alpha(accent_color(), 0.58 * (1.0 - fade))));

        if progress >= 1.0 { self.intro_start = None; }
    }

    fn title_bar(&mut self, ctx: &egui::Context) {
        let mut close_clicked = false;
        egui::TopBottomPanel::top("titlebar").exact_height(44.0).show_separator_line(false)
            .frame(egui::Frame::new().fill(sidebar_bg()))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let p = ui.painter();
                p.line_segment([full.left_bottom(), full.right_bottom()], Stroke::new(1.0_f32, border()));
                // Brand
                let logo_h = 20.0;
                let ls = self.logo.size_vec2();
                let logo_rect = Rect::from_min_size(Pos2::new(full.left() + S4, full.center().y - logo_h / 2.0), Vec2::new(logo_h * ls.x / ls.y, logo_h));
                ui.painter().image(self.logo.id(), logo_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                let t = paint_text(ui, Pos2::new(logo_rect.right() + 10.0, full.center().y), Align2::LEFT_CENTER, APP_TITLE, semi(13.0), text_color(), 200.0);
                paint_text(ui, Pos2::new(t.right() + S2, full.center().y), Align2::LEFT_CENTER, "Game Color Profiles", regular(12.0), faint(), 200.0);

                // Window buttons (Windows 11 sizes)
                let bw = 46.0;
                let close = Rect::from_min_size(Pos2::new(full.right() - bw, full.top()), Vec2::new(bw, full.height()));
                let mini = close.translate(Vec2::new(-bw, 0.0));
                // Drag region = everything else
                let drag = Rect::from_min_max(full.min, Pos2::new(mini.left(), full.bottom()));
                let dr = ui.interact(drag, Id::new("drag"), Sense::click_and_drag());
                if dr.drag_started() { ctx.send_viewport_cmd(ViewportCommand::StartDrag); }

                for (rect, ic, is_close) in [(mini, Icon::Minimize, false), (close, Icon::Close, true)] {
                    let r = ui.interact(rect, Id::new(("winbtn", is_close)), Sense::click());
                    let h = anim(ctx, r.id, r.hovered(), 0.12);
                    let fill = if is_close { alpha(DANGER, h) } else { alpha(surface_hi(), h) };
                    ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
                    icon(ui, Rect::from_center_size(rect.center(), Vec2::splat(14.0)), ic, mix(muted(), text_color(), h));
                    if r.clicked() {
                        if is_close { close_clicked = true; }
                        else { ctx.send_viewport_cmd(ViewportCommand::Minimized(true)); }
                    }
                }
            });
        if close_clicked { self.close_window(ctx); }
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("sidebar").exact_width(272.0).resizable(false).show_separator_line(true)
            .frame(egui::Frame::new().fill(sidebar_bg()).inner_margin(Margin { left: 16, right: 16, top: 20, bottom: 16 }))
            .show(ctx, |ui| {
                // ---- footer (laid out first so the list gets exactly the space left)
                egui::TopBottomPanel::bottom("sidebar_footer").show_separator_line(false)
                    .frame(egui::Frame::new().inner_margin(Margin { left: 0, right: 0, top: 16, bottom: 0 }))
                    .show_inside(ui, |ui| self.sidebar_footer(ui));

                egui::CentralPanel::default().frame(egui::Frame::new()).show_inside(ui, |ui| {
                    ui.horizontal(|ui| {
                        label(ui, "Profiles", semi(14.0), text_color());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            pill(ui, &self.settings.profiles.len().to_string(), muted());
                        });
                    });
                    ui.add_space(S3);
                    self.profile_list(ui);
                });
            });
    }

    fn profile_list(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let ripple = ((now - self.switch_start) / 0.7) as f32;
        let mut clicked = None;
        egui::ScrollArea::vertical().id_salt("profiles").drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
            let row_h = 60.0;
            let gap = 6.0;
            let w = ui.available_width();
            let top = ui.cursor().top();
            // Sliding selection highlight, painted under the rows.
            let hl_slot = ui.painter().add(egui::Shape::Noop);
            for (i, p) in self.settings.profiles.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
                let hover = anim(&ctx, Id::new(("row-h", i)), resp.hovered() && i != self.selected, 0.14);
                if hover > 0.0 { ui.painter().rect_filled(rect, CornerRadius::same(11), alpha(surface(), hover)); }
                // Avatar
                let av = Rect::from_min_size(Pos2::new(rect.left() + S3, rect.center().y - 18.0), Vec2::splat(36.0));
                let is_tarkov = is_tarkov(p);
                if i == 0 {
                    ui.painter().rect_filled(av, CornerRadius::same(10), surface_hi());
                    icon(ui, av.shrink(9.0), Icon::Monitor, muted());
                } else if let Some(texture) = p.banner_path.as_ref().and_then(|path| self.profile_banners.get(path)) {
                    egui::Image::from_texture(egui::load::SizedTexture::new(texture.id(), av.size()))
                        .corner_radius(CornerRadius::same(10)).paint_at(ui, av);
                } else if is_tarkov {
                    let uv = Rect::from_min_max(Pos2::new(0.267, 0.0), Pos2::new(0.733, 1.0));
                    egui::Image::from_texture(egui::load::SizedTexture::new(self.banner.id(), av.size()))
                        .uv(uv).corner_radius(CornerRadius::same(10)).paint_at(ui, av);
                } else {
                    let hue = avatar_color(&p.name);
                    ui.painter().rect_filled(av, CornerRadius::same(10), alpha(hue, 0.22));
                    ui.painter().rect_stroke(av, CornerRadius::same(10), Stroke::new(1.0_f32, alpha(hue, 0.45)), StrokeKind::Inside);
                    let initial: String = p.name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
                    ui.painter().text(av.center(), Align2::CENTER_CENTER, initial, semi(15.0), mix(hue, Color32::WHITE, 0.55));
                }
                // Text
                let tx = av.right() + S3;
                let max_w = rect.right() - tx - 28.0;
                let sel_t = anim(&ctx, Id::new(("row-s", i)), i == self.selected, 0.2);
                let name = if p.name.trim().is_empty() { "Untitled" } else { p.name.as_str() };
                paint_text(ui, Pos2::new(tx, rect.center().y - 9.0), Align2::LEFT_CENTER, name, semi(13.5), mix(mix(muted(), text_color(), 0.75), text_color(), sel_t), max_w);
                let sub = if i == 0 { "When no game is focused".to_string() }
                    else if p.exe.trim().is_empty() { "No .exe linked".to_string() } else { p.exe.trim().to_string() };
                paint_text(ui, Pos2::new(tx, rect.center().y + 10.0), Align2::LEFT_CENTER, &sub, regular(11.5), faint(), max_w);
                // Active indicator
                if i == self.status.active {
                    let r = if ripple < 1.0 { ctx.request_repaint(); ripple } else { 1.0 };
                    dot(ui, Pos2::new(rect.right() - S4, rect.center().y), OK, r);
                }
                if resp.clicked() { clicked = Some(i); }
                resp.on_hover_cursor(CursorIcon::PointingHand);
                ui.add_space(gap - ui.spacing().item_spacing.y);
            }
            let y = ease(&ctx, Id::new("hl-y"), self.selected as f32 * (row_h + gap), 0.26);
            let hl = Rect::from_min_size(Pos2::new(ui.min_rect().left(), top + y), Vec2::new(w, row_h));
            ui.painter().set(hl_slot, egui::Shape::Vec(vec![
                egui::Shape::rect_filled(hl, CornerRadius::same(11), surface_hi()),
                egui::Shape::rect_stroke(hl, CornerRadius::same(11), Stroke::new(1.0_f32, border_hi()), StrokeKind::Inside),
                egui::Shape::rect_filled(Rect::from_min_size(hl.left_top() + Vec2::new(0.0, 16.0), Vec2::new(3.0, row_h - 32.0)), CornerRadius::same(2), accent_color()),
            ]));
        });
        if let Some(i) = clicked { self.select(&ctx, i); }
    }

    fn sidebar_footer(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = S2;
            let left = ui.available_width() - CONTROL_H - 2.0 * S2;
            let add_w = left * 0.63;
            let scan_w = left - add_w;
            if button(ui, &self.gfx, "add", "Add game", Some(Icon::Plus), Kind::Primary, add_w, true).clicked() {
                self.add_profile(&ctx);
            }
            if button(ui, &self.gfx, "scan-games", "Find", Some(Icon::List), Kind::Ghost, scan_w, true)
                .on_hover_text("Find installed games from Steam and Epic Games").clicked() {
                self.discovery_open = true;
                self.start_game_scan();
            }
            let can_remove = self.selected > 0;
            let r = button(ui, &self.gfx, "remove", "", Some(Icon::Trash), Kind::Ghost, CONTROL_H, can_remove)
                .on_hover_text("Remove this profile");
            if r.clicked() {
                self.remove_name = self.settings.profiles[self.selected].name.clone();
                self.confirm_remove = true;
            }
        });
        ui.add_space(S4);
        // Engine status
        let rows: [(Color32, String); 3] = [
            (OK, "Sleeping until you switch apps".into()),
            (if self.status.nvidia { OK } else { accent_color() }, if self.status.nvidia { "NVIDIA vibrance".into() } else { "Screen-filter vibrance".into() }),
            (if self.sched.off_core0 { OK } else { muted() }, if self.sched.off_core0 { "Efficiency mode · off core 0".into() } else { "Efficiency mode in background".into() }),
        ];
        for (c, t) in rows {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 18.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.0, c);
                label(ui, &t, regular(12.0), muted());
            });
        }
        ui.add_space(S1);
        label(ui, &format!("{APP_TITLE} · Version {VERSION}"), regular(11.0), faint());
    }

    fn main_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(bg())).show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt("main").drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin { left: 32, right: 32, top: 28, bottom: 32 }).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(1040.0));
                    let mut changed = false;
                    // Tab bar + global toggles
                    ui.horizontal(|ui| {
                        if let Some(t) = tabs(ui, "main-tabs", &TABS, self.tab) { self.set_tab(ctx, t); }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = S2;
                            let mut preview = self.settings.live_preview;
                            if switch(ui, &self.gfx, "preview", &mut preview, "Live preview") { self.settings.live_preview = preview; changed = true; }
                            let mut auto = self.settings.auto_switch;
                            if switch(ui, &self.gfx, "auto", &mut auto, "Auto-switch") { self.settings.auto_switch = auto; changed = true; }
                        });
                    });
                    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(1.0_f32, border()));
                    ui.add_space(S6);
                    // Page content fades and rises in on every tab/profile change.
                    let t = one_shot(ctx, self.page_start, 0.28);
                    let e = egui::emath::easing::cubic_out(t);
                    ui.set_opacity(0.0f32.max(e));
                    ui.add_space((1.0 - e) * 10.0);
                    match self.tab {
                        1 => self.visualize_tab(ui),
                        2 => self.settings_tab(ui, &mut changed),
                        _ => {
                            self.header(ui);
                            self.gamma_warning(ui);
                            ui.add_space(S6);
                            self.game_card(ui, &mut changed);
                            ui.add_space(S7);
                            self.quick_looks(ui, &mut changed);
                            ui.add_space(S7);
                            self.picture(ui, &mut changed);
                            ui.add_space(S7);
                            self.color_filter(ui, &mut changed);
                        }
                    }
                    if changed { self.commit(); }
                });
            });
        });
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let idx = self.selected;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                label(ui, "EDITING PROFILE", semi(11.0), accent_color());
                ui.add_space(2.0);
                let p = &self.settings.profiles[idx];
                let name = if p.name.trim().is_empty() { "Untitled" } else { p.name.as_str() };
                label(ui, name, semi(26.0), text_color());
                ui.add_space(S1);
                let (text, color) = self.profile_state(idx);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 18.0), Sense::hover());
                    let rip = if idx == self.status.active { one_shot(&ctx, self.switch_start, 0.7) } else { 1.0 };
                    dot(ui, r.center(), color, rip);
                    label(ui, &text, regular(12.5), mix(color, muted(), 0.35));
                });
            });
        });
    }

    /// Caption + big title used at the top of the Visualize and Settings tabs.
    fn page_title(ui: &mut egui::Ui, caption_text: &str, title: &str, sub: &str) {
        label(ui, caption_text, semi(11.0), accent_color());
        ui.add_space(2.0);
        label(ui, title, semi(26.0), text_color());
        if !sub.is_empty() {
            ui.add_space(S1);
            label(ui, sub, regular(12.5), muted());
        }
    }

    fn profile_state(&self, idx: usize) -> (String, Color32) {
        let p = &self.settings.profiles[idx];
        let own_focused = !self.own_exe.is_empty() && self.status.foreground.eq_ignore_ascii_case(&self.own_exe);
        if idx == self.status.active {
            if own_focused && self.settings.live_preview { return ("Previewing live on your screen".into(), accent_color()); }
            return ("Active now".into(), OK);
        }
        if idx == 0 { return ("Used whenever no linked game is focused".into(), muted()); }
        if p.exe.trim().is_empty() { return ("Link the game's .exe to activate this profile".into(), WARN); }
        if !self.settings.auto_switch { return ("Auto-switch is off".into(), muted()); }
        (format!("Turns on when {} is focused", p.exe.trim()), muted())
    }

    fn gamma_warning(&mut self, ui: &mut egui::Ui) {
        let t = anim(ui.ctx(), Id::new("gamma-warn"), !self.status.gamma_ok, 0.25);
        if t <= 0.0 { return; }
        ui.add_space(S4 * t);
        ui.scope(|ui| {
            ui.set_opacity(t);
            egui::Frame::new().fill(alpha(WARN, 0.08)).stroke(Stroke::new(1.0_f32, alpha(WARN, 0.4)))
                .corner_radius(CornerRadius::same(RADIUS_SM)).inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    label(ui, "Windows limited this gamma / brightness.", semi(12.5), WARN);
                    label(ui, "Run Unlock-Wider-Gamma-Range.reg (as admin) and restart, or use gentler values.", regular(12.0), muted());
                });
        });
    }

    fn game_card(&mut self, ui: &mut egui::Ui, changed: &mut bool) {
        let idx = self.selected;
        let tarkov = is_tarkov(&self.settings.profiles[idx]);
        let game_banner = self.settings.profiles[idx].banner_path.as_ref()
            .and_then(|path| self.profile_banners.get(path)).cloned();
        let mut browse = false;
        let mut pick = false;
        card(ui, 20, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = S5;
                if (game_banner.is_some() || tarkov) && ui.available_width() >= 232.0 + S5 + 420.0 {
                    let w = 232.0;
                    let tex = game_banner.as_ref().unwrap_or(&self.banner);
                    let s = tex.size_vec2();
                    let size = Vec2::new(w, w * s.y / s.x);
                    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                    egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), size))
                        .corner_radius(CornerRadius::same(10)).paint_at(ui, r);
                    ui.painter().rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0_f32, border()), StrokeKind::Inside);
                }
                ui.vertical(|ui| {
                    let w = ui.available_width();
                    caption(ui, "PROFILE NAME");
                    ui.add_space(6.0);
                    let p = &mut self.settings.profiles[idx];
                    if idx == 0 {
                        ui.add_enabled_ui(false, |ui| { text_field(ui, "name", &mut p.name, "Profile name", w); });
                        ui.add_space(S4);
                        caption(ui, "WHEN IT'S USED");
                        ui.add_space(6.0);
                        label(ui, "Whenever the focused app has no profile of its own.", regular(13.0), muted());
                    } else {
                        *changed |= text_field(ui, "name", &mut p.name, "e.g. Escape from Tarkov", w).changed();
                        ui.add_space(S4);
                        caption(ui, "GAME EXECUTABLE");
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = S2;
                            let bw = 108.0;
                            let fw = (w - 2.0 * bw - 2.0 * S2).max(140.0);
                            *changed |= text_field(ui, "exe", &mut p.exe, "game.exe", fw).changed();
                            browse = button(ui, &self.gfx, "browse", "Browse", Some(Icon::Folder), Kind::Ghost, bw, true).clicked();
                            pick = button(ui, &self.gfx, "pick", "Running", Some(Icon::List), Kind::Ghost, bw, true)
                                .on_hover_text("Pick from apps that are open right now").clicked();
                        });
                    }
                });
            });
        });
        #[cfg(windows)]
        if browse {
            if let Some(path) = rfd::FileDialog::new().set_title("Choose the game's .exe").add_filter("Programs", &["exe"]).pick_file() {
                if let Some(f) = path.file_name() { self.link_exe(f.to_string_lossy().into_owned()); }
            }
        }
        #[cfg(not(windows))]
        let _ = browse;
        if pick { self.open_picker(); }
    }

    fn quick_looks(&mut self, ui: &mut egui::Ui, _changed: &mut bool) {
        section(ui, "Quick looks", "Pick a starting point, then fine-tune below.");
        let ctx = ui.ctx().clone();
        let idx = self.selected;
        let cur = self.settings.profiles[idx].clone();
        let tweening_to = self.tween.as_ref().map(|t| t.to);
        let mut chosen = None;
        columns(ui, 4, S3, |ui, i| {
            let pr = &PRESETS[i];
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 112.0), Sense::click());
            let id = Id::new(("preset", i));
            let hover = anim(&ctx, id.with("h"), resp.hovered(), 0.16);
            let press = anim(&ctx, id.with("p"), resp.is_pointer_button_down_on(), 0.08);
            let matches = match tweening_to {
                Some(to) => to == (pr.gamma, pr.brightness, pr.vibrance, pr.contrast),
                None => (cur.gamma - pr.gamma).abs() < 0.005 && cur.brightness == pr.brightness
                    && cur.vibrance == pr.vibrance && cur.contrast == pr.contrast,
            };
            let on = anim(&ctx, id.with("on"), matches, 0.22);
            let r = rect.translate(Vec2::new(0.0, -2.0 * hover + press)).shrink(press * 0.5);
            let p = ui.painter();
            if hover > 0.0 { p.rect_filled(r.translate(Vec2::new(0.0, 4.0)), CornerRadius::same(RADIUS), alpha(Color32::BLACK, 0.35 * hover)); }
            p.rect_filled(r, CornerRadius::same(RADIUS), mix(surface(), surface_hi(), hover * 0.5));
            let sw = Rect::from_min_size(r.min + Vec2::splat(10.0), Vec2::new(r.width() - 20.0, 44.0));
            gradient(ui, &self.gfx.presets[i], sw, CornerRadius::same(8), Color32::WHITE);
            let p = ui.painter();
            p.rect_stroke(r, CornerRadius::same(RADIUS), Stroke::new(1.0_f32 + on * 0.5, mix(mix(border(), border_hi(), hover), accent_color(), on)), StrokeKind::Inside);
            if on > 0.0 {
                let c = Pos2::new(sw.right() - 14.0, sw.top() + 14.0);
                p.circle_filled(c, 9.0 * on, alpha(Color32::WHITE, on));
                icon(ui, Rect::from_center_size(c, Vec2::splat(12.0)), Icon::Check, alpha(accent_deep_color(), on));
            }
            paint_text(ui, Pos2::new(r.left() + 12.0, sw.bottom() + 18.0), Align2::LEFT_CENTER, pr.name, semi(13.5), text_color(), r.width() - 24.0);
            paint_text(ui, Pos2::new(r.left() + 12.0, sw.bottom() + 38.0), Align2::LEFT_CENTER, pr.hint, regular(11.5), muted(), r.width() - 24.0);
            if resp.clicked() { chosen = Some(i); }
            resp.on_hover_cursor(CursorIcon::PointingHand);
        });
        if let Some(i) = chosen {
            let pr = &PRESETS[i];
            self.tween = Some(Tween {
                index: idx,
                from: (cur.gamma, cur.brightness as f32, cur.vibrance as f32, cur.contrast as f32),
                to: (pr.gamma, pr.brightness, pr.vibrance, pr.contrast),
                start: ctx.input(|i| i.time),
            });
        }
    }

    fn picture(&mut self, ui: &mut egui::Ui, changed: &mut bool) {
        section(ui, "Picture", "Click a value to type it. Double-click a slider to reset it.");
        let idx = self.selected;
        let sharpen = self.sharpen_ui(idx);
        let mut user_edit = false;
        let gfx = &self.gfx;
        let hue_available = self.status.filter;
        let p = &mut self.settings.profiles[idx];
        columns(ui, 3, S3, |ui, i| picture_control(ui, gfx, p, i, hue_available, &sharpen, &mut user_edit));
        ui.add_space(S3);
        columns(ui, 3, S3, |ui, i| picture_control(ui, gfx, p, i + 3, hue_available, &sharpen, &mut user_edit));
        if user_edit { self.tween = None; *changed = true; }
    }

    fn sharpen_ui(&self, idx: usize) -> SharpenUi {
        use nvsharpen::Outcome;
        let note = |enabled: bool, text: &str, color: Color32| SharpenUi { enabled, note: text.to_string(), note_color: color };
        let p = &self.settings.profiles[idx];
        if idx == 0 {
            return note(false, "Driver sharpening is set per game, so it's off for Desktop. Pick a game profile.", faint());
        }
        let Some(key) = sharpen_key(&p.exe) else {
            return note(false, "Link this game's .exe above to use driver sharpening.", faint());
        };
        match self.sharpen_state.get(&key) {
            Some(SharpenState::Saving) => note(true, "Saving to the NVIDIA driver\u{2026}", muted()),
            Some(SharpenState::Done(Outcome::NoNvidia)) =>
                note(false, "Needs an NVIDIA graphics card. You can still see it in Visualize.", faint()),
            Some(SharpenState::Done(Outcome::Denied)) =>
                note(true, "The NVIDIA driver didn't allow the change. Run GPlus as administrator and try again.", WARN),
            Some(SharpenState::Done(Outcome::Unsupported)) =>
                note(true, "Your NVIDIA driver doesn't support this sharpening setting.", WARN),
            Some(SharpenState::Done(Outcome::Failed(code))) =>
                note(true, &format!("The NVIDIA driver reported an error ({code})."), WARN),
            _ if p.sharpen > 0 && self.settings.nv_sharpen.get(&key) == Some(&p.sharpen) =>
                note(true, "Set in the NVIDIA driver. Applies the next time the game starts.", OK),
            _ if p.sharpen > 0 => note(true, "Saving to the NVIDIA driver\u{2026}", muted()),
            _ if !self.status.nvidia => note(true, "NVIDIA driver sharpening. Applies the next time the game starts.", faint()),
            _ => note(true, "Applied by the NVIDIA driver when the game starts.", faint()),
        }
    }

    fn color_filter(&mut self, ui: &mut egui::Ui, changed: &mut bool) {
        section(ui, "Color filter", "Colour-vision correction or simulation.");
        let idx = self.selected;
        let filter_ok = self.status.filter;
        let gfx = &self.gfx;
        let p = &mut self.settings.profiles[idx];
        card(ui, 20, |ui| {
            if let Some(m) = segmented(ui, "filter", &FILTERS, p.colorblind_mode) { p.colorblind_mode = m; *changed = true; }
            ui.add_space(S3);
            label(ui, FILTER_HELP[p.colorblind_mode.min(4)], regular(12.5), muted());
            ui.add_space(S5);
            let on = p.colorblind_mode != 0;
            let typed = on && p.colorblind_mode != 4;
            let t_on = anim(ui.ctx(), Id::new("filter-on"), on, 0.2);
            let t_typed = anim(ui.ctx(), Id::new("filter-typed"), typed, 0.2);
            columns(ui, 2, S6, |ui, col| {
                ui.scope(|ui| {
                    ui.set_opacity(0.4 + 0.6 * t_typed);
                    if col == 0 {
                        ui.horizontal(|ui| {
                            ui.set_min_height(20.0);
                            caption(ui, "MODE");
                        });
                        ui.add_space(S2);
                        ui.add_enabled_ui(typed, |ui| {
                            if let Some(m) = segmented(ui, "cb-mode", &MODES, p.colorblind_simulate as usize) { p.colorblind_simulate = m == 1; *changed = true; }
                        });
                        ui.add_space(S2);
                        label(ui, MODE_HELP[p.colorblind_simulate as usize], regular(12.0), muted());
                    } else {
                        ui.horizontal(|ui| {
                            ui.set_min_height(20.0);
                            caption(ui, "SEVERITY");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                label(ui, &format!("{}%", p.colorblind_severity), semi(13.0), accent_color());
                            });
                        });
                        ui.add_space(S2);
                        let spec = SliderSpec { min: 10.0, max: 100.0, step: 1.0, default: 100.0 };
                        if let Some(v) = slider(ui, gfx, "severity", p.colorblind_severity as f32, &spec, typed) {
                            p.colorblind_severity = v.round() as i32;
                            *changed = true;
                        }
                        ui.add_space(S1);
                        label(ui, &severity_name(p.colorblind_mode, p.colorblind_severity), regular(12.0), muted());
                    }
                });
            });
            ui.add_space(S5);
            ui.scope(|ui| {
                ui.set_opacity(0.4 + 0.6 * t_on);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = S4;
                    label(ui, "Strength", semi(13.5), text_color());
                    let value_w = 44.0;
                    let w = ui.available_width() - value_w - S4;
                    ui.allocate_ui_with_layout(Vec2::new(w, 26.0), Layout::left_to_right(Align::Center), |ui| {
                        let spec = SliderSpec { min: 0.0, max: 100.0, step: 1.0, default: 100.0 };
                        if let Some(v) = slider(ui, gfx, "strength", p.colorblind_strength as f32, &spec, on) {
                            p.colorblind_strength = v.round() as i32;
                            *changed = true;
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        label(ui, &format!("{}%", p.colorblind_strength), semi(13.5), accent_color());
                    });
                });
            });
            if !filter_ok {
                ui.add_space(S2);
                label(ui, "Windows screen filters aren't available on this PC.", regular(12.0), WARN);
            }
        });
    }

    // ------------------------------------------------------------------ Settings tab

    fn settings_tab(&mut self, ui: &mut egui::Ui, changed: &mut bool) {
        let ctx = ui.ctx().clone();
        Self::page_title(ui, "SETTINGS", "App settings", "");
        ui.add_space(S6);

        // ---- App colours
        section(ui, "App colours", "Choose the colour theme for GPlus.");
        ui.add_space(S2);
        card(ui, 8, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (index, theme) in ACCENT_THEMES.iter().enumerate() {
                    let (rect, response) = ui.allocate_exact_size(Vec2::new(104.0, 52.0), Sense::click());
                    let selected = self.settings.accent_theme as usize == index;
                    ui.painter().rect_filled(rect, CornerRadius::same(8), surface_hi());
                    let swatch = Rect::from_min_size(rect.min + Vec2::splat(8.0), Vec2::new(24.0, rect.height() - 16.0));
                    ui.painter().rect_filled(swatch, CornerRadius::same(5), theme.color);
                    ui.painter().text(Pos2::new(swatch.right() + 8.0, rect.center().y), Align2::LEFT_CENTER, theme.name, semi(12.5), text_color());
                    let outline = if selected { theme.color } else { border() };
                    ui.painter().rect_stroke(rect, CornerRadius::same(8), Stroke::new(if selected { 1.5 } else { 1.0_f32 }, outline), StrokeKind::Inside);
                    if response.clicked() && !selected {
                        self.settings.accent_theme = index as u8;
                        fade_to_accent_theme(&ctx, index as u8);
                        *changed = true;
                    }
                    response.on_hover_cursor(CursorIcon::PointingHand);
                }
            });
        });

        // ---- Monitors
        ui.add_space(S7);
        ui.horizontal(|ui| {
            ui.set_min_height(CONTROL_H);
            label(ui, "Monitors", semi(15.0), text_color());
            ui.add_space(S1);
            label(ui, "Choose which displays get gamma, brightness and NVIDIA vibrance.", regular(12.5), muted());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, &self.gfx, "mon-refresh", "Refresh", None, Kind::Ghost, 0.0, true).clicked() {
                    self.monitors = shell::list_monitors();
                }
            });
        });
        ui.add_space(S3);
        let gfx = &self.gfx;
        let monitors = self.monitors.clone();
        let off = &mut self.settings.monitors_off;
        card(ui, 8, |ui| {
            if monitors.is_empty() {
                ui.add_space(S3);
                label(ui, "  No displays found. Click Refresh.", regular(13.0), muted());
                ui.add_space(S3);
            }
            for (k, m) in monitors.iter().enumerate() {
                if k > 0 { divider(ui); }
                let mut on = !off.iter().any(|d| d.eq_ignore_ascii_case(&m.device));
                let mut desc = format!("Display {} · {} × {}", m.number, m.width, m.height);
                if m.primary { desc.push_str(" · Primary"); }
                if switch_row(ui, gfx, &format!("mon-{}", m.device), &mut on, &m.name, &desc, true) {
                    off.retain(|d| !d.eq_ignore_ascii_case(&m.device));
                    if !on { off.push(m.device.clone()); }
                    *changed = true;
                }
            }
        });
        ui.add_space(S2);
        label(ui, "Colour filters (and vibrance on non-NVIDIA cards) are applied by Windows to every display.", regular(12.0), faint());

        // ---- Startup & tray
        ui.add_space(S7);
        section(ui, "Startup & tray", "How GPlus starts and closes.");
        let tray_ok = self.tray_ready();
        let mut autostart = self.autostart;
        let mut autostart_clicked = false;
        card(ui, 8, |ui| {
            let mut close_to_tray = self.settings.close_to_tray;
            let desc = if tray_ok { "Profiles keep switching in the background. Quit from the tray icon." } else { "The system tray isn't available right now." };
            if switch_row(ui, gfx, "close-tray", &mut close_to_tray, "Close button sends it to the tray", desc, tray_ok) {
                self.settings.close_to_tray = close_to_tray;
                *changed = true;
            }
            divider(ui);
            let mut start_min = self.settings.start_minimized;
            if switch_row(ui, gfx, "start-min", &mut start_min, "Start minimized to the tray", "Opens quietly in the background.", tray_ok) {
                self.settings.start_minimized = start_min;
                *changed = true;
            }
            divider(ui);
            if switch_row(ui, gfx, "autostart", &mut autostart, "Launch when Windows starts", "Starts in the tray when you sign in.", true) {
                autostart_clicked = true;
            }
        });
        if autostart_clicked {
            if shell::set_autostart(autostart) { self.autostart = autostart; } else { self.autostart = shell::autostart_enabled(); }
        }

        // ---- Automation & performance
        ui.add_space(S7);
        self.automation(ui);

        // ---- About
        ui.add_space(S7);
        section(ui, "About", "");
        card(ui, 20, |ui| {
            ui.horizontal(|ui| {
                let ls = self.logo.size_vec2();
                let (r, _) = ui.allocate_exact_size(Vec2::new(28.0 * ls.x / ls.y, 28.0), Sense::hover());
                ui.painter().image(self.logo.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                ui.add_space(S2);
                ui.vertical(|ui| {
                    label(ui, &format!("{APP_TITLE} Version {VERSION}"), semi(14.0), text_color());
                    label(ui, "Per-game colour profiles for Windows 11", regular(12.0), muted());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, &self.gfx, "quit", "Quit", None, Kind::Danger, 0.0, true)
                        .on_hover_text("Exit completely and restore your normal colours").clicked()
                    {
                        shell::request_exit();
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                });
            });
        });
    }

    // ------------------------------------------------------------------ Visualize tab

    fn visualize_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let idx = self.selected;
        let profile = self.settings.profiles[idx].clone();
        let name = if profile.name.trim().is_empty() { "Untitled".to_string() } else { profile.name.clone() };
        Self::page_title(ui, "VISUALIZE", "Before & after", &format!("Showing what “{name}” does. Pick another profile in the sidebar to compare."));
        ui.add_space(S4);
        egui::Frame::new().fill(alpha(accent_color(), 0.07)).stroke(Stroke::new(1.0_f32, alpha(accent_color(), 0.3)))
            .corner_radius(CornerRadius::same(RADIUS_SM)).inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(egui::RichText::new("Screen recorders can't capture gamma or vibrance changes. Record this tab to show the difference in videos.")
                    .font(semi(12.5)).color(text_color())).wrap());
                ui.add(egui::Label::new(egui::RichText::new("Your real screen stays neutral while this tab is open, so the comparison is accurate.")
                    .font(regular(12.0)).color(muted())).wrap());
            });
        ui.add_space(S5);

        // ---- Controls
        let mut pick_shot = false;
        let mut new_source = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = S4;
            let w = ui.available_width();
            let src_w = (w * 0.6).min(420.0);
            ui.allocate_ui_with_layout(Vec2::new(src_w, 40.0), Layout::left_to_right(Align::Center), |ui| {
                if let Some(s) = segmented(ui, "viz-src", &["Test scene", "Tarkov art", "Screenshot"], self.viz.source) { new_source = Some(s); }
            });
            ui.allocate_ui_with_layout(Vec2::new((w - src_w - S4).min(240.0), 40.0), Layout::left_to_right(Align::Center), |ui| {
                if let Some(v) = segmented(ui, "viz-view", &["Split", "Side by side"], self.viz.view) { self.viz.view = v; }
            });
        });
        if let Some(s) = new_source {
            if s == 2 { pick_shot = true; } else { self.viz.source = s; self.viz.error = None; }
        }
        if self.viz.source == 2 && self.viz.shot.is_some() {
            ui.add_space(S2);
            ui.horizontal(|ui| {
                ui.set_min_height(CONTROL_H);
                label(ui, &format!("Screenshot: {}", self.viz.shot_name), regular(12.0), muted());
                if button(ui, &self.gfx, "viz-change", "Change…", None, Kind::Ghost, 0.0, true).clicked() { pick_shot = true; }
            });
        }
        if let Some(err) = &self.viz.error {
            ui.add_space(S2);
            label(ui, err, regular(12.0), WARN);
        }
        if pick_shot { self.pick_screenshot(); }
        ui.add_space(S4);

        // ---- Source + textures (rebuilt only when something changed)
        let src_ref: &preview::Source = match self.viz.source {
            1 => self.viz.art.get_or_insert_with(|| preview::from_png_bytes(include_bytes!("../assets/tarkov-banner.png")).unwrap_or_else(preview::test_scene)),
            2 if self.viz.shot.is_some() => self.viz.shot.as_ref().unwrap_or_else(|| unreachable!()),
            _ => { self.viz.source = 0; self.viz.scene.get_or_insert_with(preview::test_scene) }
        };
        let (sw, sh) = (src_ref.w as f32, src_ref.h as f32);
        let before_key = format!("{}:{}", self.viz.source, self.viz.shot_gen);
        let after_key = format!("{before_key}|{:.3}|{}|{}|{}|{}|{}|{}|{}|{}|{}", profile.gamma, profile.brightness, profile.contrast, profile.vibrance,
            profile.hue, profile.sharpen, profile.colorblind_mode, profile.colorblind_strength, profile.colorblind_simulate, profile.colorblind_severity);
        if self.viz.before.is_none() || self.viz.before_key != before_key {
            self.viz.before = Some(ctx.load_texture("viz-before", src_ref.to_image(), egui::TextureOptions::LINEAR));
            self.viz.before_key = before_key;
        }
        if self.viz.after.is_none() || self.viz.after_key != after_key {
            let img = preview::render(src_ref, &profile);
            match &mut self.viz.after {
                Some(t) if t.size() == img.size => t.set(img, egui::TextureOptions::LINEAR),
                slot => *slot = Some(ctx.load_texture("viz-after", img, egui::TextureOptions::LINEAR)),
            }
            self.viz.after_key = after_key;
        }
        let (Some(before), Some(after)) = (self.viz.before.clone(), self.viz.after.clone()) else { return };

        // ---- Image
        let avail = ui.available_width();
        let max_h = 560.0;
        let mut w = avail;
        if w * sh / sw > max_h { w = max_h * sw / sh; }
        let h = w * sh / sw;
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        if self.viz.view == 0 {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click_and_drag());
            let id = Id::new("viz-split");
            if (resp.dragged() || resp.clicked()) && resp.interact_pointer_pos().is_some() {
                let x = resp.interact_pointer_pos().map(|p| p.x).unwrap_or(rect.center().x);
                self.viz.split = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            }
            let split = if resp.dragged() { ease_snap(&ctx, id, self.viz.split); self.viz.split } else { ease(&ctx, id, self.viz.split, 0.3) };
            let painter = ui.painter();
            painter.image(after.id(), rect, uv, Color32::WHITE);
            let cut = rect.left() + rect.width() * split;
            let left = Rect::from_min_max(rect.min, Pos2::new(cut, rect.bottom()));
            painter.with_clip_rect(left).image(before.id(), rect, uv, Color32::WHITE);
            painter.rect_stroke(rect, CornerRadius::same(RADIUS_SM), Stroke::new(1.0_f32, border()), StrokeKind::Inside);
            // Divider + handle
            let hover = anim(&ctx, id.with("h"), resp.hovered() || resp.dragged(), 0.14);
            painter.line_segment([Pos2::new(cut, rect.top()), Pos2::new(cut, rect.bottom())], Stroke::new(2.0_f32, Color32::WHITE));
            let c = Pos2::new(cut, rect.center().y);
            painter.circle_filled(c, 16.0 + 2.0 * hover, Color32::WHITE);
            painter.circle_stroke(c, 16.0 + 2.0 * hover, Stroke::new(2.0_f32, accent_color()));
            for dir in [-1.0f32, 1.0] {
                let tip = c + Vec2::new(8.0 * dir, 0.0);
                painter.add(egui::Shape::convex_polygon(vec![tip, tip + Vec2::new(-5.0 * dir, -5.0), tip + Vec2::new(-5.0 * dir, 5.0)], accent_deep_color(), Stroke::NONE));
            }
            image_tag(ui, Pos2::new(rect.left() + S3, rect.top() + S3), Align2::LEFT_TOP, "BEFORE", (cut - rect.left() - S6).max(0.0));
            image_tag(ui, Pos2::new(rect.right() - S3, rect.top() + S3), Align2::RIGHT_TOP, "AFTER", (rect.right() - cut - S6).max(0.0));
            if self.viz.source == 0 { scene_labels(ui, rect); }
            if resp.hovered() || resp.dragged() { ctx.set_cursor_icon(CursorIcon::ResizeHorizontal); }
        } else {
            let gap = S3;
            let w2 = ((w - gap) / 2.0).floor();
            let h2 = w2 * sh / sw;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (tex, tag) in [(&before, "BEFORE"), (&after, "AFTER")] {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w2, h2), Sense::hover());
                    ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
                    ui.painter().rect_stroke(rect, CornerRadius::same(RADIUS_SM), Stroke::new(1.0_f32, border()), StrokeKind::Inside);
                    image_tag(ui, Pos2::new(rect.left() + S3, rect.top() + S3), Align2::LEFT_TOP, tag, w2);
                }
            });
        }
        ui.add_space(S2);
        label(ui, if self.viz.view == 0 { "Drag the handle to compare. Tip: screenshots don't include gamma either, so load one from your game." }
            else { "Left: original. Right: with this profile." }, regular(12.0), faint());

        // ---- Curve + colour check
        ui.add_space(S7);
        columns(ui, 2, S3, |ui, col| {
            if col == 0 {
                card(ui, 18, |ui| {
                    label(ui, "Tone curve", semi(14.0), text_color());
                    label(ui, "How each brightness level is changed (dashed = unchanged).", regular(12.0), muted());
                    ui.add_space(S3);
                    tone_curve(ui, &profile);
                });
            } else {
                card(ui, 18, |ui| {
                    label(ui, "Colour check", semi(14.0), text_color());
                    label(ui, "Each tile: original on the left, profile on the right.", regular(12.0), muted());
                    ui.add_space(S3);
                    colour_check(ui, &profile);
                });
            }
        });
    }

    fn pick_screenshot(&mut self) {
        #[cfg(windows)]
        {
            let Some(path) = rfd::FileDialog::new().set_title("Choose a screenshot").add_filter("Images", &["png", "jpg", "jpeg"]).pick_file() else { return };
            match preview::load_file(&path) {
                Some(src) => {
                    self.viz.shot = Some(src);
                    self.viz.shot_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.viz.shot_gen += 1;
                    self.viz.source = 2;
                    self.viz.error = None;
                }
                None => self.viz.error = Some("That image couldn't be opened. Use a PNG or JPEG screenshot.".into()),
            }
        }
        #[cfg(not(windows))]
        {
            if let Ok(p) = std::env::var("GB_TEST_SHOT") {
                if let Some(src) = preview::load_file(std::path::Path::new(&p)) {
                    self.viz.shot = Some(src);
                    self.viz.shot_name = "test.png".into();
                    self.viz.shot_gen += 1;
                    self.viz.source = 2;
                }
            }
        }
    }

    fn automation(&mut self, ui: &mut egui::Ui) {
        section(ui, "Automation & performance", "How the app keeps out of your way.");
        let fg = if self.status.foreground.is_empty() { "—".to_string() } else { self.status.foreground.clone() };
        let watching = self.settings.auto_switch;
        let active_name = self.settings.profiles.get(self.status.active).map(|p| p.name.clone()).unwrap_or_default();
        let blocks: [(&str, String, String); 3] = [
            ("FOCUSED APP", fg, format!("Profile: {active_name}")),
            ("SWITCHING", if watching { "Instant".into() } else { "Paused".into() },
                if watching { "Event-driven, no polling".into() } else { "Turn on Auto-switch to resume".into() }),
            ("IN THE BACKGROUND", "Efficiency mode".into(),
                if self.sched.off_core0 { "Low priority · kept off core 0".into() } else { "Low priority · EcoQoS".into() }),
        ];
        card(ui, 20, |ui| {
            columns(ui, 3, S5, |ui, i| {
                let (cap, value, sub) = &blocks[i];
                caption(ui, cap);
                ui.add_space(6.0);
                let color = if i == 1 && !watching { muted() } else { text_color() };
                label(ui, value, semi(15.0), color);
                ui.add_space(2.0);
                label(ui, sub, regular(12.0), muted());
            });
        });
    }

    // ------------------------------------------------------------------ modals

    fn remove_modal(&mut self, ctx: &egui::Context) {
        let open = self.confirm_remove;
        let name = self.remove_name.clone();
        let gfx = &self.gfx;
        let mut result = None;
        modal(ctx, "remove", open, 400.0, |ui| {
            label(ui, "Remove profile?", semi(17.0), text_color());
            ui.add_space(S2);
            ui.add(egui::Label::new(egui::RichText::new(format!("“{name}” and its picture settings will be deleted. This can't be undone."))
                .font(regular(13.0)).color(muted())).wrap());
            ui.add_space(S5);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = S2;
                if button(ui, gfx, "rm-yes", "Remove", Some(Icon::Trash), Kind::Danger, 0.0, open).clicked() { result = Some(true); }
                if button(ui, gfx, "rm-no", "Cancel", None, Kind::Ghost, 0.0, open).clicked() { result = Some(false); }
            });
        });
        match result {
            Some(true) => { self.confirm_remove = false; self.remove_selected(ctx); }
            Some(false) => self.confirm_remove = false,
            None => {}
        }
    }

    fn picker_modal(&mut self, ctx: &egui::Context) {
        let open = self.picker_open;
        let gfx = &self.gfx;
        let Some(picker) = self.picker.as_mut() else { return };
        let mut chosen: Option<String> = None;
        let mut cancel = false;
        let visible = modal(ctx, "picker", open, 480.0, |ui| {
            label(ui, "Pick a running game", semi(17.0), text_color());
            ui.add_space(S1);
            label(ui, "Start the game first, then choose it from this list.", regular(12.5), muted());
            ui.add_space(S4);
            let w = ui.available_width();
            let search = text_field(ui, "picker-search", &mut picker.query, "Search apps…", w);
            if open && picker.focus_pending { search.request_focus(); picker.focus_pending = false; }
            ui.add_space(S3);
            let q = picker.query.to_lowercase();
            let items: Vec<&(String, String)> = picker.items.iter()
                .filter(|(e, t)| q.is_empty() || e.to_lowercase().contains(&q) || t.to_lowercase().contains(&q))
                .collect();
            egui::Frame::new().fill(field()).stroke(Stroke::new(1.0_f32, border())).corner_radius(CornerRadius::same(RADIUS_SM))
                .inner_margin(Margin::same(6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical().id_salt("picker-list").drag_to_scroll(false).min_scrolled_height(280.0).max_height(280.0)
                        .auto_shrink([false, false]).show(ui, |ui| {
                        if items.is_empty() {
                            ui.add_space(S6);
                            ui.vertical_centered(|ui| { label(ui, "No matching apps", regular(13.0), faint()); });
                        }
                        for (k, (exe, title)) in items.iter().enumerate() {
                            let w = ui.available_width();
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::click());
                            let h = anim(ui.ctx(), Id::new(("pick", exe.as_str())), resp.hovered(), 0.12);
                            if h > 0.0 { ui.painter().rect_filled(rect, CornerRadius::same(8), alpha(surface_hi(), h)); }
                            paint_text(ui, Pos2::new(rect.left() + S3, rect.center().y - 8.0), Align2::LEFT_CENTER, exe, semi(13.0), text_color(), w - 2.0 * S3);
                            paint_text(ui, Pos2::new(rect.left() + S3, rect.center().y + 10.0), Align2::LEFT_CENTER, title, regular(11.5), faint(), w - 2.0 * S3);
                            if resp.clicked() && open { chosen = Some(exe.clone()); }
                            resp.on_hover_cursor(CursorIcon::PointingHand);
                            if k + 1 < items.len() { ui.add_space(2.0 - ui.spacing().item_spacing.y); }
                        }
                    });
                });
            ui.add_space(S4);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, gfx, "pick-cancel", "Cancel", None, Kind::Ghost, 0.0, open).clicked() { cancel = true; }
            });
        });
        if let Some(exe) = chosen { self.picker_open = false; self.link_exe(exe); }
        if cancel { self.picker_open = false; }
        if !visible && !self.picker_open { self.picker = None; }
    }

    fn discovery_modal(&mut self, ctx: &egui::Context) {
        let shown = ctx.animate_bool_with_time_and_easing(Id::new(("modal", "discover-games")), self.discovery_open, 0.2, egui::emath::easing::cubic_out);
        if shown <= 0.0 && !self.discovery_open {
            if self.discovery_rx.is_none() { self.release_discovery(); }
            return;
        }
        if !self.discovery_open { return; }
        let open = self.discovery_open;
        let gfx = &self.gfx;
        let games = self.discovery_games.clone();
        let banners = self.profile_banners.clone();
        let existing: HashSet<String> = self.settings.profiles.iter().map(|p| p.exe.to_ascii_lowercase()).collect();
        let mut add = Vec::new();
        let mut close = false;
        let mut rescan = false;
        let mut all = false;
        modal(ctx, "discover-games", open, 620.0, |ui| {
            label(ui, "Find your installed games", semi(18.0), text_color());
            ui.add_space(S1);
            label(ui, "Scan Steam and Epic Games for installed games and their artwork.", regular(13.0), muted());
            ui.add_space(S4);
            if self.discovery_loading {
                ui.vertical_centered(|ui| label(ui, "Looking through game libraries and artwork…", regular(13.0), muted()));
                ui.add_space(S5);
            } else if games.is_empty() {
                ui.vertical_centered(|ui| label(ui, "No installed games found. Make sure Steam or Epic Games Launcher is installed.", regular(13.0), muted()));
                ui.add_space(S5);
            } else {
                let available = games.iter().filter(|g| !existing.contains(&g.exe.to_ascii_lowercase())).count();
                label(ui, &format!("{} installed game{} found · {available} ready to add", games.len(), if games.len() == 1 { "" } else { "s" }), semi(13.0), text_color());
                ui.add_space(S2);
                egui::Frame::new().fill(field()).stroke(Stroke::new(1.0_f32, border())).corner_radius(CornerRadius::same(RADIUS_SM))
                    .inner_margin(Margin::same(6)).show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt("discovered-games").drag_to_scroll(false).max_height(330.0)
                            .auto_shrink([false, false]).show(ui, |ui| {
                                for (index, game) in games.iter().enumerate() {
                                    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::hover());
                                    if index % 2 == 1 { ui.painter().rect_filled(row, CornerRadius::same(7), alpha(surface(), 0.5)); }
                                    let art = Rect::from_min_size(row.min + Vec2::new(6.0, 5.0), Vec2::splat(52.0));
                                    if let Some(tex) = game.banner.as_ref().and_then(|p| banners.get(p)) {
                                        egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), art.size()))
                                            .corner_radius(CornerRadius::same(7)).paint_at(ui, art);
                                    } else {
                                        ui.painter().rect_filled(art, CornerRadius::same(7), surface_hi());
                                        let initial = game.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
                                        ui.painter().text(art.center(), Align2::CENTER_CENTER, initial, semi(16.0), text_color());
                                    }
                                    let text_x = art.right() + 10.0;
                                    let button_w = 78.0;
                                    paint_text(ui, Pos2::new(text_x, row.center().y - 9.0), Align2::LEFT_CENTER, &game.name, semi(13.5), text_color(), row.right() - text_x - button_w - 20.0);
                                    paint_text(ui, Pos2::new(text_x, row.center().y + 11.0), Align2::LEFT_CENTER, &format!("{} · {}", game.store, game.exe), regular(11.5), faint(), row.right() - text_x - button_w - 20.0);
                                    let added = existing.contains(&game.exe.to_ascii_lowercase());
                                    let rect = Rect::from_center_size(Pos2::new(row.right() - 44.0, row.center().y), Vec2::new(button_w, 32.0));
                                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
                                        if button(ui, gfx, &format!("add-found-{index}"), if added { "Added" } else { "Add" },
                                            if added { None } else { Some(Icon::Plus) }, if added { Kind::Ghost } else { Kind::Primary }, button_w, !added).clicked() && !added {
                                            add.push(game.exe.clone());
                                        }
                                    });
                                }
                            });
                    });
            }
            ui.add_space(S3);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, gfx, "discover-close", "Close", None, Kind::Ghost, 0.0, true).clicked() { close = true; }
                if !self.discovery_loading && button(ui, gfx, "discover-rescan", "Scan again", Some(Icon::List), Kind::Ghost, 0.0, true).clicked() { rescan = true; }
                if !self.discovery_loading && !games.is_empty() {
                    let count = games.iter().filter(|g| !existing.contains(&g.exe.to_ascii_lowercase())).count();
                    if button(ui, gfx, "discover-add-all", &format!("Add all ({count})"), Some(Icon::Plus), Kind::Primary, 0.0, count > 0).clicked() { all = true; }
                }
            });
        });
        if close { self.discovery_open = false; }
        if rescan { self.start_game_scan(); }
        if all { add.extend(games.iter().filter(|g| !existing.contains(&g.exe.to_ascii_lowercase())).map(|g| g.exe.clone())); }
        if !add.is_empty() { self.add_discovered(ctx, &add); }
    }
}

// ============================================================================ free helpers

/// Small dark pill on top of the preview image.
fn image_tag(ui: &egui::Ui, pos: Pos2, anchor: Align2, text: &str, room: f32) {
    let g = elided(ui, text, semi(11.0), Color32::WHITE, 200.0);
    let size = g.size() + Vec2::new(16.0, 8.0);
    if room < size.x { return; }
    let rect = anchor.anchor_size(pos, size);
    ui.painter().rect_filled(rect, CornerRadius::same(255), alpha(mix(bg(), Color32::BLACK, 0.35), 0.75));
    ui.painter().galley(rect.center() - g.size() / 2.0, g, Color32::WHITE);
}

fn scene_labels(ui: &egui::Ui, rect: Rect) {
    for (fx, fy, text) in preview::SCENE_LABELS {
        let pos = Pos2::new(rect.left() + rect.width() * fx, rect.top() + rect.height() * fy);
        let g = elided(ui, text, regular(11.0), alpha(Color32::WHITE, 0.85), 200.0);
        ui.painter().galley(pos, g, Color32::WHITE);
    }
}

/// Input→output plot of the profile's tone curve with a soft fill under it.
fn tone_curve(ui: &mut egui::Ui, p: &Profile) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 190.0), Sense::hover());
    let plot = rect.shrink2(Vec2::new(4.0, 6.0));
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(RADIUS_SM), field());
    for k in 1..4 {
        let f = k as f32 / 4.0;
        let x = plot.left() + plot.width() * f;
        let y = plot.bottom() - plot.height() * f;
        painter.line_segment([Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())], Stroke::new(1.0_f32, alpha(border(), 0.7)));
        painter.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], Stroke::new(1.0_f32, alpha(border(), 0.7)));
    }
    // Identity (dashed)
    let dashes = egui::Shape::dashed_line(&[plot.left_bottom(), plot.right_top()], Stroke::new(1.0_f32, faint()), 5.0, 4.0);
    painter.extend(dashes);
    let ramp = engine::build_ramp(p.gamma, p.brightness, p.contrast);
    let pts: Vec<Pos2> = (0..=64).map(|k| {
        let i = (k * 255 / 64).min(255);
        let out = ramp[i] as f32 / 65535.0;
        Pos2::new(plot.left() + plot.width() * (i as f32 / 255.0), plot.bottom() - plot.height() * out)
    }).collect();
    // Fill: a triangle strip down to the baseline.
    let mut mesh = egui::Mesh::default();
    for (k, pt) in pts.iter().enumerate() {
        mesh.colored_vertex(*pt, alpha(accent_color(), 0.22));
        mesh.colored_vertex(Pos2::new(pt.x, plot.bottom()), alpha(accent_color(), 0.02));
        if k > 0 {
            let b = (k as u32) * 2;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.add(egui::Shape::line(pts, Stroke::new(2.5_f32, accent_color())));
    painter.text(plot.left_top() + Vec2::new(6.0, 4.0), Align2::LEFT_TOP, "OUTPUT", semi(10.5), faint());
    painter.text(plot.right_bottom() - Vec2::new(6.0, 4.0), Align2::RIGHT_BOTTOM, "INPUT", semi(10.5), faint());
    let dark_in = 0.2f32;
    let dark_out = ramp[(dark_in * 255.0) as usize] as f32 / 65535.0;
    ui.add_space(S2);
    label(ui, &format!("Dark tones at {:.0}% come out at {:.0}%", dark_in * 100.0, dark_out * 100.0), regular(12.0), muted());
}

/// Grid of colour tiles: original | processed.
fn colour_check(ui: &mut egui::Ui, p: &Profile) {
    let cols = 4usize;
    let w = ui.available_width();
    let gap = S2;
    let tile_w = ((w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let tile_h = 30.0;
    let row_h = tile_h + 18.0;
    let rows = preview::SWATCHES.len().div_ceil(cols);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, rows as f32 * row_h + (rows as f32 - 1.0) * gap + 4.0), Sense::hover());
    for (k, (c, name)) in preview::SWATCHES.iter().enumerate() {
        let x = rect.left() + (k % cols) as f32 * (tile_w + gap);
        let y = rect.top() + (k / cols) as f32 * (row_h + gap);
        let tile = Rect::from_min_size(Pos2::new(x, y), Vec2::new(tile_w, tile_h));
        let half = Rect::from_min_size(tile.min, Vec2::new(tile_w / 2.0, tile_h));
        let painter = ui.painter();
        painter.rect_filled(tile, CornerRadius::same(6), preview::process_color(*c, p));
        painter.rect_filled(half, CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, Color32::from_rgb(c[0], c[1], c[2]));
        painter.rect_stroke(tile, CornerRadius::same(6), Stroke::new(1.0_f32, alpha(border_hi(), 0.8)), StrokeKind::Inside);
        paint_text(ui, Pos2::new(x, tile.bottom() + 9.0), Align2::LEFT_CENTER, name, regular(11.0), muted(), tile_w);
    }
}

fn severity_name(mode: usize, severity: i32) -> String {
    let stem = match mode {
        1 => "Prot", 2 => "Deuter", 3 => "Trit",
        4 => return "Monochrome ignores severity.".into(),
        _ => return "Pick a type above to adjust severity.".into(),
    };
    if severity >= 100 { format!("{stem}anopia · full colour-blindness") }
    else if severity >= 60 { format!("{stem}anomaly · strong") }
    else { format!("{stem}anomaly · mild") }
}

fn is_tarkov(p: &Profile) -> bool {
    p.name.to_ascii_lowercase().contains("tarkov") || p.exe.to_ascii_lowercase().contains("tarkov")
}

fn avatar_color(name: &str) -> Color32 {
    const HUES: [Color32; 6] = [
        Color32::from_rgb(172, 116, 255), Color32::from_rgb(98, 160, 255), Color32::from_rgb(98, 214, 164),
        Color32::from_rgb(255, 150, 110), Color32::from_rgb(255, 110, 170), Color32::from_rgb(240, 200, 90),
    ];
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    HUES[h as usize % HUES.len()]
}

/// Animated modal: backdrop fades, card fades and rises. Returns whether anything is still visible.
fn modal(ctx: &egui::Context, id: &str, open: bool, width: f32, content: impl FnOnce(&mut egui::Ui)) -> bool {
    let t = ctx.animate_bool_with_time_and_easing(Id::new(("modal", id)), open, 0.2, egui::emath::easing::cubic_out);
    if t <= 0.0 { return false; }
    let screen = ctx.screen_rect();
    egui::Area::new(Id::new(("modal-bg", id))).order(Order::Middle).fixed_pos(screen.min).interactable(open)
        .show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, CornerRadius::ZERO, alpha(mix(bg(), Color32::BLACK, 0.6), 0.72 * t));
        });
    let area = egui::Area::new(Id::new(("modal-card", id))).order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::new(0.0, (1.0 - t) * 16.0)).interactable(open);
    if open { ctx.memory_mut(|m| m.set_modal_layer(area.layer())); }
    area.show(ctx, |ui| {
        ui.set_opacity(t);
        egui::Frame::new().fill(surface()).stroke(Stroke::new(1.0_f32, border_hi())).corner_radius(CornerRadius::same(16))
            .inner_margin(Margin::same(24))
            .shadow(egui::Shadow { offset: [0, 12], blur: 40, spread: 0, color: alpha(Color32::BLACK, 0.55 * t) })
            .show(ui, |ui| {
                ui.set_width(width - 48.0);
                content(ui);
            });
    });
    true
}

/// Invisible edge strips so the borderless window can still be resized.
fn resize_grips(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as D;
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) { return; }
    let s = ctx.screen_rect();
    let (e, c) = (5.0, 12.0);
    let zones = [
        (Rect::from_min_max(Pos2::new(s.left() + c, s.top()), Pos2::new(s.right() - c, s.top() + e)), D::North, CursorIcon::ResizeVertical),
        (Rect::from_min_max(Pos2::new(s.left() + c, s.bottom() - e), Pos2::new(s.right() - c, s.bottom())), D::South, CursorIcon::ResizeVertical),
        (Rect::from_min_max(Pos2::new(s.left(), s.top() + c), Pos2::new(s.left() + e, s.bottom() - c)), D::West, CursorIcon::ResizeHorizontal),
        (Rect::from_min_max(Pos2::new(s.right() - e, s.top() + c), Pos2::new(s.right(), s.bottom() - c)), D::East, CursorIcon::ResizeHorizontal),
        (Rect::from_min_size(s.left_top(), Vec2::splat(c)), D::NorthWest, CursorIcon::ResizeNwSe),
        (Rect::from_min_size(Pos2::new(s.right() - c, s.top()), Vec2::splat(c)), D::NorthEast, CursorIcon::ResizeNeSw),
        (Rect::from_min_size(Pos2::new(s.left(), s.bottom() - c), Vec2::splat(c)), D::SouthWest, CursorIcon::ResizeNeSw),
        (Rect::from_min_size(Pos2::new(s.right() - c, s.bottom() - c), Vec2::splat(c)), D::SouthEast, CursorIcon::ResizeNwSe),
    ];
    for (k, (rect, dir, cursor)) in zones.into_iter().enumerate() {
        egui::Area::new(Id::new(("grip", k))).order(Order::Foreground).fixed_pos(rect.min).show(ctx, |ui| {
            let (_, r) = ui.allocate_exact_size(rect.size(), Sense::drag());
            if r.hovered() || r.dragged() { ctx.set_cursor_icon(cursor); }
            // Hand the resize to Windows on the press itself. Waiting for egui to recognise a
            // drag (a few pixels of movement) made the edge jump to catch up with the cursor.
            if r.hovered() && ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
            }
        });
    }
}

/// The thin DWM border around the borderless window, tinted to the current theme.
fn window_border_rgb() -> [u8; 3] {
    let c = mix(border(), border_hi(), 0.2);
    [c.r(), c.g(), c.b()]
}

fn decode_png(bytes: &[u8]) -> egui::ColorImage {
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
        }
        Err(_) => egui::ColorImage::new([1, 1], Color32::TRANSPARENT),
    }
}

/// Decodes the logo once: returns a small cropped UI texture and the 256 px window icon.
fn logo_assets() -> (egui::ColorImage, egui::IconData) {
    let Ok(img) = image::load_from_memory(include_bytes!("../assets/logo.png")) else {
        return (egui::ColorImage::new([1, 1], Color32::TRANSPARENT), egui::IconData::default());
    };
    let rgba = img.to_rgba8();
    // Crop to the visible pixels so the mark isn't swimming in padding.
    let (w, h) = rgba.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, px) in rgba.enumerate_pixels() {
        if px[3] > 8 { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); }
    }
    let cropped = if x1 > x0 && y1 > y0 { image::imageops::crop_imm(&rgba, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image() } else { rgba };
    let (cw, ch) = cropped.dimensions();
    let small_h = 64u32;
    let small_w = ((cw as u64 * small_h as u64) / ch as u64).max(1) as u32;
    let small = image::imageops::resize(&cropped, small_w, small_h, image::imageops::FilterType::Lanczos3);
    let ui_img = egui::ColorImage::from_rgba_unmultiplied([small_w as usize, small_h as usize], small.as_raw());
    let side = 256u32;
    let scale = side as f32 / cw.max(ch) as f32;
    let (iw, ih) = (((cw as f32 * scale) as u32).max(1), ((ch as f32 * scale) as u32).max(1));
    let resized = image::imageops::resize(&cropped, iw, ih, image::imageops::FilterType::Lanczos3);
    let mut square = image::RgbaImage::from_pixel(side, side, image::Rgba([0, 0, 0, 0]));
    image::imageops::overlay(&mut square, &resized, ((side - iw) / 2) as i64, ((side - ih) / 2) as i64);
    (ui_img, egui::IconData { rgba: square.into_raw(), width: side, height: side })
}

fn main() -> eframe::Result<()> {
    if !sys::claim_single_instance(APP_TITLE) { return Ok(()); }
    let sched = sys::init_scheduling();
    let settings = load_settings();
    let launched_at_startup = std::env::args().any(|a| a.eq_ignore_ascii_case("--tray"));
    let start_hidden = launched_at_startup || settings.start_minimized;
    let (logo_small, icon) = logo_assets();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_TITLE)
            .with_inner_size([1160.0, 800.0])
            .with_min_inner_size([940.0, 640.0])
            .with_decorations(false)
            .with_resizable(true)
            .with_icon(icon),
        centered: true,
        vsync: true,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };
    eframe::run_native(APP_TITLE, options, Box::new(move |cc| Ok(Box::new(App::new(cc, settings, start_hidden, logo_small, sched)))))
}
