use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use core_types::{AppError, AppResult};

/// 64-bit physical filesystem fingerprint (kept strictly inside Rust — never exposed as JS `number`
/// across IPC to avoid 53-bit truncation).
///
/// IRON RULE: NEVER include `ctime`! Creating or removing a hardlink modifies the
/// underlying inode/MFT `nlink` count and refreshes `ctime`, which would trigger cache avalanches
/// across every instance sharing that blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStatFingerprint {
    pub dev_id: u64,
    pub ino: u64,
    pub file_size: u64,
    pub mtime_ms: i64,
}

impl FileStatFingerprint {
    #[inline]
    pub const fn has_valid_inode(self) -> bool {
        self.dev_id != 0 && self.ino != 0
    }

    #[inline]
    pub const fn same_physical_inode(self, other: Self) -> bool {
        self.has_valid_inode() && self.dev_id == other.dev_id && self.ino == other.ino
    }
}

/// Converts a `SystemTime` to signed Unix milliseconds, preserving pre-1970 negative timestamps
/// instead of clamping them to `0`.
pub fn system_time_to_ms(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis().min(i64::MAX as u128) as i64,
        Err(e) => -(e.duration().as_millis().min(i64::MAX as u128) as i64),
    }
}

/// Reads `(dev_id, ino, file_size, mtime_ms)` without following symlinks and without requesting
/// data read/write access (avoids antivirus full-file scan triggers and game-running lock clashes).
pub fn stat_file_fingerprint(path: &Path) -> AppResult<FileStatFingerprint> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| AppError::io(format!("读取文件元数据 {}", path.display()), e))?;
    let file_size = meta.len();
    let mtime_ms = meta.modified().map(system_time_to_ms).unwrap_or(0);

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(FileStatFingerprint {
            dev_id: meta.dev(),
            ino: meta.ino(),
            file_size,
            mtime_ms,
        })
    }

    #[cfg(target_os = "windows")]
    {
        let (dev_id, ino) = win32_query_volume_and_index(path, false).unwrap_or((0, 0));
        Ok(FileStatFingerprint {
            dev_id,
            ino,
            file_size,
            mtime_ms,
        })
    }

    #[cfg(not(any(unix, target_os = "windows")))]
    {
        Ok(FileStatFingerprint {
            dev_id: 0,
            ino: 0,
            file_size,
            mtime_ms,
        })
    }
}

/// Returns the volume/device identifier (`dwVolumeSerialNumber` on Windows, `st_dev` on Unix)
/// for a directory, enabling exact same-volume hardlink detection even across NTFS mount points.
pub fn stat_dir_dev_id(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(dir).ok().map(|m| m.dev())
    }

    #[cfg(target_os = "windows")]
    {
        win32_query_volume_and_index(dir, true)
            .map(|(dev, _)| dev)
            .filter(|&d| d != 0)
    }

    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = dir;
        None
    }
}

#[cfg(target_os = "windows")]
fn win32_query_volume_and_index(path: &Path, is_dir: bool) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let flags = if is_dir {
        FILE_FLAG_BACKUP_SEMANTICS
    } else {
        FILE_FLAG_OPEN_REPARSE_POINT
    };

    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            flags,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return None;
        }
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let ok = GetFileInformationByHandle(handle, &mut info);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        let dev_id = u64::from(info.dwVolumeSerialNumber);
        let ino = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        Some((dev_id, ino))
    }
}
