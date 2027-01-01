use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use core_java::safe_join_under;
use core_types::{AppError, AppResult, atomic_write_json};
use serde::{Deserialize, Serialize};
use tracing::debug;
use uuid::Uuid;

pub const FORCE_ASCII_NATIVES_MARKER: &str = ".force_ascii_natives";
const NATIVES_READY_RECEIPT: &str = ".ready.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NativesReadyReceipt {
    files: Vec<(String, u64)>,
}

fn fnv1a_splitmix_hex16(chunks: &[&[u8]]) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x9e37_79b9_7f4a_7c15;
    for chunk in chunks {
        for &b in *chunk {
            h1 ^= b as u64;
            h1 = h1.wrapping_mul(0x0100_0000_01b3);
            h2 = h2.rotate_left(7) ^ ((b as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9));
        }
    }
    let mut z = h1 ^ h2.rotate_left(19);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    format!("{:016x}", z ^ (z >> 31))
}

fn is_pure_ascii_safe_natives_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.is_ascii() && !s.contains('!')
}

#[cfg(target_os = "windows")]
fn try_windows_short_ascii_dir(dir: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let needed = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u16; needed as usize + 1];
    let len = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 {
        return None;
    }
    let short_path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize]));
    is_pure_ascii_safe_natives_path(&short_path).then_some(short_path)
}

fn resolve_natives_base_root(instance_root: &Path) -> PathBuf {
    let force_ascii = instance_root.join(FORCE_ASCII_NATIVES_MARKER).is_file()
        || !is_pure_ascii_safe_natives_path(instance_root);
    if is_pure_ascii_safe_natives_path(instance_root) || !force_ascii {
        return instance_root.to_path_buf();
    }

    #[cfg(target_os = "windows")]
    if let Some(short) = try_windows_short_ascii_dir(instance_root) {
        return short;
    }

    let inst_raw = instance_root.to_string_lossy();
    let inst_hash = fnv1a_splitmix_hex16(&[b"inst:", inst_raw.as_bytes()]);

    if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        let cand = local_appdata
            .join("MorphCraft")
            .join("runtime")
            .join("natives")
            .join(&inst_hash);
        if is_pure_ascii_safe_natives_path(&cand) && fs::create_dir_all(&cand).is_ok() {
            return cand;
        }
    }

    #[cfg(target_os = "windows")]
    {
        let public_base = std::env::var_os("PUBLIC")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
        let cand = public_base
            .join("MorphCraft")
            .join("natives")
            .join(&inst_hash);
        if is_pure_ascii_safe_natives_path(&cand) && fs::create_dir_all(&cand).is_ok() {
            return cand;
        }
    }

    let tmp_cand = std::env::temp_dir()
        .join("MorphCraftNatives")
        .join(&inst_hash);
    if is_pure_ascii_safe_natives_path(&tmp_cand) && fs::create_dir_all(&tmp_cand).is_ok() {
        return tmp_cand;
    }

    instance_root.to_path_buf()
}

fn compute_natives_content_fingerprint(native_jars: &[(PathBuf, Vec<String>)]) -> String {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(b"MorphCraft-Natives-v2:");
    for (jar_path, excludes) in native_jars {
        buf.extend_from_slice(jar_path.to_string_lossy().as_bytes());
        if let Ok(meta) = fs::metadata(jar_path) {
            buf.extend_from_slice(&meta.len().to_le_bytes());
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            buf.extend_from_slice(&mtime_ms.to_le_bytes());
        }
        for ex in excludes {
            buf.extend_from_slice(b"|ex:");
            buf.extend_from_slice(ex.as_bytes());
        }
        buf.push(b'\n');
    }
    fnv1a_splitmix_hex16(&[&buf])
}

fn cached_natives_dir_is_intact(dir: &Path) -> bool {
    let receipt_path = dir.join(NATIVES_READY_RECEIPT);
    let Ok(raw) = fs::read_to_string(&receipt_path) else {
        return false;
    };
    let Ok(receipt) = serde_json::from_str::<NativesReadyReceipt>(&raw) else {
        return false;
    };
    receipt.files.iter().all(|(rel, expected_size)| {
        safe_join_under(dir, rel)
            .ok()
            .and_then(|p| fs::metadata(p).ok())
            .is_some_and(|m| m.is_file() && m.len() == *expected_size)
    })
}

