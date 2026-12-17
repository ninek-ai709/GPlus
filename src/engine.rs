#![allow(clippy::needless_range_loop)]
//! Colour engine. Runs on its own thread, sleeps until Windows reports a focus change
//! (or the UI changes a setting), applies only what changed, then goes back to sleep.

use crate::{shell, sys};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub exe: String,
    pub gamma: f32,
    pub brightness: i32,
    /// -50..50. 0 is neutral; applied through the display gamma ramp as an S-curve.
    #[serde(default)]
    pub contrast: i32,
    pub vibrance: i32,
    /// -180..180 degrees, applied by the Windows screen colour matrix.
    #[serde(default)]
    pub hue: i32,
    /// 0..100. NVIDIA driver image sharpening for this game (set in the driver's profile for the
    /// .exe, so it applies when the game starts); also previewed in Visualize.
    #[serde(default)]
    pub sharpen: i32,
    /// 0 off, 1 protan, 2 deutan, 3 tritan, 4 monochrome (achromatopsia)
    pub colorblind_mode: usize,
    pub colorblind_strength: i32,
    /// false = correct (daltonize), true = simulate how that vision type sees colour.
    #[serde(default)]
    pub colorblind_simulate: bool,
    /// 10..100: mild (-anomaly) to full (-opia).
    #[serde(default = "full_severity")]
    pub colorblind_severity: i32,
    /// Cached launcher artwork shown beside this profile.
    #[serde(default)]
    pub banner_path: Option<String>,
}

fn full_severity() -> i32 { 100 }

impl Profile {
    pub fn desktop() -> Self {
        Self { name: "Desktop (default)".into(), exe: String::new(), gamma: 1.0, brightness: 0, contrast: 0, vibrance: 50,
            hue: 0, sharpen: 0, colorblind_mode: 0, colorblind_strength: 100, colorblind_simulate: false,
            colorblind_severity: 100, banner_path: None }
    }
    pub fn tarkov() -> Self {
        Self { name: "Escape from Tarkov".into(), exe: "EscapeFromTarkov.exe".into(), gamma: 1.20, brightness: 5,
            vibrance: 70, ..Self::desktop() }
    }
    pub fn new_game() -> Self {
        Self { name: "New game".into(), ..Self::desktop() }
    }
    /// Unchanged picture (used while the Visualize tab is open so the in-app comparison is honest).
    pub fn neutral() -> Self { Self::desktop() }
    pub fn matches_exe(&self, exe: &str) -> bool {
        let e = self.exe.trim();
        !e.is_empty() && (e.eq_ignore_ascii_case(exe)
            || exe.len() == e.len() + 4 && exe[..e.len()].eq_ignore_ascii_case(e) && exe[e.len()..].eq_ignore_ascii_case(".exe"))
    }
}

/// What the UI hands to the engine.
#[derive(Clone)]
pub struct Request {
    pub profiles: Vec<Profile>,
    pub auto_switch: bool,
    pub live_preview: bool,
    pub selected: usize,
    /// Monitors (GDI device names) the user excluded.
    pub monitors_off: Vec<String>,
    /// Visualize tab is open and focused: keep the real screen neutral.
    pub visualizing: bool,
}

/// What the engine reports back.
#[derive(Clone, Default)]
pub struct Status {
    pub active: usize,
    pub foreground: String,
    pub gamma_ok: bool,
    pub nvidia: bool,
    pub filter: bool,
    pub switches: u64,
    /// None until the engine thread has tried to create the tray icon.
    pub tray: Option<bool>,
}

struct Shared {
    request: Mutex<Request>,
    status: Mutex<Status>,
    ui_visible: AtomicBool,
}

