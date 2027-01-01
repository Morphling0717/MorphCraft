use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::Database;
use core_installer::LoaderKind;
use core_net::{DownloadRequest, ExpectedHash, NetClient, prepend_mcim_candidates_for_urls};
use core_storage::{
    ContentDomain, ingest_file_into_cas_with_provenance_and_pin, parse_archive_metadata,
    strip_disabled_suffix,
};
use core_types::{AppError, AppResult, ResolvedAppPaths, SafeJsUint, TaskNode};
use futures_util::stream::{self, StreamExt};
use uuid::Uuid;
use zip::ZipArchive;

use super::common::{
    ModpackCasTarget, StagedRemoteOverride, TempDirDrop, domain_and_file_from_rel_path,
    extract_modrinth_ids_from_cdn_url, should_include_remote_file,
};
use crate::blocked_watcher::{BlockedFileSpec, resolve_blocked_files_tier1_and_2};
use crate::curseforge::{
    CfFileDetail, CfModDetail, CurseForgeClient, build_curseforge_download_page_url,
};
use crate::installer::{download_and_ingest_platform_file, sanitize_platform_filename_for_domain};
use crate::models::{PlatformFileDto, PlatformSource};
use crate::modpack::archive_guard::{
    MAX_SINGLE_OVERRIDE_BYTES, MAX_TOTAL_ARCHIVE_EXTRACT_BYTES, classify_cas_domain_for_override,
    compute_disk_file_sha256, extract_zip_entry_to_file_bounded, is_protected_user_save_path,
};
use crate::modpack::{ModpackOverrideEntry, ModpackRemoteSource, NormalizedModpackSpec};

