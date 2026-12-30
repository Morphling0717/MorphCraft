use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::{debug, info};
use uuid::Uuid;

use crate::fs_fingerprint::{stat_dir_dev_id, stat_file_fingerprint};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LinkMode {
    Hardlink,
    Copy,
}

impl LinkMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hardlink => "hardlink",
            Self::Copy => "copy",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        if s.eq_ignore_ascii_case("copy") {
            Self::Copy
        } else {
            Self::Hardlink
        }
    }
}

/// Seals a CAS blob file read-only so stray mods or editors cannot corrupt the shared store.
pub fn seal_file_readonly(path: &Path) -> AppResult<()> {
    let mut perms = fs::metadata(path)
        .map_err(|e| AppError::io(format!("读取 CAS 文件权限 {}", path.display()), e))?
        .permissions();
    if !perms.readonly() {
        perms.set_readonly(true);
        fs::set_permissions(path, perms)
            .map_err(|e| AppError::io(format!("封存 CAS 只读属性 {}", path.display()), e))?;
    }
    Ok(())
}

/// Removes the read-only attribute from a file (used only on writable copies or during GC deletion).
pub fn unseal_file_writable(path: &Path) -> AppResult<()> {
    let mut perms = fs::metadata(path)
        .map_err(|e| AppError::io(format!("读取文件权限 {}", path.display()), e))?
        .permissions();
    if perms.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(path, perms)
            .map_err(|e| AppError::io(format!("解除只读属性 {}", path.display()), e))?;
    }
    Ok(())
}

/// Marks temporary staging directories as Hidden + NotContentIndexed on Windows to keep
/// Windows Search indexer from holding transient locks during atomic staging.
pub fn mark_staging_dir_hidden(dir: &Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, SetFileAttributesW,
        };
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let _ = SetFileAttributesW(
                wide.as_ptr(),
                FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dir;
    }
}

/// Unlinks an instance file that may be a read-only NTFS hardlink to `store/blobs/<sha256>`
/// WITHOUT losing the read-only attribute on the underlying shared MFT record.
///
/// - On Win10 1809+ / Win11 NTFS: invokes `SetFileInformationByHandle(FileDispositionInfoEx, 0x13)`
///   (`DELETE | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE`) so the shared MFT read-only bit is
///   NEVER flipped even for a microsecond!
/// - Fallback (older Windows / non-NTFS): opens a `FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES`
///   handle, unlinks the entry, and unconditionally restores `readonly = true` on `Drop`.
/// - On Unix: standard `unlink` never requires file write permission and preserves inode mode bits.
pub fn unlink_cas_entry(target_path: &Path, cas_blob_path: Option<&Path>) -> AppResult<()> {
    if fs::symlink_metadata(target_path).is_err() {
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        for attempt in 0..4u32 {
            match try_win32_ignore_readonly_delete(target_path) {
                Win32UnlinkOutcome::Deleted => return Ok(()),
                Win32UnlinkOutcome::TransientSharingViolation if attempt < 3 => {
                    std::thread::sleep(Duration::from_millis(20u64 * (1u64 << attempt)));
                }
                _ => break,
            }
        }
        unlink_win32_fallback_preserve_readonly(target_path, cas_blob_path)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = cas_blob_path;
        fs::remove_file(target_path)
            .map_err(|e| AppError::io(format!("解绑实例文件 {}", target_path.display()), e))
    }
}

#[cfg(target_os = "windows")]
enum Win32UnlinkOutcome {
    Deleted,
    TransientSharingViolation,
    FallbackRequired,
}

