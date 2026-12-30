use std::collections::HashMap;

use core_db::Database;
use core_types::{AppError, AppResult, ResolvedAppPaths, SafeJsUint};

use crate::cas::load_icon_data_uri;
use crate::linker::LinkMode;
use crate::mutations::list_pending_mutation_dtos;

use super::{ContentDomain, InstanceContentItemDto, InstanceContentListDto};

/// Lists tracked instance content items (with CSP-safe inline icon data URIs) + queued mutations.
pub async fn list_instance_content_dtos(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    domain: Option<ContentDomain>,
    is_running: bool,
) -> AppResult<InstanceContentListDto> {
    crate::snapshot::remember_app_paths(instance_id, paths);
    let prefix = domain.map(ContentDomain::as_dir_name);
    let rows = db
        .list_instance_files_with_blobs(instance_id, prefix)
        .await?;
    let pending_mutations = list_pending_mutation_dtos(db, instance_id).await?;
    let store_dir = paths.store_dir.clone();

    let (items, has_copied_items, total_bytes) = tokio::task::spawn_blocking(move || {
        let mut items = Vec::with_capacity(rows.len());
        let mut has_copied = false;
        let mut total = 0u64;
        // Cache icon data URIs in-memory during a single listing call to avoid duplicate disk reads
        let mut icon_memo: HashMap<String, Option<String>> = HashMap::new();

        for row in rows {
            let Some(dom) = ContentDomain::from_relative_path(&row.file.relative_path) else {
                continue;
            };
            let file_name = row
                .file
                .relative_path
                .rsplit('/')
                .next()
                .unwrap_or(&row.file.relative_path)
                .to_string();
            let link_mode = LinkMode::from_db_str(&row.file.link_mode);
            if link_mode == LinkMode::Copy {
                has_copied = true;
            }
            let size = row.blob.file_size.max(0) as u64;
            total = total.saturating_add(size);

            let loader_flags: Vec<String> = row
                .blob
                .loader_flags
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();
            let provided_mod_ids: Vec<String> = row
                .blob
                .provided_mod_ids_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();
            let mixin_configs: Vec<String> = row
                .blob
                .mixin_configs_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();

            let icon_data_uri = row.blob.icon_sha1.as_deref().and_then(|sha1| {
                icon_memo
                    .entry(sha1.to_string())
                    .or_insert_with(|| load_icon_data_uri(&store_dir, Some(sha1)))
                    .clone()
            });

            let display_name = row
                .blob
                .mod_name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| row.blob.mod_id.clone())
                .unwrap_or_else(|| file_name.clone());

            items.push(InstanceContentItemDto {
                relative_path: row.file.relative_path,
                domain: dom,
                file_name,
                enabled: row.file.enabled,
                link_mode,
                origin: row.file.origin,
                version_locked: row.file.version_locked,
                blob_sha256: row.file.blob_sha256,
                sha1: row.blob.sha1,
                file_size: SafeJsUint::new_saturating(size),
                resource_type: row.blob.resource_type,
                mod_id: row.blob.mod_id,
                display_name,
                mod_version: row.blob.mod_version,
                loader_flags,
                provided_mod_ids,
                mixin_configs,
                max_class_major: row.blob.max_class_major.map(|v| v.max(0) as u32),
                icon_data_uri,
                updated_at_ms: SafeJsUint::new_saturating(row.file.updated_at.max(0) as u64),
            });
        }
        (items, has_copied, total)
    })
    .await
    .map_err(|e| AppError::Internal(format!("读取实例内容列表异常: {e}")))?;

    Ok(InstanceContentListDto {
        items,
        pending_mutations,
        is_running,
        has_copied_items,
        total_bytes: SafeJsUint::new_saturating(total_bytes),
    })
}
