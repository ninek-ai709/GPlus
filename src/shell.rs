//! Windows shell integration: tray icon, window show/hide, icons, monitor names, autostart.
//! Non-Windows builds get harmless stubs (used only for development screenshots).

use std::sync::atomic::{AtomicBool, Ordering};

static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static HARD_EXIT: AtomicBool = AtomicBool::new(false);

/// The user asked to quit for real (not just hide to the tray).
pub fn request_exit() { EXIT_REQUESTED.store(true, Ordering::SeqCst); }
pub fn exit_requested() -> bool { EXIT_REQUESTED.load(Ordering::SeqCst) }
/// Exit was chosen from the tray while the window was hidden: the engine thread ends the process.
pub fn hard_exit_requested() -> bool { HARD_EXIT.load(Ordering::SeqCst) }

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    /// GDI device name, e.g. `\\.\DISPLAY1` (stable key used in settings).
    pub device: String,
    /// Friendly model name when Windows knows it, e.g. "ASUS VG27AQ".
    pub name: String,
    pub number: u32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
}

fn display_number(device: &str) -> u32 {
    device.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(0)
}

#[cfg(windows)]
pub use win::*;
#[cfg(not(windows))]
pub use stub::*;

// ======================================================================= Windows

#[cfg(windows)]
mod win {
    #![allow(non_snake_case, clippy::upper_case_acronyms)]
    use super::{display_number, MonitorInfo, EXIT_REQUESTED, HARD_EXIT};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
    use std::sync::Mutex;

    type HANDLE = *mut c_void;
    type HWND = *mut c_void;
    type BOOL = i32;
    type WndProc = unsafe extern "system" fn(HWND, u32, usize, isize) -> isize;
    type MonitorEnumProc = unsafe extern "system" fn(HANDLE, HANDLE, *mut c_void, isize) -> BOOL;