#[cfg(target_os = "windows")]
fn try_win32_ignore_readonly_delete(path: &Path) -> Win32UnlinkOutcome {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_SHARING_VIOLATION, GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, DELETE, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_INFO_EX, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FileDispositionInfoEx, OPEN_EXISTING, SetFileInformationByHandle,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            DELETE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return if GetLastError() == ERROR_SHARING_VIOLATION {
                Win32UnlinkOutcome::TransientSharingViolation
            } else {
                Win32UnlinkOutcome::FallbackRequired
            };
        }
        let info = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_FLAG_DELETE
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        };
        let ok = SetFileInformationByHandle(
            handle,
            FileDispositionInfoEx,
            (&info as *const FILE_DISPOSITION_INFO_EX).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        );
        let last_err = if ok == 0 { GetLastError() } else { 0 };
        CloseHandle(handle);
        if ok != 0 {
            Win32UnlinkOutcome::Deleted
        } else if last_err == ERROR_SHARING_VIOLATION {
            Win32UnlinkOutcome::TransientSharingViolation
        } else {
            Win32UnlinkOutcome::FallbackRequired
        }
    }
}

#[cfg(target_os = "windows")]
fn unlink_win32_fallback_preserve_readonly(
    target_path: &Path,
    cas_blob_path: Option<&Path>,
) -> AppResult<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES};

    struct ReadonlyRestoreGuard<'a> {
        handle: Option<fs::File>,
        original_perms: Option<fs::Permissions>,
        cas_blob_path: Option<&'a Path>,
    }

    impl Drop for ReadonlyRestoreGuard<'_> {
        fn drop(&mut self) {
            if let (Some(h), Some(perms)) = (self.handle.as_ref(), self.original_perms.as_ref()) {
                let _ = h.set_permissions(perms.clone());
            }
            if let Some(blob) = self.cas_blob_path
                && blob.is_file()
            {
                let _ = seal_file_readonly(blob);
            }
        }
    }

    let attr_file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .open(target_path)
        .ok();

    let guard = ReadonlyRestoreGuard {
        original_perms: attr_file
            .as_ref()
            .and_then(|f| f.metadata().ok().map(|m| m.permissions())),
        handle: attr_file,
        cas_blob_path,
    };

    if let (Some(h), Some(orig)) = (guard.handle.as_ref(), guard.original_perms.as_ref())
        && orig.readonly()
    {
        let mut writable = orig.clone();
        #[allow(clippy::permissions_set_readonly_false)]
        writable.set_readonly(false);
        let _ = h.set_permissions(writable);
    }

    let mut last_err = None;
    for attempt in 0..5u32 {
        match fs::remove_file(target_path) {
            Ok(()) => {
                drop(guard);
                return Ok(());
            }
            Err(err) => {
                last_err = Some(err);
                std::thread::sleep(Duration::from_millis(20u64 * (1u64 << attempt)));
            }
        }
    }

    // Let `guard` drop naturally here so `ReadonlyRestoreGuard::drop` restores readonly on failure!
    drop(guard);
    Err(AppError::io(
        format!("解绑实例文件 {}", target_path.display()),
        last_err.unwrap_or_else(|| std::io::Error::other("unlink failed")),
    ))
}

/// Recursively deletes a directory tree without following symlinks/junctions AND without ever
/// flipping read-only attributes on shared `store/blobs/` CAS hardlink targets!
///
/// Every regular file inside `dir` is unlinked via `unlink_cas_entry` (Win32 `FileDispositionInfoEx`
/// `0x13` on NTFS), guaranteeing peer instances and the global CAS store remain `readonly = true`.
pub fn remove_dir_all_preserving_cas_readonly(dir: &Path) -> AppResult<()> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(AppError::io(format!("检查待删目录 {}", dir.display()), e)),
    };

    if meta.file_type().is_symlink() {
        // Never traverse into symlinks/junctions — remove only the link entry itself
        if fs::remove_dir(dir).is_err() {
            fs::remove_file(dir)
                .map_err(|e| AppError::io(format!("移除符号链接 {}", dir.display()), e))?;
        }
        return Ok(());
    }

    if !meta.is_dir() {
        return unlink_cas_entry(dir, None);
    }

    let entries =
        fs::read_dir(dir).map_err(|e| AppError::io(format!("遍历目录 {}", dir.display()), e))?;
    for entry_res in entries {
        let entry =
            entry_res.map_err(|e| AppError::io(format!("读取目录条目 {}", dir.display()), e))?;
        let path = entry.path();
        let child_meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(AppError::io(format!("读取条目属性 {}", path.display()), e)),
        };

        if child_meta.file_type().is_symlink() {
            if fs::remove_dir(&path).is_err() {
                fs::remove_file(&path)
                    .map_err(|e| AppError::io(format!("移除符号链接 {}", path.display()), e))?;
            }
        } else if child_meta.is_dir() {
            remove_dir_all_preserving_cas_readonly(&path)?;
        } else {
            unlink_cas_entry(&path, None)?;
        }
    }

    // Directories themselves are never CAS blobs; unseal if read-only before removing
    let _ = unseal_file_writable(dir);
    let mut last_err = None;
    for attempt in 0..5u32 {
        match fs::remove_dir(dir) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(20u64 * (1u64 << attempt)));
            }
        }
    }
    Err(AppError::io(
        format!("删除目录 {}", dir.display()),
        last_err.unwrap_or_else(|| std::io::Error::other("remove_dir failed")),
    ))
}

