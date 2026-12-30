use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use core_db::{Database, InstanceComponentRow, InstanceRow};
use core_installer::{
    LoaderKind, PRIORITY_LOADER, UID_FABRIC, UID_FORGE, UID_NEOFORGE, UID_QUILT, compare_versions,
    ensure_vanilla_files_ready, fetch_loader_versions, invalidate_instance_install_lock,
};
use core_java::{ensure_java_runtime, ensure_windows_high_performance_gpu, scan_java_runtimes};
use core_net::NetClient;
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskKind, TaskRegistry};

use super::world_and_config::soft_reset_render_packs_on_disk;
use crate::args::split_args_quote_aware;
use crate::crash_analyzer::types::FixExecutionResultDto;

#[allow(clippy::too_many_arguments)]
pub(super) async fn exec_switch_managed_java(
    db: &Database,
    net: &NetClient,
    paths: &ResolvedAppPaths,
    tasks: &TaskRegistry,
    inst: &InstanceRow,
    target_major: u32,
    require_64bit: bool,
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let task = tasks.create_task(
        format!("自动配齐并切换托管 Java {target_major}"),
        TaskKind::DownloadAssets,
        1,
        0,
    );
    let runtimes_dir = paths.store_dir.join("runtimes");
    let rt =
        match ensure_java_runtime(net, db, &runtimes_dir, target_major, None, Some(&task)).await {
            Ok(r) => {
                task.mark_completed(format!("Java {} 已就绪", r.java_version));
                r
            }
            Err(e) => {
                task.mark_failed(e.to_string());
                return Err(e);
            }
        };
    if require_64bit && rt.arch == core_java::JavaArch::X86 {
        return Err(AppError::Validation(
            "仅发现 32 位 Java，无法满足 64 位内存需求".to_string(),
        ));
    }
    db.update_instance_runtime_settings(
        &inst.id,
        Some(&rt.executable_path),
        &inst.jvm_memory_mode,
        inst.jvm_max_mb,
        inst.extra_jvm_args.as_deref(),
        &inst.gpu_preference,
    )
    .await?;
    Ok(FixExecutionResultDto {
        applied_summary: format!(
            "已为实例切换至 64 位托管 Java {}（{}）",
            rt.java_version, rt.major_version
        ),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details: vec![rt.executable_path],
    })
}