    #[repr(C)]
    #[derive(Default)]
    struct WinRect { left: i32, top: i32, right: i32, bottom: i32 }
    #[repr(C)]
    struct MonitorInfoEx { size: u32, monitor: WinRect, work: WinRect, flags: u32, device: [u16; 32] }
    #[repr(C)]
    #[derive(Default)]
    struct Point { x: i32, y: i32 }
    #[repr(C)]
    struct WndClassExW {
        size: u32, style: u32, proc_: Option<WndProc>, cls_extra: i32, wnd_extra: i32, instance: HANDLE,
        icon: HANDLE, cursor: HANDLE, background: HANDLE, menu_name: *const u16, class_name: *const u16, icon_sm: HANDLE,
    }
    #[repr(C)]
    struct Guid { a: u32, b: u16, c: u16, d: [u8; 8] }
    #[repr(C)]
    struct NotifyIconData {
        size: u32, hwnd: HWND, id: u32, flags: u32, callback: u32, icon: HANDLE, tip: [u16; 128],
        state: u32, state_mask: u32, info: [u16; 256], timeout_or_version: u32, info_title: [u16; 64],
        info_flags: u32, guid: Guid, balloon_icon: HANDLE,
    }
    // QueryDisplayConfig structures (all 4-byte aligned except ModeInfo)
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Luid { low: u32, high: i32 }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct PathSource { adapter: Luid, id: u32, mode_idx: u32, status: u32 }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct PathTarget {
        adapter: Luid, id: u32, mode_idx: u32, tech: u32, rotation: u32, scaling: u32,
        refresh_num: u32, refresh_den: u32, scanline: u32, available: i32, status: u32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct PathInfo { source: PathSource, target: PathTarget, flags: u32 }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct ModeInfo { _data: [u64; 8] }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DevHeader { kind: u32, size: u32, adapter: Luid, id: u32 }
    #[repr(C)]
    struct SourceName { header: DevHeader, gdi: [u16; 32] }
    #[repr(C)]
    struct TargetName {
        header: DevHeader, flags: u32, tech: u32, edid_mfg: u16, edid_product: u16, connector: u32,
        friendly: [u16; 64], path: [u16; 128],
    }
    const _: () = assert!(std::mem::size_of::<PathInfo>() == 72);
    const _: () = assert!(std::mem::size_of::<ModeInfo>() == 64);
    const _: () = assert!(std::mem::size_of::<SourceName>() == 84);
    const _: () = assert!(std::mem::size_of::<TargetName>() == 420);
    const _: () = assert!(std::mem::size_of::<NotifyIconData>() == 976);
    const _: () = assert!(std::mem::size_of::<WndClassExW>() == 80);

    #[link(name = "user32")]
    extern "system" {
        fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
        fn IsWindowVisible(hwnd: HWND) -> BOOL;
        fn IsIconic(hwnd: HWND) -> BOOL;
        fn SetForegroundWindow(hwnd: HWND) -> BOOL;
        fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> BOOL;
        fn SendMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn RegisterClassExW(class: *const WndClassExW) -> u16;
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
            parent: HWND, menu: HANDLE, instance: HANDLE, param: *const c_void) -> HWND;
        fn DestroyWindow(hwnd: HWND) -> BOOL;
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn PostQuitMessage(code: i32);
        fn LoadImageW(instance: HANDLE, name: *const u16, kind: u32, cx: i32, cy: i32, flags: u32) -> HANDLE;
        fn LoadIconW(instance: HANDLE, name: *const u16) -> HANDLE;
        fn GetSystemMetrics(index: i32) -> i32;
        fn CreatePopupMenu() -> HANDLE;
        fn AppendMenuW(menu: HANDLE, flags: u32, id: usize, text: *const u16) -> BOOL;
        fn SetMenuDefaultItem(menu: HANDLE, item: u32, by_pos: u32) -> BOOL;
        fn TrackPopupMenu(menu: HANDLE, flags: u32, x: i32, y: i32, reserved: i32, hwnd: HWND, rect: *const c_void) -> BOOL;
        fn DestroyMenu(menu: HANDLE) -> BOOL;
        fn GetCursorPos(p: *mut Point) -> BOOL;
        fn SetClassLongPtrW(hwnd: HWND, index: i32, value: isize) -> usize;
        fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
        fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, w: i32, h: i32, flags: u32) -> BOOL;
        fn GetWindowRect(hwnd: HWND, rect: *mut WinRect) -> BOOL;
        fn SystemParametersInfoW(action: u32, param: u32, data: *mut c_void, win_ini: u32) -> BOOL;
        fn EnumDisplayMonitors(dc: HANDLE, clip: *const c_void, cb: Option<MonitorEnumProc>, data: isize) -> BOOL;
        fn GetMonitorInfoW(monitor: HANDLE, info: *mut MonitorInfoEx) -> BOOL;
        fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
        fn QueryDisplayConfig(flags: u32, np: *mut u32, paths: *mut PathInfo, nm: *mut u32, modes: *mut ModeInfo, topo: *mut c_void) -> i32;
        fn DisplayConfigGetDeviceInfo(header: *mut DevHeader) -> i32;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(message: u32, data: *const NotifyIconData) -> BOOL;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> HANDLE;
        fn GetCurrentThreadId() -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn PostThreadMessageW(tid: u32, msg: u32, wparam: usize, lparam: isize) -> BOOL;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(key: isize, sub: *const u16, opts: u32, access: u32, out: *mut isize) -> i32;
        fn RegSetValueExW(key: isize, name: *const u16, reserved: u32, kind: u32, data: *const u8, len: u32) -> i32;
        fn RegQueryValueExW(key: isize, name: *const u16, reserved: *mut u32, kind: *mut u32, data: *mut u8, len: *mut u32) -> i32;
        fn RegDeleteValueW(key: isize, name: *const u16) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }

    const WM_NULL: u32 = 0x0000;
    const WM_CLOSE: u32 = 0x0010;
    const WM_SETICON: u32 = 0x0080;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_CONTEXTMENU: u32 = 0x007B;
    const WM_TRAY: u32 = 0x8000 + 2;
    const NIM_ADD: u32 = 0;
    const NIM_MODIFY: u32 = 1;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 1;
    const NIF_ICON: u32 = 2;
    const NIF_TIP: u32 = 4;
    const NIF_INFO: u32 = 0x10;
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x80;
    const WS_EX_APPWINDOW: isize = 0x40000;
    const SWP_NOSIZE: u32 = 0x1;
    const SWP_NOZORDER: u32 = 0x4;
    const SWP_NOACTIVATE: u32 = 0x10;
    const SWP_FRAMECHANGED: u32 = 0x20;
    const ID_OPEN: usize = 1;
    const ID_EXIT: usize = 2;
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const RUN_VALUE: &str = "GammaBooster";

    static MAIN: AtomicIsize = AtomicIsize::new(0);
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static TIP: Mutex<String> = Mutex::new(String::new());

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }
    fn copy_wide<const N: usize>(dst: &mut [u16; N], s: &str) {
        let mut i = 0;
        for c in s.encode_utf16() { if i + 1 >= N { break; } dst[i] = c; i += 1; }
        dst[i] = 0;
    }
    fn from_wide(s: &[u16]) -> String {
        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        String::from_utf16_lossy(&s[..end])
    }
    fn h(v: isize) -> HWND { v as HWND }

    // ------------------------------------------------------------ icons

    unsafe fn app_icon(cx: i32, cy: i32) -> HANDLE {
        // Resource id 1 = assets/app.ico embedded by build.rs.
        let icon = LoadImageW(GetModuleHandleW(std::ptr::null()), std::ptr::without_provenance::<u16>(1), 1 /* IMAGE_ICON */, cx, cy, 0);
        if icon.is_null() { LoadIconW(std::ptr::null_mut(), std::ptr::without_provenance::<u16>(32512) /* IDI_APPLICATION */) } else { icon }
    }

    /// Sets both the big (taskbar / Alt-Tab) and small (title) icons, on the window and its class.
    /// winit only sets the small one, which is why the taskbar icon could vanish.
    pub fn set_window_icons(hwnd: isize) {
        if hwnd == 0 { return; }
        unsafe {
            let big = app_icon(GetSystemMetrics(11), GetSystemMetrics(12));
            let small = app_icon(GetSystemMetrics(49), GetSystemMetrics(50));
            if !big.is_null() {
                SendMessageW(h(hwnd), WM_SETICON, 1 /* ICON_BIG */, big as isize);
                SetClassLongPtrW(h(hwnd), -14 /* GCLP_HICON */, big as isize);
            }
            if !small.is_null() {
                SendMessageW(h(hwnd), WM_SETICON, 0 /* ICON_SMALL */, small as isize);
                SetClassLongPtrW(h(hwnd), -34 /* GCLP_HICONSM */, small as isize);
            }
        }
    }

    // ------------------------------------------------------------ window visibility

    pub fn show_window(hwnd: isize) {
        if hwnd == 0 { return; }
        unsafe {
            ShowWindow(h(hwnd), 5 /* SW_SHOW */);
            if IsIconic(h(hwnd)) != 0 { ShowWindow(h(hwnd), 9 /* SW_RESTORE */); }
            SetForegroundWindow(h(hwnd));
        }
    }
    pub fn hide_window(hwnd: isize) { if hwnd != 0 { unsafe { ShowWindow(h(hwnd), 0 /* SW_HIDE */); } } }
    pub fn window_visible(hwnd: isize) -> bool { hwnd != 0 && unsafe { IsWindowVisible(h(hwnd)) != 0 } }
    pub fn window_minimized(hwnd: isize) -> bool { hwnd != 0 && unsafe { IsIconic(h(hwnd)) != 0 } }

    /// Starting minimized: eframe always shows the window after its first frame, so keep it
    /// off-screen and out of the taskbar until we hide it.
    pub fn prepare_hidden_start(hwnd: isize) {
        if hwnd == 0 { return; }
        unsafe {
            let ex = GetWindowLongPtrW(h(hwnd), GWL_EXSTYLE);
            SetWindowLongPtrW(h(hwnd), GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW);
            SetWindowPos(h(hwnd), std::ptr::null_mut(), -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// Ends a hidden start: hides (or shows, if the tray isn't available), puts the window back in the
    /// taskbar and centres it on the primary work area.
    pub fn finish_hidden_start(hwnd: isize, keep_hidden: bool) {
        if hwnd == 0 { return; }
        unsafe {
            ShowWindow(h(hwnd), 0);
            let ex = GetWindowLongPtrW(h(hwnd), GWL_EXSTYLE);
            SetWindowLongPtrW(h(hwnd), GWL_EXSTYLE, ex & !WS_EX_TOOLWINDOW);
            let mut work = WinRect::default();
            let mut win = WinRect::default();
            if SystemParametersInfoW(0x30 /* SPI_GETWORKAREA */, 0, &mut work as *mut _ as *mut c_void, 0) != 0
                && GetWindowRect(h(hwnd), &mut win) != 0
            {
                let (w, ht) = (win.right - win.left, win.bottom - win.top);
                let x = work.left + ((work.right - work.left) - w).max(0) / 2;
                let y = work.top + ((work.bottom - work.top) - ht).max(0) / 2;
                SetWindowPos(h(hwnd), std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            }
            if !keep_hidden { show_window(hwnd); }
        }
    }

    // ------------------------------------------------------------ tray

    unsafe fn tray_data(hwnd: HWND) -> NotifyIconData {
        let mut d: NotifyIconData = std::mem::zeroed();
        d.size = std::mem::size_of::<NotifyIconData>() as u32;
        d.hwnd = hwnd;
        d.id = 1;
        d
    }

    unsafe fn tray_add(hwnd: HWND) -> bool {
        let mut d = tray_data(hwnd);
        d.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.callback = WM_TRAY;
        d.icon = app_icon(GetSystemMetrics(49), GetSystemMetrics(50));
        let tip = TIP.lock().map(|t| t.clone()).unwrap_or_default();
        copy_wide(&mut d.tip, if tip.is_empty() { "GPlus" } else { &tip });
        Shell_NotifyIconW(NIM_ADD, &d) != 0
    }

    unsafe fn show_menu(hwnd: HWND) {
        let menu = CreatePopupMenu();
        if menu.is_null() { return; }
        let open = wide("Open GPlus");
        let exit = wide("Exit");
        AppendMenuW(menu, 0 /* MF_STRING */, ID_OPEN, open.as_ptr());
        AppendMenuW(menu, 0x800 /* MF_SEPARATOR */, 0, std::ptr::null());
        AppendMenuW(menu, 0, ID_EXIT, exit.as_ptr());
        SetMenuDefaultItem(menu, ID_OPEN as u32, 0);
        let mut p = Point::default();
        GetCursorPos(&mut p);
        // Required so the menu closes when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, 0x100 /* RETURNCMD */ | 0x2 /* RIGHTBUTTON */ | 0x80 /* NONOTIFY */, p.x, p.y, 0, hwnd, std::ptr::null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        // Menu loops drop thread messages, so a focus change during the menu could be missed:
        // wake the engine (same thread) so it re-checks the focused app.
        PostThreadMessageW(GetCurrentThreadId(), crate::sys::WM_APP_WAKE, 0, 0);
        match cmd as usize {
            ID_OPEN => show_window(MAIN.load(Ordering::SeqCst)),
            ID_EXIT => exit_from_tray(),
            _ => {}
        }
    }

    unsafe fn exit_from_tray() {
        EXIT_REQUESTED.store(true, Ordering::SeqCst);
        let main = MAIN.load(Ordering::SeqCst);
        if window_visible(main) && !window_minimized(main) {
            // The UI is running frames: let it close normally (saves + restores colours).
            PostMessageW(h(main), WM_CLOSE, 0, 0);
        } else {
            // Hidden/minimized: settings are already saved, so the engine thread restores colours and ends the process.
            HARD_EXIT.store(true, Ordering::SeqCst);
            PostQuitMessage(0);
        }
    }

    unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
        if msg == WM_TRAY {
            match lparam as u32 & 0xFFFF {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_window(MAIN.load(Ordering::SeqCst)),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            return 0;
        }
        let tc = TASKBAR_CREATED.load(Ordering::SeqCst);
        if tc != 0 && msg == tc {
            // Explorer restarted: the old tray icon is gone, add it again.
            tray_add(hwnd);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    /// Tray icon. Must be created and dropped on a thread that pumps messages (the engine thread).
    pub struct Tray { hwnd: isize }

    impl Tray {
        pub fn create(main_hwnd: isize, tip: &str) -> Option<Tray> {
            unsafe {
                MAIN.store(main_hwnd, Ordering::SeqCst);
                if let Ok(mut t) = TIP.lock() { *t = tip.to_string(); }
                let instance = GetModuleHandleW(std::ptr::null());
                let class = wide("GammaBoosterTrayWindow");
                let wc = WndClassExW {
                    size: std::mem::size_of::<WndClassExW>() as u32, style: 0, proc_: Some(tray_proc), cls_extra: 0,
                    wnd_extra: 0, instance, icon: std::ptr::null_mut(), cursor: std::ptr::null_mut(),
                    background: std::ptr::null_mut(), menu_name: std::ptr::null(), class_name: class.as_ptr(),
                    icon_sm: std::ptr::null_mut(),
                };
                RegisterClassExW(&wc); // fails harmlessly if already registered
                let title = wide("GammaBoosterTray");
                // A hidden top-level window (not message-only) so it receives the TaskbarCreated broadcast.
                let hwnd = CreateWindowExW(0x80 /* TOOLWINDOW */, class.as_ptr(), title.as_ptr(), 0x8000_0000 /* WS_POPUP */,
                    0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
                if hwnd.is_null() { return None; }
                TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::SeqCst);
                if !tray_add(hwnd) {
                    DestroyWindow(hwnd);
                    return None;
                }
                TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);
                Some(Tray { hwnd: hwnd as isize })
            }
        }

        pub fn set_tip(&self, tip: &str) {
            if let Ok(mut t) = TIP.lock() { if *t == tip { return; } *t = tip.to_string(); }
            unsafe {
                let mut d = tray_data(h(self.hwnd));
                d.flags = NIF_TIP;
                copy_wide(&mut d.tip, tip);
                Shell_NotifyIconW(NIM_MODIFY, &d);
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            TRAY_HWND.store(0, Ordering::SeqCst);
            unsafe {
                let d = tray_data(h(self.hwnd));
                Shell_NotifyIconW(NIM_DELETE, &d);
                DestroyWindow(h(self.hwnd));
            }
        }
    }

    /// One-off balloon/toast from the tray icon (any thread).
    pub fn tray_notify(title: &str, text: &str) {
        let hwnd = TRAY_HWND.load(Ordering::SeqCst);
        if hwnd == 0 { return; }
        unsafe {
            let mut d = tray_data(h(hwnd));
            d.flags = NIF_INFO;
            copy_wide(&mut d.info, text);
            copy_wide(&mut d.info_title, title);
            d.info_flags = 1 /* NIIF_INFO */ | 0x80 /* RESPECT_QUIET_TIME */;
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    // ------------------------------------------------------------ monitors

    unsafe extern "system" fn monitor_cb(monitor: HANDLE, _: HANDLE, _: *mut c_void, data: isize) -> BOOL {
        let out = &mut *(data as *mut Vec<MonitorInfo>);
        let mut info = MonitorInfoEx { size: std::mem::size_of::<MonitorInfoEx>() as u32, monitor: WinRect::default(),
            work: WinRect::default(), flags: 0, device: [0; 32] };
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            let device = from_wide(&info.device);
            out.push(MonitorInfo {
                number: display_number(&device),
                name: String::new(),
                width: info.monitor.right - info.monitor.left,
                height: info.monitor.bottom - info.monitor.top,
                primary: info.flags & 1 != 0,
                device,
            });
        }
        1
    }

    /// Friendly monitor model names keyed by GDI device name.
    fn friendly_names() -> Vec<(String, String)> {
        let mut out = Vec::new();
        unsafe {
            let (mut np, mut nm) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(2 /* QDC_ONLY_ACTIVE_PATHS */, &mut np, &mut nm) != 0 { return out; }
            let mut paths = vec![PathInfo::default(); np as usize];
            let mut modes = vec![ModeInfo::default(); nm as usize];
            if QueryDisplayConfig(2, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), std::ptr::null_mut()) != 0 { return out; }
            paths.truncate(np as usize);
            for p in &paths {
                let mut src = SourceName { header: DevHeader { kind: 1, size: std::mem::size_of::<SourceName>() as u32,
                    adapter: p.source.adapter, id: p.source.id }, gdi: [0; 32] };
                if DisplayConfigGetDeviceInfo(&mut src.header) != 0 { continue; }
                let mut tgt: TargetName = std::mem::zeroed();
                tgt.header = DevHeader { kind: 2, size: std::mem::size_of::<TargetName>() as u32, adapter: p.target.adapter, id: p.target.id };
                if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 { continue; }
                let name = from_wide(&tgt.friendly);
                if !name.trim().is_empty() { out.push((from_wide(&src.gdi), name.trim().to_string())); }
            }
        }
        out
    }

    pub fn list_monitors() -> Vec<MonitorInfo> {
        let mut out: Vec<MonitorInfo> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(monitor_cb), &mut out as *mut _ as isize); }
        let names = friendly_names();
        for m in &mut out {
            m.name = names.iter().find(|(d, _)| d.eq_ignore_ascii_case(&m.device)).map(|(_, n)| n.clone())
                .unwrap_or_else(|| if m.number > 0 { format!("Display {}", m.number) } else { "Display".into() });
        }
        out.sort_by_key(|m| (m.number, m.device.clone()));
        out
    }

    // ------------------------------------------------------------ autostart

    fn run_command() -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        Some(format!("\"{}\" --tray", exe.display()))
    }

    fn with_run_key<R>(write: bool, f: impl FnOnce(isize) -> R) -> Option<R> {
        unsafe {
            let mut key = 0isize;
            let access = if write { 0x0001 | 0x0002 } else { 0x0001 }; // QUERY_VALUE | SET_VALUE
            if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, access, &mut key) != 0 { return None; }
            let r = f(key);
            RegCloseKey(key);
            Some(r)
        }
    }

    fn read_run_value() -> Option<String> {
        with_run_key(false, |key| unsafe {
            let name = wide(RUN_VALUE);
            let mut kind = 0u32;
            let mut len = 0u32;
            if RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut kind, std::ptr::null_mut(), &mut len) != 0 || kind != 1 { return None; }
            let mut buf = vec![0u16; (len as usize / 2) + 1];
            let mut len2 = (buf.len() * 2) as u32;
            if RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut kind, buf.as_mut_ptr() as *mut u8, &mut len2) != 0 { return None; }
            Some(from_wide(&buf))
        }).flatten()
    }

    pub fn autostart_enabled() -> bool { read_run_value().is_some() }

    pub fn set_autostart(on: bool) -> bool {
        with_run_key(true, |key| unsafe {
            let name = wide(RUN_VALUE);
            if on {
                let Some(cmd) = run_command() else { return false };
                let data = wide(&cmd);
                RegSetValueExW(key, name.as_ptr(), 0, 1 /* REG_SZ */, data.as_ptr() as *const u8, (data.len() * 2) as u32) == 0
            } else {
                let r = RegDeleteValueW(key, name.as_ptr());
                r == 0 || r == 2 /* not found */
            }
        }).unwrap_or(false)
    }

    /// If the app was moved, point the startup entry at the new location.
    pub fn refresh_autostart_path() {
        if let (Some(current), Some(wanted)) = (read_run_value(), run_command()) {
            if !current.eq_ignore_ascii_case(&wanted) { set_autostart(true); }
        }
    }
}

