use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_java::safe_join_under;
use core_net::{CandidateUrl, DownloadRequest, MirrorPreference, NetClient, build_candidate_urls};
use core_types::{AppResult, TaskNode};
use futures_util::stream::{self, StreamExt};

use crate::component::{ComponentPatch, MavenCoordinate};
use crate::version_json::maven_coord_to_path;

pub(super) async fn run_environment_download_batch(
    net: &NetClient,
    instance_name: &str,
    download_queue: Vec<DownloadRequest>,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    let total_items = download_queue.len();
    let total_bytes: u64 = download_queue
        .iter()
        .map(|r| r.expected_size.unwrap_or(64 * 1024))
        .sum();

    if let Some(node) = task_node {
        node.preallocate_subtasks(
            download_queue
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let label = r
                        .destination
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                        .to_string();
                    (i as u32, label, r.expected_size.unwrap_or(64 * 1024))
                })
                .collect(),
        );
        node.set_message(format!(
            "正在高速校验并补齐 {instance_name}（共 {total_items} 个文件，约 {:.1} MiB）...",
            (total_bytes as f64) / (1024.0 * 1024.0)
        ));
    }

    let net_cloned = net.clone();
    let node_cloned = task_node.cloned();
    let results: Vec<AppResult<PathBuf>> = stream::iter(download_queue.into_iter().enumerate())
        .map(|(idx, mut req)| {
            let net_ref = net_cloned.clone();
            let node_ref = node_cloned.clone();
            if total_items.saturating_sub(idx) <= 8 {
                req.is_long_tail = true;
            }
            async move {
                if let Some(n) = node_ref.as_deref() {
                    n.inc_active_workers();
                    n.set_subtask_status(idx, core_types::TaskStatus::Running);
                }
                let progress = node_ref.as_deref().map(|n| (n, Some(idx)));
                let res = net_ref.download_file(&req, progress).await;
                if let Some(n) = node_ref.as_deref() {
                    n.dec_active_workers();
                    match &res {
                        Ok(_) => {
                            n.set_subtask_status(idx, core_types::TaskStatus::Completed);
                            n.inc_completed_units();
                        }
                        Err(_) => {
                            n.set_subtask_status(idx, core_types::TaskStatus::Failed);
                        }
                    }
                }
                res
            }
        })
        .buffer_unordered(20)
        .collect()
        .await;

    for r in results {
        r?;
    }
    Ok(())
}

pub(super) fn has_missing_local_processor_outputs(
    patch: &ComponentPatch,
    libraries_dir: &Path,
) -> bool {
    for rel_path in &patch.processor_outputs {
        if let Ok(full) = safe_join_under(libraries_dir, rel_path)
            && (!full.is_file() || fs::metadata(&full).is_ok_and(|m| m.len() == 0))
        {
            return true;
        }
    }
    for lib in &patch.libraries {
        let is_local_only = match lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
            Some(art) => art.url.trim().is_empty(),
            None => lib.url.as_deref().is_none_or(|u| u.trim().is_empty()),
        };
        if !is_local_only {
            continue;
        }
        let rel = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.path.clone())
            .or_else(|| maven_coord_to_path(&lib.name));
        if let Some(rel_path) = rel
            && let Ok(full) = safe_join_under(libraries_dir, &rel_path)
            && !full.is_file()
        {
            return true;
        }
    }
    false
}

pub(super) fn build_library_download_candidates(
    maven_name: &str,
    rel_path: &str,
    explicit_base_url: Option<&str>,
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    let mut urls: Vec<CandidateUrl> = Vec::new();
    let mut push_unique = |cand: CandidateUrl| {
        if !urls.iter().any(|existing| existing.url == cand.url) {
            urls.push(cand);
        }
    };

    let base = explicit_base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("https://libraries.minecraft.net/");
    let primary = format!("{}/{}", base.trim_end_matches('/'), rel_path);
    for cand in build_candidate_urls(&primary, pref) {
        push_unique(cand);
    }

    if let Some(coord) = MavenCoordinate::parse(maven_name)
        && coord.group_id == "net.minecraftforge"
        && matches!(coord.artifact_id.as_str(), "forge" | "minecraftforge")
        && coord.classifier.is_none()
    {
        let uni_rel = coord
            .with_classifier(Some("universal".to_string()))
            .to_relative_path();
        let uni_url = format!("https://maven.minecraftforge.net/{uni_rel}");
        for cand in build_candidate_urls(&uni_url, pref) {
            push_unique(cand);
        }
    }

    for extra_base in [
        "https://libraries.minecraft.net",
        "https://repo1.maven.org/maven2",
    ] {
        let extra = format!("{extra_base}/{rel_path}");
        for cand in build_candidate_urls(&extra, pref) {
            push_unique(cand);
        }
    }

    urls
}
