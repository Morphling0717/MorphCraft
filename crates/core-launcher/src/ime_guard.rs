// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors
// 100% Clean-Room Authored Zero-Hook Win32 Session Keyboard Layout & StickyKeys Guard
// (STRICTLY ZERO WH_KEYBOARD_LL hooks, ZERO DLL injection, ZERO registry writes for keyboard layouts!)

use core_db::Database;
use serde::{Deserialize, Serialize};
use specta::Type;

const INGAME_IME_MOD_IDS: &[&str] = &["imblocker", "ingameime", "imblockerlegacy", "contria"];

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InputGuardStatusDto {
    pub is_windows: bool,
    pub five_shift_sticky_keys_enabled: bool,
    pub instance_has_ingame_ime_mod: bool,
    pub detected_ime_mod_name: Option<String>,
}

/// Checks whether the target instance already has an enabled in-game IME management mod
/// (`IMBlocker` / `IngameIME`) so the launcher automatically defers to Layer 1 mod control.
pub async fn detect_instance_ingame_ime_mod(db: &Database, instance_id: &str) -> Option<String> {
    let rows = db
        .list_instance_files_with_blobs(instance_id, Some("mods"))
        .await
        .ok()?;
    for row in rows {
        if !row.file.enabled {
            continue;
        }
        let lower_id = row
            .blob
            .mod_id
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let lower_path = row.file.relative_path.to_ascii_lowercase();
        if INGAME_IME_MOD_IDS
            .iter()
            .any(|m| lower_id == *m || lower_path.contains(m))
        {
            return Some(
                row.blob
                    .mod_name
                    .unwrap_or_else(|| row.file.relative_path.clone()),
            );
        }
    }
    None
}

pub async fn get_input_guard_status(
    db: &Database,
    instance_id: Option<&str>,
) -> InputGuardStatusDto {
    let detected = match instance_id {
        Some(iid) => detect_instance_ingame_ime_mod(db, iid).await,
        None => None,
    };
    InputGuardStatusDto {
        is_windows: cfg!(target_os = "windows"),
        five_shift_sticky_keys_enabled: is_five_shift_sticky_keys_hotkey_enabled(),
        instance_has_ingame_ime_mod: detected.is_some(),
        detected_ime_mod_name: detected,
    }
}

