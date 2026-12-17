//! NVIDIA driver image sharpening, set per game through the driver's own profile database
//! (the same place NVIDIA Control Panel's "Program Settings" live).
//!
//! Windows has no screen-wide sharpening API, but the NVIDIA driver has a sharpening filter
//! that runs inside the game's own rendering. GPlus writes it into the driver profile that
//! matches the game's .exe, so it costs GPlus nothing while you play. The driver reads its
//! profile when a game starts, so a change shows the next time the game is launched.

/// Outcome of one driver update, shown under the Sharpen slider.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Sharpening is now set in the driver at this strength (0 = removed).
    Applied(i32),
    /// No NVIDIA driver (or its settings API) on this PC.
    NoNvidia,
    /// The driver refused to save (usually needs GPlus to run as administrator).
    Denied,
    /// This driver doesn't know the sharpening setting.
    Unsupported,
    /// Any other driver error code.
    Failed(i32),
}

#[cfg(windows)]
mod imp {
    use super::Outcome;
    use std::ffi::{c_char, c_void, CString};

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    // Driver setting IDs (NVIDIA driver 441.87 and newer).
    const SHARPEN_ENABLED: u32 = 0x0059_8928; // 0 off, 1 on
    const SHARPEN_VALUE: u32 = 0x002E_D8CD; // 0..100 = 0.00..1.00

    // Status codes from nvapi_lite_common.h.
    const OK: i32 = 0;
    const INVALID_USER_PRIVILEGE: i32 = -137;
    const SETTING_NOT_FOUND: i32 = -160;
    const PROFILE_NAME_IN_USE: i32 = -164;
    const EXECUTABLE_NOT_FOUND: i32 = -166;
    const ACCESS_DENIED: i32 = -175;

    // Struct sizes and offsets measured against NVIDIA's nvapi.h (R560) with the Windows
    // x64 compiler: NVDRS_SETTING_V1, NVDRS_APPLICATION_V4, NVDRS_PROFILE_V1.
    const SETTING_SIZE: usize = 12320;
    const SETTING_VER: u32 = SETTING_SIZE as u32 | (1 << 16);
    const SETTING_ID_OFF: usize = 4100;
    const SETTING_TYPE_OFF: usize = 4104; // NVDRS_DWORD_TYPE = 0
    const SETTING_CURRENT_OFF: usize = 8220;
    const APP_SIZE: usize = 20492;
    const APP_VER: u32 = APP_SIZE as u32 | (4 << 16);
    const APP_NAME_OFF: usize = 8;
    const PROFILE_SIZE: usize = 4116;
    const PROFILE_VER: u32 = PROFILE_SIZE as u32 | (1 << 16);
    const PROFILE_NAME_OFF: usize = 4;
    const UNICODE_MAX: usize = 2048;

    type Handle = *mut c_void;
    type Init = unsafe extern "C" fn() -> i32;
    type CreateSession = unsafe extern "C" fn(*mut Handle) -> i32;
    type SessionOp = unsafe extern "C" fn(Handle) -> i32;
    type FindApp = unsafe extern "C" fn(Handle, *const u16, *mut Handle, *mut u8) -> i32;
    type FindProfile = unsafe extern "C" fn(Handle, *const u16, *mut Handle) -> i32;
    type CreateProfile = unsafe extern "C" fn(Handle, *mut u8, *mut Handle) -> i32;
    type CreateApp = unsafe extern "C" fn(Handle, Handle, *mut u8) -> i32;
    type SetSetting = unsafe extern "C" fn(Handle, Handle, *mut u8) -> i32;
    type GetSetting = unsafe extern "C" fn(Handle, Handle, u32, *mut u8) -> i32;
    type DeleteSetting = unsafe extern "C" fn(Handle, Handle, u32) -> i32;

    struct Api {
        create_session: CreateSession, destroy_session: SessionOp, load: SessionOp, save: SessionOp,
        find_app: FindApp, find_profile: FindProfile, create_profile: CreateProfile, create_app: CreateApp,
        set: SetSetting, get: GetSetting, delete: DeleteSetting,
    }