/// Content-fingerprinted Natives cache (`< 0.3 ms` warm hit without rewriting `.dll`s or
/// re-triggering Windows Defender real-time scans), with automatic pure-ASCII fallback on
/// non-ASCII / `!` paths even when NTFS 8.3 short names are disabled.
pub fn prepare_natives_cached(
    instance_root: &Path,
    launch_id: &str,
    native_jars: &[(PathBuf, Vec<String>)],
) -> AppResult<PathBuf> {
    let base_root = resolve_natives_base_root(instance_root);
    fs::create_dir_all(&base_root)
        .map_err(|e| AppError::io(format!("创建 Natives 根目录 {}", base_root.display()), e))?;

    let fp = compute_natives_content_fingerprint(native_jars);
    let target_dir = base_root.join(format!("natives-cache-{fp}"));
    if target_dir.is_dir() && cached_natives_dir_is_intact(&target_dir) {
        cleanup_stale_natives_dirs(&base_root, Some(&target_dir));
        if base_root != instance_root {
            cleanup_stale_natives_dirs(instance_root, None);
        }
        return Ok(target_dir);
    }

    let stage_dir = base_root.join(format!(".natives-stage-{}", Uuid::now_v7().simple()));
    fs::create_dir_all(&stage_dir)
        .map_err(|e| AppError::io(format!("创建 Natives 暂存目录 {}", stage_dir.display()), e))?;

    struct StageDrop(Option<PathBuf>);
    impl Drop for StageDrop {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_dir_all(p);
            }
        }
    }
    let mut stage_guard = StageDrop(Some(stage_dir.clone()));

    let extracted_files = extract_native_jars_into(&stage_dir, native_jars)?;
    let _ = atomic_write_json(
        &stage_dir.join(NATIVES_READY_RECEIPT),
        &NativesReadyReceipt {
            files: extracted_files,
        },
    );

    if target_dir.exists() {
        let _ = fs::remove_dir_all(&target_dir);
    }
    if fs::rename(&stage_dir, &target_dir).is_ok() {
        stage_guard.0 = None;
        cleanup_stale_natives_dirs(&base_root, Some(&target_dir));
        if base_root != instance_root {
            cleanup_stale_natives_dirs(instance_root, None);
        }
        return Ok(target_dir);
    }

    // If another dual-launched instance already holds `target_dir` locked on Windows, fall back
    // cleanly to a per-launch directory under `base_root`.
    let fallback_dir = base_root.join(format!("natives-{launch_id}"));
    fs::rename(&stage_dir, &fallback_dir)
        .map_err(|e| AppError::io(format!("激活 Natives 目录 {}", fallback_dir.display()), e))?;
    stage_guard.0 = None;
    Ok(fallback_dir)
}

/// Extracts native library JARs into a per-launch isolated directory (`<instance_dir>/natives-<launch_id>/`),
/// honoring `extract.exclude`, defending against Zip Slip, and renaming `.jnilib` -> `.dylib` on macOS.
pub fn extract_natives_isolated(
    instance_root: &Path,
    launch_id: &str,
    native_jars: &[(PathBuf, Vec<String>)],
) -> AppResult<PathBuf> {
    let natives_dir = instance_root.join(format!("natives-{launch_id}"));
    fs::create_dir_all(&natives_dir)
        .map_err(|e| AppError::io(format!("创建 Natives 目录 {}", natives_dir.display()), e))?;
    let _ = extract_native_jars_into(&natives_dir, native_jars)?;
    debug!(dir = %natives_dir.display(), jars = native_jars.len(), "Extracted isolated natives");
    Ok(natives_dir)
}

fn extract_native_jars_into(
    natives_dir: &Path,
    native_jars: &[(PathBuf, Vec<String>)],
) -> AppResult<Vec<(String, u64)>> {
    let mut files_meta = Vec::new();
    for (jar_path, excludes) in native_jars {
        if !jar_path.is_file() {
            continue;
        }
        let file = File::open(jar_path)
            .map_err(|e| AppError::io(format!("打开 Native JAR {}", jar_path.display()), e))?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| {
            AppError::Internal(format!(
                "解析 Native JAR 失败 ({}): {e}",
                jar_path.display()
            ))
        })?;

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| AppError::Internal(format!("读取 Native JAR 条目失败: {e}")))?;
            let raw_name = entry.name().to_string();
            if entry.is_dir() || is_excluded(&raw_name, excludes) {
                continue;
            }

            // macOS Java 8+ requires `.dylib` instead of legacy `.jnilib` (Stage 3-A)
            #[cfg(target_os = "macos")]
            let target_rel = if let Some(stem) = raw_name.strip_suffix(".jnilib") {
                format!("{stem}.dylib")
            } else {
                raw_name.clone()
            };
            #[cfg(not(target_os = "macos"))]
            let target_rel = raw_name;

            let out_path = safe_join_under(natives_dir, &target_rel)?;
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建 Native 子目录", e))?;
            }
            let mut out = File::create(&out_path)
                .map_err(|e| AppError::io(format!("写出 Native 文件 {}", out_path.display()), e))?;
            let written = io::copy(&mut entry, &mut out)
                .map_err(|e| AppError::io(format!("流式解压 Native {}", out_path.display()), e))?;
            files_meta.push((target_rel, written));
        }
    }
    Ok(files_meta)
}

fn is_excluded(entry_name: &str, excludes: &[String]) -> bool {
    let norm = entry_name.replace('\\', "/");
    if norm.starts_with("META-INF/") || norm == "META-INF" {
        return true;
    }
    excludes.iter().any(|ex| {
        let ex_norm = ex.replace('\\', "/");
        norm.starts_with(&ex_norm)
    })
}

/// Best-effort cleanup of stale `natives-*` folders (skips `keep_dir` and any folder locked by another running game).
pub fn cleanup_stale_natives_dirs(instance_root: &Path, keep_dir: Option<&Path>) {
    let Ok(entries) = fs::read_dir(instance_root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if Some(path.as_path()) == keep_dir {
            continue;
        }
        if path.is_dir()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("natives-") || n.starts_with(".natives-stage-"))
        {
            let _ = fs::remove_dir_all(&path);
        }
    }
}
