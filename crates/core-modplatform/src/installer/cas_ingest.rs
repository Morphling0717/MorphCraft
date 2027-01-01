use std::fs;
use std::path::PathBuf;

use core_db::{CasBlobRow, Database};
use core_net::{DownloadRequest, ExpectedHash, NetClient, prepend_mcim_candidates_for_urls};
use core_storage::{
    blob_path_for_sha256, ingest_file_into_cas_with_provenance_uris_and_pin, parse_archive_metadata,
};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode, unix_timestamp_ms};
use uuid::Uuid;

use crate::models::{PlatformFileDto, PlatformSource};

/// Ensures an `install_jobs` record (and its `install_job_blob_refs` pins) is ALWAYS released
/// even if the surrounding async future is dropped mid-flight by Tokio/Tauri cancellation.
pub(crate) struct ActiveInstallJobGuard {
    db: Database,
    job_id: String,
    settled: bool,
}

impl ActiveInstallJobGuard {
    pub fn new(db: Database, job_id: String) -> Self {
        Self {
            db,
            job_id,
            settled: false,
        }
    }

    pub async fn complete(mut self) -> AppResult<()> {
        self.db
            .complete_install_job(&self.job_id, unix_timestamp_ms() as i64)
            .await?;
        self.settled = true;
        Ok(())
    }

    pub async fn fail(mut self, state: &str, reason: &str) {
        self.settled = true;
        let _ = self
            .db
            .fail_install_job(&self.job_id, state, reason, unix_timestamp_ms() as i64)
            .await;
    }
}

impl Drop for ActiveInstallJobGuard {
    fn drop(&mut self) {
        if !self.settled {
            let db = self.db.clone();
            let jid = self.job_id.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = db
                        .fail_install_job(
                            &jid,
                            "canceled",
                            "安装任务在完成前被取消或中止",
                            unix_timestamp_ms() as i64,
                        )
                        .await;
                });
            }
        }
    }
}

fn valid_hex_hash(raw: Option<&str>, expected_len: usize) -> Option<String> {
    raw.map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == expected_len && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Ensures a remote platform file is present in the global read-only CAS pool:
/// 1. Zero-bandwidth fast-path via `cas_blobs.sha1` or `cas_blob_uris.uri`;
/// 2. Multi-mirror download (`MCIM` prepended) with strict streaming SHA-512 / SHA-1 check;
/// 3. Metadata sniff + atomic single-tx read-only CAS ingestion + job pin + URI cache recording.
#[allow(clippy::too_many_arguments)]
pub async fn download_and_ingest_platform_file(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    platform: PlatformSource,
    project_id: Option<&str>,
    version_id: Option<&str>,
    file: &PlatformFileDto,
    extra_urls: &[String],
    job_id: Option<&str>,
    progress: Option<(&TaskNode, Option<usize>)>,
) -> AppResult<CasBlobRow> {
    let mut urls = Vec::new();
    if let Some(primary) = file.download_url.as_ref().filter(|s| !s.trim().is_empty()) {
        urls.push(primary.clone());
    }
    for u in extra_urls {
        if !u.trim().is_empty() && !urls.contains(u) {
            urls.push(u.clone());
        }
    }

    // 1A & 1B. Race-free local CAS fast-path (SHA-1 or URI cache) under shared CAS GC read lock,
    // atomically enriching authoritative platform provenance, recording URIs, and pinning `job_id`.
    {
        let _gc_guard = core_storage::hold_cas_gc_read_guard().await;
        let now_ms = unix_timestamp_ms() as i64;

        if let Some(sha1) = valid_hex_hash(file.sha1.as_deref(), 40)
            && let Some(row) = db.find_cas_blob_by_sha1(&sha1).await?
            && blob_path_for_sha256(&paths.store_dir, &row.sha256).is_file()
            && let Some(enriched) = db
                .enrich_cas_blob_provenance_and_pin(
                    &row.sha256,
                    Some(platform.as_str()),
                    project_id,
                    version_id,
                    &urls,
                    job_id,
                    now_ms,
                )
                .await?
        {
            return Ok(enriched);
        }

        for u in &urls {
            if let Some(row) = db.find_cas_blob_by_uri(u).await?
                && blob_path_for_sha256(&paths.store_dir, &row.sha256).is_file()
                && let Some(enriched) = db
                    .enrich_cas_blob_provenance_and_pin(
                        &row.sha256,
                        Some(platform.as_str()),
                        project_id,
                        version_id,
                        &urls,
                        job_id,
                        now_ms,
                    )
                    .await?
            {
                return Ok(enriched);
            }
        }
    }

    if urls.is_empty() {
        return Err(AppError::Validation(format!(
            "文件 {} 缺少可用下载地址（可能是 CurseForge 禁止三方下载）",
            file.file_name
        )));
    }

    let candidates = prepend_mcim_candidates_for_urls(&urls, net.mirror_preference());
    let expected_hash = if let Some(h512) = valid_hex_hash(file.sha512.as_deref(), 128) {
        Some(ExpectedHash::Sha512(h512))
    } else {
        valid_hex_hash(file.sha1.as_deref(), 40).map(ExpectedHash::Sha1)
    };

    let tmp_dir = paths.store_dir.join(".tmp");
    fs::create_dir_all(&tmp_dir).map_err(|e| AppError::io("创建平台下载临时目录", e))?;
    let tmp_path = tmp_dir.join(format!("dl_{}.tmp", Uuid::now_v7().simple()));
    struct TmpCleanup(PathBuf);
    impl Drop for TmpCleanup {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _cleanup = TmpCleanup(tmp_path.clone());

    let req = DownloadRequest {
        candidates,
        destination: tmp_path.clone(),
        expected_hash,
        expected_size: (file.size_bytes.get() > 0).then_some(file.size_bytes.get()),
        is_long_tail: false,
    };
    net.download_file(&req, progress).await?;

    let tmp_path_parse = tmp_path.clone();
    let fname_parse = file.file_name.clone();
    let parsed = tokio::task::spawn_blocking(move || {
        parse_archive_metadata(&tmp_path_parse, &fname_parse)
            .map(|(_, meta)| meta)
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    let (blob, _) = ingest_file_into_cas_with_provenance_uris_and_pin(
        db,
        paths,
        &tmp_path,
        parsed,
        platform.as_str(),
        project_id,
        version_id,
        &urls,
        job_id,
    )
    .await?;

    Ok(blob)
}
