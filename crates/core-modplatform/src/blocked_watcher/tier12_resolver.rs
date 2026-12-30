use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use core_db::{CasBlobRow, Database};
use core_net::{
    CandidateUrl, DownloadRequest, ExpectedHash, MCIM_ROOT, MirrorPreference, NetClient,
    UpstreamPool, prepend_mcim_candidates_for_urls,
};
use core_storage::{
    blob_path_for_sha256, hold_cas_gc_read_guard, ingest_file_into_cas_with_provenance_and_pin,
    parse_archive_metadata,
};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode, unix_timestamp_ms};
use futures_util::stream::{self, StreamExt};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::modrinth::{ModrinthClient, encode_path_segment};

use super::{BlockedFileSpec, valid_hex_hash};

#[derive(Debug, Clone)]
pub struct ResolvedBlockedBlob {
    pub spec: BlockedFileSpec,
    pub blob: CasBlobRow,
    pub tier: &'static str,
}

#[derive(Debug, Clone)]
pub struct Tier12ResolutionReport {
    pub resolved: Vec<ResolvedBlockedBlob>,
    pub still_blocked: Vec<BlockedFileSpec>,
}

/// Runs Tier-1 (local CAS SHA-1 / Murmur2+size with GC read guard + atomic provenance enrichment)
/// and Tier-2 (Modrinth SHA-1 cross-seed & MCIM CDN mirror with mandatory SHA-1 verification)
/// silent resolution for CurseForge blocked files.
pub async fn resolve_blocked_files_tier1_and_2(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    specs: Vec<BlockedFileSpec>,
    job_id: Option<&str>,
    task_node: Option<&TaskNode>,
) -> AppResult<Tier12ResolutionReport> {
    let mut resolved = Vec::new();
    let mut after_tier1 = Vec::new();

    for spec in specs {
        if let Some(node) = task_node {
            node.checkpoint().await?;
        }
        let enriched_hit = {
            let _gc_guard = hold_cas_gc_read_guard().await;
            let mut hit = None;
            if let Some(sha1) = valid_hex_hash(spec.expected_sha1.as_deref(), 40)
                && let Some(row) = db.find_cas_blob_by_sha1(&sha1).await?
                && blob_path_for_sha256(&paths.store_dir, &row.sha256).is_file()
            {
                hit = Some(row);
            }
            if hit.is_none()
                && let Some(m2) = spec.murmur2
                && spec.expected_size > 0
                && let Some(row) = db
                    .find_cas_blob_by_murmur2(i64::from(m2), spec.expected_size as i64)
                    .await?
                && blob_path_for_sha256(&paths.store_dir, &row.sha256).is_file()
            {
                hit = Some(row);
            }
            if let Some(row) = hit {
                db.enrich_cas_blob_provenance_and_pin(
                    &row.sha256,
                    Some("curseforge"),
                    Some(&spec.project_id),
                    Some(&spec.file_id),
                    &[],
                    job_id,
                    unix_timestamp_ms() as i64,
                )
                .await?
            } else {
                None
            }
        };

        if let Some(blob) = enriched_hit {
            resolved.push(ResolvedBlockedBlob {
                spec,
                blob,
                tier: "L1_LOCAL_CAS",
            });
        } else {
            after_tier1.push(spec);
        }
    }

    if after_tier1.is_empty() {
        return Ok(Tier12ResolutionReport {
            resolved,
            still_blocked: Vec::new(),
        });
    }

    let sha1_list: Vec<String> = after_tier1
        .iter()
        .filter_map(|s| valid_hex_hash(s.expected_sha1.as_deref(), 40))
        .collect();
    let mr_hits = if !sha1_list.is_empty() {
        let mr = ModrinthClient::new(net);
        mr.lookup_versions_by_sha1(&sha1_list)
            .await
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let tmp_dir = paths.store_dir.join(".tmp");
    let _ = fs::create_dir_all(&tmp_dir);

    enum Tier2Outcome {
        Resolved(Box<ResolvedBlockedBlob>),
        StillBlocked(Box<BlockedFileSpec>),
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

    let total_tier2 = after_tier1.len();
    let completed_tier2 = Arc::new(AtomicUsize::new(0));
    let mr_hits = Arc::new(mr_hits);
    let job_id_owned = job_id.map(str::to_string);

    let tier2_results: Vec<AppResult<Tier2Outcome>> = stream::iter(after_tier1)
        .map(|spec| {
            let db = db.clone();
            let paths = paths.clone();
            let net = net.clone();
            let tmp_dir = tmp_dir.clone();
            let mr_hits = mr_hits.clone();
            let job_id_owned = job_id_owned.clone();
            let completed_tier2 = completed_tier2.clone();
            async move {
                if let Some(node) = task_node {
                    node.checkpoint().await?;
                }
                let _worker = ActiveWorkerGuard::enter(task_node);
                let Some(sha1) = valid_hex_hash(spec.expected_sha1.as_deref(), 40) else {
                    let done = completed_tier2.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(node) = task_node {
                        node.set_message(format!("正在查找替代下载源 ({done}/{total_tier2})..."));
                    }
                    return Ok(Tier2Outcome::StillBlocked(Box::new(spec)));
                };

                let mut candidates: Vec<CandidateUrl> = Vec::new();
                if let Some(mr_ver) = mr_hits.get(&sha1)
                    && let Some(mr_file) = mr_ver
                        .files
                        .iter()
                        .find(|f| {
                            f.sha1
                                .as_deref()
                                .is_some_and(|h| h.eq_ignore_ascii_case(&sha1))
                        })
                        .or_else(|| mr_ver.files.first())
                    && let Some(url) = &mr_file.download_url
                {
                    candidates.extend(prepend_mcim_candidates_for_urls(
                        std::slice::from_ref(url),
                        net.mirror_preference(),
                    ));
                }

                if net.mirror_preference() != MirrorPreference::OfficialOnly
                    && let Ok(fid_num) = spec.file_id.parse::<u64>()
                {
                    let p1 = fid_num / 1000;
                    let p2 = fid_num % 1000;
                    let raw_name = if !spec.upstream_file_name.trim().is_empty() {
                        spec.upstream_file_name.as_str()
                    } else {
                        spec.file_name.as_str()
                    };
                    let enc_name = encode_path_segment(raw_name);
                    candidates.push(CandidateUrl {
                        url: format!("{MCIM_ROOT}/files/{p1}/{p2}/{enc_name}"),
                        pool: UpstreamPool::Mcim,
                    });
                }

                if candidates.is_empty() {
                    let done = completed_tier2.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(node) = task_node {
                        node.set_message(format!("正在查找替代下载源 ({done}/{total_tier2})..."));
                    }
                    return Ok(Tier2Outcome::StillBlocked(Box::new(spec)));
                }

                let tmp_dst = tmp_dir.join(format!("crossseed_{}.tmp", Uuid::now_v7().simple()));
                struct TmpCleanup(PathBuf);
                impl Drop for TmpCleanup {
                    fn drop(&mut self) {
                        let _ = fs::remove_file(&self.0);
                    }
                }
                let _tmp_cleanup = TmpCleanup(tmp_dst.clone());
                let req = DownloadRequest {
                    candidates,
                    destination: tmp_dst.clone(),
                    expected_hash: Some(ExpectedHash::Sha1(sha1.clone())),
                    expected_size: (spec.expected_size > 0).then_some(spec.expected_size),
                    is_long_tail: false,
                };

                let outcome = match net.download_file(&req, task_node.map(|n| (n, None))).await {
                    Ok(_) => {
                        let parsed = parse_archive_metadata(&tmp_dst, &spec.file_name)
                            .map(|(_, meta)| meta)
                            .unwrap_or_default();
                        let ingested = ingest_file_into_cas_with_provenance_and_pin(
                            &db,
                            &paths,
                            &tmp_dst,
                            parsed,
                            "curseforge",
                            Some(&spec.project_id),
                            Some(&spec.file_id),
                            job_id_owned.as_deref(),
                        )
                        .await;
                        let _ = fs::remove_file(&tmp_dst);
                        match ingested {
                            Ok((blob, _)) => {
                                info!(
                                    file_name = %spec.file_name,
                                    sha256 = %blob.sha256,
                                    "Tier-2 silent cross-seed resolved CurseForge blocked file"
                                );
                                Ok(Tier2Outcome::Resolved(Box::new(ResolvedBlockedBlob {
                                    spec,
                                    blob,
                                    tier: "L2_CROSS_SEED",
                                })))
                            }
                            Err(err) => {
                                warn!(file_name = %spec.file_name, error = %err, "Failed ingesting cross-seeded file");
                                Ok(Tier2Outcome::StillBlocked(Box::new(spec)))
                            }
                        }
                    }
                    Err(AppError::Canceled) => {
                        let _ = fs::remove_file(&tmp_dst);
                        Err(AppError::Canceled)
                    }
                    Err(err) => {
                        let _ = fs::remove_file(&tmp_dst);
                        debug!(
                            file_name = %spec.file_name,
                            error = %err,
                            "Tier-2 cross-seed miss; escalating to browser watch"
                        );
                        Ok(Tier2Outcome::StillBlocked(Box::new(spec)))
                    }
                };
                let done = completed_tier2.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(node) = task_node {
                    node.set_message(format!("正在查找替代下载源 ({done}/{total_tier2})..."));
                }
                outcome
            }
        })
        .buffer_unordered(8)
        .collect()
        .await;

    let mut still_blocked = Vec::new();
    for res in tier2_results {
        match res? {
            Tier2Outcome::Resolved(item) => resolved.push(*item),
            Tier2Outcome::StillBlocked(spec) => still_blocked.push(*spec),
        }
    }

    Ok(Tier12ResolutionReport {
        resolved,
        still_blocked,
    })
}
