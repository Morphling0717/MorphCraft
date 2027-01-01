use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use core_types::{AppError, AppResult, BUNDLE_IDENTIFIER, LaunchStorageMode};
use parking_lot::Mutex;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tracing::warn;
use uuid::Uuid;
use zeroize::Zeroizing;

const VAULT_FILE_NAME: &str = ".morphcraft.vault.enc";
const VAULT_KEY_SEED_NAME: &str = ".morphcraft.vault.seed";

#[derive(Debug, Serialize, Deserialize)]
struct EncryptedEnvelope {
    version: u32,
    nonce_b64: String,
    ciphertext_b64: String,
}

/// Dual-mode credential vault:
/// - `SystemStandard`: OS native Keyring (`Windows Credential Manager` / macOS Keychain / Linux Secret Service),
///   falling back to encrypted file envelope if OS keyring is unavailable (e.g. headless Linux).
/// - `Portable`: `ChaCha20-Poly1305` AEAD encrypted envelope in `<data_dir>/.morphcraft.vault.enc`
///   so refresh tokens never sit in plaintext SQLite or JSON.
#[derive(Clone)]
pub struct CredentialVault {
    mode: LaunchStorageMode,
    data_dir: PathBuf,
    file_lock: Arc<Mutex<()>>,
}

impl CredentialVault {
    pub fn new(mode: LaunchStorageMode, data_dir: PathBuf) -> Self {
        Self {
            mode,
            data_dir,
            file_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn set_secret(&self, key: &str, value: &str) -> AppResult<()> {
        if self.mode == LaunchStorageMode::SystemStandard {
            match keyring::Entry::new(BUNDLE_IDENTIFIER, key) {
                Ok(entry) if entry.set_password(value).is_ok() => {
                    // Keep encrypted fallback file in sync so stale tokens cannot linger
                    if self.data_dir.join(VAULT_FILE_NAME).is_file() {
                        let _ = self.delete_from_encrypted_file(key);
                    }
                    return Ok(());
                }
                Ok(_) | Err(_) => {
                    warn!(
                        key,
                        "OS keyring unavailable; falling back to encrypted local vault"
                    );
                }
            }
        }
        self.set_in_encrypted_file(key, value)
    }

    pub fn get_secret(&self, key: &str) -> AppResult<Option<Zeroizing<String>>> {
        if self.mode == LaunchStorageMode::SystemStandard {
            // Check encrypted fallback file FIRST: `set_secret` deletes `key` from the fallback
            // file whenever OS keyring succeeds, so if `key` exists in `.morphcraft.vault.enc`
            // it is strictly NEWER than any stale rotated token left in OS keyring!
            if self.data_dir.join(VAULT_FILE_NAME).is_file()
                && let Ok(Some(fallback_val)) = self.get_from_encrypted_file(key)
            {
                if let Ok(entry) = keyring::Entry::new(BUNDLE_IDENTIFIER, key)
                    && entry.set_password(fallback_val.as_str()).is_ok()
                {
                    let _ = self.delete_from_encrypted_file(key);
                }
                return Ok(Some(fallback_val));
            }
            if let Ok(entry) = keyring::Entry::new(BUNDLE_IDENTIFIER, key) {
                match entry.get_password() {
                    Ok(pw) => return Ok(Some(Zeroizing::new(pw))),
                    Err(keyring::Error::NoEntry) => {}
                    Err(_) => {}
                }
            }
        }
        self.get_from_encrypted_file(key)
    }

    pub fn delete_secret(&self, key: &str) -> AppResult<()> {
        if self.mode == LaunchStorageMode::SystemStandard
            && let Ok(entry) = keyring::Entry::new(BUNDLE_IDENTIFIER, key)
        {
            let _ = entry.delete_credential();
        }
        self.delete_from_encrypted_file(key)
    }

    /// Async-friendly `set_secret` offloading OS keyring RPC, `File::sync_all()`, and retry
    /// sleeps onto Tokio's dedicated blocking thread pool (`spawn_blocking`).
    pub async fn set_secret_async(&self, key: &str, value: &str) -> AppResult<()> {
        let vault = self.clone();
        let k = key.to_string();
        let v = Zeroizing::new(value.to_string());
        tokio::task::spawn_blocking(move || vault.set_secret(&k, v.as_str()))
            .await
            .map_err(|e| AppError::Internal(format!("写入系统凭据箱线程异常: {e}")))?
    }

    /// Async-friendly `get_secret` offloading OS keyring RPC and file decryption onto `spawn_blocking`.
    pub async fn get_secret_async(&self, key: &str) -> AppResult<Option<Zeroizing<String>>> {
        let vault = self.clone();
        let k = key.to_string();
        tokio::task::spawn_blocking(move || vault.get_secret(&k))
            .await
            .map_err(|e| AppError::Internal(format!("读取系统凭据箱线程异常: {e}")))?
    }

    /// Async-friendly `delete_secret` offloading OS keyring RPC and file rewrite onto `spawn_blocking`.
    pub async fn delete_secret_async(&self, key: &str) -> AppResult<()> {
        let vault = self.clone();
        let k = key.to_string();
        tokio::task::spawn_blocking(move || vault.delete_secret(&k))
            .await
            .map_err(|e| AppError::Internal(format!("删除系统凭据箱线程异常: {e}")))?
    }

    fn load_or_init_cipher_key(&self) -> AppResult<Zeroizing<[u8; 32]>> {
        let seed_path = self.data_dir.join(VAULT_KEY_SEED_NAME);
        let seed = if seed_path.is_file() {
            let raw = Zeroizing::new(
                read_bytes_with_retry(&seed_path)
                    .map_err(|e| AppError::io("读取便携凭据密钥种子", e))?,
            );
            if raw.len() < 32 {
                return Err(AppError::Internal(
                    "便携凭据密钥种子文件已损坏（长度不足 32 字节），已中止读写以保护既有凭据。"
                        .to_string(),
                ));
            }
            raw
        } else {
            let mut bytes = Zeroizing::new([0u8; 32]);
            rand::thread_rng().fill_bytes(&mut bytes[..]);
            write_bytes_atomic(&seed_path, &bytes[..])?;
            Zeroizing::new(bytes.to_vec())
        };

        let mut hasher = blake3::Hasher::new();
        hasher.update(b"MorphCraft-Portable-Vault-v1:");
        hasher.update(BUNDLE_IDENTIFIER.as_bytes());
        hasher.update(&seed);
        let derived = hasher.finalize();
        Ok(Zeroizing::new(*derived.as_bytes()))
    }

    fn read_map_locked(&self) -> AppResult<HashMap<String, String>> {
        let vault_path = self.data_dir.join(VAULT_FILE_NAME);
        if !vault_path.is_file() {
            return Ok(HashMap::new());
        }
        let raw_bytes =
            read_bytes_with_retry(&vault_path).map_err(|e| AppError::io("读取加密凭据箱", e))?;
        let raw = String::from_utf8(raw_bytes)
            .map_err(|e| AppError::Internal(format!("凭据箱 UTF-8 解码失败: {e}")))?;
        let env: EncryptedEnvelope = serde_json::from_str(&raw)?;
        let nonce_bytes = BASE64_STD
            .decode(&env.nonce_b64)
            .map_err(|e| AppError::Internal(format!("凭据箱 Nonce 解码失败: {e}")))?;
        let ct_bytes = BASE64_STD
            .decode(&env.ciphertext_b64)
            .map_err(|e| AppError::Internal(format!("凭据箱密文解码失败: {e}")))?;
        if nonce_bytes.len() != 12 {
            return Err(AppError::Internal("凭据箱 Nonce 长度非法".to_string()));
        }

        let key = self.load_or_init_cipher_key()?;
        let cipher = ChaCha20Poly1305::new_from_slice(&*key)
            .map_err(|e| AppError::Internal(format!("初始化加密器失败: {e}")))?;
        let plaintext = Zeroizing::new(
            cipher
                .decrypt(Nonce::from_slice(&nonce_bytes), ct_bytes.as_slice())
                .map_err(|_| {
                    AppError::Internal(
                        "解密本地凭据箱失败（文件可能已损坏或密钥不匹配）".to_string(),
                    )
                })?,
        );

        let map: HashMap<String, String> = serde_json::from_slice(&plaintext)?;
        Ok(map)
    }

    fn write_map_locked(&self, map: &HashMap<String, String>) -> AppResult<()> {
        let key = self.load_or_init_cipher_key()?;
        let cipher = ChaCha20Poly1305::new_from_slice(&*key)
            .map_err(|e| AppError::Internal(format!("初始化加密器失败: {e}")))?;

        let plaintext = Zeroizing::new(serde_json::to_vec(map)?);
        let mut nonce_raw = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce_raw);

        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce_raw), plaintext.as_slice())
            .map_err(|_| AppError::Internal("加密凭据箱失败".to_string()))?;

