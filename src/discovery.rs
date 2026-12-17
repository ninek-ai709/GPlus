//! Reads installed game manifests from Steam and Epic Games Launcher.
//! Artwork is taken from each launcher's local cache when possible, with a
//! best-effort download into the app's cache when it is missing.

use std::{collections::HashSet, fs, path::{Path, PathBuf}};

#[derive(Clone, Debug)]
pub struct InstalledGame {
    pub name: String,
    pub exe: String,
    pub store: &'static str,
    pub banner: Option<String>,
}

pub fn scan() -> Vec<InstalledGame> {
    #[cfg(windows)]
    {
        let mut games = scan_steam();
        games.extend(scan_epic());
        let mut seen = HashSet::new();
        games.retain(|g| !g.exe.is_empty() && seen.insert(g.exe.to_ascii_lowercase()));
        games.sort_by_key(|g| g.name.to_lowercase());
        games
    }
    #[cfg(not(windows))]
    { Vec::new() }
}

#[cfg(windows)]
fn scan_steam() -> Vec<InstalledGame> {
    let mut roots = Vec::new();
    if let Some(path) = registry_steam_path() { roots.push(path); }
    for (var, suffix) in [("PROGRAMFILES(X86)", "Steam"), ("PROGRAMFILES", "Steam"), ("LOCALAPPDATA", "Steam")] {
        if let Some(base) = std::env::var_os(var) { roots.push(PathBuf::from(base).join(suffix)); }
    }
    let mut libraries = Vec::new();
    for root in roots {
        if !libraries.contains(&root) { libraries.push(root.clone()); }
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = fs::read_to_string(vdf) {
            for line in text.lines() {
                if !line.contains("\"path\"") { continue; }
                if let Some(value) = quoted_values(line).get(1) {
                    let path = PathBuf::from(value.replace("\\\\", "\\"));
                    if !libraries.contains(&path) { libraries.push(path); }
                }
            }
        }
    }

    let mut games = Vec::new();
    for library in libraries {
        let steamapps = library.join("steamapps");
        let Ok(entries) = fs::read_dir(&steamapps) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file) = path.file_name().and_then(|s| s.to_str()) else { continue };
            if !file.starts_with("appmanifest_") || !file.ends_with(".acf") { continue; }
            let Ok(text) = fs::read_to_string(&path) else { continue };
            let name = acf_value(&text, "name").unwrap_or_default();
            let app_id = acf_value(&text, "appid").or_else(|| file.strip_prefix("appmanifest_")?.strip_suffix(".acf").map(str::to_owned)).unwrap_or_default();
            let install_dir = acf_value(&text, "installdir").unwrap_or_default();
            if name.trim().is_empty() || install_dir.trim().is_empty() || is_steam_runtime(&name) { continue; }
            if let Some(flags) = acf_value(&text, "StateFlags").and_then(|s| s.parse::<u32>().ok()) {
                if flags & 4 == 0 { continue; }
            }
            let game_dir = steamapps.join("common").join(install_dir);
            if !game_dir.is_dir() { continue; }
            let exe_path = find_game_exe(&game_dir, &name);
            let exe = exe_path.as_ref().and_then(|p| p.file_name()).and_then(|s| s.to_str()).unwrap_or("").to_owned();
            if exe.is_empty() { continue; }
            let banner = steam_banner(&library, &app_id, &name);
            games.push(InstalledGame { name, exe, store: "Steam", banner });
        }
    }
    games
}

#[cfg(windows)]
fn scan_epic() -> Vec<InstalledGame> {
    let Some(program_data) = std::env::var_os("PROGRAMDATA") else { return Vec::new() };
    let manifests = PathBuf::from(program_data).join("EpicGamesLauncher").join("Data").join("Manifests");
    let Ok(entries) = fs::read_dir(manifests) else { return Vec::new() };
    let mut games = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("item") { continue; }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        if json.get("bIsApplication").and_then(|v| v.as_bool()) == Some(false) { continue; }
        let name = json.get("DisplayName").and_then(|v| v.as_str()).unwrap_or("").trim().to_owned();
        let install = json.get("InstallLocation").and_then(|v| v.as_str()).unwrap_or("");
        let launch = json.get("LaunchExecutable").and_then(|v| v.as_str()).unwrap_or("");
        if name.is_empty() || install.is_empty() || launch.is_empty() { continue; }
        let install = PathBuf::from(install);
        let exe_path = install.join(launch.replace('/', "\\"));
        if !exe_path.is_file() { continue; }
        let exe = exe_path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_owned();
        let banner = epic_banner(&json, &name);
        games.push(InstalledGame { name, exe, store: "Epic Games", banner });
    }
    games
}

#[cfg(windows)]
fn steam_banner(library: &Path, app_id: &str, name: &str) -> Option<String> {
    let cache_dirs = [library.join("steamapps/librarycache"), library.join("appcache/librarycache")];
    for dir in &cache_dirs {
        for suffix in ["_library_600x900.jpg", "_library_600x900.png", "_header.jpg", "_header.png", "_library_hero.jpg"] {
            let p = dir.join(format!("{app_id}{suffix}"));
            if p.is_file() { return Some(p.to_string_lossy().into_owned()); }
        }
    }
    let file = cache_dir().join(format!("steam-{app_id}.jpg"));
    if file.is_file() { return Some(file.to_string_lossy().into_owned()); }
    let url = format!("https://cdn.akamai.steamstatic.com/steam/apps/{app_id}/header.jpg");
    if download_to_file(&url, &file) { Some(file.to_string_lossy().into_owned()) }
    else { let _ = name; None }
}