// ======================================================================= stubs

#[cfg(not(windows))]
mod stub {
    use super::{display_number, MonitorInfo};
    use std::sync::atomic::{AtomicBool, Ordering};
    static AUTOSTART: AtomicBool = AtomicBool::new(false);

    pub fn set_window_icons(_: isize) {}
    #[allow(dead_code)]
    pub fn show_window(_: isize) {}
    pub fn hide_window(_: isize) {}
    pub fn window_visible(_: isize) -> bool { true }
    #[allow(dead_code)]
    pub fn window_minimized(_: isize) -> bool { false }
    pub fn prepare_hidden_start(_: isize) {}
    pub fn finish_hidden_start(_: isize, _: bool) {}
    pub struct Tray;
    impl Tray {
        pub fn create(_: isize, _: &str) -> Option<Tray> { Some(Tray) }
        pub fn set_tip(&self, _: &str) {}
    }
    impl Drop for Tray { fn drop(&mut self) {} }
    pub fn tray_notify(_: &str, _: &str) {}
    pub fn list_monitors() -> Vec<MonitorInfo> {
        [("\\\\.\\DISPLAY1", "ASUS VG27AQ", 2560, 1440, true), ("\\\\.\\DISPLAY2", "DELL S2421H", 1920, 1080, false)]
            .iter().map(|(d, n, w, h, p)| MonitorInfo { device: d.to_string(), name: n.to_string(), number: display_number(d), width: *w, height: *h, primary: *p })
            .collect()
    }
    pub fn autostart_enabled() -> bool { AUTOSTART.load(Ordering::SeqCst) }
    pub fn set_autostart(on: bool) -> bool { AUTOSTART.store(on, Ordering::SeqCst); true }
    pub fn refresh_autostart_path() {}
}