        let env = EncryptedEnvelope {
            version: 1,
            nonce_b64: BASE64_STD.encode(nonce_raw),
            ciphertext_b64: BASE64_STD.encode(ct),
        };
        let encoded = serde_json::to_vec_pretty(&env)?;
        let vault_path = self.data_dir.join(VAULT_FILE_NAME);
        write_bytes_atomic(&vault_path, &encoded)
    }

    fn set_in_encrypted_file(&self, key: &str, value: &str) -> AppResult<()> {
        let _guard = self.file_lock.lock();
        // NEVER `.unwrap_or_default()` on read errors — propagate so a transient lock or
        // corrupt file never silently wipes all other accounts' stored tokens!
        let mut map = self.read_map_locked()?;
        map.insert(key.to_string(), value.to_string());
        self.write_map_locked(&map)
    }

    fn get_from_encrypted_file(&self, key: &str) -> AppResult<Option<Zeroizing<String>>> {
        let _guard = self.file_lock.lock();
        let map = self.read_map_locked()?;
        Ok(map.get(key).cloned().map(Zeroizing::new))
    }

    fn delete_from_encrypted_file(&self, key: &str) -> AppResult<()> {
        let _guard = self.file_lock.lock();
        let mut map = self.read_map_locked()?;
        if map.remove(key).is_some() {
            self.write_map_locked(&map)?;
        }
        Ok(())
    }
}

