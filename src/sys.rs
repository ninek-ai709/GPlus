//! Thin platform layer. Everything Windows-specific lives here.
//! On other platforms (used only for development screenshots) the functions are harmless stubs.

#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
pub use stub::*;

/// What the scheduler managed to set up, shown in the UI.
#[derive(Clone, Copy, Default)]
pub struct SchedInfo {
    pub off_core0: bool,
}

// ======================================================================= Windows

#[cfg(windows)]
mod win {
    #![allow(non_snake_case, clippy::upper_case_acronyms)]
    use super::SchedInfo;
    use std::ffi::{c_char, c_void, CString};
    use std::path::Path;

    type HANDLE = *mut c_void;
    type HWND = *mut c_void;
    type BOOL = i32;

    #[repr(C)]
    #[derive(Default)]
    struct POINT { x: i32, y: i32 }
    #[repr(C)]
    #[derive(Default)]
    struct MSG { hwnd: usize, message: u32, wparam: usize, lparam: isize, time: u32, pt: POINT, private: u32 }
    #[repr(C)]
    struct WinRect { left: i32, top: i32, right: i32, bottom: i32 }
    #[repr(C)]
    struct MonitorInfoEx { size: u32, monitor: WinRect, work: WinRect, flags: u32, device: [u16; 32] }
    #[repr(C)]
    struct PowerThrottlingState { version: u32, control_mask: u32, state_mask: u32 }
    #[repr(C)]
    struct LogicalProcInfo { mask: usize, relationship: u32, _pad: u32, _union: [u64; 2] }

