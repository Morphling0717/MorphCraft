use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::{CasBlobRow, Database, InstallJobRow};
use core_net::{DownloadRequest, ExpectedHash, NetClient, prepend_mcim_candidates_for_urls};
use core_storage::{
    ContentDomain, PendingMutation, apply_add_blob_with_state_now, blob_path_for_sha256,
    ingest_file_into_cas_with_provenance_and_pin, normalize_mod_filename, parse_archive_metadata,
    remove_instance_file, strip_disabled_suffix,
};
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, TaskNode, unix_timestamp_ms,
};
use futures_util::stream::{self, StreamExt};
use tracing::{info, warn};
use uuid::Uuid;

use crate::blocked_watcher::{
    BlockedDownloadRegistry, BlockedFileSpec, make_instance_capture_callback,
    resolve_blocked_files_tier1_and_2,
};
use crate::models::{
    InstallPlatformResourceReportDto, InstallPlatformResourceReq, PlatformFileDto, PlatformSource,
    ResourceKind,
};
use crate::modpack::archive_guard::sanitize_archive_rel_path;
use crate::resolver::{ResolvedDownloadEntry, resolve_resource_install_plan};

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

    let parsed = parse_archive_metadata(&tmp_path, &file.file_name)
        .map(|(_, meta)| meta)
        .unwrap_or_default();
    let (blob, _) = ingest_file_into_cas_with_provenance_and_pin(
        db,
        paths,
        &tmp_path,
        parsed,
        platform.as_str(),
        project_id,
        version_id,
        job_id,
    )
    .await?;

    let now = unix_timestamp_ms() as i64;
    for u in &urls {
        let _ = db.upsert_cas_blob_uri(u, &blob.sha256, now).await;
    }

    Ok(blob)
}

/// Validates an optional `replace_existing_relative_path` against archive path traversal and
/// ensures it stays strictly inside the target `ContentDomain` directory.
/// Strips any trailing `.disabled` suffix so disabled mods/packs can be upgraded cleanly.
fn validate_replace_relative_path(raw: &str, target_domain: ContentDomain) -> AppResult<String> {
    let (stripped, _) = strip_disabled_suffix(raw.trim());
    let clean = sanitize_archive_rel_path(stripped)?;
    let expected_prefix = format!("{}/", target_domain.as_dir_name());
    let Some(rest) = clean.strip_prefix(&expected_prefix) else {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: format!("替换路径必须位于 {expected_prefix} 域目录内，已阻断越界删除"),
        });
    };
    if rest.is_empty() || rest.contains('/') {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "替换路径必须指向域根目录下的单个资源文件".to_string(),
        });
    }
    Ok(clean)
}