    unsafe fn f<T: Copy>(query: unsafe extern "C" fn(u32) -> *mut c_void, id: u32) -> Option<T> {
        let p = query(id);
        if p.is_null() { None } else { Some(std::mem::transmute_copy(&p)) }
    }

    fn api() -> Option<Api> {
        unsafe {
            let lib = LoadLibraryA(CString::new("nvapi64.dll").ok()?.as_ptr());
            if lib.is_null() { return None; }
            let q = GetProcAddress(lib, CString::new("nvapi_QueryInterface").ok()?.as_ptr());
            if q.is_null() { return None; }
            let query: unsafe extern "C" fn(u32) -> *mut c_void = std::mem::transmute(q);
            let init: Init = f(query, 0x0150_E828)?;
            if init() != OK { return None; }
            Some(Api {
                create_session: f(query, 0x0694_D52E)?,
                destroy_session: f(query, 0xDAD9_CFF8)?,
                load: f(query, 0x375D_BD6B)?,
                save: f(query, 0xFCBC_7E14)?,
                find_app: f(query, 0xEEE5_66B2)?,
                find_profile: f(query, 0x7E4A_9A0B)?,
                create_profile: f(query, 0xCC17_6068)?,
                create_app: f(query, 0x4347_A9DE)?,
                set: f(query, 0x577D_D202)?,
                get: f(query, 0x73BF_8338)?,
                delete: f(query, 0xE4A2_6362)?,
            })
        }
    }

    /// A zeroed, 8-byte aligned buffer for one of the driver's structs.
    fn buffer(size: usize) -> Vec<u64> { vec![0u64; size.div_ceil(8)] }
    fn bytes(b: &mut [u64]) -> *mut u8 { b.as_mut_ptr() as *mut u8 }
    unsafe fn put_u32(b: &mut [u64], off: usize, v: u32) { (bytes(b).add(off) as *mut u32).write_unaligned(v); }
    unsafe fn get_u32(b: &mut [u64], off: usize) -> u32 { (bytes(b).add(off) as *const u32).read_unaligned() }
    unsafe fn put_wstr(b: &mut [u64], off: usize, s: &str) {
        let dst = bytes(b).add(off) as *mut u16;
        for (i, unit) in s.encode_utf16().take(UNICODE_MAX - 1).enumerate() { dst.add(i).write_unaligned(unit); }
    }
    fn wstr(s: &str) -> Vec<u16> {
        let mut v: Vec<u16> = s.encode_utf16().take(UNICODE_MAX - 1).collect();
        v.resize(UNICODE_MAX, 0);
        v
    }

