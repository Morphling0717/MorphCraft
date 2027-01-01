use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use core_net::verify_file_sha256;
use core_types::{AppError, AppResult};
#[cfg(target_os = "windows")]
use tracing::warn;
use uuid::Uuid;

#[inline]
pub fn is_clean_javaagent_ascii_path(s: &str) -> bool {
    s.is_ascii() && !s.contains('!') && !s.contains('=')
}

pub(crate) fn resolve_javaagent_safe_path(jar_path: &Path) -> AppResult<PathBuf> {
    let clean = dunce::simplified(jar_path).to_path_buf();
    let s = clean.to_string_lossy();
    if is_clean_javaagent_ascii_path(&s) {
        return Ok(clean);
    }

    #[cfg(target_os = "windows")]
    {
        // 1) Try Win32 8.3 short path first (`GetShortPathNameW`)
        if let Some(short) = try_get_short_ascii_path(&clean) {
            return Ok(short);
        }

        // 2) Prefer per-user directories (`LOCALAPPDATA` or `USERPROFILE`) when pure ASCII without `!` or `=`
        for env_key in ["LOCALAPPDATA", "USERPROFILE"] {
            if let Some(base_os) = std::env::var_os(env_key) {
                let base = PathBuf::from(base_os);
                if is_clean_javaagent_ascii_path(&base.to_string_lossy()) {
                    let per_user_dir = if env_key == "LOCALAPPDATA" {
                        base.join("MorphCraft").join("runtime").join("javaagent")
                    } else {
                        base.join("AppData")
                            .join("Local")
                            .join("MorphCraft")
                            .join("runtime")
                            .join("javaagent")
                    };
                    if let Ok(staged) = stage_jar_into_private_dir(&clean, &per_user_dir) {
                        return Ok(staged);
                    }
                }
            }
        }

        // 3) Hardened system-wide ASCII fallback (`C:\ProgramData\MorphCraft\runtime` -> `C:\Users\Public\MorphCraft\runtime`)
        let mut last_err = None;
        for shared_root in [
            Path::new(r"C:\ProgramData\MorphCraft\runtime"),
            Path::new(r"C:\Users\Public\MorphCraft\runtime"),
        ] {
            match stage_jar_into_windows_shared_root(&clean, shared_root) {
                Ok(staged) => return Ok(staged),
                Err(err) => {
                    warn!(
                        root = %shared_root.display(),
                        error = %err,
                        "Windows shared javaagent springboard candidate rejected; trying next fallback"
                    );
                    last_err = Some(err);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            AppError::Internal("无法创建受保护的 Windows javaagent ASCII 跳板目录".to_string())
        }))
    }

    #[cfg(not(target_os = "windows"))]
    {
        let dir = choose_unix_private_springboard_dir();
        stage_jar_into_private_dir(&clean, &dir)
    }
}

#[cfg(not(target_os = "windows"))]
fn choose_unix_private_springboard_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME") {
        let cand = PathBuf::from(xdg).join("morphcraft_agent");
        if is_clean_javaagent_ascii_path(&cand.to_string_lossy()) {
            return cand;
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let cand = PathBuf::from(home).join(".cache").join("morphcraft_agent");
        if is_clean_javaagent_ascii_path(&cand.to_string_lossy()) {
            return cand;
        }
    }
    let user = std::env::var("USER")
        .unwrap_or_else(|_| "user".to_string())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect::<String>();
    let suffix = if user.is_empty() { "user" } else { &user };
    std::env::temp_dir().join(format!("morphcraft_agent_{suffix}"))
}

fn stage_jar_into_private_dir(src_jar: &Path, springboard_dir: &Path) -> AppResult<PathBuf> {
    #[cfg(target_os = "windows")]
    verify_no_windows_reparse_in_springboard(springboard_dir)?;
    fs::create_dir_all(springboard_dir)
        .map_err(|e| AppError::io("创建个人 javaagent ASCII 跳板目录", e))?;
    #[cfg(target_os = "windows")]
    verify_no_windows_reparse_in_springboard(springboard_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(springboard_dir, fs::Permissions::from_mode(0o700));
    }

    let file_name = sanitized_jar_filename(src_jar);
    write_verified_springboard_jar(src_jar, springboard_dir, &file_name, false)
}