fn read_bytes_with_retry(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut last_err = None;
    for attempt in 0..5u32 {
        match fs::read(path) {
            Ok(bytes) => return Ok(bytes),
            Err(err)
                if err.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(err.raw_os_error(), Some(32 | 33)) =>
            {
                last_err = Some(err);
                std::thread::sleep(Duration::from_millis(20u64 * (1u64 << attempt)));
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("read failed")))
}

struct TmpCleanupGuard(Option<PathBuf>);
impl Drop for TmpCleanupGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

fn write_bytes_atomic(target: &Path, data: &[u8]) -> AppResult<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::io("创建凭据目录", e))?;
    }
    let tmp = target.with_file_name(format!(".vault.{}.tmp", Uuid::now_v7()));
    let mut cleanup = TmpCleanupGuard(Some(tmp.clone()));
    {
        let mut opts = OpenOptions::new();
        opts.create(true).truncate(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(&tmp)
            .map_err(|e| AppError::io("创建临时凭据文件", e))?;
        f.write_all(data)
            .map_err(|e| AppError::io("写入临时凭据文件", e))?;
        f.sync_all()
            .map_err(|e| AppError::io("刷盘临时凭据文件", e))?;
    }
    for attempt in 0..5u32 {
        match fs::rename(&tmp, target) {
            Ok(()) => {
                cleanup.0 = None;
                return Ok(());
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20u64 * (1u64 << attempt))),
        }
    }
    Err(AppError::Internal("原子保存加密凭据箱失败".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_chacha20_vault_roundtrips_without_plaintext_leak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = CredentialVault::new(LaunchStorageMode::Portable, dir.path().to_path_buf());
        vault
            .set_secret("ms_refresh:acc1", "super-secret-refresh-token-xyz")
            .expect("set");

        let raw_on_disk =
            fs::read_to_string(dir.path().join(VAULT_FILE_NAME)).expect("read enc file");
        assert!(!raw_on_disk.contains("super-secret-refresh-token-xyz"));

        let loaded = vault
            .get_secret("ms_refresh:acc1")
            .expect("get")
            .expect("present");
        assert_eq!(loaded.as_str(), "super-secret-refresh-token-xyz");

        vault.delete_secret("ms_refresh:acc1").expect("delete");
        assert!(vault.get_secret("ms_refresh:acc1").expect("get").is_none());
    }

    #[test]
    fn vault_propagates_read_error_without_wiping_existing_secrets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = CredentialVault::new(LaunchStorageMode::Portable, dir.path().to_path_buf());
        vault.set_secret("acc1", "token-1").expect("initial set");

        // Corrupt the ciphertext slightly so decryption fails (simulating key mismatch or partial corruption)
        let vault_file = dir.path().join(VAULT_FILE_NAME);
        let original_bytes = fs::read(&vault_file).expect("read vault");
        fs::write(&vault_file, b"{corrupt-json-envelope").expect("corrupt vault");

        // Attempting to write or delete MUST fail rather than overwriting the file with an empty map!
        assert!(vault.set_secret("acc2", "token-2").is_err());
        assert!(vault.delete_secret("acc1").is_err());
        assert_eq!(
            fs::read(&vault_file).expect("read after failed writes"),
            b"{corrupt-json-envelope"
        );

        // Restore valid vault and corrupt seed length (< 32 bytes): must also refuse to wipe
        fs::write(&vault_file, &original_bytes).expect("restore");
        let seed_file = dir.path().join(VAULT_KEY_SEED_NAME);
        fs::write(&seed_file, b"too-short-seed").expect("truncate seed");
        assert!(vault.set_secret("acc2", "token-2").is_err());
        assert_eq!(fs::read(&vault_file).expect("unchanged"), original_bytes);
    }
}