/// Materializes a read-only CAS blob into an instance directory:
/// 1. Idempotent 0ms skip if destination already shares the exact `(dev_id, ino)` with `blob_path`;
/// 2. Unlinks any existing different file first (NEVER overwrites a shared hardlink in-place!);
/// 3. Prefers same-volume `std::fs::hard_link`, seamlessly degrading to atomic staged writable `Copy`
///    on cross-volume (`EXDEV`), NTFS 1023 link limit (`ERROR_TOO_MANY_LINKS` / `EMLINK`), or
///    FAT32/exFAT (`EPERM` / `EINVAL` / `ERROR_INVALID_FUNCTION`);
/// 4. Never invokes privileged Windows `symlink_file`.
pub fn materialize_blob_to_instance(
    blob_path: &Path,
    dest_path: &Path,
    force_copy: bool,
) -> AppResult<LinkMode> {
    let parent = dest_path.parent().ok_or_else(|| AppError::InvalidPath {
        path: dest_path.display().to_string(),
        reason: "缺少目标父目录".to_string(),
    })?;
    fs::create_dir_all(parent)
        .map_err(|e| AppError::io(format!("创建实例资源目录 {}", parent.display()), e))?;

    let src_fp = stat_file_fingerprint(blob_path)?;

    if fs::symlink_metadata(dest_path).is_ok() {
        if !force_copy
            && let Ok(dst_fp) = stat_file_fingerprint(dest_path)
            && src_fp.same_physical_inode(dst_fp)
        {
            return Ok(LinkMode::Hardlink);
        }
        // Existing file is distinct from `blob_path`: do NOT pass the new `blob_path` as its restore target
        unlink_cas_entry(dest_path, None)?;
    }

    if !force_copy {
        let same_vol = stat_dir_dev_id(parent)
            .is_some_and(|dst_dev| src_fp.dev_id != 0 && src_fp.dev_id == dst_dev);
        if same_vol || src_fp.dev_id == 0 {
            match fs::hard_link(blob_path, dest_path) {
                Ok(()) => return Ok(LinkMode::Hardlink),
                Err(err) if is_degradable_hardlink_error(&err) => {
                    info!(
                        src = %blob_path.display(),
                        dst = %dest_path.display(),
                        error = %err,
                        "Hardlink unavailable (cross-device / link-limit / non-NTFS); degrading to atomic writable Copy"
                    );
                }
                Err(err) => {
                    return Err(AppError::io(
                        format!("建立硬链接 {}", dest_path.display()),
                        err,
                    ));
                }
            }
        } else {
            debug!(
                src_dev = src_fp.dev_id,
                dst = %dest_path.display(),
                "Blob and instance reside on different volumes; using atomic Copy"
            );
        }
    }

    atomic_copy_writable(blob_path, dest_path)?;
    Ok(LinkMode::Copy)
}

/// Decouples a single hardlinked instance file into an independent writable physical copy,
/// keeping the shared CAS blob intact and read-only.
pub fn decouple_hardlink_to_writable_copy(
    blob_path: &Path,
    instance_file_path: &Path,
) -> AppResult<()> {
    let _ = materialize_blob_to_instance(blob_path, instance_file_path, true)?;
    Ok(())
}

