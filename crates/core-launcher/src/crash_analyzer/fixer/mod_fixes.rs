use std::fs;
use std::path::Path;
use std::sync::Arc;

use core_db::{Database, InstanceRow};
use core_installer::{UID_OPTIFINE, invalidate_instance_install_lock};
use core_modplatform::{
    BlockedDownloadRegistry, CurseForgeClient, InstallPlatformResourceReq, McmodDictionary,
    ModrinthClient, PlatformSearchReq, PlatformSource, ResourceKind, SearchSortOrder,
    compatible_loaders_for_instance, install_platform_resource, pick_best_version,
    search_platform_resources,
};
use core_net::NetClient;
use core_storage::{
    create_instance_snapshot, rollback_instance_snapshot, sync_instance_content,
    toggle_instance_file,
};
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, TaskKind, TaskNode, TaskRegistry,
    unix_timestamp_ms,
};

use super::sandbox::validate_single_mod_rel_path;
use crate::crash_analyzer::types::{
    FilenameRenamePair, FixExecutionResultDto, MissingModRequirement, SuspectModFile,
};

#[allow(clippy::too_many_arguments)]
pub(super) async fn exec_install_missing_dependencies(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    tasks: &TaskRegistry,
    locks: &InstanceLockManager,
    blocked_downloads: &BlockedDownloadRegistry,
    curseforge_api_key: Option<String>,
    inst: &InstanceRow,
    game_dir: &Path,
    requirements: &[MissingModRequirement],
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let task = tasks.create_task(
        format!("安装 {} 个缺失前置", requirements.len()),
        TaskKind::DownloadAssets,
        requirements.len().max(1) as u32,
        0,
    );
    let mut installed_details = Vec::new();
    let mut succeeded_count = 0u32;
    for req in requirements {
        let installed = search_and_install_single_mod_by_slug(
            db,
            paths,
            net,
            locks,
            blocked_downloads,
            curseforge_api_key.clone(),
            &inst.id,
            game_dir,
            &inst.mc_version,
            &inst.primary_loader,
            &req.mod_id,
            Some(&task),
        )
        .await;
        match installed {
            Ok(desc) => {
                succeeded_count += 1;
                installed_details.push(desc);
            }
            Err(err) => {
                installed_details.push(format!("未能自动匹配 {}: {err}", req.display_name));
            }
        }
        task.inc_completed_units();
    }
    if succeeded_count > 0 {
        task.mark_completed(format!("已安装 {succeeded_count} 个缺失前置"));
    } else {
        task.mark_failed("未能自动匹配并安装任何缺失前置，请手动前往 Mod 下载页安装");
    }
    Ok(FixExecutionResultDto {
        applied_summary: if succeeded_count > 0 {
            format!(
                "已自动安装 {succeeded_count}/{} 个缺失前置 Mod",
                requirements.len()
            )
        } else {
            "未能自动匹配缺失前置 Mod，请前往「下载」手动搜索安装".to_string()
        },
        created_snapshot_id: None,
        should_relaunch: auto_relaunch && succeeded_count > 0,
        details: installed_details,
    })
}

