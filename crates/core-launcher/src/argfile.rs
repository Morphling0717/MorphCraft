use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use core_types::{AppError, AppResult};
use uuid::Uuid;

const ARGFILE_PREFIX: &str = ".mc_tok_";
const ARGFILE_SUFFIX: &str = ".arg";

/// Gate 1.4 Pure-ASCII `@argfile` Token Isolation Guard for Java 9+.
///
/// Writes ONLY `--accessToken <jwt>` (guaranteed 100% pure ASCII — zero backslashes, zero `#`,
/// zero Chinese codepage divergence between Java 9..17 and Java 18+!) into a private temp file
/// so `--accessToken` NEVER appears in OS process listings (Task Manager / `wmic` / `ps`).
///
/// Crucially, the file is NOT deleted immediately after `spawn()` (preventing Windows `libjli`
/// read race conditions); instead, `wipe_now()` is triggered as soon as the child JVM emits its
/// first stdout/stderr byte (proving `args.c` finished parsing) or upon process exit / `Drop`.
struct SecretArgFileInner {
    path: PathBuf,
    wiped: AtomicBool,
}

impl SecretArgFileInner {
    fn wipe_now(&self) {
        if self.wiped.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(meta) = fs::metadata(&self.path) {
            let zeros = vec![0u8; meta.len().min(64 * 1024) as usize];
            let _ = fs::write(&self.path, &zeros);
        }
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for SecretArgFileInner {
    fn drop(&mut self) {
        // Runs atomically ONCE when the final Arc<SecretArgFileInner> is dropped (zero strong_count race!)
        self.wipe_now();
    }
}

#[derive(Clone)]
pub struct SecretArgFileGuard {
    inner: Arc<SecretArgFileInner>,
}

impl SecretArgFileGuard {
    /// Creates an `@argfile` containing ONLY `--accessToken` and `<token>` if `token` is pure ASCII
    /// and contains no whitespace/quotes/`#`/`\`. Returns `Ok(None)` if token is unsuitable.
    pub fn create_for_token(instance_root: &Path, token: &str) -> AppResult<Option<Self>> {
        if token.is_empty()
            || !token.is_ascii()
            || token
                .chars()
                .any(|c| c.is_whitespace() || c == '#' || c == '\\' || c == '"' || c == '\'')
        {
            return Ok(None);
        }

        let dir = instance_root.join(".tmp_launch");
        fs::create_dir_all(&dir).map_err(|e| AppError::io("创建临时 Token argfile 目录", e))?;
        let path = dir.join(format!(
            "{ARGFILE_PREFIX}{}{ARGFILE_SUFFIX}",
            Uuid::now_v7()
        ));

        let content = format!("--accessToken\n{token}\n");
        {
            let mut f = create_private_file(&path)?;
            f.write_all(content.as_bytes())
                .map_err(|e| AppError::io("写入 @argfile Token", e))?;
            f.sync_all()
                .map_err(|e| AppError::io("刷盘 @argfile Token", e))?;
        }

        Ok(Some(Self {
            inner: Arc::new(SecretArgFileInner {
                path,
                wiped: AtomicBool::new(false),
            }),
        }))
    }

    pub fn cli_arg(&self) -> String {
        format!("@{}", dunce::simplified(&self.inner.path).display())
    }

    /// Returns a pure-ASCII `@.tmp_launch/<file>` (or `@../.tmp_launch/<file>`) relative CLI
    /// argument on Windows Java 9..18 when the absolute path contains non-ASCII characters
    /// (avoiding JVM C `args.c` ACP mojibake), working seamlessly even with `custom_game_dir`.
    pub fn cli_arg_for_launch(
        &self,
        instance_root: &Path,
        game_dir: &Path,
        java_major: u32,
    ) -> String {
        let abs = dunce::simplified(&self.inner.path)
            .to_string_lossy()
            .to_string();
        if cfg!(target_os = "windows")
            && java_major < 19
            && !abs.is_ascii()
            && let Some(fname) = self.inner.path.file_name().and_then(|n| n.to_str())
            && fname.is_ascii()
        {
            if self.inner.path.parent() == Some(game_dir.join(".tmp_launch").as_path()) {
                return format!("@.tmp_launch/{fname}");
            }
            if game_dir == instance_root.join(".minecraft") {
                return format!("@../.tmp_launch/{fname}");
            }
        }
        format!("@{abs}")
    }

    /// Overwrites the `@argfile` with zeros before unlinking (idempotent).
    pub fn wipe_now(&self) {
        self.inner.wipe_now();
    }
}

fn create_private_file(path: &Path) -> AppResult<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| AppError::io("创建私有权限 @argfile", e))
    }
    #[cfg(not(unix))]
    {
        std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(|e| AppError::io("创建私有 @argfile", e))
    }
}

/// Sweeps any stale `.mc_tok_*.arg` left behind by an OS power-loss across `instances/`.
pub fn sweep_orphaned_argfiles(instances_dir: &Path) {
    let Ok(inst_entries) = fs::read_dir(instances_dir) else {
        return;
    };
    for inst in inst_entries.flatten() {
        let root = inst.path();
        for tmp_dir in [
            root.join(".tmp_launch"),
            root.join(".minecraft").join(".tmp_launch"),
        ] {
            if let Ok(files) = fs::read_dir(&tmp_dir) {
                for f in files.flatten() {
                    if let Some(name) = f.file_name().to_str()
                        && name.starts_with(ARGFILE_PREFIX)
                        && name.ends_with(ARGFILE_SUFFIX)
                    {
                        let _ = fs::remove_file(f.path());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_pure_ascii_argfile_and_wipes_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let guard =
            SecretArgFileGuard::create_for_token(dir.path(), "eyJhbGciOiJIUzI1NiJ9.payload.sig")
                .expect("create")
                .expect("some");
        assert!(guard.cli_arg().starts_with('@'));
        let raw = fs::read_to_string(&guard.inner.path).expect("read");
        assert_eq!(raw, "--accessToken\neyJhbGciOiJIUzI1NiJ9.payload.sig\n");

        guard.wipe_now();
        assert!(!guard.inner.path.exists());
    }
}
