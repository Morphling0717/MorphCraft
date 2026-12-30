use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::{Database, InstanceRow};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use tracing::{info, warn};

use crate::cas::{
    ParsedBlobMetadata, ScopedInstallJobPin, ingest_file_into_cas_with_provenance_and_pin,
};
use crate::linker::LinkMode;
use crate::mutations::{PendingMutation, apply_add_blob_now, enqueue_mutation};
use crate::parsers::mod_metadata::{DetectedResourceKind, parse_archive_metadata};
use crate::parsers::sniffer::{
    DroppedPathAction, DroppedPathInspection, inspect_dropped_path, normalize_mod_filename,
};
use crate::snapshot::create_instance_snapshot;
use crate::world_peeler::{copy_world_folder_to_saves, extract_peeled_world_archive};

use super::{
    ContentDomain, ImportPathsReport, ImportedItemSummary, default_resource_type_for_domain,
};

/// Fast `< 15ms` batch preview for dropped file/folder paths.
pub async fn inspect_dropped_paths_batch(
    paths: Vec<String>,
) -> AppResult<Vec<DroppedPathInspection>> {
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|p| inspect_dropped_path(Path::new(&p)))
            .collect()
    })
    .await
    .map_err(|e| AppError::Internal(format!("路径嗅探线程异常: {e}")))
}

/// Imports one or more local file/folder paths into an instance:
/// - Pins in-flight ingested blobs via [`ScopedInstallJobPin`] against concurrent `gc_cas_blobs(0)`;
/// - Auto-creates `[自动保护] 批量导入前备份` snapshot if importing >= 5 managed items while idle;
/// - Normalizes malformed `.jar.zip`/`.jar.1`/`.apk` extensions;
/// - Ingests Mod/ResourcePack/ShaderPack into read-only CAS and hardlinks (or queues if running);
/// - Peels nested Chinese world `.zip` archives into `saves/<World>` + extracts companion packs;
/// - Intercepts `.mrpack` / CurseForge modpack archives cleanly without polluting `mods/`.
pub async fn import_local_paths_to_instance(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    source_paths: Vec<String>,
    is_running: bool,
    task_node: Option<Arc<TaskNode>>,
) -> AppResult<ImportPathsReport> {
    let inspections = inspect_dropped_paths_batch(source_paths).await?;

    let managed_batch_count = inspections
        .iter()
        .filter(|i| {
            matches!(
                i.action,
                DroppedPathAction::InstallMod
                    | DroppedPathAction::InstallResourcePack
                    | DroppedPathAction::InstallShaderPack
            )
        })
        .count();

    let mut auto_snapshot_id = None;
    if managed_batch_count >= 5 && !is_running {
        if let Some(node) = task_node.as_ref() {
            node.set_message("导入前正在自动创建备份...");
        }
        match create_instance_snapshot(
            db,
            paths,
            instance,
            game_dir,
            "[自动保护] 批量导入前备份",
            false,
        )
        .await
        {
            Ok(snap) => {
                auto_snapshot_id = Some(snap.id);
            }
            Err(err) => {
                warn!(instance_id = %instance.id, error = %err, "Auto pre-import snapshot failed; continuing import");
            }
        }
    }

    let pin = ScopedInstallJobPin::acquire(db, Some(&instance.id), "import_local_paths").await?;
    let res = import_inspections_with_pin(
        db,
        paths,
        instance,
        game_dir,
        inspections,
        auto_snapshot_id,
        is_running,
        task_node.as_ref(),
        pin.job_id(),
    )
    .await;
    pin.finish(db, res.is_ok()).await;
    res
}