#[cfg(windows)]
fn epic_banner(json: &serde_json::Value, name: &str) -> Option<String> {
    let url = json.get("VaultThumbnailUrl").and_then(|v| v.as_str()).filter(|s| s.starts_with("https://"))?;
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let file = cache_dir().join(format!("epic-{}.jpg", safe.trim_matches('-')));
    if file.is_file() || download_to_file(url, &file) { Some(file.to_string_lossy().into_owned()) } else { None }
}

#[cfg(windows)]
fn cache_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
        .join("GameColorProfiles").join("banners")
}

#[cfg(windows)]
fn download_to_file(url: &str, file: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    if let Some(parent) = file.parent() { if fs::create_dir_all(parent).is_err() { return false; } }
    let url: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    let path: Vec<u16> = file.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { URLDownloadToFileW(std::ptr::null_mut(), url.as_ptr(), path.as_ptr(), 0, std::ptr::null_mut()) == 0 && file.is_file() }
}

#[cfg(windows)]
fn find_game_exe(root: &Path, game_name: &str) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
        if depth > 4 || out.len() > 1600 { return; }
        let Ok(entries) = fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                let part = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
                if ["redist", "redistributables", "prerequisites", "easyanticheat", "battleye", "unins", "_commonredist"].iter().any(|x| part.contains(x)) { continue; }
                walk(&p, depth + 1, out);
            } else if p.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("exe")) == Some(true) {
                out.push(p);
            }
        }
    }
    fn compact(s: &str) -> String { s.chars().filter(|c| c.is_ascii_alphanumeric()).flat_map(char::to_lowercase).collect() }
    let mut paths = Vec::new();
    walk(root, 0, &mut paths);
    paths.sort_by_key(|p| {
        let file = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let f = compact(file); let g = compact(game_name);
        let excluded = ["unins", "crashreport", "benchmark", "launcher", "setup", "redist", "vc_redist", "dxsetup"]
            .iter().any(|x| f.contains(x));
        let depth = p.strip_prefix(root).map(|r| r.components().count()).unwrap_or(99);
        if excluded { (3u8, 99usize, 0usize) }
        else if !g.is_empty() && (f == g || g.starts_with(&f) || f.starts_with(&g)) { (0, depth, 0) }
        else { (1, depth, 0) }
    });
    paths.into_iter().find(|p| {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        !["unins", "crashreport", "benchmark", "launcher", "setup", "redist", "dxsetup"].iter().any(|x| stem.contains(x))
    })
}

#[cfg(windows)]
fn is_steam_runtime(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["steamworks common redistributables", "steam linux runtime", "proton", "soundtrack", "dedicated server"]
        .iter().any(|s| n.contains(s))
}

#[cfg(windows)]
fn acf_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        if !line.to_ascii_lowercase().contains(&format!("\"{}\"", key.to_ascii_lowercase())) { return None; }
        quoted_values(line).get(1).cloned()
    })
}

#[cfg(windows)]
fn quoted_values(line: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' { continue; }
        let mut s = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' if chars.peek() == Some(&'"') => { chars.next(); s.push('"'); }
                _ => s.push(c),
            }
        }
        values.push(s);
    }
    values
}

#[cfg(windows)]
fn registry_steam_path() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStrExt;
    type HKey = isize;
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(key: HKey, subkey: *const u16, options: u32, access: u32, result: *mut HKey) -> i32;
        fn RegQueryValueExW(key: HKey, name: *const u16, reserved: *mut u32, kind: *mut u32, data: *mut u8, size: *mut u32) -> i32;
        fn RegCloseKey(key: HKey) -> i32;
    }
    let subkey: Vec<u16> = std::ffi::OsStr::new("Software\\Valve\\Steam").encode_wide().chain(Some(0)).collect();
    let value: Vec<u16> = std::ffi::OsStr::new("SteamPath").encode_wide().chain(Some(0)).collect();
    let mut key: HKey = 0;
    unsafe {
        if RegOpenKeyExW(0x80000001u32 as i32 as HKey, subkey.as_ptr(), 0, 0x20019, &mut key) != 0 { return None; }
        let mut size = 0u32; let mut kind = 0u32;
        if RegQueryValueExW(key, value.as_ptr(), std::ptr::null_mut(), &mut kind, std::ptr::null_mut(), &mut size) != 0 || size < 2 {
            RegCloseKey(key); return None;
        }
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        let ok = RegQueryValueExW(key, value.as_ptr(), std::ptr::null_mut(), &mut kind, data.as_mut_ptr() as *mut u8, &mut size) == 0;
        RegCloseKey(key);
        if !ok { return None; }
        let end = data.iter().position(|c| *c == 0).unwrap_or(data.len());
        Some(PathBuf::from(String::from_utf16_lossy(&data[..end])))
    }
}

#[cfg(windows)]
#[link(name = "urlmon")]
extern "system" {
    fn URLDownloadToFileW(caller: *mut std::ffi::c_void, url: *const u16, file: *const u16,
        reserved: u32, callback: *mut std::ffi::c_void) -> i32;
}