/// Downloads & ingests CAS remote files + bundled CAS overrides (opening the archive ONCE),
/// AND stages non-CAS remote files (e.g. `.mrpack` `config/*.toml` or `options.txt`) as plain
/// writable files for 3-way override merging while enforcing 100% `saves/` protection on updates.
#[allow(clippy::too_many_arguments)]
pub(super) async fn materialize_modpack_targets(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    archive_path: &Path,
    spec: &NormalizedModpackSpec,
    selected_optional_paths: Option<&HashSet<String>>,
    job_id: &str,
    staging_dir: &Path,
    is_in_place_update: bool,
    task_node: Option<&TaskNode>,
) -> AppResult<(
    Vec<ModpackCasTarget>,
    Vec<StagedRemoteOverride>,
    Vec<BlockedFileSpec>,
    Vec<String>,
)> {
    let mut warnings = spec.warnings.clone();
    let mut cas_targets: Vec<ModpackCasTarget> = Vec::new();
    let mut blocked_specs: Vec<BlockedFileSpec> = Vec::new();
    let is_liteloader =
        spec.primary_loader == LoaderKind::LiteLoader || spec.liteloader_version.is_some();

    struct DirectCasJob {
        rel_path: String,
        domain: ContentDomain,
        file_name: String,
        raw_upstream_name: String,
        needs_domain_sniff: bool,
        urls: Vec<String>,
        sha1: Option<String>,
        sha512: Option<String>,
        size: u64,
        default_enabled: bool,
        platform: PlatformSource,
        project_id: Option<String>,
        version_id: Option<String>,
    }
    struct DirectNonCasJob {
        rel_path: String,
        urls: Vec<String>,
        sha1: Option<String>,
        sha512: Option<String>,
        size: u64,
    }

    let mut direct_cas_jobs: Vec<DirectCasJob> = Vec::new();
    let mut direct_non_cas_jobs: Vec<DirectNonCasJob> = Vec::new();
    let mut cf_pairs: Vec<(u64, u64, bool)> = Vec::new();

    for rf in &spec.remote_files {
        if !should_include_remote_file(rf, selected_optional_paths) {
            continue;
        }
        match &rf.source {
            ModpackRemoteSource::DirectUrls {
                urls,
                sha1,
                sha512,
                size,
            } => {
                // IRON INVARIANT: On in-place updates, NEVER let remote_files touch `saves/`, `screenshots/`, etc.
                if is_in_place_update && is_protected_user_save_path(&rf.target_relative_path) {
                    warnings.push(format!(
                        "已拦截整合包远端文件对玩家受保护目录的写入: {}",
                        rf.target_relative_path
                    ));
                    continue;
                }

                if let Some(domain) = classify_cas_domain_for_override(&rf.target_relative_path) {
                    let (mr_pid, mr_vid) = urls
                        .iter()
                        .find_map(|u| extract_modrinth_ids_from_cdn_url(u))
                        .map(|(p, v)| (Some(p), Some(v)))
                        .unwrap_or((None, None));
                    let (stripped, path_enabled) = strip_disabled_suffix(&rf.target_relative_path);
                    let raw_fname = stripped.rsplit('/').next().unwrap_or(stripped);
                    let clean_fname =
                        sanitize_platform_filename_for_domain(raw_fname, domain, is_liteloader);
                    let clean_rel = format!("{}/{clean_fname}", domain.as_dir_name());
                    if urls.is_empty() {
                        let hash_key = sha1
                            .as_deref()
                            .or(sha512.as_deref())
                            .unwrap_or(&clean_fname);
                        blocked_specs.push(BlockedFileSpec {
                            key: format!("mrpack-empty:{hash_key}"),
                            project_id: mr_pid.unwrap_or_else(|| clean_fname.clone()),
                            file_id: mr_vid.unwrap_or_else(|| hash_key.to_string()),
                            file_name: clean_fname,
                            upstream_file_name: raw_fname.to_string(),
                            expected_size: *size,
                            expected_sha1: sha1.clone(),
                            expected_md5: None,
                            murmur2: None,
                            download_page_url: "https://modrinth.com/mods".to_string(),
                            target_relative_path: clean_rel,
                            origin: "modpack".to_string(),
                            target_enabled: path_enabled && rf.default_enabled,
                            is_root: false,
                            replace_old_relative_path: None,
                        });
                    } else {
                        direct_cas_jobs.push(DirectCasJob {
                            rel_path: clean_rel,
                            domain,
                            file_name: clean_fname,
                            raw_upstream_name: raw_fname.to_string(),
                            needs_domain_sniff: false,
                            urls: urls.clone(),
                            sha1: sha1.clone(),
                            sha512: sha512.clone(),
                            size: *size,
                            default_enabled: path_enabled && rf.default_enabled,
                            platform: PlatformSource::Modrinth,
                            project_id: mr_pid,
                            version_id: mr_vid,
                        });
                    }
                } else if urls.is_empty() {
                    warnings.push(format!(
                        "整合包非模组文件 {} 未提供下载直链，已跳过",
                        rf.target_relative_path
                    ));
                } else {
                    direct_non_cas_jobs.push(DirectNonCasJob {
                        rel_path: rf.target_relative_path.clone(),
                        urls: urls.clone(),
                        sha1: sha1.clone(),
                        sha512: sha512.clone(),
                        size: *size,
                    });
                }
            }
            ModpackRemoteSource::CurseForgeFile {
                project_id,
                file_id,
            } => {
                cf_pairs.push((*project_id, *file_id, rf.default_enabled));
            }
        }
    }

    // Batch-resolve CurseForge files & project classIds so resourcepacks/shaders preserve `.zip`
    if !cf_pairs.is_empty() {
        if let Some(node) = task_node {
            node.checkpoint().await?;
            node.set_message(format!(
                "正在向国内 MCIM 镜像并发解析 {} 个 CurseForge 模组元数据...",
                cf_pairs.len()
            ));
        }
        let cf = CurseForgeClient::new(net, curseforge_api_key);
        let file_ids: Vec<u64> = cf_pairs.iter().map(|(_, fid, _)| *fid).collect();

        let mut files_meta: HashMap<u64, CfFileDetail> = cf
            .get_files_batch_with_progress(&file_ids, |done, total| {
                if let Some(node) = task_node {
                    node.set_message(format!(
                        "正在向国内 MCIM 镜像并发解析 CurseForge 清单 ({done}/{total})..."
                    ));
                }
            })
            .await?
            .into_iter()
            .map(|f| (f.id, f))
            .collect();

        for &(pid, fid, _) in &cf_pairs {
            if !files_meta.contains_key(&fid)
                && let Ok(single) = cf.get_file(pid, fid).await
            {
                files_meta.insert(single.id, single);
            }
        }

        let needed_mod_ids: Vec<u64> = {
            let mut set = BTreeSet::new();
            for (pid, fid, _) in &cf_pairs {
                if let Some(fd) = files_meta.get(fid) {
                    let is_jar = fd.file_name.to_ascii_lowercase().ends_with(".jar");
                    if !is_jar || fd.download_url.is_none() {
                        set.insert(*pid);
                    }
                }
            }
            set.into_iter().collect()
        };
        if let Some(node) = task_node {
            node.checkpoint().await?;
            if !needed_mod_ids.is_empty() {
                node.set_message(format!(
                    "已解析 {}/{} 个文件清单，正在补查 {} 个资源包/禁下项目信息...",
                    files_meta.len(),
                    file_ids.len(),
                    needed_mod_ids.len()
                ));
            }
        }
        let mut mods_meta: HashMap<u64, CfModDetail> = if needed_mod_ids.is_empty() {
            HashMap::new()
        } else {
            cf.get_mods_batch(&needed_mod_ids)
                .await?
                .into_iter()
                .map(|m| (m.id, m))
                .collect()
        };
        for &pid in &needed_mod_ids {
            if !mods_meta.contains_key(&pid)
                && let Ok(single) = cf.get_mod(pid).await
            {
                mods_meta.insert(single.id, single);
            }
        }

        for (pid, fid, default_enabled) in cf_pairs {
            let Some(fdetail) = files_meta.get(&fid) else {
                warnings.push(format!(
                    "未能从 CurseForge 查到文件 #{fid} (项目 #{pid})，已跳过"
                ));
                continue;
            };
            let mdetail = mods_meta.get(&pid);
            let known_class_id = mdetail.and_then(|m| m.class_id);
            let is_zip_without_class = known_class_id.is_none()
                && fdetail.file_name.to_ascii_lowercase().ends_with(".zip");
            let domain = match known_class_id.unwrap_or(6) {
                12 => ContentDomain::ResourcePacks,
                6552 | 4546 => ContentDomain::ShaderPacks,
                _ => ContentDomain::Mods,
            };
            let clean_name = if is_zip_without_class {
                sanitize_platform_filename_for_domain(
                    &fdetail.file_name,
                    ContentDomain::ResourcePacks,
                    is_liteloader,
                )
            } else {
                sanitize_platform_filename_for_domain(&fdetail.file_name, domain, is_liteloader)
            };
            let rel_path = format!("{}/{clean_name}", domain.as_dir_name());

            if let Some(url) = &fdetail.download_url {
                let encoded_url = url.trim().replace(' ', "%20");
                direct_cas_jobs.push(DirectCasJob {
                    rel_path,
                    domain,
                    file_name: clean_name,
                    raw_upstream_name: fdetail.file_name.clone(),
                    needs_domain_sniff: is_zip_without_class,
                    urls: vec![encoded_url],
                    sha1: fdetail.sha1.clone(),
                    sha512: None,
                    size: fdetail.file_length,
                    default_enabled,
                    platform: PlatformSource::CurseForge,
                    project_id: Some(pid.to_string()),
                    version_id: Some(fid.to_string()),
                });
            } else {
                let page_url = build_curseforge_download_page_url(
                    mdetail.and_then(|m| m.website_url.as_deref()),
                    mdetail.map(|m| m.slug.as_str()),
                    mdetail.and_then(|m| m.class_id),
                    fid,
                );
                blocked_specs.push(BlockedFileSpec {
                    key: format!("{pid}:{fid}"),
                    project_id: pid.to_string(),
                    file_id: fid.to_string(),
                    file_name: clean_name,
                    upstream_file_name: fdetail.file_name.clone(),
                    expected_size: fdetail.file_length,
                    expected_sha1: fdetail.sha1.clone(),
                    expected_md5: fdetail.md5.clone(),
                    murmur2: fdetail.murmur2,
                    download_page_url: page_url,
                    target_relative_path: rel_path,
                    origin: "modpack".to_string(),
                    target_enabled: default_enabled,
                    is_root: false,
                    replace_old_relative_path: None,
                });
            }
        }
    }

    struct ActiveWorkerGuard<'a>(Option<&'a TaskNode>);
    impl<'a> ActiveWorkerGuard<'a> {
        fn enter(node: Option<&'a TaskNode>) -> Self {
            if let Some(n) = node {
                n.inc_active_workers();
            }
            Self(node)
        }
    }
    impl Drop for ActiveWorkerGuard<'_> {
        fn drop(&mut self) {
            if let Some(n) = self.0 {
                n.dec_active_workers();
            }
        }
    }

    let total_direct_cas = direct_cas_jobs.len();
    let total_direct_bytes: u64 = direct_cas_jobs.iter().map(|j| j.size).sum();
    if let Some(node) = task_node
        && total_direct_cas > 0
    {
        if total_direct_bytes > 0 {
            node.add_total_bytes(total_direct_bytes);
        }
        node.add_total_units(total_direct_cas as u64);
        node.set_message(format!(
            "正在并发下载远端模组与资源 (0/{total_direct_cas})..."
        ));
    }
    let completed_direct_cas = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let cas_results: Vec<AppResult<ModpackCasTarget>> = stream::iter(direct_cas_jobs)
        .map(|job| {
            let db = db.clone();
            let paths = paths.clone();
            let net = net.clone();
            let jid = job_id.to_string();
            let counter = completed_direct_cas.clone();
            async move {
                if let Some(node) = task_node {
                    node.checkpoint().await?;
                }
                let _worker = ActiveWorkerGuard::enter(task_node);
                let primary_url = job.urls.first().cloned();
                let extra_urls = if job.urls.len() > 1 {
                    &job.urls[1..]
                } else {
                    &[]
                };
                let file_dto = PlatformFileDto {
                    file_name: job.file_name.clone(),
                    download_url: primary_url,
                    size_bytes: SafeJsUint::new_saturating(job.size),
                    primary: true,
                    sha1: job.sha1,
                    sha512: job.sha512,
                    md5: None,
                    murmur2: None,
                    blocked_distribution: false,
                };
                let blob = download_and_ingest_platform_file(
                    &db,
                    &paths,
                    &net,
                    job.platform,
                    job.project_id.as_deref(),
                    job.version_id.as_deref(),
                    &file_dto,
                    extra_urls,
                    Some(&jid),
                    task_node.map(|n| (n, None)),
                )
                .await?;
                let done = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                if let Some(node) = task_node {
                    node.inc_completed_units();
                    node.set_message(format!(
                        "正在并发下载远端模组与资源 ({done}/{total_direct_cas})..."
                    ));
                }
                let (final_domain, final_name, final_rel) = if job.needs_domain_sniff {
                    let sniffed = match blob.resource_type.as_str() {
                        "resourcepack" => ContentDomain::ResourcePacks,
                        "shaderpack" | "shader" => ContentDomain::ShaderPacks,
                        _ => ContentDomain::Mods,
                    };
                    let fname = sanitize_platform_filename_for_domain(
                        &job.raw_upstream_name,
                        sniffed,
                        is_liteloader,
                    );
                    let rel = format!("{}/{fname}", sniffed.as_dir_name());
                    (sniffed, fname, rel)
                } else {
                    (job.domain, job.file_name, job.rel_path)
                };
                Ok(ModpackCasTarget {
                    relative_path: final_rel,
                    domain: final_domain,
                    file_name: final_name,
                    blob,
                    default_enabled: job.default_enabled,
                })
            }
        })
        .buffer_unordered(12)
        .collect()
        .await;

    for res in cas_results {
        cas_targets.push(res?);
    }

    // Concurrently download & stage all non-CAS remote overrides as writable files (6-way bounded)
    let mut staged_remote_overrides: Vec<StagedRemoteOverride> = Vec::new();
    if !direct_non_cas_jobs.is_empty() {
        fs::create_dir_all(staging_dir).map_err(|e| AppError::io("创建远端覆写暂存目录", e))?;
        let cumulative_non_cas_bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let non_cas_results: Vec<AppResult<StagedRemoteOverride>> =
            stream::iter(direct_non_cas_jobs)
                .map(|job| {
                    let net = net.clone();
                    let staging_dir = staging_dir.to_path_buf();
                    let total_counter = cumulative_non_cas_bytes.clone();
                    async move {
                        if let Some(node) = task_node {
                            node.checkpoint().await?;
                        }
                        if job.size > MAX_SINGLE_OVERRIDE_BYTES {
                            return Err(AppError::Validation(format!(
                                "整合包远端覆写文件 {} 超过 512 MiB 安全上限",
                                job.rel_path
                            )));
                        }
                        let _worker = ActiveWorkerGuard::enter(task_node);
                        let dst = staging_dir.join(format!("rov_{}.tmp", Uuid::now_v7().simple()));
                        let expected_hash = job
                            .sha512
                            .as_deref()
                            .filter(|h| h.len() == 128)
                            .map(|h| ExpectedHash::Sha512(h.to_ascii_lowercase()))
                            .or_else(|| {
                                job.sha1
                                    .as_deref()
                                    .filter(|h| h.len() == 40)
                                    .map(|h| ExpectedHash::Sha1(h.to_ascii_lowercase()))
                            });
                        let req = DownloadRequest {
                            candidates: prepend_mcim_candidates_for_urls(
                                &job.urls,
                                net.mirror_preference(),
                            ),
                            destination: dst.clone(),
                            expected_hash,
                            expected_size: (job.size > 0).then_some(job.size),
                            is_long_tail: false,
                        };
                        net.download_file(&req, task_node.map(|n| (n, None)))
                            .await?;
                        let dst_for_hash = dst.clone();
                        let (sha256, actual_size) = tokio::task::spawn_blocking(move || {
                            compute_disk_file_sha256(&dst_for_hash)
                        })
                        .await
                        .map_err(|e| {
                            AppError::Internal(format!("校验远端覆写文件线程异常: {e}"))
                        })??;
                        if actual_size > MAX_SINGLE_OVERRIDE_BYTES {
                            let _ = fs::remove_file(&dst);
                            return Err(AppError::Validation(format!(
                                "整合包远端覆写文件 {} 实际体积超过 512 MiB 安全上限",
                                job.rel_path
                            )));
                        }
                        let new_total = total_counter
                            .fetch_add(actual_size, std::sync::atomic::Ordering::Relaxed)
                            .saturating_add(actual_size);
                        if new_total > MAX_TOTAL_ARCHIVE_EXTRACT_BYTES {
                            let _ = fs::remove_file(&dst);
                            return Err(AppError::Validation(
                                "整合包远端覆写文件累计体积超过 8 GiB 安全上限，已中止".to_string(),
                            ));
                        }
                        Ok(StagedRemoteOverride {
                            relative_path: job.rel_path,
                            staged_path: dst,
                            sha256,
                            size: actual_size,
                        })
                    }
                })
                .buffer_unordered(6)
                .collect()
                .await;

        for res in non_cas_results {
            staged_remote_overrides.push(res?);
        }
    }

    // Resolve blocked CurseForge items via Tier-1 Local CAS & Tier-2 SHA-1 cross-seed
    let mut still_blocked = Vec::new();
    if !blocked_specs.is_empty() {
        if let Some(node) = task_node {
            node.set_message(format!(
                "正在为 {} 个受限 Mod 查找替代下载源...",
                blocked_specs.len()
            ));
        }
        let t12 = resolve_blocked_files_tier1_and_2(
            db,
            paths,
            net,
            blocked_specs,
            Some(job_id),
            task_node,
        )
        .await?;
        for resolved in t12.resolved {
            let (domain, file_name) =
                domain_and_file_from_rel_path(&resolved.spec.target_relative_path);
            cas_targets.push(ModpackCasTarget {
                relative_path: resolved.spec.target_relative_path,
                domain,
                file_name,
                blob: resolved.blob,
                default_enabled: resolved.spec.target_enabled,
            });
        }
        still_blocked = t12.still_blocked;
    }

    // Extract ALL bundled CAS-domain overrides in ONE ZipArchive open (O(N))
    let cas_overrides: Vec<ModpackOverrideEntry> = spec
        .overrides
        .iter()
        .filter(|o| o.route_to_cas)
        .cloned()
        .collect();
    if !cas_overrides.is_empty() {
        let total_bundled = cas_overrides.len();
        if let Some(node) = task_node {
            node.set_message(format!("正在提取 {total_bundled} 个内置文件..."));
        }
        let bundled_tmp_dir = paths
            .store_dir
            .join(".tmp")
            .join(format!("bundled_{}", Uuid::now_v7().simple()));
        let _bundled_guard = TempDirDrop(bundled_tmp_dir.clone());
        fs::create_dir_all(&bundled_tmp_dir)
            .map_err(|e| AppError::io("创建整合包内置模组暂存目录", e))?;

        let archive_owned = archive_path.to_path_buf();
        let bundled_dir_owned = bundled_tmp_dir.clone();
        let cancel_tok = task_node.map(|n| n.cancel_token());
        let extracted_list: Vec<(ModpackOverrideEntry, PathBuf)> =
            tokio::task::spawn_blocking(move || -> AppResult<_> {
                let f = File::open(&archive_owned)
                    .map_err(|e| AppError::io("重新打开整合包归档", e))?;
                let mut zip = ZipArchive::new(f)
                    .map_err(|e| AppError::Validation(format!("打开整合包 ZIP 失败: {e}")))?;
                let mut total_extracted = 0u64;
                let mut out = Vec::with_capacity(cas_overrides.len());
                for ov in cas_overrides {
                    if cancel_tok.as_ref().is_some_and(|t| t.is_cancelled()) {
                        return Err(AppError::Canceled);
                    }
                    let tmp_file =
                        bundled_dir_owned.join(format!("entry_{}.tmp", Uuid::now_v7().simple()));
                    let mut entry = zip.by_index(ov.zip_index).map_err(|e| {
                        AppError::Validation(format!(
                            "定位归档条目 {} (#{}) 失败: {e}",
                            ov.zip_entry_name, ov.zip_index
                        ))
                    })?;
                    let _ = extract_zip_entry_to_file_bounded(
                        &mut entry,
                        &bundled_dir_owned,
                        &tmp_file,
                        &mut total_extracted,
                    )?;
                    out.push((ov, tmp_file));
                }
                Ok(out)
            })
            .await
            .map_err(|e| AppError::Internal(format!("批量解压内置模组线程异常: {e}")))??;

        for (ov, tmp_file) in extracted_list {
            if let Some(node) = task_node {
                node.checkpoint().await?;
            }
            let (stripped, default_enabled) = strip_disabled_suffix(&ov.relative_path);
            let (domain, raw_fname) = domain_and_file_from_rel_path(stripped);
            let clean_fname =
                sanitize_platform_filename_for_domain(&raw_fname, domain, is_liteloader);
            let clean_rel = format!("{}/{clean_fname}", domain.as_dir_name());

            let tmp_for_parse = tmp_file.clone();
            let clean_fname_for_parse = clean_fname.clone();
            let parsed = tokio::task::spawn_blocking(move || {
                parse_archive_metadata(&tmp_for_parse, &clean_fname_for_parse)
                    .map(|(_, meta)| meta)
                    .unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            let (blob, _) = ingest_file_into_cas_with_provenance_and_pin(
                db,
                paths,
                &tmp_file,
                parsed,
                "modpack_override",
                None,
                None,
                Some(job_id),
            )
            .await?;

            cas_targets.retain(|t| !t.relative_path.eq_ignore_ascii_case(&clean_rel));
            cas_targets.push(ModpackCasTarget {
                relative_path: clean_rel,
                domain,
                file_name: clean_fname,
                blob,
                default_enabled,
            });
        }
    }

    Ok((
        cas_targets,
        staged_remote_overrides,
        still_blocked,
        warnings,
    ))
}