/// Hardens staging inside a system-wide Windows directory (`C:\ProgramData\MorphCraft\runtime`
/// or `C:\Users\Public\MorphCraft\runtime`):
/// - Isolates per user (`runtime-<username_hash>`)
/// - Applies strict `icacls` `/inheritance:r` ACL (`SYSTEM`, `Administrators`, current user ONLY)
/// - Refuses directory on `PermissionDenied` from `icacls` or foreign-file unlink
/// - NEVER skips writing on matching size/hash (`dst_matches`), always unlinks pre-existing target,
///   verifies `.tmp` by SHA-256, atomically renames, and sets read-only attributes.
#[cfg(target_os = "windows")]
pub fn stage_jar_into_windows_shared_root(
    src_jar: &Path,
    shared_root: &Path,
) -> AppResult<PathBuf> {
    verify_no_windows_reparse_in_springboard(shared_root)?;
    let mut h = blake3::Hasher::new();
    h.update(b"MorphCraft-Agent-Springboard-v2:");
    h.update(std::env::var("USERDOMAIN").unwrap_or_default().as_bytes());
    h.update(b"\\");
    h.update(std::env::var("USERNAME").unwrap_or_default().as_bytes());
    let user_hash = &h.finalize().to_hex()[..16];

    let user_dir = shared_root.join(format!("runtime-{user_hash}"));
    fs::create_dir_all(&user_dir)
        .map_err(|e| AppError::io("创建用户隔离的 javaagent 共享跳板目录", e))?;
    verify_no_windows_reparse_in_springboard(&user_dir)?;

    lock_down_windows_dir_acl(&user_dir)?;

    let file_name = sanitized_jar_filename(src_jar);
    write_verified_springboard_jar(src_jar, &user_dir, &file_name, true)
}

fn sanitized_jar_filename(src_jar: &Path) -> String {
    let raw = src_jar
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("authlib-injector.jar");
    if is_clean_javaagent_ascii_path(raw) {
        raw.to_string()
    } else {
        "authlib-injector.jar".to_string()
    }
}

fn write_verified_springboard_jar(
    src_jar: &Path,
    dir: &Path,
    file_name: &str,
    mark_readonly: bool,
) -> AppResult<PathBuf> {
    let src_bytes =
        fs::read(src_jar).map_err(|e| AppError::io("读取 authlib-injector 源文件", e))?;
    let expected_sha256 = sha256_hex(&src_bytes);

    let mut dst = dir.join(file_name);
    if let Ok(meta) = fs::symlink_metadata(&dst) {
        if meta.file_type().is_symlink() || is_windows_reparse_metadata(&meta) {
            return Err(AppError::InvalidPath {
                path: dst.display().to_string(),
                reason: "安全拦截：javaagent 跳板目标文件为符号链接或重解析点".to_string(),
            });
        }
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(&dst, perms).map_err(|e| {
                AppError::io("清除跳板目录既有文件只读属性失败（拒绝复用非受控文件）", e)
            })?;
        }
        match fs::remove_file(&dst) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            // `ERROR_SHARING_VIOLATION` (32) occurs only when our own running JVM instance holds
            // `dst` open inside this user-locked directory; write a fresh unique filename instead
            // of reusing the pre-existing file. Refuse `PermissionDenied` (5) immediately!
            Err(e) if cfg!(target_os = "windows") && e.raw_os_error() == Some(32) => {
                dst = dir.join(format!("authlib-injector-{}.jar", Uuid::now_v7().simple()));
            }
            Err(e) => {
                return Err(AppError::io(
                    "移除跳板目录既有文件失败（拒绝复用不可信既有文件）",
                    e,
                ));
            }
        }
    }

    let tmp = dir.join(format!(".{file_name}.{}.tmp", Uuid::now_v7().simple()));
    {
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(&tmp)
            .map_err(|e| AppError::io("创建 authlib-injector 跳板临时文件", e))?;
        f.write_all(&src_bytes)
            .map_err(|e| AppError::io("写入 authlib-injector 跳板临时文件", e))?;
        f.sync_all()
            .map_err(|e| AppError::io("刷盘 authlib-injector 跳板临时文件", e))?;
    }

    if !verify_file_sha256(&tmp, &expected_sha256).unwrap_or(false) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::Internal(
            "authlib-injector 跳板临时文件 SHA-256 校验未通过".to_string(),
        ));
    }

    if let Err(err) = fs::rename(&tmp, &dst) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::io("原子替换 authlib-injector 跳板文件", err));
    }

    if mark_readonly {
        let mut perms = fs::metadata(&dst)
            .map_err(|e| AppError::io("读取跳板文件权限属性", e))?
            .permissions();
        perms.set_readonly(true);
        fs::set_permissions(&dst, perms)
            .map_err(|e| AppError::io("设置跳板文件只读保护属性", e))?;
    }

    if !verify_file_sha256(&dst, &expected_sha256).unwrap_or(false) {
        let _ = fs::remove_file(&dst);
        return Err(AppError::Internal(
            "authlib-injector 跳板目标文件最终 SHA-256 校验未通过".to_string(),
        ));
    }

    Ok(dst)
}

