// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::collections::HashSet;
use std::fs::File;
use std::path::Path;

use core_db::Database;

use crate::crash_analyzer::types::SuspectModFile;

/// Fast `< 1ms` Mixin & Mod culprit locator backed by SQLite `instance_files JOIN cas_blobs`
/// (`mod_id`, `provided_mod_ids_json`, `mixin_configs_json`), with a safe ZIP central-directory
/// fallback scan for any unindexed jars in `mods/`.
pub struct MixinCulpritLocator;

impl MixinCulpritLocator {
    pub async fn resolve_to_instance_jars(
        db: &Database,
        instance_id: &str,
        game_dir: &Path,
        suspect_mod_ids: &[String],
        suspect_mixin_jsons: &[String],
    ) -> Vec<SuspectModFile> {
        let mut results = Vec::new();
        let mut seen_paths = HashSet::new();

        let id_set: HashSet<String> = suspect_mod_ids
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let mixin_set: HashSet<String> = suspect_mixin_jsons
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        if id_set.is_empty() && mixin_set.is_empty() {
            return results;
        }

        // Layer 1 (< 1ms): SQLite `instance_files JOIN cas_blobs`
        if let Ok(rows) = db
            .list_instance_files_with_blobs(instance_id, Some("mods"))
            .await
        {
            for row in rows {
                if !row.file.enabled {
                    continue;
                }
                let mut matched_reason: Option<String> = None;

                if let Some(mid) = row.blob.mod_id.as_deref()
                    && id_set.contains(&mid.to_ascii_lowercase())
                {
                    matched_reason = Some(format!("mod_id: {mid}"));
                }

                if matched_reason.is_none()
                    && let Some(prov_json) = row.blob.provided_mod_ids_json.as_deref()
                    && let Ok(provided) = serde_json::from_str::<Vec<String>>(prov_json)
                    && let Some(hit) = provided
                        .iter()
                        .find(|p| id_set.contains(&p.to_ascii_lowercase()))
                {
                    matched_reason = Some(format!("jij_nested_id: {hit}"));
                }

                if matched_reason.is_none()
                    && let Some(mx_json) = row.blob.mixin_configs_json.as_deref()
                    && let Ok(mixins) = serde_json::from_str::<Vec<String>>(mx_json)
                    && let Some(hit) = mixins.iter().find(|m| {
                        let base = m.rsplit('/').next().unwrap_or(m).to_ascii_lowercase();
                        mixin_set.contains(&base) || mixin_set.contains(&m.to_ascii_lowercase())
                    })
                {
                    matched_reason = Some(format!("mixin_config: {hit}"));
                }

                if let Some(via) = matched_reason
                    && seen_paths.insert(row.file.relative_path.clone())
                {
                    results.push(SuspectModFile {
                        relative_path: row.file.relative_path,
                        mod_id: row.blob.mod_id,
                        mod_name: row.blob.mod_name,
                        origin: row.file.origin,
                        matched_via: via,
                    });
                }
            }
        }

        // Layer 2 fallback: ZIP central-directory check in `mods/*.jar` for unindexed mixin jsons
        if results.is_empty() && !mixin_set.is_empty() {
            let mods_dir = game_dir.join("mods");
            if let Ok(entries) = std::fs::read_dir(&mods_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let fname = entry.file_name().to_string_lossy().to_string();
                    if !path.is_file() || !fname.to_ascii_lowercase().ends_with(".jar") {
                        continue;
                    }
                    let Ok(file) = File::open(&path) else {
                        continue;
                    };
                    let Ok(archive) = zip::ZipArchive::new(file) else {
                        continue;
                    };
                    let matched_mx = archive.file_names().find(|n| {
                        let base = n.rsplit('/').next().unwrap_or(n).to_ascii_lowercase();
                        mixin_set.contains(&base) || mixin_set.contains(&n.to_ascii_lowercase())
                    });
                    if let Some(hit) = matched_mx {
                        let rel = format!("mods/{fname}");
                        if seen_paths.insert(rel.clone()) {
                            results.push(SuspectModFile {
                                relative_path: rel,
                                mod_id: None,
                                mod_name: Some(fname),
                                origin: "user".to_string(),
                                matched_via: format!("zip_scan: {hit}"),
                            });
                        }
                    }
                }
            }
        }

        // Prioritize user-added mods (`origin == "user"`) ahead of modpack-bundled mods
        results.sort_by_key(|item| if item.origin == "user" { 0 } else { 1 });
        results
    }
}
