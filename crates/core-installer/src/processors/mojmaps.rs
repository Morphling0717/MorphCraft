use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use core_net::{DownloadRequest, NetClient};
use core_types::{AppResult, TaskNode};
use tracing::info;

use crate::processors::profile_io::validate_processor_output_path;
use crate::version_json::VersionJson;

/// Parses `--key value` options from a Forge / NeoForge processor `args` slice.
pub fn parse_processor_options(args: &[String]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(key) = args[i].strip_prefix("--") {
            if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                map.insert(key.to_string(), args[i + 1].clone());
                i += 2;
                continue;
            }
            map.insert(key.to_string(), "true".to_string());
        }
        i += 1;
    }
    map
}

/// Intercepts Forge / NeoForge `--task DOWNLOAD_MOJMAPS` processors and downloads Mojang
/// `downloads.client_mappings` directly through `core-net` (BMCLAPI accelerated + official SHA-1 verified)
/// instead of letting `InstallerTools` connect directly to overseas Mojang servers!
///
/// Enforces lexical path normalization and `store_dir` containment before creating directories
/// or writing the mapping file.
pub async fn try_handle_download_mojmaps(
    net: &NetClient,
    vanilla_version: &VersionJson,
    resolved_args: &[String],
    store_dir: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<bool> {
    let opts = parse_processor_options(resolved_args);
    let is_mojmaps = opts
        .get("task")
        .is_some_and(|t| t.eq_ignore_ascii_case("DOWNLOAD_MOJMAPS"));
    let is_client = opts
        .get("side")
        .is_some_and(|s| s.eq_ignore_ascii_case("client"));
    let has_sanitize = opts.contains_key("sanitize");

    if !is_mojmaps || !is_client || has_sanitize {
        return Ok(false);
    }

    let Some(output_str) = opts.get("output").filter(|s| !s.trim().is_empty()) else {
        return Ok(false);
    };
    let output_path =
        validate_processor_output_path(Path::new(output_str), store_dir, None, false)?;

    let Some(mappings) = vanilla_version
        .downloads
        .as_ref()
        .and_then(|d| d.client_mappings.as_ref())
    else {
        return Ok(false);
    };

    if let Some(parent) = output_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    if let Some(node) = task_node {
        node.set_message(format!(
            "正在下载 Minecraft {} 映射表...",
            vanilla_version.id
        ));
    }

    let req = DownloadRequest::from_official(
        &mappings.url,
        net.mirror_preference(),
        output_path.clone(),
        crate::vanilla::non_empty_sha1(mappings.sha1.as_deref()),
        mappings.size,
    );
    net.download_file(&req, task_node.map(|n| (n.as_ref(), None)))
        .await?;
    info!(
        mc_version = %vanilla_version.id,
        output = %output_path.display(),
        "Accelerated DOWNLOAD_MOJMAPS via domestic mirror"
    );
    Ok(true)
}