#[cfg(target_os = "windows")]
mod win32_impl {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, TRUE, WPARAM};
    use windows_sys::Win32::UI::Accessibility::{SKF_HOTKEYACTIVE, STICKYKEYS};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        ActivateKeyboardLayout, GetKeyboardLayout, GetKeyboardLayoutList, HKL, KLF_ACTIVATE,
        KLF_SUBSTITUTE_OK, LoadKeyboardLayoutW, UnloadKeyboardLayout,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
        IsWindowVisible, PostMessageW, SPI_GETSTICKYKEYS, SPI_SETSTICKYKEYS, SPIF_SENDCHANGE,
        SPIF_UPDATEINIFILE, SystemParametersInfoW, WM_INPUTLANGCHANGEREQUEST,
    };

    const US_ENGLISH_KLID_UTF16: &[u16] = &[
        b'0' as u16,
        b'0' as u16,
        b'0' as u16,
        b'0' as u16,
        b'0' as u16,
        b'4' as u16,
        b'0' as u16,
        b'9' as u16,
        0,
    ];
    const LANG_EN_US: usize = 0x0409;

    static EPHEMERAL_ENG_REFCOUNT: AtomicUsize = AtomicUsize::new(0);

    /// Session-scoped RAII US-English keyboard layout guard.
    /// Posts `WM_INPUTLANGCHANGEREQUEST` ONLY to the bound Minecraft `HWND` (never to an unrelated
    /// foreground application when the game closes), and calls `UnloadKeyboardLayout` on drop ONLY
    /// when loaded ephemerally and the last active guard drops.
    pub struct ImeSessionGuard {
        original_hkl: HKL,
        eng_hkl: HKL,
        bound_hwnd: AtomicUsize,
        loaded_ephemerally: bool,
    }

    unsafe impl Send for ImeSessionGuard {}
    unsafe impl Sync for ImeSessionGuard {}

    impl ImeSessionGuard {
        pub fn acquire_for_game_session() -> Option<Self> {
            unsafe {
                let fg_hwnd = GetForegroundWindow();
                let fg_tid = if !fg_hwnd.is_null() {
                    GetWindowThreadProcessId(fg_hwnd, std::ptr::null_mut())
                } else {
                    0
                };
                let original_hkl = GetKeyboardLayout(fg_tid);

                let count = GetKeyboardLayoutList(0, std::ptr::null_mut());
                let mut existing_hkls: Vec<HKL> = vec![std::ptr::null_mut(); count.max(0) as usize];
                if count > 0 {
                    GetKeyboardLayoutList(count, existing_hkls.as_mut_ptr());
                }

                if let Some(&preinstalled_eng) = existing_hkls
                    .iter()
                    .find(|&&hkl| (hkl as usize & 0xFFFF) == LANG_EN_US)
                {
                    let shared_ephemeral = {
                        let mut cur = EPHEMERAL_ENG_REFCOUNT.load(Ordering::Acquire);
                        loop {
                            if cur == 0 {
                                break false;
                            }
                            match EPHEMERAL_ENG_REFCOUNT.compare_exchange_weak(
                                cur,
                                cur + 1,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            ) {
                                Ok(_) => break true,
                                Err(actual) => cur = actual,
                            }
                        }
                    };
                    return Some(Self {
                        original_hkl,
                        eng_hkl: preinstalled_eng,
                        bound_hwnd: AtomicUsize::new(0),
                        loaded_ephemerally: shared_ephemeral,
                    });
                }

                let eng_hkl = LoadKeyboardLayoutW(
                    US_ENGLISH_KLID_UTF16.as_ptr(),
                    KLF_ACTIVATE | KLF_SUBSTITUTE_OK,
                );
                if eng_hkl.is_null() {
                    return None;
                }
                EPHEMERAL_ENG_REFCOUNT.fetch_add(1, Ordering::AcqRel);

                Some(Self {
                    original_hkl,
                    eng_hkl,
                    bound_hwnd: AtomicUsize::new(0),
                    loaded_ephemerally: true,
                })
            }
        }

        pub(crate) fn bind_to_minecraft_hwnd(&self, mc_hwnd: HWND) {
            if !mc_hwnd.is_null() && !self.eng_hkl.is_null() {
                self.bound_hwnd.store(mc_hwnd as usize, Ordering::Release);
                unsafe {
                    let _ = PostMessageW(
                        mc_hwnd,
                        WM_INPUTLANGCHANGEREQUEST,
                        0 as WPARAM,
                        self.eng_hkl as LPARAM,
                    );
                }
            }
        }
    }

    impl Drop for ImeSessionGuard {
        fn drop(&mut self) {
            unsafe {
                if !self.original_hkl.is_null() {
                    let _ = ActivateKeyboardLayout(self.original_hkl, 0);
                    let bound = self.bound_hwnd.load(Ordering::Acquire) as HWND;
                    if !bound.is_null() && IsWindow(bound) != 0 {
                        let _ = PostMessageW(
                            bound,
                            WM_INPUTLANGCHANGEREQUEST,
                            0 as WPARAM,
                            self.original_hkl as LPARAM,
                        );
                    }
                }
                if self.loaded_ephemerally
                    && !self.eng_hkl.is_null()
                    && EPHEMERAL_ENG_REFCOUNT.fetch_sub(1, Ordering::AcqRel) == 1
                {
                    let _ = UnloadKeyboardLayout(self.eng_hkl);
                }
            }
        }
    }

    struct HwndSearchCtx {
        allowed_pids: Vec<u32>,
        found_main_hwnd: HWND,
    }

    fn collect_descendant_java_pids(root_pid: u32) -> Vec<u32> {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let mut allowed = vec![root_pid];
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        let root = Pid::from_u32(root_pid);
        for (pid, proc_ref) in sys.processes() {
            if proc_ref.parent() == Some(root) {
                allowed.push(pid.as_u32());
            }
        }
        allowed
    }

    unsafe extern "system" fn enum_mc_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return TRUE;
        }
        let mut class_buf = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32) };
        if len <= 0 {
            return TRUE;
        }
        let class_name = OsString::from_wide(&class_buf[..len as usize]);
        let cls = class_name.to_string_lossy();
        if cls != "GLFW30" && cls != "LWJGL" {
            return TRUE;
        }

        let ctx = unsafe { &mut *(lparam as *mut HwndSearchCtx) };
        let mut win_pid: u32 = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut win_pid) };
        if ctx.allowed_pids.contains(&win_pid) {
            ctx.found_main_hwnd = hwnd;
            return 0;
        }
        TRUE
    }

    pub async fn watch_and_bind_game_window(game_pid: u32, guard: &ImeSessionGuard) {
        let mut last_bound_hwnd: usize = 0;
        let mut stable_ticks = 0u8;
        let mut allowed_pids = vec![game_pid];

        // Poll up to ~10 minutes (305 steps) so heavy 400-mod packs still bind cleanly;
        // `guardian` aborts this task the instant the game process exits.
        for step in 0..305u32 {
            if step == 2 || (step > 0 && step.is_multiple_of(8) && last_bound_hwnd == 0) {
                allowed_pids =
                    tokio::task::spawn_blocking(move || collect_descendant_java_pids(game_pid))
                        .await
                        .unwrap_or_else(|_| vec![game_pid]);
            }
            let found = unsafe {
                let mut ctx = HwndSearchCtx {
                    allowed_pids: allowed_pids.clone(),
                    found_main_hwnd: std::ptr::null_mut(),
                };
                EnumWindows(Some(enum_mc_window_proc), &mut ctx as *mut _ as LPARAM);
                ctx.found_main_hwnd
            };

            if !found.is_null() {
                let addr = found as usize;
                if addr != last_bound_hwnd {
                    guard.bind_to_minecraft_hwnd(found);
                    last_bound_hwnd = addr;
                    stable_ticks = 1;
                } else {
                    stable_ticks += 1;
                    if stable_ticks >= 4 {
                        break;
                    }
                }
            }

            let delay_ms = if step < 10 { 600 } else { 2000 };
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
    }

    pub fn is_five_shift_sticky_keys_hotkey_enabled() -> bool {
        unsafe {
            let mut sk = STICKYKEYS {
                cbSize: std::mem::size_of::<STICKYKEYS>() as u32,
                dwFlags: 0,
            };
            let ok =
                SystemParametersInfoW(SPI_GETSTICKYKEYS, sk.cbSize, &mut sk as *mut _ as *mut _, 0);
            ok != 0 && (sk.dwFlags & SKF_HOTKEYACTIVE) != 0
        }
    }

    pub fn set_five_shift_sticky_keys_hotkey(enable_hotkey: bool) -> bool {
        unsafe {
            let mut sk = STICKYKEYS {
                cbSize: std::mem::size_of::<STICKYKEYS>() as u32,
                dwFlags: 0,
            };
            if SystemParametersInfoW(SPI_GETSTICKYKEYS, sk.cbSize, &mut sk as *mut _ as *mut _, 0)
                == 0
            {
                return false;
            }
            if enable_hotkey {
                sk.dwFlags |= SKF_HOTKEYACTIVE;
            } else {
                sk.dwFlags &= !SKF_HOTKEYACTIVE;
            }
            SystemParametersInfoW(
                SPI_SETSTICKYKEYS,
                sk.cbSize,
                &mut sk as *mut _ as *mut _,
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            ) != 0
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win32_impl {
    pub struct ImeSessionGuard;
    impl ImeSessionGuard {
        pub fn acquire_for_game_session() -> Option<Self> {
            None
        }
    }
    pub async fn watch_and_bind_game_window(_game_pid: u32, _guard: &ImeSessionGuard) {}
    pub fn is_five_shift_sticky_keys_hotkey_enabled() -> bool {
        false
    }
    pub fn set_five_shift_sticky_keys_hotkey(_enable_hotkey: bool) -> bool {
        false
    }
}

pub use win32_impl::{
    ImeSessionGuard, is_five_shift_sticky_keys_hotkey_enabled, set_five_shift_sticky_keys_hotkey,
    watch_and_bind_game_window,
};
