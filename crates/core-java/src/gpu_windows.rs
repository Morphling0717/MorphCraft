use std::path::Path;

#[cfg(target_os = "windows")]
use tracing::{debug, info};

/// Known Chinese remote-desktop / emulator virtual display drivers filtered out during GPU inventory.
pub const VIRTUAL_DISPLAY_BLACKLIST: &[&str] = &[
    "microsoft basic display",
    "microsoft remote display",
    "parsec virtual display",
    "oray",
    "sunlogin",
    "todesk",
    "uu remote",
    "mumu",
    "spacedesk",
    "idd sample driver",
    "virtual display",
    "luminoncore",
    "usb mobile monitor",
    "citrix indirect display",
    "teamviewer",
    "anydesk",
    "huawei virtual",
    "honor virtual",
    "vmware svga",
];

pub fn is_virtual_display_adapter(adapter_name: &str) -> bool {
    let lower = adapter_name.to_ascii_lowercase();
    VIRTUAL_DISPLAY_BLACKLIST.iter().any(|k| lower.contains(k))
}

/// Normalizes a Windows `javaw.exe` path for `HKCU\Software\Microsoft\DirectX\UserGpuPreferences`:
/// - Canonicalizes when present on disk, then strips Rust's `\\?\` / `\\?\UNC\` verbatim prefix
///   (otherwise DirectX silently ignores the registry entry!)
/// - Forces Windows backslash separators.
pub fn normalize_windows_gpu_reg_key(javaw_path: &Path) -> String {
    let resolved = dunce::canonicalize(javaw_path)
        .unwrap_or_else(|_| dunce::simplified(javaw_path).to_path_buf());
    let raw = resolved.to_string_lossy().replace('/', "\\");
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        raw
    }
}

/// Unprivileged Windows 10/11 high-performance discrete GPU binding.
///
/// Writes `<javaw_full_path> = "GpuPreference=2;"` into
/// `HKCU\Software\Microsoft\DirectX\UserGpuPreferences` unless the user has already
/// configured a non-default explicit preference (`GpuPreference=1;` or `GpuPreference=2;`).
#[cfg(target_os = "windows")]
pub fn ensure_windows_high_performance_gpu(javaw_path: &Path) -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let key_name = normalize_windows_gpu_reg_key(javaw_path);
    if key_name.is_empty() || key_name.starts_with(r"\\?\") {
        return false;
    }

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok((gpu_key, _disp)) = hkcu.create_subkey(r"Software\Microsoft\DirectX\UserGpuPreferences")
    else {
        return false;
    };

    // Preserve explicit user preference (`GpuPreference=1;` or `GpuPreference=2;`),
    // while upgrading empty or Windows-default `GpuPreference=0;` ("Let Windows decide").
    if let Ok(existing) = gpu_key.get_value::<String, _>(&key_name) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("GpuPreference=0;") {
            debug!(
                path = %key_name,
                existing = trimmed,
                "DirectX UserGpuPreferences explicit entry present; preserving user choice"
            );
            return false;
        }
    }

    match gpu_key.set_value(&key_name, &"GpuPreference=2;") {
        Ok(()) => {
            info!(path = %key_name, "Bound javaw.exe to High-Performance discrete GPU (GpuPreference=2;)");
            true
        }
        Err(_) => false,
    }
}

#[cfg(not(target_os = "windows"))]
pub fn ensure_windows_high_performance_gpu(_javaw_path: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn strips_verbatim_prefix_and_normalizes_slashes_for_directx_registry() {
        let verbatim = PathBuf::from(r"\\?\D:\MorphCraft\store\runtimes\bin\javaw.exe");
        let normalized = normalize_windows_gpu_reg_key(&verbatim);
        assert!(!normalized.starts_with(r"\\?\"));
        assert!(!normalized.contains('/'));
        assert!(normalized.ends_with(r"bin\javaw.exe"));
    }

    #[test]
    fn filters_chinese_virtual_display_drivers() {
        assert!(is_virtual_display_adapter("OrayIddDriver Device"));
        assert!(is_virtual_display_adapter("Parsec Virtual Display Adapter"));
        assert!(!is_virtual_display_adapter(
            "NVIDIA GeForce RTX 4070 Laptop GPU"
        ));
    }
}