#[cfg(target_os = "windows")]
fn is_windows_reparse_metadata(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(target_os = "windows"))]
fn is_windows_reparse_metadata(_meta: &fs::Metadata) -> bool {
    false
}

#[cfg(target_os = "windows")]
fn lock_down_windows_dir_acl(dir: &Path) -> AppResult<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let username = std::env::var("USERNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            AppError::io(
                "读取当前 Windows 用户名失败",
                std::io::Error::new(std::io::ErrorKind::PermissionDenied, "missing USERNAME"),
            )
        })?;
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    let principal = if domain.trim().is_empty() {
        username.clone()
    } else {
        format!("{}\\{username}", domain.trim())
    };

    let run_icacls = |user_grant: &str| -> std::io::Result<std::process::Output> {
        Command::new("icacls")
            .arg(dir)
            .args([
                "/inheritance:r",
                "/grant:r",
                "*S-1-5-18:(OI)(CI)F",
                "*S-1-5-32-544:(OI)(CI)F",
                user_grant,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
    };

    let mut out = run_icacls(&format!("{principal}:(OI)(CI)F"))
        .map_err(|e| AppError::io("调用 icacls 收紧跳板目录 ACL", e))?;

    if !out.status.success() && out.status.code() == Some(1332) {
        if let Some(sid) = query_current_windows_user_sid() {
            out = run_icacls(&format!("*{sid}:(OI)(CI)F"))
                .map_err(|e| AppError::io("调用 icacls (SID) 收紧跳板目录 ACL", e))?;
        } else {
            out = run_icacls(&format!("{username}:(OI)(CI)F"))
                .map_err(|e| AppError::io("调用 icacls (用户名) 收紧跳板目录 ACL", e))?;
        }
    }

    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(AppError::io(
            "收紧共享跳板目录 Windows ACL 失败，拒绝使用潜在非受控目录",
            std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("icacls exit {:?}: {detail}", out.status.code()),
            ),
        ));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn query_current_windows_user_sid() -> Option<String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let out = Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let sid = line.trim().rsplit(',').next()?.trim().trim_matches('"');
    if sid.starts_with("S-1-") && sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Some(sid.to_string())
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn verify_no_windows_reparse_in_springboard(dir: &Path) -> AppResult<()> {
    let mut cur = dir;
    loop {
        if let Ok(meta) = fs::symlink_metadata(cur)
            && is_windows_reparse_metadata(&meta)
        {
            return Err(AppError::InvalidPath {
                path: cur.display().to_string(),
                reason: "安全拦截：javaagent 跳板路径包含符号链接或目录联接".to_string(),
            });
        }
        match cur.parent() {
            Some(p) if !p.as_os_str().is_empty() && p != cur => cur = p,
            _ => break,
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn try_get_short_ascii_path(path: &Path) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let len = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    let written = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), len) };
    if written == 0 || written >= len {
        return None;
    }
    let short = PathBuf::from(OsString::from_wide(&buf[..written as usize]));
    if is_clean_javaagent_ascii_path(&short.to_string_lossy()) && short.is_file() {
        Some(short)
    } else {
        None
    }
}

/// Pure-Rust FIPS 180-4 SHA-256 hex digest (paired with `core_net::verify_file_sha256` on disk).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, &word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (dst, add) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *dst = dst.wrapping_add(add);
        }
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    hex::encode(out)
}