pub(super) async fn exec_disable_suspect_mods(
    db: &Database,
    paths: &ResolvedAppPaths,
    inst: &InstanceRow,
    game_dir: &Path,
    targets: &[SuspectModFile],
    create_snapshot_first: bool,
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let mut validated_targets = Vec::with_capacity(targets.len());
    for target in targets {
        let (clean_rel, disk_path) = validate_single_mod_rel_path(game_dir, &target.relative_path)?;
        validated_targets.push((clean_rel, disk_path));
    }

    let snap_id = if create_snapshot_first {
        create_instance_snapshot(
            db,
            paths,
            inst,
            game_dir,
            "[自动保护] 崩溃诊断禁用冲突 Mod 前备份",
            false,
        )
        .await
        .ok()
        .map(|s| s.id)
    } else {
        None
    };

    let mut disabled_list = Vec::new();
    for (clean_rel, src) in validated_targets {
        if toggle_instance_file(db, paths, &inst.id, game_dir, &clean_rel, false, false)
            .await
            .is_ok()
        {
            disabled_list.push(format!("已禁用 {clean_rel}"));
        } else {
            let dst = src.with_file_name(format!(
                "{}.disabled",
                src.file_name().unwrap_or_default().to_string_lossy()
            ));
            if src.is_file() && !dst.exists() && fs::rename(&src, &dst).is_ok() {
                disabled_list.push(format!("已直接禁用 {clean_rel}"));
            }
        }
    }
    let _ = sync_instance_content(db, paths, &inst.id, game_dir, false).await;
    Ok(FixExecutionResultDto {
        applied_summary: format!("已禁用 {} 个冲突 Mod", disabled_list.len()),
        created_snapshot_id: snap_id,
        should_relaunch: auto_relaunch,
        details: disabled_list,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn exec_replace_optifine_with_modern_shader_stack(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    tasks: &TaskRegistry,
    locks: &InstanceLockManager,
    blocked_downloads: &BlockedDownloadRegistry,
    curseforge_api_key: Option<String>,
    inst: &InstanceRow,
    game_dir: &Path,
    optifine_paths_to_disable: &[String],
    install_mods: &[String],
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let snap_id = create_instance_snapshot(
        db,
        paths,
        inst,
        game_dir,
        "[自动保护] 替换 OptiFine 为现代光影栈前备份",
        false,
    )
    .await
    .ok()
    .map(|s| s.id);

    let mut details = Vec::new();
    if db
        .remove_instance_component(&inst.id, UID_OPTIFINE)
        .await
        .is_ok()
    {
        invalidate_instance_install_lock(paths, &inst.id);
        details.push("已移除组件栈中的 OptiFine 组件".to_string());
    }
    for rel in optifine_paths_to_disable {
        let _ = toggle_instance_file(db, paths, &inst.id, game_dir, rel, false, false).await;
        details.push(format!("已禁用 {rel}"));
    }

    let task = tasks.create_task(
        format!("配齐现代光影栈 ({})", install_mods.join(" + ")),
        TaskKind::DownloadAssets,
        install_mods.len().max(1) as u32,
        0,
    );
    for slug in install_mods {
        match search_and_install_single_mod_by_slug(
            db,
            paths,
            net,
            locks,
            blocked_downloads,
            curseforge_api_key.clone(),
            &inst.id,
            game_dir,
            &inst.mc_version,
            &inst.primary_loader,
            slug,
            Some(&task),
        )
        .await
        {
            Ok(d) => details.push(d),
            Err(e) => details.push(format!("未能自动安装 {slug}: {e}")),
        }
        task.inc_completed_units();
    }
    task.mark_completed("现代渲染/光影栈已配齐");
    Ok(FixExecutionResultDto {
        applied_summary: format!(
            "已移除 OptiFine 并为您配齐 {}（原有光影包已完整保留）",
            install_mods.join(" + ")
        ),
        created_snapshot_id: snap_id,
        should_relaunch: auto_relaunch,
        details,
    })
}

pub(super) async fn exec_normalize_non_ascii_mod_filenames(
    db: &Database,
    paths: &ResolvedAppPaths,
    inst: &InstanceRow,
    game_dir: &Path,
    rename_pairs: &[FilenameRenamePair],
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let mut validated_pairs = Vec::with_capacity(rename_pairs.len());
    for pair in rename_pairs {
        let (old_clean, src) = validate_single_mod_rel_path(game_dir, &pair.old_rel_path)?;
        let (new_clean, dst) = validate_single_mod_rel_path(game_dir, &pair.new_rel_path)?;
        validated_pairs.push((old_clean, src, new_clean, dst));
    }

    let snap_id = create_instance_snapshot(
        db,
        paths,
        inst,
        game_dir,
        "[自动保护] 规范化纯中文 Mod 文件名前备份",
        false,
    )
    .await
    .ok()
    .map(|s| s.id);
    let mut details = Vec::new();
    let now = unix_timestamp_ms() as i64;
    for (old_clean, src, new_clean, dst) in validated_pairs {
        if src.is_file() && !dst.exists() && fs::rename(&src, &dst).is_ok() {
            let _ = db
                .rename_instance_file_relative_path(&inst.id, &old_clean, &new_clean, now)
                .await;
            details.push(format!("{old_clean} -> {new_clean}"));
        }
    }
    let _ = sync_instance_content(db, paths, &inst.id, game_dir, false).await;
    Ok(FixExecutionResultDto {
        applied_summary: format!("已合规重命名 {} 个纯中文 Mod 文件", details.len()),
        created_snapshot_id: snap_id,
        should_relaunch: auto_relaunch,
        details,
    })
}

pub(super) fn exec_clean_extracted_mod_directories(
    instance_root: &Path,
    game_dir: &Path,
    offending_rel_dirs: &[String],
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let quarantine = instance_root
        .join(".recovered_extracted_mods")
        .join(format!("{}", unix_timestamp_ms() / 1000));
    fs::create_dir_all(&quarantine).map_err(|e| AppError::io("创建误解压模组隔离备份目录", e))?;
    let mut details = Vec::new();
    let canon_mods =
        dunce::canonicalize(game_dir.join("mods")).unwrap_or_else(|_| game_dir.join("mods"));
    for rel in offending_rel_dirs {
        let src = game_dir.join(rel);
        if let Ok(cs) = dunce::canonicalize(&src)
            && cs.starts_with(&canon_mods)
            && cs != canon_mods
            && cs.is_dir()
        {
            let name = cs
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let dst = quarantine.join(&name);
            if fs::rename(&cs, &dst).is_ok() {
                details.push(format!("已隔离移出 {rel}"));
            }
        }
    }
    Ok(FixExecutionResultDto {
        applied_summary: format!("已安全隔离清理 {} 个误解压模组文件夹", details.len()),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details,
    })
}

pub(super) async fn exec_rollback_to_last_snapshot(
    db: &Database,
    paths: &ResolvedAppPaths,
    inst: &InstanceRow,
    game_dir: &Path,
    snapshot_id: &str,
    snapshot_reason: &str,
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let report = rollback_instance_snapshot(db, paths, inst, game_dir, snapshot_id, false).await?;
    Ok(FixExecutionResultDto {
        applied_summary: format!(
            "已恢复到备份「{snapshot_reason}」（恢复 {} 项，存档未改动）",
            report.restored_files
        ),
        created_snapshot_id: Some(snapshot_id.to_string()),
        should_relaunch: auto_relaunch,
        details: vec![format!(
            "恢复文件 {}，移除新增 {}，还原配置 {}",
            report.restored_files,
            report.removed_files,
            if report.config_restored { "是" } else { "否" }
        )],
    })
}

fn matches_exact_mod_candidate(platform: PlatformSource, slug: &str, needle: &str) -> bool {
    let s = slug.trim().to_ascii_lowercase();
    let n = needle.trim().to_ascii_lowercase();
    if s.is_empty() || n.is_empty() {
        return false;
    }
    if s == n
        || s.replace('-', "_") == n.replace('-', "_")
        || s.replace(['-', '_'], "") == n.replace(['-', '_'], "")
    {
        return true;
    }
    let dict = McmodDictionary::global();
    if let Some(entry) = dict.enrich(false, platform, &s, None)
        && entry.mod_ids.iter().any(|m| {
            m.eq_ignore_ascii_case(&n) || m.replace(['-', '_'], "") == n.replace(['-', '_'], "")
        })
    {
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
async fn search_and_install_single_mod_by_slug(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    locks: &InstanceLockManager,
    blocked_downloads: &BlockedDownloadRegistry,
    curseforge_api_key: Option<String>,
    instance_id: &str,
    game_dir: &Path,
    mc_version: &str,
    loader: &str,
    mod_id_or_slug: &str,
    task_node: Option<&TaskNode>,
) -> AppResult<String> {
    let compat_loaders = compatible_loaders_for_instance(mc_version, loader);
    let needle = mod_id_or_slug.trim().to_ascii_lowercase();

    let mr_search = search_platform_resources(
        db,
        net,
        curseforge_api_key.clone(),
        &PlatformSearchReq {
            platform: PlatformSource::Modrinth,
            kind: ResourceKind::Mod,
            query: mod_id_or_slug.to_string(),
            mc_version: Some(mc_version.to_string()),
            loader: (!loader.eq_ignore_ascii_case("vanilla")).then(|| loader.to_string()),
            sort: SearchSortOrder::Relevance,
            offset: 0,
            limit: 12,
            target_instance_id: Some(instance_id.to_string()),
        },
    )
    .await;

    let mut chosen_match: Option<(PlatformSource, String, String, String)> = None;
    if let Ok(res) = mr_search
        && let Some(hit) = res
            .items
            .iter()
            .find(|h| matches_exact_mod_candidate(PlatformSource::Modrinth, &h.slug, &needle))
        && let Ok(versions) = ModrinthClient::new(net)
            .get_project_versions(&hit.project_id, Some(mc_version), &compat_loaders)
            .await
        && let Some(ver) = pick_best_version(versions, &compat_loaders)
    {
        chosen_match = Some((
            PlatformSource::Modrinth,
            hit.project_id.clone(),
            ver.version_id,
            hit.title.clone(),
        ));
    }

    if chosen_match.is_none()
        && let Ok(cf_res) = search_platform_resources(
            db,
            net,
            curseforge_api_key.clone(),
            &PlatformSearchReq {
                platform: PlatformSource::CurseForge,
                kind: ResourceKind::Mod,
                query: mod_id_or_slug.to_string(),
                mc_version: Some(mc_version.to_string()),
                loader: (!loader.eq_ignore_ascii_case("vanilla")).then(|| loader.to_string()),
                sort: SearchSortOrder::Relevance,
                offset: 0,
                limit: 12,
                target_instance_id: Some(instance_id.to_string()),
            },
        )
        .await
        && let Some(hit) = cf_res
            .items
            .iter()
            .find(|h| matches_exact_mod_candidate(PlatformSource::CurseForge, &h.slug, &needle))
        && let Ok(cf_id) = hit.project_id.parse::<u64>()
        && let Ok(versions) = CurseForgeClient::new(net, curseforge_api_key.clone())
            .get_mod_files(cf_id, Some(mc_version), &compat_loaders)
            .await
        && let Some(ver) = pick_best_version(versions, &compat_loaders)
    {
        chosen_match = Some((
            PlatformSource::CurseForge,
            hit.project_id.clone(),
            ver.version_id,
            hit.title.clone(),
        ));
    }

    let Some((platform, project_id, version_id, title)) = chosen_match else {
        return Err(AppError::Validation(format!(
            "未在 Modrinth 或 CurseForge 找到与 `{mod_id_or_slug}` 精确匹配且适配 MC {mc_version} 的版本"
        )));
    };

    let report = install_platform_resource(
        db,
        paths,
        net,
        blocked_downloads,
        locks,
        Arc::new(|_| false),
        curseforge_api_key,
        &InstallPlatformResourceReq {
            instance_id: instance_id.to_string(),
            platform,
            kind: ResourceKind::Mod,
            project_id,
            version_id,
            include_dependencies: true,
            replace_existing_relative_path: None,
        },
        game_dir,
        false,
        task_node,
    )
    .await?;

    Ok(format!("已安装 {title}（{} 项）", report.installed_count))
}