    struct Session<'a> { api: &'a Api, h: Handle }
    impl Drop for Session<'_> {
        fn drop(&mut self) { unsafe { (self.api.destroy_session)(self.h); } }
    }

    fn map_err(code: i32) -> Outcome {
        match code {
            INVALID_USER_PRIVILEGE | ACCESS_DENIED => Outcome::Denied,
            SETTING_NOT_FOUND => Outcome::Unsupported,
            c => Outcome::Failed(c),
        }
    }

    /// Sets (amount > 0) or removes (amount == 0) driver sharpening for `exe`.
    pub fn apply(exe: &str, friendly_name: &str, amount: i32) -> Outcome {
        let exe = exe.trim();
        if exe.is_empty() { return Outcome::Applied(0); }
        let exe = if exe.to_ascii_lowercase().ends_with(".exe") { exe.to_string() } else { format!("{exe}.exe") };
        let Some(api) = api() else { return Outcome::NoNvidia };
        let amount = amount.clamp(0, 100);
        unsafe {
            let mut h: Handle = std::ptr::null_mut();
            let rc = (api.create_session)(&mut h);
            if rc != OK || h.is_null() { return map_err(rc); }
            let session = Session { api: &api, h };
            let rc = (api.load)(session.h);
            if rc != OK { return map_err(rc); }

            // Find the driver profile this .exe belongs to (NVIDIA ships profiles for most games).
            let mut profile: Handle = std::ptr::null_mut();
            let mut app = buffer(APP_SIZE);
            put_u32(&mut app, 0, APP_VER);
            let name = wstr(&exe);
            let rc = (api.find_app)(session.h, name.as_ptr(), &mut profile, bytes(&mut app));
            if rc == EXECUTABLE_NOT_FOUND || (rc == OK && profile.is_null()) {
                if amount == 0 { return Outcome::Applied(0); } // nothing of ours to remove
                // No profile yet: make one named after the game and attach the .exe to it.
                let label = format!("GPlus - {}", if friendly_name.trim().is_empty() { exe.as_str() } else { friendly_name.trim() });
                let mut pinfo = buffer(PROFILE_SIZE);
                put_u32(&mut pinfo, 0, PROFILE_VER);
                put_wstr(&mut pinfo, PROFILE_NAME_OFF, &label);
                let rc = (api.create_profile)(session.h, bytes(&mut pinfo), &mut profile);
                if rc == PROFILE_NAME_IN_USE {
                    let pname = wstr(&label);
                    let rc = (api.find_profile)(session.h, pname.as_ptr(), &mut profile);
                    if rc != OK { return map_err(rc); }
                } else if rc != OK {
                    return map_err(rc);
                }
                let mut new_app = buffer(APP_SIZE);
                put_u32(&mut new_app, 0, APP_VER);
                put_wstr(&mut new_app, APP_NAME_OFF, &exe);
                let rc = (api.create_app)(session.h, profile, bytes(&mut new_app));
                if rc != OK { return map_err(rc); }
            } else if rc != OK {
                return map_err(rc);
            }

            if amount > 0 {
                for (id, value) in [(SHARPEN_ENABLED, 1u32), (SHARPEN_VALUE, amount as u32)] {
                    let mut s = buffer(SETTING_SIZE);
                    put_u32(&mut s, 0, SETTING_VER);
                    put_u32(&mut s, SETTING_ID_OFF, id);
                    put_u32(&mut s, SETTING_TYPE_OFF, 0);
                    put_u32(&mut s, SETTING_CURRENT_OFF, value);
                    let rc = (api.set)(session.h, profile, bytes(&mut s));
                    if rc != OK { return map_err(rc); }
                }
            } else {
                // Back to the driver's default for this game.
                for id in [SHARPEN_ENABLED, SHARPEN_VALUE] {
                    let rc = (api.delete)(session.h, profile, id);
                    if rc != OK && rc != SETTING_NOT_FOUND { return map_err(rc); }
                }
            }
            let rc = (api.save)(session.h);
            if rc != OK { return map_err(rc); }

            // Read it back from a fresh load, so "Applied" means the driver really kept it.
            // (Reloading invalidates profile handles, so look the game up again.)
            let rc = (api.load)(session.h);
            if rc != OK { return map_err(rc); }
            let mut again: Handle = std::ptr::null_mut();
            let mut app = buffer(APP_SIZE);
            put_u32(&mut app, 0, APP_VER);
            let rc = (api.find_app)(session.h, name.as_ptr(), &mut again, bytes(&mut app));
            if rc != OK { return map_err(rc); }
            let mut check = buffer(SETTING_SIZE);
            put_u32(&mut check, 0, SETTING_VER);
            let rc = (api.get)(session.h, again, SHARPEN_VALUE, bytes(&mut check));
            if amount == 0 { return Outcome::Applied(0); }
            if rc != OK { return map_err(rc); }
            let kept = get_u32(&mut check, SETTING_CURRENT_OFF) as i32;
            if kept == amount { Outcome::Applied(amount) } else { Outcome::Unsupported }
        }
    }
}

#[cfg(windows)]
pub use imp::apply;

#[cfg(not(windows))]
pub fn apply(_exe: &str, _friendly_name: &str, _amount: i32) -> Outcome { Outcome::NoNvidia }