/// Installs a platform resource (plus its missing `Required` dependencies) into a target instance,
/// preserving `.zip` extensions for ResourcePacks/ShaderPacks, pinning in-flight CAS blobs against
/// concurrent GC, supporting running-game deferred mutations, CurseForge 4-tier blocked-file
/// resolution, automatic same-project version replacement, and shader `.zip.txt` migration.
#[allow(clippy::too_many_arguments)]
pub async fn install_platform_resource(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    blocked_registry: &BlockedDownloadRegistry,
    instance_locks: &InstanceLockManager,
    is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    curseforge_api_key: Option<String>,
    req: &InstallPlatformResourceReq,
    game_dir: &Path,
    is_running: bool,
    task_node: Option<&TaskNode>,
) -> AppResult<InstallPlatformResourceReportDto> {
    let target_domain = req
        .kind
        .content_domain()
        .ok_or_else(|| AppError::Validation("整合包请使用整合包部署接口安装".to_string()))?;

    // Security check BEFORE any network or DB side effects!
    let validated_explicit_replace = match req
        .replace_existing_relative_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(validate_replace_relative_path(raw, target_domain)?),
        None => None,
    };

    let inst = db
        .get_instance(&req.instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到目标实例 ({})", req.instance_id)))?;
    let is_liteloader = inst.primary_loader.eq_ignore_ascii_case("liteloader");

    let graph = resolve_resource_install_plan(
        db,
        net,
        curseforge_api_key,
        &req.instance_id,
        req.platform,
        req.kind,
        &req.project_id,
        &req.version_id,
        req.include_dependencies,
    )
    .await?;

    // Auto-detect an existing unlocked non-modpack installation of the same `(platform, project_id)`
    // so marketplace upgrades cleanly replace the old version instead of leaving dual JARs!
    let existing_domain_rows = db
        .list_instance_files_with_blobs(&req.instance_id, Some(target_domain.as_dir_name()))
        .await?;
    let auto_project_replace = if validated_explicit_replace.is_none() {
        existing_domain_rows
            .iter()
            .find(|r| {
                !r.file.version_locked
                    && r.file.origin != "modpack"
                    && r.blob
                        .upstream_source
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(req.platform.as_str()))
                    && r.blob.upstream_project_id.as_deref() == Some(req.project_id.as_str())
            })
            .map(|r| r.file.relative_path.clone())
    } else {
        None
    };

    let known_replace_rel = validated_explicit_replace
        .clone()
        .or_else(|| auto_project_replace.clone());
    let known_replace_enabled = known_replace_rel
        .as_deref()
        .and_then(|rel| {
            existing_domain_rows
                .iter()
                .find(|r| r.file.relative_path.eq_ignore_ascii_case(rel))
                .map(|r| r.file.enabled)
        })
        .unwrap_or(true);

    let mut warnings = graph.plan.warnings;
    let mut skipped_already_installed = 0u32;
    let mut to_download: Vec<ResolvedDownloadEntry> = Vec::new();
    let mut blocked_specs: Vec<BlockedFileSpec> = Vec::new();

    for entry in graph.entries {
        if entry.dto.already_installed && !entry.dto.is_root {
            skipped_already_installed += 1;
            continue;
        }
        let clean_name = sanitize_platform_filename_for_domain(
            &entry.primary_file.file_name,
            target_domain,
            is_liteloader,
        );
        let rel_path = format!("{}/{clean_name}", target_domain.as_dir_name());

        if entry.primary_file.blocked_distribution || entry.primary_file.download_url.is_none() {
            let replace_old = if entry.dto.is_root {
                known_replace_rel.clone()
            } else {
                None
            };
            blocked_specs.push(BlockedFileSpec {
                key: format!("{}:{}", entry.dto.project_id, entry.dto.version_id),
                project_id: entry.dto.project_id.clone(),
                file_id: entry.dto.version_id.clone(),
                file_name: clean_name,
                upstream_file_name: entry.primary_file.file_name.clone(),
                expected_size: entry.primary_file.size_bytes.get(),
                expected_sha1: entry.primary_file.sha1.clone(),
                expected_md5: entry.primary_file.md5.clone(),
                murmur2: entry.primary_file.murmur2,
                download_page_url: entry
                    .dto
                    .website_url
                    .clone()
                    .unwrap_or_else(|| "https://www.curseforge.com/minecraft/mc-mods".to_string()),
                target_relative_path: rel_path,
                origin: "user".to_string(),
                target_enabled: if entry.dto.is_root {
                    known_replace_enabled
                } else {
                    true
                },
                is_root: entry.dto.is_root,
                replace_old_relative_path: replace_old,
            });
        } else {
            to_download.push(entry);
        }
    }

    let job_id = Uuid::now_v7().to_string();
    let now = unix_timestamp_ms() as i64;
    db.create_install_job(&InstallJobRow {
        id: job_id.clone(),
        instance_id: Some(req.instance_id.clone()),
        job_kind: "install_resource".to_string(),
        state: "running".to_string(),
        rollback_snapshot_id: None,
        payload_json: serde_json::to_string(req).unwrap_or_else(|_| "{}".to_string()),
        updated_at: now,
    })
    .await?;
    let job_guard = ActiveInstallJobGuard::new(db.clone(), job_id.clone());

    let work_res: AppResult<InstallPlatformResourceReportDto> = async {
        let mut materialized_blobs: Vec<(String, String, CasBlobRow, bool)> = Vec::new();

        // Download & ingest all directly downloadable resources concurrently (4-way bounded)
        let download_results: Vec<AppResult<(String, String, CasBlobRow, bool)>> =
            stream::iter(to_download)
                .map(|entry| {
                    let db = db.clone();
                    let paths = paths.clone();
                    let net = net.clone();
                    let jid = job_id.clone();
                    async move {
                        let blob = download_and_ingest_platform_file(
                            &db,
                            &paths,
                            &net,
                            entry.dto.platform,
                            Some(&entry.dto.project_id),
                            Some(&entry.dto.version_id),
                            &entry.primary_file,
                            &[],
                            Some(&jid),
                            task_node.map(|n| (n, None)),
                        )
                        .await?;
                        let clean_name = sanitize_platform_filename_for_domain(
                            &entry.primary_file.file_name,
                            target_domain,
                            is_liteloader,
                        );
                        let rel = format!("{}/{clean_name}", target_domain.as_dir_name());
                        Ok((clean_name, rel, blob, entry.dto.is_root))
                    }
                })
                .buffer_unordered(4)
                .collect()
                .await;

        for res in download_results {
            materialized_blobs.push(res?);
        }

        // Run Tier-1/Tier-2 silent resolution on any CurseForge blocked items
        let mut blocked_session_id = None;
        let mut blocked_items = Vec::new();
        if !blocked_specs.is_empty() {
            let t12 = resolve_blocked_files_tier1_and_2(
                db,
                paths,
                net,
                blocked_specs,
                Some(&job_id),
                task_node,
            )
            .await?;
            for resolved in t12.resolved {
                let clean_name = resolved.spec.file_name.clone();
                let rel = resolved.spec.target_relative_path.clone();
                materialized_blobs.push((clean_name, rel, resolved.blob, resolved.spec.is_root));
            }
            if !t12.still_blocked.is_empty() {
                let cb = make_instance_capture_callback(
                    db.clone(),
                    paths.clone(),
                    instance_locks.clone(),
                    is_running_fn.clone(),
                    req.instance_id.clone(),
                    game_dir.to_path_buf(),
                    HashSet::new(),
                );
                let session = blocked_registry.start_session(
                    db.clone(),
                    paths.clone(),
                    Some(req.instance_id.clone()),
                    t12.still_blocked,
                    Vec::new(),
                    Some(cb),
                );
                blocked_session_id = Some(session.session_id);
                blocked_items = session.items;
                warnings.push(
                    "部分 CurseForge 资源禁用了三方 API 自动下载，已弹出自动捕获向导。".to_string(),
                );
            }
        }

        // Resolve automatic same-mod_id replacement BEFORE materializing so `.disabled` state
        // is inherited accurately even when upgrading a local JAR with no prior `project_id`!
        let new_root_mod_id = materialized_blobs
            .iter()
            .find(|(_, _, _, is_root)| *is_root)
            .and_then(|(_, _, blob, _)| blob.mod_id.clone());
        let effective_replace_old =
            validated_explicit_replace
                .or(auto_project_replace)
                .or_else(|| {
                    let root_mid = new_root_mod_id.as_deref()?;
                    existing_domain_rows
                        .iter()
                        .find(|r| {
                            !r.file.version_locked
                                && r.file.origin != "modpack"
                                && r.blob
                                    .mod_id
                                    .as_deref()
                                    .is_some_and(|m| m.eq_ignore_ascii_case(root_mid))
                        })
                        .map(|r| r.file.relative_path.clone())
                });
        let inherited_root_enabled = effective_replace_old
            .as_deref()
            .and_then(|rel| {
                existing_domain_rows
                    .iter()
                    .find(|r| r.file.relative_path.eq_ignore_ascii_case(rel))
                    .map(|r| r.file.enabled)
            })
            .unwrap_or(true);

        // Materialize verified CAS blobs into instance (populating `fs_file_cache` immediately!)
        let mut installed_count = 0u32;
        let mut queued_for_exit = 0u32;
        let mut migrated_shader_config = false;
        let mut new_root_filename: Option<String> = None;

        for (file_name, rel_path, blob, is_root) in materialized_blobs {
            if is_root {
                new_root_filename = Some(file_name.clone());
            }
            let target_enabled = if is_root {
                inherited_root_enabled
            } else {
                true
            };
            if is_running {
                let mutation = PendingMutation::AddBlob {
                    domain: target_domain,
                    file_name,
                    blob_sha256: blob.sha256.clone(),
                    force_copy: false,
                    origin: "user".to_string(),
                };
                let _ = core_storage::mutations::enqueue_mutation(db, &req.instance_id, &mutation)
                    .await?;
                if !target_enabled {
                    let disable_mut = PendingMutation::SetEnabled {
                        relative_path: rel_path,
                        enabled: false,
                    };
                    let _ = core_storage::mutations::enqueue_mutation(
                        db,
                        &req.instance_id,
                        &disable_mut,
                    )
                    .await?;
                }
                queued_for_exit += 1;
            } else {
                apply_add_blob_with_state_now(
                    db,
                    paths,
                    &req.instance_id,
                    game_dir,
                    target_domain,
                    &file_name,
                    &blob.sha256,
                    false,
                    "user",
                    target_enabled,
                    None,
                )
                .await?;
                installed_count += 1;
            }
        }

        // Atomic replacement cleanup + shader `.zip.txt` player config migration!
        if let Some(old_rel) = effective_replace_old.as_deref()
            && let Some(new_name) = new_root_filename.as_deref()
        {
            let new_rel = format!("{}/{new_name}", target_domain.as_dir_name());
            if !old_rel.eq_ignore_ascii_case(&new_rel) {
                if req.kind == ResourceKind::ShaderPack {
                    let old_disk = game_dir.join(old_rel);
                    let old_cfg = PathBuf::from(format!("{}.txt", old_disk.display()));
                    let new_cfg =
                        PathBuf::from(format!("{}.txt", game_dir.join(&new_rel).display()));
                    if old_cfg.is_file() && !new_cfg.exists() {
                        if let Some(parent) = new_cfg.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        if let Err(err) = fs::copy(&old_cfg, &new_cfg) {
                            warn!(error = %err, "Failed migrating shader .zip.txt config");
                        } else {
                            migrated_shader_config = true;
                            info!(
                                from = %old_cfg.display(),
                                to = %new_cfg.display(),
                                "Migrated Iris/OptiFine shader config sidecar"
                            );
                        }
                    }
                }
                let _ = remove_instance_file(
                    db,
                    paths,
                    &req.instance_id,
                    game_dir,
                    old_rel,
                    is_running,
                )
                .await;
            }
        }

        Ok(InstallPlatformResourceReportDto {
            installed_count,
            skipped_already_installed,
            queued_for_exit,
            migrated_shader_config,
            blocked_session_id,
            blocked_items,
            warnings,
        })
    }
    .await;

    match work_res {
        Ok(report) => {
            job_guard.complete().await?;
            Ok(report)
        }
        Err(err) => {
            let state = if matches!(err, AppError::Canceled) {
                "canceled"
            } else {
                "failed"
            };
            job_guard.fail(state, &err.to_string()).await;
            Err(err)
        }
    }
}

