use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_WAKEUP_IPC_BYTES: u64 = 64 * 1024;

use core_types::{AppError, AppResult, atomic_write_json};
use fs4::fs_std::FileExt;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use uuid::Uuid;

const LOCK_FILE_NAME: &str = ".morphcraft.instance.lock";
const IPC_FILE_NAME: &str = ".morphcraft.ipc.json";

#[derive(Debug, Serialize, Deserialize)]
struct WakeupEndpoint {
    port: u16,
    token: String,
    pid: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct WakeupRequest {
    token: String,
    args: Vec<String>,
}

/// Holds the OS-enforced exclusive lock for a specific `canonical_data_dir`.
///
/// Keyed strictly on `canonical_data_dir` (never mixing application version!) so that:
/// - Launching an old & new portable binary against the same `launcher_data/` cannot corrupt SQLite.
/// - Two deliberately separate portable directories can still run independently.
/// - Kernel automatically releases the lock on process crash (zero stale lock deadlocks).
pub struct SingleInstanceGuard {
    _lock_file: File,
    ipc_file: PathBuf,
    pub lock_fingerprint: String,
}

impl SingleInstanceGuard {
    pub fn ipc_file_path(&self) -> &Path {
        &self.ipc_file
    }

    pub fn cleanup_ipc_file(&self) {
        let _ = fs::remove_file(&self.ipc_file);
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.cleanup_ipc_file();
    }
}

pub enum SingleInstanceOutcome {
    Primary(SingleInstanceGuard),
    ForwardedToExisting,
}

/// Computes a stable BLAKE3 hash solely over the canonical data directory path.
pub fn data_dir_lock_fingerprint(canonical_data_dir: &Path) -> String {
    let normalized = dunce::simplified(canonical_data_dir)
        .to_string_lossy()
        .to_string();
    #[cfg(target_os = "windows")]
    let key = normalized.to_ascii_lowercase();
    #[cfg(not(target_os = "windows"))]
    let key = normalized;

    blake3::hash(key.as_bytes()).to_hex().to_string()
}

/// Acquires the per-`canonical_data_dir` single-instance lock *before* mounting SQLite or rotating logs.
/// If another process owns the lock, sends an authenticated wake-up packet over loopback TCP and returns
/// `SingleInstanceOutcome::ForwardedToExisting`.
pub fn acquire_or_wake_existing<F>(
    canonical_data_dir: &Path,
    cli_args: Vec<String>,
    on_wake: F,
) -> AppResult<SingleInstanceOutcome>
where
    F: Fn(Vec<String>) + Send + 'static,
{
    fs::create_dir_all(canonical_data_dir)
        .map_err(|e| AppError::io(format!("创建数据目录 {}", canonical_data_dir.display()), e))?;

    let lock_path = canonical_data_dir.join(LOCK_FILE_NAME);
    let ipc_path = canonical_data_dir.join(IPC_FILE_NAME);
    let lock_fingerprint = data_dir_lock_fingerprint(canonical_data_dir);

    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| AppError::io(format!("打开单实例锁 {}", lock_path.display()), e))?;

    let mut acquired = matches!(lock_file.try_lock_exclusive(), Ok(true));
    if !acquired && let Err(err) = send_wakeup_to_primary(&ipc_path, cli_args) {
        warn!(error = %err, "Failed to wake existing primary MorphCraft window; retrying lock once after 150ms");
        std::thread::sleep(Duration::from_millis(150));
        acquired = matches!(lock_file.try_lock_exclusive(), Ok(true));
    }

    if acquired {
        let token = Uuid::now_v7().to_string();
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| AppError::io("绑定单实例本地唤醒端口", e))?;
        let port = listener
            .local_addr()
            .map_err(|e| AppError::io("读取本地唤醒端口", e))?
            .port();

        let endpoint = WakeupEndpoint {
            port,
            token: token.clone(),
            pid: std::process::id(),
        };
        atomic_write_json(&ipc_path, &endpoint)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&ipc_path, fs::Permissions::from_mode(0o600));
        }

        std::thread::Builder::new()
            .name("morphcraft-single-instance".to_string())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                    let mut reader = BufReader::new((&stream).take(MAX_WAKEUP_IPC_BYTES));
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_ok()
                        && line.len() < MAX_WAKEUP_IPC_BYTES as usize
                        && let Ok(req) = serde_json::from_str::<WakeupRequest>(line.trim())
                        && req.token == token
                    {
                        let mut writer = &stream;
                        let _ = writer.write_all(b"ACK\n");
                        let _ = writer.flush();
                        on_wake(req.args);
                    }
                }
            })
            .map_err(|e| AppError::io("启动单实例监听线程", e))?;

        info!(
            fingerprint = %lock_fingerprint,
            port,
            "Acquired primary single-instance lock for data_dir"
        );

        Ok(SingleInstanceOutcome::Primary(SingleInstanceGuard {
            _lock_file: lock_file,
            ipc_file: ipc_path,
            lock_fingerprint,
        }))
    } else {
        Ok(SingleInstanceOutcome::ForwardedToExisting)
    }
}

fn send_wakeup_to_primary(ipc_path: &Path, args: Vec<String>) -> AppResult<()> {
    // Brief backoff handles the race window where the primary process just acquired the flock
    // but hasn't finished writing `.morphcraft.ipc.json` or binding the loopback listener yet.
    let backoffs_ms = [0u64, 25, 60, 120, 200];
    let mut last_err = None;
    for delay_ms in backoffs_ms {
        if delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
        match try_send_wakeup_once(ipc_path, &args) {
            Ok(()) => return Ok(()),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| AppError::Internal("唤醒已有实例失败".to_string())))
}

fn try_send_wakeup_once(ipc_path: &Path, args: &[String]) -> AppResult<()> {
    let raw = fs::read_to_string(ipc_path)
        .map_err(|e| AppError::io(format!("读取已有实例端点 {}", ipc_path.display()), e))?;
    let endpoint: WakeupEndpoint = serde_json::from_str(&raw)?;

    let addr = SocketAddr::from(([127, 0, 0, 1], endpoint.port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| AppError::io("连接已有 MorphCraft 实例", e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let req = WakeupRequest {
        token: endpoint.token,
        args: args.to_vec(),
    };
    let mut payload = serde_json::to_string(&req)?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| AppError::io("发送唤醒指令", e))?;
    stream
        .flush()
        .map_err(|e| AppError::io("刷新唤醒指令", e))?;

    let mut reader = BufReader::new(stream);
    let mut ack = String::new();
    let _ = reader.read_line(&mut ack);
    Ok(())
}