pub struct EngineHandle {
    shared: Arc<Shared>,
    waker: Option<sys::Waker>,
    thread: Option<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn start(request: Request, main_hwnd: isize, repaint: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared {
            request: Mutex::new(request),
            status: Mutex::new(Status { gamma_ok: true, ..Default::default() }),
            ui_visible: AtomicBool::new(true),
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let worker_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("color-engine".into())
            .spawn(move || {
                sys::boost_current_thread();
                let _ = tx.send(sys::current_waker());
                worker(worker_shared, main_hwnd, repaint);
            })
            .ok();
        let waker = if thread.is_some() { rx.recv().ok() } else { None };
        Self { shared, waker, thread }
    }

    pub fn update(&self, f: impl FnOnce(&mut Request)) {
        if let Ok(mut r) = self.shared.request.lock() { f(&mut r); }
        if let Some(w) = self.waker { w.wake(); }
    }

    pub fn status(&self) -> Status {
        self.shared.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn set_ui_visible(&self, visible: bool) { self.shared.ui_visible.store(visible, Ordering::Relaxed); }

    /// Restores the original picture and joins the thread. Safe to call more than once.
    pub fn stop(&mut self) {
        if let Some(w) = self.waker.take() { w.quit(); }
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) { self.stop(); }
}

// --------------------------------------------------------------------------- worker

fn tray_tip(name: &str) -> String {
    let tip = format!("GPlus · {name}");
    tip.chars().take(120).collect()
}

fn worker(shared: Arc<Shared>, main_hwnd: isize, repaint: impl Fn()) {
    let own_exe = std::env::current_exe().ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let mut out = Output::new();
    // The tray icon lives on this thread because it pumps messages.
    let tray = shell::Tray::create(main_hwnd, "GPlus");
    {
        let mut s = shared.status.lock().unwrap_or_else(|e| e.into_inner());
        s.nvidia = out.nvidia.available();
        s.filter = out.filter.available();
        s.tray = Some(tray.is_some());
    }
    if shared.ui_visible.load(Ordering::Relaxed) { repaint(); }
    let mut cached_pid = 0u32;
    let mut cached_exe = String::new();
    let mut last_active = usize::MAX;

    sys::run_loop(4000, |wake| {
        // 1. Which app is focused? (pid lookup is cached; OpenProcess only on change)
        let exe = match sys::foreground() {
            Some((pid, _)) if pid == cached_pid => cached_exe.clone(),
            Some((pid, _)) => {
                cached_pid = pid;
                cached_exe = sys::exe_for(pid).unwrap_or_default();
                cached_exe.clone()
            }
            None => String::new(),
        };

        // 2. Pick the profile.
        let (index, profile, off) = {
            let r = shared.request.lock().unwrap_or_else(|e| e.into_inner());
            if r.profiles.is_empty() { return true; }
            let own_focused = !own_exe.is_empty() && exe.eq_ignore_ascii_case(&own_exe);
            let idx = if own_focused && r.live_preview {
                r.selected.min(r.profiles.len() - 1)
            } else if r.auto_switch && !exe.is_empty() {
                r.profiles.iter().enumerate().skip(1).find(|(_, p)| p.matches_exe(&exe)).map(|(i, _)| i).unwrap_or(0)
            } else { 0 };
            let profile = if own_focused && r.visualizing { Profile::neutral() } else { r.profiles[idx].clone() };
            (idx, profile, r.monitors_off.clone())
        };

        // 3. Apply (only the parts that changed). On a timer tick, re-assert gamma in case a game reset it.
        let gamma_ok = out.apply(&profile, &off, matches!(wake, sys::Wake::Tick) && index != 0);

        // 4. Report back; only wake the UI if something it shows actually changed.
        let changed = {
            let mut s = shared.status.lock().unwrap_or_else(|e| e.into_inner());
            let changed = s.active != index || s.foreground != exe || s.gamma_ok != gamma_ok || s.filter != out.filter_ok;
            s.active = index;
            s.foreground = exe;
            s.gamma_ok = gamma_ok;
            s.filter = out.filter_ok;
            if last_active != index { s.switches += 1; }
            changed
        };
        if last_active != index {
            if let Some(t) = &tray {
                let name = shared.request.lock().ok().and_then(|r| r.profiles.get(index).map(|p| p.name.clone())).unwrap_or_default();
                t.set_tip(&tray_tip(&name));
            }
        }
        last_active = index;
        if changed && shared.ui_visible.load(Ordering::Relaxed) { repaint(); }
        true
    });

    out.restore();
    drop(out); // screen filter resets on this thread
    drop(tray);
    if shell::hard_exit_requested() {
        // "Exit" from the tray while the window was hidden: everything is restored and saved.
        std::process::exit(0);
    }
}

fn device_name(device: &[u16]) -> String {
    let end = device.iter().position(|&c| c == 0).unwrap_or(device.len());
    String::from_utf16_lossy(&device[..end])
}

/// Owns every OS colour output and remembers what it last applied.
struct Output {
    originals: Vec<(Vec<u16>, sys::Ramp)>,
    nvidia: sys::Nvidia,
    filter: sys::ScreenFilter,
    last_ramp: Option<(f32, i32, i32, Vec<String>)>,
    last_vibrance: Option<(i32, Vec<String>)>,
    last_matrix: Option<[[f64; 3]; 3]>,
    filter_ok: bool,
    gamma_ok: bool,
}

impl Output {
    fn new() -> Self {
        let originals = sys::monitors().into_iter()
            .filter_map(|m| sys::get_ramp(&m).map(|r| (m, r)))
            .collect();
        Self { originals, nvidia: sys::Nvidia::new(), filter: sys::ScreenFilter::new(),
            last_ramp: None, last_vibrance: None, last_matrix: None, filter_ok: false, gamma_ok: true }
    }

    fn apply(&mut self, p: &Profile, off: &[String], reassert: bool) -> bool {
        let key = (p.gamma, p.brightness, p.contrast, off.to_vec());
        if reassert || self.last_ramp.as_ref() != Some(&key) {
            self.gamma_ok = self.set_ramps(p.gamma, p.brightness, p.contrast, off, reassert);
            self.last_ramp = Some(key);
        }
        let vkey = (p.vibrance, off.to_vec());
        if self.nvidia.available() && self.last_vibrance.as_ref() != Some(&vkey) {
            self.nvidia.apply(p.vibrance, off);
            self.last_vibrance = Some(vkey);
        }
        let matrix = screen_matrix(p, self.nvidia.available());
        if self.last_matrix != Some(matrix) {
            self.filter_ok = self.filter.apply(matrix);
            self.last_matrix = self.filter_ok.then_some(matrix);
        }
        self.gamma_ok
    }

    fn set_ramps(&self, gamma: f32, brightness: i32, contrast: i32, off: &[String], only_if_reset: bool) -> bool {
        let neutral = (gamma - 1.0).abs() < 0.005 && brightness == 0 && contrast == 0;
        let built = if neutral { None } else { Some(build_ramp(gamma, brightness, contrast)) };
        let mut ok = true;
        for device in sys::monitors() {
            let excluded = off.iter().any(|o| o.eq_ignore_ascii_case(&device_name(&device)));
            let ramp = match (&built, excluded) {
                (Some(r), false) => *r,
                _ => self.originals.iter().find(|(n, _)| *n == device).map(|(_, r)| *r).unwrap_or_else(|| build_ramp(1.0, 0, 0)),
            };
            if only_if_reset && sys::get_ramp(&device).is_some_and(|cur| cur == ramp) { continue; }
            if !sys::set_ramp(&device, &ramp) && !excluded { ok = false; }
        }
        ok
    }

    fn restore(&mut self) {
        for (device, ramp) in &self.originals { sys::set_ramp(device, ramp); }
        self.nvidia.restore();
    }
}

// --------------------------------------------------------------------------- colour math

pub type M3 = [[f64; 3]; 3];

fn identity() -> M3 { [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]] }

fn mul(a: M3, b: M3) -> M3 {
    let mut r = [[0.; 3]; 3];
    for i in 0..3 { for j in 0..3 { for k in 0..3 { r[i][j] += a[i][k] * b[k][j]; } } }
    r
}

fn saturation_matrix(s: f64) -> M3 {
    let l = [0.2126, 0.7152, 0.0722];
    let mut r = [[0.; 3]; 3];
    for i in 0..3 { for j in 0..3 { r[i][j] = (1. - s) * l[j] + if i == j { s } else { 0. }; } }
    r
}

/// Machado et al. 2009 dichromat simulation matrices (full severity).
fn simulation(mode: usize) -> M3 {
    match mode {
        1 => [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
        2 => [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
        _ => [[1.255528, -0.076749, -0.178779], [-0.078411, 0.930809, 0.147602], [0.004733, 0.691367, 0.303900]],
    }
}

fn lerp_m(a: M3, b: M3, t: f64) -> M3 {
    let mut r = a;
    for i in 0..3 { for j in 0..3 { r[i][j] = a[i][j] + (b[i][j] - a[i][j]) * t; } }
    r
}

/// Colour-vision matrix.
///
/// Correct uses Daltonization (moves information a colour-blind viewer can't see into channels
/// they can); simulate shows how that vision type perceives colour. Severity scales from mild
/// (-anomaly) to full (-opia); strength blends with the original picture.
pub fn colorblind_matrix(mode: usize, severity: f64, simulate: bool, strength: f64) -> M3 {
    if mode == 0 || strength <= 0. { return identity(); }
    if mode == 4 { return saturation_matrix(1. - strength.clamp(0., 1.)); }
    let sim = lerp_m(identity(), simulation(mode), severity.clamp(0., 1.));
    let target = if simulate {
        sim
    } else {
        let shift: M3 = if mode == 3 { [[1., 0., 0.7], [0., 1., 0.7], [0., 0., 0.]] } else { [[0., 0., 0.], [0.7, 1., 0.], [0.7, 0., 1.]] };
        let mut err = identity();
        for i in 0..3 { for j in 0..3 { err[i][j] -= sim[i][j]; } }
        let mut corr = mul(shift, err);
        for (i, row) in corr.iter_mut().enumerate() { row[i] += 1.; }
        corr
    };
    lerp_m(identity(), target, strength.clamp(0., 1.))
}

fn profile_colorblind(p: &Profile) -> M3 {
    colorblind_matrix(p.colorblind_mode, p.colorblind_severity as f64 / 100.0, p.colorblind_simulate, p.colorblind_strength as f64 / 100.0)
}

/// The matrix sent to the Windows screen filter. With NVIDIA, vibrance above 50 is done by the driver.
fn screen_matrix(p: &Profile, nvidia: bool) -> M3 {
    let saturation = if nvidia && p.vibrance >= 50 { 1.0 } else { p.vibrance as f64 / 50.0 };
    mul(hue_matrix(p.hue), mul(profile_colorblind(p), saturation_matrix(saturation)))
}

/// Rotates colour around the gray axis while preserving neutral gray values.
pub fn hue_matrix(degrees: i32) -> M3 {
    if degrees == 0 { return identity(); }
    let angle = degrees.clamp(-180, 180) as f64 * std::f64::consts::PI / 180.0;
    let (cos, sin) = (angle.cos(), angle.sin());
    [
        [0.213 + cos * 0.787 - sin * 0.213, 0.715 - cos * 0.715 - sin * 0.715, 0.072 - cos * 0.072 + sin * 0.928],
        [0.213 - cos * 0.213 + sin * 0.143, 0.715 + cos * 0.285 + sin * 0.140, 0.072 - cos * 0.072 - sin * 0.283],
        [0.213 - cos * 0.213 - sin * 0.787, 0.715 - cos * 0.715 + sin * 0.715, 0.072 + cos * 0.928 + sin * 0.072],
    ]
}

/// Everything the profile does, as (colour matrix, 8-bit tone curve), for the in-app preview.
/// NVIDIA digital vibrance is approximated as extra saturation.
pub fn preview_pipeline(p: &Profile) -> (M3, [u8; 256]) {
    let v = p.vibrance as f64;
    let saturation = if v >= 50. { 1.0 + (v - 50.) / 50. * 0.9 } else { v / 50. };
    let m = mul(hue_matrix(p.hue), mul(profile_colorblind(p), saturation_matrix(saturation)));
    let ramp = build_ramp(p.gamma, p.brightness, p.contrast);
    let mut lut = [0u8; 256];
    for (i, l) in lut.iter_mut().enumerate() { *l = (ramp[i] >> 8) as u8; }
    (m, lut)
}

pub fn is_identity(m: &M3) -> bool { *m == identity() }

pub fn build_ramp(gamma: f32, brightness: i32, contrast: i32) -> sys::Ramp {
    let mut ramp = [0u16; 768];
    let offset = brightness as f64 / 100.0 * 0.5;
    let c = contrast.clamp(-50, 50) as f64 / 50.0;
    for i in 0..256 {
        let v = (i as f64 / 255.0).powf(1.0 / gamma as f64);
        let v = apply_contrast(v, c);
        let v = (v + offset).clamp(0.0, 1.0);
        let n = (v * 65535.0).round() as u16;
        ramp[i] = n;
        ramp[256 + i] = n;
        ramp[512 + i] = n;
    }
    ramp
}

/// Contrast around mid-grey. `c` is -1..1. Raising it blends toward a smooth S-curve, which
/// deepens shadows and brightens highlights while black and white stay put (no clipping).
/// Lowering it pulls the curve toward mid-grey for a flatter, softer picture.
fn apply_contrast(v: f64, c: f64) -> f64 {
    if c > 0.0 {
        let s = v * v * (3.0 - 2.0 * v);
        v + (s - v) * c
    } else if c < 0.0 {
        let flat = 0.5 + (v - 0.5) * 0.6;
        v + (flat - v) * -c
    } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neutral_is_identity() {
        let m = mul(colorblind_matrix(0, 1.0, false, 1.0), saturation_matrix(1.0));
        assert_eq!(m, identity());
        let r = build_ramp(1.0, 0, 0);
        assert_eq!(r[0], 0);
        assert_eq!(r[255], 65535);
        assert_eq!(r[128], (128.0 / 255.0 * 65535.0f64).round() as u16);
    }
    #[test]
    fn severity_and_strength_zero_are_identity() {
        for mode in 1..=3 {
            assert_eq!(colorblind_matrix(mode, 0.0, true, 1.0), identity());
            assert_eq!(colorblind_matrix(mode, 1.0, false, 0.0), identity());
        }
    }
    #[test]
    fn exe_match_accepts_missing_extension() {
        let mut p = Profile::new_game();
        p.exe = "EscapeFromTarkov".into();
        assert!(p.matches_exe("EscapeFromTarkov.exe"));
        p.exe = " escapefromtarkov.EXE ".into();
        assert!(p.matches_exe("EscapeFromTarkov.exe"));
        assert!(!p.matches_exe("Discord.exe"));
        p.exe = String::new();
        assert!(!p.matches_exe("Discord.exe"));
    }
    #[test]
    fn old_settings_still_load() {
        let json = r#"{"name":"A","exe":"a.exe","gamma":1.2,"brightness":3,"vibrance":60,"colorblind_mode":1,"colorblind_strength":80}"#;
        let p: Profile = serde_json::from_str(json).unwrap();
        assert!(!p.colorblind_simulate);
        assert_eq!(p.colorblind_severity, 100);
    }
    #[test]
    fn contrast_keeps_black_and_white_and_steepens_mid() {
        let up = build_ramp(1.0, 0, 50);
        assert_eq!(up[0], 0);
        assert_eq!(up[255], 65535);
        assert!(up[64] < build_ramp(1.0, 0, 0)[64]);
        assert!(up[192] > build_ramp(1.0, 0, 0)[192]);
        let down = build_ramp(1.0, 0, -50);
        assert!(down[0] > 0 && down[255] < 65535);
    }
    #[test]
    fn ramp_is_monotonic() {
        for g in [0.3f32, 1.0, 1.2, 3.0] {
            for b in [-50, 0, 50] {
                for c in [-50, -20, 0, 20, 50] {
                    let r = build_ramp(g, b, c);
                    assert!(r[..256].windows(2).all(|w| w[0] <= w[1]));
                }
            }
        }
    }
    #[test]
    fn daltonize_keeps_gray() {
        for (mode, sim) in [(1, false), (2, false), (3, false), (4, false), (1, true), (2, true), (3, true)] {
            let m = colorblind_matrix(mode, 1.0, sim, 1.0);
            let out: Vec<f64> = (0..3).map(|i| m[i][0] * 0.5 + m[i][1] * 0.5 + m[i][2] * 0.5).collect();
            for v in out { assert!((v - 0.5).abs() < 0.03, "mode {mode} (simulate {sim}) drifts gray to {v}"); }
        }
    }
}