/// Domain-aware platform filename sanitizer:
/// - `Mods`: repairs malformed suffixes (`.JAR` -> `.jar`, `.jar.zip` -> `.jar`) while preserving `.litemod` for LiteLoader;
/// - `ResourcePacks` / `ShaderPacks`: strictly preserves `.zip` (NEVER rewrites them to `.jar`!).
pub fn sanitize_platform_filename_for_domain(
    raw: &str,
    domain: ContentDomain,
    is_liteloader: bool,
) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let cleaned: String = base
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_end_matches([' ', '.']).trim();

    let default_ext = match domain {
        ContentDomain::Mods => "jar",
        ContentDomain::ResourcePacks | ContentDomain::ShaderPacks => "zip",
    };

    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return format!("resource_{}.{default_ext}", Uuid::now_v7().simple());
    }

    let normalized = match domain {
        ContentDomain::Mods => normalize_mod_filename(trimmed, is_liteloader),
        ContentDomain::ResourcePacks | ContentDomain::ShaderPacks => {
            let lower = trimmed.to_ascii_lowercase();
            if lower.ends_with(".zip") {
                format!("{}.zip", &trimmed[..trimmed.len() - 4])
            } else {
                format!("{trimmed}.zip")
            }
        }
    };

    if normalized.is_empty() || normalized == "." || normalized == ".." {
        format!("resource_{}.{default_ext}", Uuid::now_v7().simple())
    } else if sanitize_archive_rel_path(&normalized).is_err() {
        format!("pack_{normalized}")
    } else {
        normalized
    }
}

/// Backward-compatible wrapper sanitizing a Mod filename.
pub fn sanitize_platform_filename(raw: &str) -> String {
    sanitize_platform_filename_for_domain(raw, ContentDomain::Mods, false)
}