#[allow(clippy::too_many_arguments)]
async fn import_inspections_with_pin(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    inspections: Vec<DroppedPathInspection>,
    auto_snapshot_id: Option<String>,
    is_running: bool,
    task_node: Option<&Arc<TaskNode>>,
    pin_job_id: &str,
) -> AppResult<ImportPathsReport> {
    let mut report = ImportPathsReport {
        installed_count: 0,
        queued_count: 0,
        skipped_count: 0,
        warning_count: 0,
        error_count: 0,
        auto_snapshot_id,
        vanilla_mod_warning: false,
        items: Vec::with_capacity(inspections.len()),
    };

    let mut imported_any_mod = false;

    for insp in inspections {
        if let Some(node) = task_node {
            node.checkpoint().await?;
            node.set_message(format!("正在处理：{}", insp.original_name));
        }

        let src_path = PathBuf::from(&insp.source_path);
        match insp.action {
            DroppedPathAction::InstallMod
            | DroppedPathAction::InstallResourcePack
            | DroppedPathAction::InstallShaderPack => {
                let domain = match insp.action {
                    DroppedPathAction::InstallMod => ContentDomain::Mods,
                    DroppedPathAction::InstallResourcePack => ContentDomain::ResourcePacks,
                    _ => ContentDomain::ShaderPacks,
                };
                if domain == ContentDomain::Mods {
                    imported_any_mod = true;
                }

                let src_parse = src_path.clone();
                let orig_name = insp.original_name.clone();
                let parsed = tokio::task::spawn_blocking(move || {
                    parse_archive_metadata(&src_parse, &orig_name)
                })
                .await
                .map_err(|e| AppError::Internal(format!("解析导入文件线程异常: {e}")))?;

                let mut parsed_meta = match parsed {
                    Ok((_, m)) => m,
                    Err(_) => ParsedBlobMetadata::default(),
                };
                if parsed_meta.resource_type.is_empty() || parsed_meta.resource_type == "unknown" {
                    parsed_meta.resource_type =
                        default_resource_type_for_domain(domain).to_string();
                }

                let target_file_name = if domain == ContentDomain::Mods {
                    let is_lite = parsed_meta.loader_flags.iter().any(|l| l == "liteloader");
                    normalize_mod_filename(&insp.original_name, is_lite)
                } else {
                    insp.normalized_name.clone()
                };

                match ingest_file_into_cas_with_provenance_and_pin(
                    db,
                    paths,
                    &src_path,
                    parsed_meta,
                    "local_import",
                    None,
                    None,
                    Some(pin_job_id),
                )
                .await
                {
                    Ok((blob_row, _)) => {
                        let target_label = format!("{}/{target_file_name}", domain.as_dir_name());
                        if is_running {
                            enqueue_mutation(
                                db,
                                &instance.id,
                                &PendingMutation::AddBlob {
                                    domain,
                                    file_name: target_file_name,
                                    blob_sha256: blob_row.sha256,
                                    force_copy: false,
                                    origin: "local_import".to_string(),
                                },
                            )
                            .await?;
                            report.queued_count += 1;
                            report.items.push(ImportedItemSummary {
                                source_path: insp.source_path,
                                action: insp.action,
                                target_label,
                                status: "queued".to_string(),
                                detail: "游戏运行中，将在退出游戏后生效".to_string(),
                                link_mode: None,
                            });
                        } else {
                            match apply_add_blob_now(
                                db,
                                paths,
                                &instance.id,
                                game_dir,
                                domain,
                                &target_file_name,
                                &blob_row.sha256,
                                false,
                                "local_import",
                            )
                            .await
                            {
                                Ok(()) => {
                                    let link_mode = db
                                        .get_instance_file(&instance.id, &target_label)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|r| LinkMode::from_db_str(&r.link_mode));
                                    report.installed_count += 1;
                                    let detail = match (insp.warning.as_deref(), link_mode) {
                                        (Some(w), Some(_)) => format!("{w}；已安装"),
                                        _ => "已安装".to_string(),
                                    };
                                    report.items.push(ImportedItemSummary {
                                        source_path: insp.source_path,
                                        action: insp.action,
                                        target_label,
                                        status: "installed".to_string(),
                                        detail,
                                        link_mode,
                                    });
                                }
                                Err(err) => {
                                    report.error_count += 1;
                                    report.items.push(ImportedItemSummary {
                                        source_path: insp.source_path,
                                        action: insp.action,
                                        target_label,
                                        status: "error".to_string(),
                                        detail: err.to_string(),
                                        link_mode: None,
                                    });
                                }
                            }
                        }
                    }
                    Err(err) => {
                        report.error_count += 1;
                        report.items.push(ImportedItemSummary {
                            source_path: insp.source_path,
                            action: insp.action,
                            target_label: insp.original_name,
                            status: "error".to_string(),
                            detail: format!("导入失败：{err}"),
                            link_mode: None,
                        });
                    }
                }
            }
            DroppedPathAction::InstallWorldSave => {
                import_world_save_item(
                    db,
                    paths,
                    instance,
                    game_dir,
                    &src_path,
                    insp,
                    is_running,
                    pin_job_id,
                    &mut report,
                )
                .await?;
            }
            DroppedPathAction::ModpackHint => {
                report.warning_count += 1;
                report.items.push(ImportedItemSummary {
                    source_path: insp.source_path,
                    action: insp.action,
                    target_label: insp.display_title,
                    status: "warning".to_string(),
                    detail: insp.detail,
                    link_mode: None,
                });
            }
            DroppedPathAction::UnsupportedArchive | DroppedPathAction::Ignored => {
                report.skipped_count += 1;
                report.items.push(ImportedItemSummary {
                    source_path: insp.source_path,
                    action: insp.action,
                    target_label: insp.original_name,
                    status: "skipped".to_string(),
                    detail: insp.detail,
                    link_mode: None,
                });
            }
        }

        if let Some(node) = task_node {
            node.inc_completed_units();
        }
    }

    report.vanilla_mod_warning =
        imported_any_mod && instance.primary_loader.eq_ignore_ascii_case("vanilla");

    info!(
        instance_id = %instance.id,
        installed = report.installed_count,
        queued = report.queued_count,
        warnings = report.warning_count,
        errors = report.error_count,
        "Completed local paths import"
    );

    Ok(report)
}