    type WinEventProc = unsafe extern "system" fn(HANDLE, u32, HWND, i32, i32, u32, u32);
    type MonitorEnumProc = unsafe extern "system" fn(HANDLE, HANDLE, *mut c_void, isize) -> BOOL;
    type EnumWindowsProc = unsafe extern "system" fn(HWND, isize) -> BOOL;
    type SetProcessInformationFn = unsafe extern "system" fn(HANDLE, i32, *const c_void, u32) -> BOOL;

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> HWND;
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
        fn EnumDisplayMonitors(dc: HANDLE, clip: *const c_void, cb: Option<MonitorEnumProc>, data: isize) -> BOOL;
        fn GetMonitorInfoW(monitor: HANDLE, info: *mut MonitorInfoEx) -> BOOL;
        fn SetWinEventHook(min: u32, max: u32, module: HANDLE, cb: Option<WinEventProc>, pid: u32, tid: u32, flags: u32) -> HANDLE;
        fn UnhookWinEvent(hook: HANDLE) -> BOOL;
        fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> BOOL;
        fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> BOOL;
        fn DispatchMessageW(msg: *const MSG) -> isize;
        fn PostThreadMessageW(tid: u32, msg: u32, wparam: usize, lparam: isize) -> BOOL;
        fn SetTimer(hwnd: HWND, id: usize, ms: u32, cb: *const c_void) -> usize;
        fn KillTimer(hwnd: HWND, id: usize) -> BOOL;
        fn EnumWindows(cb: Option<EnumWindowsProc>, data: isize) -> BOOL;
        fn IsWindowVisible(hwnd: HWND) -> BOOL;
        fn GetWindow(hwnd: HWND, cmd: u32) -> HWND;
        fn GetWindowTextW(hwnd: HWND, buf: *mut u16, len: i32) -> i32;
        fn GetWindowTextLengthW(hwnd: HWND) -> i32;
        fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
        fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
        fn SetForegroundWindow(hwnd: HWND) -> BOOL;
        fn IsIconic(hwnd: HWND) -> BOOL;
        fn GetAsyncKeyState(key: i32) -> i16;
        fn GetSystemMetrics(index: i32) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateDCW(driver: *const u16, device: *const u16, output: *const u16, init: *const c_void) -> HANDLE;
        fn DeleteDC(dc: HANDLE) -> BOOL;
        fn GetDeviceGammaRamp(dc: HANDLE, ramp: *mut c_void) -> BOOL;
        fn SetDeviceGammaRamp(dc: HANDLE, ramp: *const c_void) -> BOOL;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
        fn QueryFullProcessImageNameW(process: HANDLE, flags: u32, name: *mut u16, size: *mut u32) -> BOOL;
        fn CloseHandle(handle: HANDLE) -> BOOL;
        fn LoadLibraryA(name: *const c_char) -> HANDLE;
        fn GetModuleHandleA(name: *const c_char) -> HANDLE;
        fn GetProcAddress(module: HANDLE, name: *const c_char) -> *mut c_void;
        fn GetCurrentThreadId() -> u32;
        fn GetCurrentThread() -> HANDLE;
        fn GetCurrentProcess() -> HANDLE;
        fn SetThreadPriority(thread: HANDLE, priority: i32) -> BOOL;
        fn SetPriorityClass(process: HANDLE, class: u32) -> BOOL;
        fn GetProcessAffinityMask(process: HANDLE, proc_mask: *mut usize, sys_mask: *mut usize) -> BOOL;
        fn SetProcessAffinityMask(process: HANDLE, mask: usize) -> BOOL;
        fn GetLogicalProcessorInformation(buf: *mut LogicalProcInfo, len: *mut u32) -> BOOL;
        fn K32EmptyWorkingSet(process: HANDLE) -> BOOL;
        fn CreateMutexW(attrs: *const c_void, owner: BOOL, name: *const u16) -> HANDLE;
        fn GetLastError() -> u32;
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const c_void, size: u32) -> i32;
        fn DwmGetWindowAttribute(hwnd: HWND, attr: u32, value: *mut c_void, size: u32) -> i32;
    }

    const WM_QUIT: u32 = 0x0012;
    const WM_TIMER: u32 = 0x0113;
    pub const WM_APP_WAKE: u32 = 0x8000 + 1;
    const PM_NOREMOVE: u32 = 0;

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }
    fn cstr(s: &str) -> CString { CString::new(s).unwrap_or_default() }

    // ------------------------------------------------------------ single instance

    /// Returns false (and focuses the running copy) when another instance is already open.
    pub fn claim_single_instance(window_title: &str) -> bool {
        unsafe {
            let name = wide("Local\\GammaBooster.SingleInstance");
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            const ERROR_ALREADY_EXISTS: u32 = 183;
            if !handle.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                let title = wide(window_title);
                let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
                if !hwnd.is_null() {
                    ShowWindow(hwnd, 5 /* SW_SHOW: it may be hidden in the tray */);
                    if IsIconic(hwnd) != 0 { ShowWindow(hwnd, 9 /* SW_RESTORE */); }
                    SetForegroundWindow(hwnd);
                }
                return false;
            }
            // The handle is intentionally leaked: it must live as long as the process.
            true
        }
    }

    // ------------------------------------------------------------ scheduling

    /// Keeps the process off physical core 0 (and its SMT sibling) when the CPU has enough cores,
    /// and starts at below-normal priority so games always win the scheduler.
    pub fn init_scheduling() -> SchedInfo {
        let mut info = SchedInfo::default();
        unsafe {
            let process = GetCurrentProcess();
            SetPriorityClass(process, 0x0000_4000 /* BELOW_NORMAL */);

            let (mut proc_mask, mut sys_mask) = (0usize, 0usize);
            if GetProcessAffinityMask(process, &mut proc_mask, &mut sys_mask) == 0 { return info; }
            if sys_mask.count_ones() < 4 { return info; }

            let core0 = core0_mask().unwrap_or(1);
            let wanted = proc_mask & !core0;
            if wanted != 0 && wanted.count_ones() >= 2 && SetProcessAffinityMask(process, wanted) != 0 {
                info.off_core0 = true;
            }
        }
        info
    }

    /// Mask of the logical processors that share physical core 0.
    unsafe fn core0_mask() -> Option<usize> {
        let mut len = 0u32;
        GetLogicalProcessorInformation(std::ptr::null_mut(), &mut len);
        let count = len as usize / std::mem::size_of::<LogicalProcInfo>();
        if count == 0 { return None; }
        let mut buf: Vec<LogicalProcInfo> = Vec::with_capacity(count);
        if GetLogicalProcessorInformation(buf.as_mut_ptr(), &mut len) == 0 { return None; }
        buf.set_len((len as usize / std::mem::size_of::<LogicalProcInfo>()).min(count));
        buf.iter().find(|e| e.relationship == 0 /* RelationProcessorCore */ && e.mask & 1 != 0).map(|e| e.mask)
    }

    /// Background = Windows 11 Efficiency mode (EcoQoS + idle priority).
    /// Foreground = normal clocks, below-normal priority, so the UI animates smoothly.
    pub fn set_efficiency_mode(background: bool) {
        unsafe {
            let process = GetCurrentProcess();
            SetPriorityClass(process, if background { 0x0000_0040 /* IDLE */ } else { 0x0000_4000 /* BELOW_NORMAL */ });
            let kernel = GetModuleHandleA(cstr("kernel32.dll").as_ptr());
            if kernel.is_null() { return; }
            let f = GetProcAddress(kernel, cstr("SetProcessInformation").as_ptr());
            if f.is_null() { return; }
            let set: SetProcessInformationFn = std::mem::transmute(f);
            // EXECUTION_SPEED (1) | IGNORE_TIMER_RESOLUTION (4)
            let state = PowerThrottlingState { version: 1, control_mask: 1 | 4, state_mask: if background { 1 | 4 } else { 0 } };
            set(process, 4 /* ProcessPowerThrottling */, &state as *const _ as *const c_void,
                std::mem::size_of::<PowerThrottlingState>() as u32);
        }
    }

    /// Whether the primary mouse button is physically held right now (honours swapped buttons).
    pub fn primary_mouse_down() -> Option<bool> {
        unsafe {
            const SM_SWAPBUTTON: i32 = 23;
            let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { 0x02 } else { 0x01 }; // VK_RBUTTON : VK_LBUTTON
            Some(GetAsyncKeyState(key) as u16 & 0x8000 != 0)
        }
    }

    /// Hands unused memory pages back to Windows (used when minimized).
    pub fn trim_memory() { unsafe { K32EmptyWorkingSet(GetCurrentProcess()); } }

    /// The worker sleeps almost always; when it wakes it must react instantly even under game load.
    pub fn boost_current_thread() { unsafe { SetThreadPriority(GetCurrentThread(), 15 /* TIME_CRITICAL */); } }

    // ------------------------------------------------------------ window styling

    /// Windows 11 rounded corners, dark frame and a subtle border colour for the borderless window.
    pub fn style_window(hwnd: isize, border_rgb: [u8; 3]) {
        let hwnd = hwnd as HWND;
        if hwnd.is_null() { return; }
        unsafe {
            let dark: i32 = 1;
            DwmSetWindowAttribute(hwnd, 20, &dark as *const _ as *const c_void, 4); // immersive dark mode
            let round: i32 = 2; // DWMWCP_ROUND
            DwmSetWindowAttribute(hwnd, 33, &round as *const _ as *const c_void, 4);
            let colorref: u32 = border_rgb[0] as u32 | (border_rgb[1] as u32) << 8 | (border_rgb[2] as u32) << 16;
            DwmSetWindowAttribute(hwnd, 34, &colorref as *const _ as *const c_void, 4);
        }
    }

    // ------------------------------------------------------------ worker message loop

    #[derive(Clone, Copy)]
    pub struct Waker { tid: u32 }
    impl Waker {
        pub fn wake(&self) { unsafe { PostThreadMessageW(self.tid, WM_APP_WAKE, 0, 0); } }
        pub fn quit(&self) { unsafe { PostThreadMessageW(self.tid, WM_QUIT, 0, 0); } }
    }

    /// Creates the calling thread's message queue and returns a handle other threads can wake it with.
    pub fn current_waker() -> Waker {
        unsafe {
            let mut msg = MSG::default();
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            Waker { tid: GetCurrentThreadId() }
        }
    }

    pub enum Wake { Changed, Tick }

    unsafe extern "system" fn on_foreground(_: HANDLE, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
        PostThreadMessageW(GetCurrentThreadId(), WM_APP_WAKE, 0, 0);
    }

    /// Blocks on the thread's message queue. Calls `handler` on every wake.
    /// Foreground changes arrive through a WinEvent hook, so nothing polls while idle.
    /// Returns when `handler` returns false or WM_QUIT arrives.
    pub fn run_loop(tick_ms: u32, mut handler: impl FnMut(Wake) -> bool) -> bool {
        unsafe {
            const EVENT_SYSTEM_FOREGROUND: u32 = 3;
            let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(),
                Some(on_foreground), 0, 0, 0 /* WINEVENT_OUTOFCONTEXT */);
            let hooked = !hook.is_null();
            // Without the hook, fall back to a gentle 1 s check.
            let timer = SetTimer(std::ptr::null_mut(), 0, if hooked { tick_ms } else { 1000 }, std::ptr::null());
            if !handler(Wake::Changed) { cleanup(hook, timer); return hooked; }
            let mut msg = MSG::default();
            loop {
                let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if r <= 0 { break; }
                let keep = match msg.message {
                    WM_APP_WAKE => {
                        // Collapse a burst of wakes (e.g. slider drags) into a single apply.
                        let mut extra = MSG::default();
                        while PeekMessageW(&mut extra, std::ptr::null_mut(), WM_APP_WAKE, WM_APP_WAKE, 1) != 0 {}
                        handler(Wake::Changed)
                    }
                    WM_TIMER => handler(Wake::Tick),
                    _ => { DispatchMessageW(&msg); true }
                };
                if !keep { break; }
            }
            cleanup(hook, timer);
            hooked
        }
    }

    unsafe fn cleanup(hook: HANDLE, timer: usize) {
        if !hook.is_null() { UnhookWinEvent(hook); }
        if timer != 0 { KillTimer(std::ptr::null_mut(), timer); }
    }

    // ------------------------------------------------------------ processes & windows

    fn exe_of_pid(pid: u32) -> Option<String> {
        unsafe {
            let process = OpenProcess(0x1000 /* QUERY_LIMITED_INFORMATION */, 0, pid);
            if process.is_null() { return None; }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(process);
            if !ok { return None; }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned())
        }
    }

    /// (pid, exe file name) of the focused window.
    pub fn foreground() -> Option<(u32, HWNDValue)> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() { return None; }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 { return None; }
            Some((pid, hwnd as isize))
        }
    }
    pub type HWNDValue = isize;

    pub fn exe_for(pid: u32) -> Option<String> { exe_of_pid(pid) }

    /// Visible top-level app windows as (exe, title), for the "Pick running game" list.
    pub fn list_app_windows() -> Vec<(String, String)> {
        unsafe extern "system" fn cb(hwnd: HWND, data: isize) -> BOOL {
            let out = &mut *(data as *mut Vec<(u32, String)>);
            if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, 4 /* GW_OWNER */).is_null() { return 1; }
            let mut cloaked: u32 = 0;
            if DwmGetWindowAttribute(hwnd, 14, &mut cloaked as *mut _ as *mut c_void, 4) == 0 && cloaked != 0 { return 1; }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 { return 1; }
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if n <= 0 { return 1; }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            out.push((pid, String::from_utf16_lossy(&buf[..n as usize])));
            1
        }
        let mut raw: Vec<(u32, String)> = Vec::new();
        unsafe { EnumWindows(Some(cb), &mut raw as *mut _ as isize); }
        let mut out: Vec<(String, String)> = Vec::new();
        for (pid, title) in raw {
            if let Some(exe) = exe_of_pid(pid) {
                if !out.iter().any(|(e, _)| e.eq_ignore_ascii_case(&exe)) { out.push((exe, title)); }
            }
        }
        out
    }

    // ------------------------------------------------------------ gamma ramps

    pub type Ramp = [u16; 768];

    unsafe extern "system" fn monitor_cb(monitor: HANDLE, _: HANDLE, _: *mut c_void, data: isize) -> BOOL {
        let out = &mut *(data as *mut Vec<Vec<u16>>);
        let mut info = MonitorInfoEx {
            size: std::mem::size_of::<MonitorInfoEx>() as u32,
            monitor: WinRect { left: 0, top: 0, right: 0, bottom: 0 },
            work: WinRect { left: 0, top: 0, right: 0, bottom: 0 },
            flags: 0, device: [0; 32],
        };
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            let end = info.device.iter().position(|&c| c == 0).unwrap_or(32);
            let mut name = info.device[..end].to_vec();
            name.push(0);
            out.push(name);
        }
        1
    }

    /// Device names of all active monitors (NUL-terminated UTF-16).
    pub fn monitors() -> Vec<Vec<u16>> {
        let mut out: Vec<Vec<u16>> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(monitor_cb), &mut out as *mut _ as isize); }
        out
    }

    fn with_dc<R>(device: &[u16], f: impl FnOnce(HANDLE) -> R) -> Option<R> {
        unsafe {
            let driver = wide("DISPLAY");
            let dc = CreateDCW(driver.as_ptr(), device.as_ptr(), std::ptr::null(), std::ptr::null());
            if dc.is_null() { return None; }
            let r = f(dc);
            DeleteDC(dc);
            Some(r)
        }
    }

    pub fn get_ramp(device: &[u16]) -> Option<Ramp> {
        with_dc(device, |dc| {
            let mut ramp = [0u16; 768];
            if unsafe { GetDeviceGammaRamp(dc, ramp.as_mut_ptr() as *mut c_void) } != 0 { Some(ramp) } else { None }
        }).flatten()
    }

    pub fn set_ramp(device: &[u16], ramp: &Ramp) -> bool {
        with_dc(device, |dc| unsafe { SetDeviceGammaRamp(dc, ramp.as_ptr() as *const c_void) != 0 }).unwrap_or(false)
    }

    // ------------------------------------------------------------ NVIDIA digital vibrance

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Dvc { version: u32, current: i32, min: i32, max: i32 }
    type NvInit = unsafe extern "C" fn() -> i32;
    type NvEnum = unsafe extern "C" fn(i32, *mut *mut c_void) -> i32;
    type NvGet = unsafe extern "C" fn(*mut c_void, i32, *mut Dvc) -> i32;
    type NvSet = unsafe extern "C" fn(*mut c_void, i32, i32) -> i32;
    type NvName = unsafe extern "C" fn(*mut c_void, *mut [c_char; 64]) -> i32;

    /// Each NVIDIA display: handle, original vibrance info, and its Windows device name
    /// (e.g. `\\.\DISPLAY1`) when the driver reports it.
    pub struct Nvidia { set: Option<NvSet>, displays: Vec<(*mut c_void, Dvc, Option<String>)> }

    unsafe fn fn_from<T: Copy>(p: *mut c_void) -> Option<T> { if p.is_null() { None } else { Some(std::mem::transmute_copy(&p)) } }

    impl Nvidia {
        pub fn new() -> Self {
            let none = Self { set: None, displays: Vec::new() };
            unsafe {
                let lib = LoadLibraryA(cstr("nvapi64.dll").as_ptr());
                if lib.is_null() { return none; }
                let q = GetProcAddress(lib, cstr("nvapi_QueryInterface").as_ptr());
                if q.is_null() { return none; }
                let query: unsafe extern "C" fn(u32) -> *mut c_void = std::mem::transmute(q);
                let (Some(init), Some(enumerate), Some(get), Some(set)) = (
                    fn_from::<NvInit>(query(0x0150_E828)), fn_from::<NvEnum>(query(0x9ABD_D40D)),
                    fn_from::<NvGet>(query(0x4085_DE45)), fn_from::<NvSet>(query(0x1724_09B4)),
                ) else { return none; };
                let name_of = fn_from::<NvName>(query(0x22A7_8B05));
                if init() != 0 { return none; }
                let mut displays = Vec::new();
                for i in 0..16 {
                    let mut h = std::ptr::null_mut();
                    if enumerate(i, &mut h) != 0 { break; }
                    let mut d = Dvc { version: std::mem::size_of::<Dvc>() as u32 | (1 << 16), current: 0, min: 0, max: 0 };
                    if get(h, 0, &mut d) == 0 {
                        let name = name_of.and_then(|f| {
                            let mut buf = [0 as c_char; 64];
                            if f(h, &mut buf) != 0 { return None; }
                            let bytes: Vec<u8> = buf.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
                            Some(String::from_utf8_lossy(&bytes).into_owned()).filter(|s| !s.is_empty())
                        });
                        displays.push((h, d, name));
                    }
                }
                if displays.is_empty() { return none; }
                Self { set: Some(set), displays }
            }
        }
        pub fn available(&self) -> bool { self.set.is_some() }
        /// 50 = the user's own NVIDIA Control Panel level, 100 = maximum.
        /// Displays listed in `off` keep their original level. If the driver didn't report a
        /// display's name, it follows the setting (we can't tell which monitor it is).
        pub fn apply(&self, vibrance: i32, off: &[String]) {
            let Some(set) = self.set else { return };
            for (h, o, name) in &self.displays {
                let excluded = name.as_ref().is_some_and(|n| off.iter().any(|x| x.eq_ignore_ascii_case(n)));
                let level = if excluded || vibrance == 50 { o.current } else if vibrance < 50 { o.min }
                    else { o.min + ((vibrance - 50) as f32 / 50.0 * (o.max - o.min) as f32).round() as i32 };
                unsafe { set(*h, 0, level); }
            }
        }
        pub fn restore(&self) {
            let Some(set) = self.set else { return };
            for (h, o, _) in &self.displays { unsafe { set(*h, 0, o.current); } }
        }
    }

    // ------------------------------------------------------------ full-screen colour matrix

    #[repr(C)]
    struct MagColorEffect { transform: [f32; 25] }
    type MagBool = unsafe extern "system" fn() -> BOOL;
    type MagSet = unsafe extern "system" fn(*const MagColorEffect) -> BOOL;

    pub struct ScreenFilter { set: Option<MagSet>, uninit: Option<MagBool> }

    impl ScreenFilter {
        /// Must be created, used and dropped on the same thread.
        pub fn new() -> Self {
            let none = Self { set: None, uninit: None };
            unsafe {
                let lib = LoadLibraryA(cstr("Magnification.dll").as_ptr());
                if lib.is_null() { return none; }
                let init = GetProcAddress(lib, cstr("MagInitialize").as_ptr());
                let set = GetProcAddress(lib, cstr("MagSetFullscreenColorEffect").as_ptr());
                let uninit = GetProcAddress(lib, cstr("MagUninitialize").as_ptr());
                if init.is_null() || set.is_null() || uninit.is_null() { return none; }
                let init: MagBool = std::mem::transmute(init);
                if init() == 0 { return none; }
                Self { set: Some(std::mem::transmute::<*mut c_void, MagSet>(set)), uninit: Some(std::mem::transmute::<*mut c_void, MagBool>(uninit)) }
            }
        }
        pub fn available(&self) -> bool { self.set.is_some() }
        /// `m` is a 3x3 matrix in column-vector convention (out = m * rgb).
        pub fn apply(&self, m: [[f64; 3]; 3]) -> bool {
            let Some(set) = self.set else { return false };
            let mut e = MagColorEffect { transform: [0.0; 25] };
            for (i, row) in m.iter().enumerate() {
                for (j, v) in row.iter().enumerate() { e.transform[j * 5 + i] = *v as f32; }
            }
            e.transform[18] = 1.0;
            e.transform[24] = 1.0;
            unsafe { set(&e) != 0 }
        }
    }
    impl Drop for ScreenFilter {
        fn drop(&mut self) {
            if self.set.is_some() {
                self.apply([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
                if let Some(f) = self.uninit { unsafe { f(); } }
            }
        }
    }
}

// ======================================================================= stubs (non-Windows dev builds)

#[cfg(not(windows))]
mod stub {
    use super::SchedInfo;
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
    use std::sync::Mutex;
    use std::time::Duration;

    pub fn claim_single_instance(_: &str) -> bool { true }
    pub fn init_scheduling() -> SchedInfo { SchedInfo { off_core0: true } }
    pub fn set_efficiency_mode(_: bool) {}
    pub fn trim_memory() {}
    pub fn primary_mouse_down() -> Option<bool> { None }
    pub fn boost_current_thread() {}
    #[allow(dead_code)]
    pub fn style_window(_: isize, _: [u8; 3]) {}
    static CHANNEL: Mutex<Option<Sender<bool>>> = Mutex::new(None);
    thread_local! { static RX: std::cell::RefCell<Option<Receiver<bool>>> = const { std::cell::RefCell::new(None) }; }

    #[derive(Clone, Copy)]
    pub struct Waker;
    impl Waker {
        pub fn wake(&self) { if let Some(tx) = CHANNEL.lock().unwrap().as_ref() { let _ = tx.send(true); } }
        pub fn quit(&self) { if let Some(tx) = CHANNEL.lock().unwrap().as_ref() { let _ = tx.send(false); } }
    }
    pub fn current_waker() -> Waker {
        let (tx, rx) = channel();
        *CHANNEL.lock().unwrap() = Some(tx);
        RX.with(|r| *r.borrow_mut() = Some(rx));
        Waker
    }
    pub enum Wake { Changed, Tick }
    pub fn run_loop(tick_ms: u32, mut handler: impl FnMut(Wake) -> bool) -> bool {
        if !handler(Wake::Changed) { return true; }
        RX.with(|r| {
            let r = r.borrow();
            let Some(rx) = r.as_ref() else { return };
            loop {
                let keep = match rx.recv_timeout(Duration::from_millis(tick_ms as u64)) {
                    Ok(true) => { while let Ok(true) = rx.try_recv() {} handler(Wake::Changed) }
                    Ok(false) | Err(RecvTimeoutError::Disconnected) => false,
                    Err(RecvTimeoutError::Timeout) => handler(Wake::Tick),
                };
                if !keep { break; }
            }
        });
        true
    }

    pub type HWNDValue = isize;
    pub fn foreground() -> Option<(u32, HWNDValue)> { None }
    pub fn exe_for(_: u32) -> Option<String> { None }
    pub fn list_app_windows() -> Vec<(String, String)> {
        vec![("EscapeFromTarkov.exe".into(), "EscapeFromTarkov".into()), ("Discord.exe".into(), "Discord".into()),
             ("obs64.exe".into(), "OBS 31.0".into()), ("CapCut.exe".into(), "CapCut".into())]
    }

    pub type Ramp = [u16; 768];
    pub fn monitors() -> Vec<Vec<u16>> { vec![vec![0]] }
    pub fn get_ramp(_: &[u16]) -> Option<Ramp> { None }
    pub fn set_ramp(_: &[u16], _: &Ramp) -> bool { true }

    pub struct Nvidia;
    impl Nvidia {
        pub fn new() -> Self { Nvidia }
        pub fn available(&self) -> bool { true }
        pub fn apply(&self, _: i32, _: &[String]) {}
        pub fn restore(&self) {}
    }
    pub struct ScreenFilter;
    impl ScreenFilter {
        pub fn new() -> Self { ScreenFilter }
        pub fn available(&self) -> bool { true }
        pub fn apply(&self, _: [[f64; 3]; 3]) -> bool { true }
    }
}