/// Returns `true` when `a` and `b` refer to the exact same physical file (including
/// case-only filename aliases on Windows NTFS / macOS APFS).
pub fn paths_refer_to_same_physical_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(fp_a), Ok(fp_b)) = (stat_file_fingerprint(a), stat_file_fingerprint(b))
        && fp_a.same_physical_inode(fp_b)
    {
        return true;
    }
    if let (Some(pa), Some(pb), Some(na), Some(nb)) =
        (a.parent(), b.parent(), a.file_name(), b.file_name())
        && pa == pb
        && na
            .to_string_lossy()
            .eq_ignore_ascii_case(&nb.to_string_lossy())
        && cfg!(any(target_os = "windows", target_os = "macos"))
    {
        return true;
    }
    false
}

/// Safely renames `from -> to`, handling case-only filename changes on Windows NTFS / macOS APFS
/// via a two-step temporary sibling rename so `unlink_cas_entry` NEVER self-deletes the file!
pub fn rename_preserving_case_only_change(from: &Path, to: &Path) -> AppResult<()> {
    if from == to {
        return Ok(());
    }
    if paths_refer_to_same_physical_file(from, to) {
        let parent = to.parent().ok_or_else(|| AppError::InvalidPath {
            path: to.display().to_string(),
            reason: "缺少目标父目录".to_string(),
        })?;
        let tmp = parent.join(format!(".morph_case_{}.tmp", Uuid::now_v7().simple()));
        atomic_rename_with_backoff(from, &tmp)?;
        if let Err(err) = atomic_rename_with_backoff(&tmp, to) {
            let _ = atomic_rename_with_backoff(&tmp, from);
            return Err(err);
        }
        return Ok(());
    }
    if fs::symlink_metadata(to).is_ok() {
        unlink_cas_entry(to, None)?;
    }
    atomic_rename_with_backoff(from, to)
}

/// Atomic file rename with 5x exponential backoff against Windows Defender / AV transient locks.
pub fn atomic_rename_with_backoff(from: &Path, to: &Path) -> AppResult<()> {
    let mut last_err = None;
    for attempt in 0..5u32 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                std::thread::sleep(Duration::from_millis(20u64 * (1u64 << attempt)));
            }
        }
    }
    Err(AppError::io(
        format!("原子重命名 {} -> {}", from.display(), to.display()),
        last_err.unwrap_or_else(|| std::io::Error::other("rename failed")),
    ))
}

fn atomic_copy_writable(src: &Path, dst: &Path) -> AppResult<()> {
    let parent = dst.parent().ok_or_else(|| AppError::InvalidPath {
        path: dst.display().to_string(),
        reason: "缺少目标父目录".to_string(),
    })?;
    let tmp = parent.join(format!(".morph_copy_{}.tmp", Uuid::now_v7().simple()));
    if let Err(err) = fs::copy(src, &tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::io(
            format!("流式复制至临时文件 {}", tmp.display()),
            err,
        ));
    }
    // Copied instance files should be writable so legacy self-mutating mods don't hit AccessDenied
    let _ = unseal_file_writable(&tmp);
    if let Ok(f) = fs::File::open(&tmp) {
        let _ = f.sync_data();
    }
    if let Err(err) = atomic_rename_with_backoff(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn is_degradable_hardlink_error(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        ErrorKind::CrossesDevices
            | ErrorKind::TooManyLinks
            | ErrorKind::PermissionDenied
            | ErrorKind::Unsupported
            | ErrorKind::InvalidInput
    ) {
        return true;
    }
    if let Some(code) = err.raw_os_error() {
        // Windows: ERROR_INVALID_FUNCTION(1), ERROR_ACCESS_DENIED(5), ERROR_NOT_SAME_DEVICE(17),
        //          ERROR_NOT_SUPPORTED(50), ERROR_TOO_MANY_LINKS(1142)
        // POSIX:   EPERM(1), EXDEV(18), EINVAL(22), EMLINK(31), ENOSYS(38), EOPNOTSUPP(95/45)
        return matches!(code, 1 | 5 | 17 | 18 | 22 | 31 | 38 | 45 | 50 | 95 | 1142);
    }
    false
}