#[allow(clippy::too_many_arguments)]
async fn import_world_save_item(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    src_path: &Path,
    insp: DroppedPathInspection,
    is_running: bool,
    pin_job_id: &str,
    report: &mut ImportPathsReport,
) -> AppResult<()> {
    let saves_dir = game_dir.join("saves");
    let tmp_dir = paths.store_dir.join(".tmp").join("world_peel");
    let src_c = src_path.to_path_buf();
    let orig_name = insp.original_name.clone();
    let res = tokio::task::spawn_blocking(move || {
        if src_c.is_dir() {
            copy_world_folder_to_saves(&src_c, &saves_dir)
        } else {
            let (kind, _) = parse_archive_metadata(&src_c, &orig_name)?;
            match kind {
                DetectedResourceKind::WorldSave { peel_plan } => {
                    extract_peeled_world_archive(&src_c, &saves_dir, &tmp_dir, &peel_plan)
                }
                _ => Err(AppError::Validation(
                    "归档内未检测到有效的 level.dat".to_string(),
                )),
            }
        }
    })
    .await
    .map_err(|e| AppError::Internal(format!("地图剥壳导入线程异常: {e}")))?;

    match res {
        Ok(extracted) => {
            let mut companion_imported = 0u32;
            for (pack_name, tmp_pack) in &extracted.companion_pack_temps {
                let tmp_for_parse = tmp_pack.clone();
                let pack_name_c = pack_name.clone();
                let parsed = tokio::task::spawn_blocking(move || {
                    parse_archive_metadata(&tmp_for_parse, &pack_name_c)
                })
                .await
                .ok()
                .and_then(Result::ok);

                if let Some((DetectedResourceKind::ResourcePack { .. }, mut meta)) = parsed {
                    if meta.resource_type.is_empty() {
                        meta.resource_type = "resourcepack".to_string();
                    }
                    if let Ok((blob_row, _)) = ingest_file_into_cas_with_provenance_and_pin(
                        db,
                        paths,
                        tmp_pack,
                        meta,
                        "world_companion",
                        None,
                        None,
                        Some(pin_job_id),
                    )
                    .await
                    {
                        if is_running {
                            let _ = enqueue_mutation(
                                db,
                                &instance.id,
                                &PendingMutation::AddBlob {
                                    domain: ContentDomain::ResourcePacks,
                                    file_name: pack_name.clone(),
                                    blob_sha256: blob_row.sha256,
                                    force_copy: false,
                                    origin: "world_companion".to_string(),
                                },
                            )
                            .await;
                            companion_imported += 1;
                        } else if apply_add_blob_now(
                            db,
                            paths,
                            &instance.id,
                            game_dir,
                            ContentDomain::ResourcePacks,
                            pack_name,
                            &blob_row.sha256,
                            false,
                            "world_companion",
                        )
                        .await
                        .is_ok()
                        {
                            companion_imported += 1;
                        }
                    }
                }
                let _ = fs::remove_file(tmp_pack);
            }

            report.installed_count += 1;
            let extra = if companion_imported > 0 {
                format!("，并已顺带自动导入 {companion_imported} 个伴生材质包")
            } else {
                String::new()
            };
            report.items.push(ImportedItemSummary {
                source_path: insp.source_path,
                action: insp.action,
                target_label: format!("saves/{}", extracted.world_folder_name),
                status: "installed".to_string(),
                detail: format!("存档已导入至 saves/{}{extra}", extracted.world_folder_name),
                link_mode: None,
            });
        }
        Err(err) => {
            report.error_count += 1;
            report.items.push(ImportedItemSummary {
                source_path: insp.source_path,
                action: insp.action,
                target_label: insp.original_name,
                status: "error".to_string(),
                detail: err.to_string(),
                link_mode: None,
            });
        }
    }
    Ok(())
}
