use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use core_types::{AppError, AppResult, ResolvedAppPaths, atomic_write_json, unix_timestamp_ms};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::{
    EASYTIER_VERSION, EasyTierArtifactSpec, MAX_EXTRACTED_BINARY_BYTES, cli_binary_name,
    core_binary_name, managed_runtime_dir,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RuntimeReceipt {
    pub(super) version: String,
    pub(super) platform: String,
    pub(super) archive_sha256: String,
    pub(super) core_sha256: String,
    pub(super) cli_sha256: String,
    pub(super) installed_at_ms: u64,
}

pub(super) fn compute_sha256_file(path: &Path) -> AppResult<String> {
    let mut f = File::open(path).map_err(|e| AppError::io("打开联机组件包", e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| AppError::io("读取联机组件包", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub(super) fn extract_verified_easytier_zip(
    paths: &ResolvedAppPaths,
    spec: EasyTierArtifactSpec,
    archive_path: &Path,
) -> AppResult<()> {
    let target_dir = managed_runtime_dir(paths, spec);
    let parent = target_dir
        .parent()
        .ok_or_else(|| AppError::Internal("无效的联机组件目录".to_string()))?;
    fs::create_dir_all(parent).map_err(|e| AppError::io("创建联机组件目录", e))?;

    let stage_dir = parent.join(format!(".stage-{}", Uuid::now_v7().simple()));
    fs::create_dir_all(&stage_dir).map_err(|e| AppError::io("创建临时解压目录", e))?;
    struct StageGuard(Option<PathBuf>);
    impl Drop for StageGuard {
        fn drop(&mut self) {
            if let Some(d) = self.0.take() {
                let _ = fs::remove_dir_all(d);
            }
        }
    }
    let mut stage_guard = StageGuard(Some(stage_dir.clone()));

    let f = File::open(archive_path).map_err(|e| AppError::io("打开 EasyTier 压缩包", e))?;
    let mut archive = zip::ZipArchive::new(f)
        .map_err(|e| AppError::Validation(format!("EasyTier 压缩包已损坏或格式无效：{e}")))?;

    let core_name = core_binary_name();
    let cli_name = cli_binary_name();
    let mut core_sha256: Option<String> = None;
    let mut cli_sha256: Option<String> = None;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| AppError::Validation(format!("读取压缩包条目失败：{e}")))?;
        if entry.is_dir() {
            continue;
        }
        let file_name = Path::new(entry.name())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        let dest_info: Option<(String, Option<bool>)> = if file_name.eq_ignore_ascii_case(core_name)
        {
            Some((core_name.to_string(), Some(true)))
        } else if file_name.eq_ignore_ascii_case(cli_name) {
            Some((cli_name.to_string(), Some(false)))
        } else if cfg!(windows)
            && (file_name.eq_ignore_ascii_case("Packet.dll")
                || file_name.eq_ignore_ascii_case("wintun.dll"))
        {
            Some((file_name.to_string(), None))
        } else {
            None
        };

        let Some((canonical_name, role_flag)) = dest_info else {
            continue;
        };

        if entry.size() > MAX_EXTRACTED_BINARY_BYTES {
            return Err(AppError::Validation(format!(
                "压缩包内文件 {canonical_name} 体积超出 128 MiB 安全限制。"
            )));
        }

        let dst = stage_dir.join(&canonical_name);
        let mut out = File::create(&dst).map_err(|e| AppError::io("写入联机组件文件", e))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| AppError::io("解压联机组件", e))?;
            if n == 0 {
                break;
            }
            written = written.saturating_add(n as u64);
            if written > MAX_EXTRACTED_BINARY_BYTES {
                return Err(AppError::Validation(format!(
                    "解压 {canonical_name} 超出 128 MiB 安全限制。"
                )));
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])
                .map_err(|e| AppError::io("写入联机组件", e))?;
        }
        out.sync_data()
            .map_err(|e| AppError::io("落盘联机组件", e))?;
        drop(out);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&dst)
                .map_err(|e| AppError::io("读取组件权限", e))?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&dst, perms).map_err(|e| AppError::io("设置组件可执行权限", e))?;
        }

        let digest = hex::encode(hasher.finalize());
        if role_flag == Some(true) {
            core_sha256 = Some(digest);
        } else if role_flag == Some(false) {
            cli_sha256 = Some(digest);
        }
    }

    let (Some(core_sha), Some(cli_sha)) = (core_sha256, cli_sha256) else {
        return Err(AppError::Validation(format!(
            "压缩包内缺少 {core_name} 或 {cli_name}，请确认是否为官方发布包。"
        )));
    };

    let receipt = RuntimeReceipt {
        version: EASYTIER_VERSION.to_string(),
        platform: spec.platform_tag.to_string(),
        archive_sha256: spec.sha256.to_string(),
        core_sha256: core_sha,
        cli_sha256: cli_sha,
        installed_at_ms: unix_timestamp_ms(),
    };
    atomic_write_json(&stage_dir.join(".verified.json"), &receipt)?;

    if target_dir.exists() {
        let backup_dir = parent.join(format!(".replacing-{}", Uuid::now_v7().simple()));
        if fs::rename(&target_dir, &backup_dir).is_ok() {
            if let Err(err) = fs::rename(&stage_dir, &target_dir) {
                let _ = fs::rename(&backup_dir, &target_dir);
                return Err(AppError::io("激活联机组件目录", err));
            }
            let _ = fs::remove_dir_all(&backup_dir);
            stage_guard.0 = None;
            return Ok(());
        }
        let _ = fs::remove_dir_all(&target_dir);
    }
    fs::rename(&stage_dir, &target_dir).map_err(|e| AppError::io("激活联机组件目录", e))?;
    stage_guard.0 = None;
    Ok(())
}