pub(super) async fn exec_sanitize_invalid_jvm_args(
    db: &Database,
    inst: &InstanceRow,
    offending_flags: &[String],
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let current = inst.extra_jvm_args.as_deref().unwrap_or("");
    let tokens = split_args_quote_aware(current);
    let mut removed = Vec::new();
    let kept: Vec<String> = tokens
        .into_iter()
        .filter(|tok| {
            let bad = offending_flags
                .iter()
                .any(|f| !f.is_empty() && (tok == f || tok.starts_with(f) || tok.contains(f)));
            if bad {
                removed.push(tok.clone());
                false
            } else {
                true
            }
        })
        .collect();
    let next_args = if kept.is_empty() {
        None
    } else {
        Some(kept.join(" "))
    };
    db.update_instance_runtime_settings(
        &inst.id,
        inst.java_override_path.as_deref(),
        &inst.jvm_memory_mode,
        inst.jvm_max_mb,
        next_args.as_deref(),
        &inst.gpu_preference,
    )
    .await?;
    Ok(FixExecutionResultDto {
        applied_summary: format!("已清理 {} 个异常 JVM 启动参数", removed.len()),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details: removed,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn exec_upgrade_loader_version(
    db: &Database,
    net: &NetClient,
    paths: &ResolvedAppPaths,
    tasks: &TaskRegistry,
    inst: &InstanceRow,
    game_dir: &Path,
    loader_uid: &str,
    recommended_min_version: Option<&str>,
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let loader_kind = match loader_uid {
        UID_FORGE => LoaderKind::Forge,
        UID_NEOFORGE => LoaderKind::NeoForge,
        UID_FABRIC => LoaderKind::Fabric,
        UID_QUILT => LoaderKind::Quilt,
        _ => {
            return Err(AppError::Validation(format!(
                "不支持自动升级该组件: {loader_uid}"
            )));
        }
    };
    let existing_comps = db.list_instance_components(&inst.id).await?;
    let current_installed_ver = existing_comps
        .iter()
        .find(|c| c.component_uid == loader_uid)
        .map(|c| c.version.as_str());

    let versions = fetch_loader_versions(net, &inst.mc_version, loader_kind).await?;
    let is_prerelease = |v: &str| {
        let l = v.to_ascii_lowercase();
        l.contains("beta") || l.contains("alpha") || l.contains("-rc")
    };
    let meets_floor = |ver: &str| -> bool {
        let ok_min = recommended_min_version
            .is_none_or(|min_v| compare_versions(ver, min_v) != Ordering::Less);
        let ok_cur = current_installed_ver
            .is_none_or(|cur_v| compare_versions(ver, cur_v) != Ordering::Less);
        ok_min && ok_cur
    };

    let picked = versions
        .iter()
        .filter(|v| meets_floor(&v.version) && !is_prerelease(&v.version) && v.recommended)
        .max_by(|a, b| compare_versions(&a.version, &b.version))
        .or_else(|| {
            versions
                .iter()
                .filter(|v| meets_floor(&v.version) && !is_prerelease(&v.version))
                .max_by(|a, b| compare_versions(&a.version, &b.version))
        })
        .or_else(|| {
            versions
                .iter()
                .filter(|v| meets_floor(&v.version))
                .max_by(|a, b| compare_versions(&a.version, &b.version))
        })
        .ok_or_else(|| {
            AppError::Validation(format!(
                "未找到 MC {} 对应的 {} 可升级版本",
                inst.mc_version, loader_uid
            ))
        })?;

    let comp_name = match loader_kind {
        LoaderKind::Forge => "Forge",
        LoaderKind::NeoForge => "NeoForge",
        LoaderKind::Fabric => "Fabric Loader",
        LoaderKind::Quilt => "Quilt Loader",
        _ => "Loader",
    };
    db.upsert_instance_component(&InstanceComponentRow {
        instance_id: inst.id.clone(),
        component_uid: loader_uid.to_string(),
        component_name: comp_name.to_string(),
        version: picked.version.clone(),
        priority_order: PRIORITY_LOADER,
        important: false,
        dependency_only: false,
        enabled: true,
        custom_patch_json: None,
    })
    .await?;
    invalidate_instance_install_lock(paths, &inst.id);

    let updated_inst = db
        .get_instance(&inst.id)
        .await?
        .unwrap_or_else(|| inst.clone());
    let task = tasks.create_task(
        format!("升级 {comp_name} 至 {}", picked.version),
        TaskKind::DownloadAssets,
        1,
        0,
    );
    match ensure_vanilla_files_ready(net, db, paths, &updated_inst, game_dir, Some(&task)).await {
        Ok(_) => {
            task.mark_completed(format!("{comp_name} {} 已安装就绪", picked.version));
        }
        Err(AppError::Canceled) => {
            task.mark_canceled("已取消加载器升级");
            return Err(AppError::Canceled);
        }
        Err(err) => {
            task.mark_failed(err.to_string());
            return Err(err);
        }
    }
    Ok(FixExecutionResultDto {
        applied_summary: format!("已将 {comp_name} 升级至 {}", picked.version),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details: vec![format!("{loader_uid} -> {}", picked.version)],
    })
}

pub(super) async fn exec_increase_jvm_heap_memory(
    db: &Database,
    inst: &InstanceRow,
    previous_mb: u32,
    recommended_mb: u32,
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let clamped = recommended_mb.clamp(1024, 65536);
    db.update_instance_runtime_settings(
        &inst.id,
        inst.java_override_path.as_deref(),
        "manual",
        Some(i64::from(clamped)),
        inst.extra_jvm_args.as_deref(),
        &inst.gpu_preference,
    )
    .await?;
    Ok(FixExecutionResultDto {
        applied_summary: format!("已将实例最大堆内存从 {previous_mb} MiB 安全提升至 {clamped} MiB"),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details: vec![format!("-Xmx{clamped}m")],
    })
}

pub(super) async fn exec_resolve_native_pagefile_exhaustion(
    db: &Database,
    inst: &InstanceRow,
    safe_lower_xmx_mb: Option<u32>,
    open_windows_pagefile_dialog: bool,
) -> AppResult<FixExecutionResultDto> {
    let mut details = Vec::new();
    if let Some(low) = safe_lower_xmx_mb {
        db.update_instance_runtime_settings(
            &inst.id,
            inst.java_override_path.as_deref(),
            "manual",
            Some(i64::from(low)),
            inst.extra_jvm_args.as_deref(),
            &inst.gpu_preference,
        )
        .await?;
        details.push(format!("已将过高 -Xmx 回调至安全水位 {low} MiB"));
    }
    if open_windows_pagefile_dialog {
        #[cfg(target_os = "windows")]
        {
            let _ = std::process::Command::new("SystemPropertiesPerformance.exe").spawn();
            details.push(
                "已打开 Windows 性能选项窗口，请前往「高级 -> 虚拟内存 -> 更改」勾选「自动管理所有驱动器的分页文件大小」"
                    .to_string(),
            );
        }
    }
    Ok(FixExecutionResultDto {
        applied_summary: "已执行系统虚拟内存保护策略（未盲目调大 -Xmx）".to_string(),
        created_snapshot_id: None,
        should_relaunch: false,
        details,
    })
}

pub(super) async fn exec_bind_high_performance_gpu(
    db: &Database,
    paths: &ResolvedAppPaths,
    inst: &InstanceRow,
    game_dir: &Path,
    javaw_abs_path: &str,
    also_soft_disable_shader: bool,
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let mut details = Vec::new();
    let target_javaw = if !javaw_abs_path.trim().is_empty() {
        Some(PathBuf::from(javaw_abs_path))
    } else {
        scan_java_runtimes(db, &paths.store_dir.join("runtimes"))
            .await
            .ok()
            .and_then(|list| list.into_iter().next())
            .map(|r| PathBuf::from(r.javaw_path))
    };
    if let Some(jp) = target_javaw {
        let _ = ensure_windows_high_performance_gpu(&jp);
        details.push(format!("已写入高性能独显绑定: {}", jp.display()));
    }
    db.update_instance_runtime_settings(
        &inst.id,
        inst.java_override_path.as_deref(),
        &inst.jvm_memory_mode,
        inst.jvm_max_mb,
        inst.extra_jvm_args.as_deref(),
        "high_performance",
    )
    .await?;
    if also_soft_disable_shader {
        let sd = soft_reset_render_packs_on_disk(game_dir, true, false);
        details.extend(sd);
    }
    Ok(FixExecutionResultDto {
        applied_summary: "已为当前实例 Java 强制绑定高性能独立显卡".to_string(),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details,
    })
}
