use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::{Database, InstanceComponentRow, InstanceRow};
use core_java::{ensure_java_runtime, required_java_major, safe_join_under};
use core_net::{DownloadRequest, ExpectedHash, NetClient};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use tracing::{info, warn};

use crate::component::{
    ComponentPatch, LoaderKind, PRIORITY_MC, UID_FABRIC, UID_FORGE, UID_LITELOADER, UID_LWJGL2,
    UID_LWJGL3, UID_MINECRAFT, UID_NEOFORGE, UID_OPTIFINE, UID_QUILT,
    validate_component_compatibility,
};
use crate::loaders::{
    ensure_optifine_artifacts_ready, install_fabric_or_quilt, install_forge_or_neoforge,
    install_liteloader, install_optifine, validate_jar_internal_checksums,
};
use crate::manifest::fetch_version_catalog;
use crate::normalizer::{BRIDGE_GROUP, normalize_manifest_for_launch};
use crate::processors::ensure_transformer_discovery_bridge;
use crate::synthesizer::{resolve_component_row, synthesize_vanilla_components};
use crate::version_json::{RuntimeContext, VersionJson, maven_coord_to_path};

use super::assets_and_lock::{
    check_warm_client_jar_stamp, compute_components_lock_fingerprint,
    enqueue_assets_with_warm_lock, filter_verified_warm_artifacts, materialize_legacy_assets,
    read_install_lock_async, write_install_lock_with_stamps,
};
use super::download_batch::{
    build_library_download_candidates, has_missing_local_processor_outputs,
    run_environment_download_batch,
};
use super::{
    PreparedVanillaEnvironment, existing_hashless_artifact_ready, non_empty_sha1,
    validate_safe_single_segment,
};

/// Ensures Mojang's `<mc_version>.json` is cached under `store/versions/<mc>/<mc>.json`,
/// fetching it through domestic mirrors if not present on disk yet.
pub async fn ensure_vanilla_version_json_cached(
    net: &NetClient,
    paths: &ResolvedAppPaths,
    mc_version: &str,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<VersionJson> {
    let safe_mc = validate_safe_single_segment(mc_version, "Minecraft 版本号")?;
    let versions_dir = safe_join_under(&paths.store_dir.join("versions"), safe_mc)?;
    fs::create_dir_all(&versions_dir)
        .map_err(|e| AppError::io(format!("创建版本清单目录 {}", versions_dir.display()), e))?;
    let version_json_path = versions_dir.join(format!("{safe_mc}.json"));
    let vjson_probe = version_json_path.clone();
    if let Some(cached_vjson) = tokio::task::spawn_blocking(move || -> Option<VersionJson> {
        if !vjson_probe.is_file() {
            return None;
        }
        let raw = fs::read_to_string(&vjson_probe).ok()?;
        serde_json::from_str(&raw).ok()
    })
    .await
    .ok()
    .flatten()
    {
        return Ok(cached_vjson);
    }
    if let Some(node) = task_node {
        node.set_message(format!("正在拉取 Minecraft {safe_mc} 版本清单..."));
    }
    let catalog = fetch_version_catalog(net).await?;
    let entry = catalog
        .versions
        .iter()
        .find(|v| v.id == safe_mc)
        .ok_or_else(|| AppError::Internal(format!("未在官方清单中找到版本 {safe_mc}")))?;
    let req = DownloadRequest::from_official(
        &entry.url,
        net.mirror_preference(),
        version_json_path.clone(),
        non_empty_sha1(entry.sha1.as_deref()),
        None,
    );
    net.download_file(&req, task_node.map(|n| (n.as_ref(), None)))
        .await?;
    let raw = fs::read_to_string(&version_json_path)
        .map_err(|e| AppError::io("读取下载的 version.json", e))?;
    Ok(serde_json::from_str(&raw)?)
}

/// Ensures Vanilla `version.json`, clean `client.jar`, managed Java runtime, all attached mod loader
/// components (`Fabric`/`Quilt`/`Forge`/`NeoForge`/`OptiFine`/`LiteLoader`), pure-function folded
/// libraries & natives, legacy `1.5.2 fmllibs`, ModLauncher bridge, and all asset objects are ready.
pub async fn ensure_vanilla_files_ready(
    net: &NetClient,
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<PreparedVanillaEnvironment> {
    let safe_mc = validate_safe_single_segment(&instance.mc_version, "Minecraft 版本号")?;
    let safe_inst_id = validate_safe_single_segment(&instance.id, "实例 ID")?;

    let versions_dir = safe_join_under(&paths.store_dir.join("versions"), safe_mc)?;
    let libraries_dir = paths.store_dir.join("libraries");
    let assets_dir = paths.store_dir.join("assets");
    let runtimes_dir = paths.store_dir.join("runtimes");
    let instance_root = safe_join_under(&paths.instances_dir, safe_inst_id)?;
    for d in [
        &versions_dir,
        &libraries_dir,
        &assets_dir,
        &runtimes_dir,
        &instance_root,
    ] {
        fs::create_dir_all(d)
            .map_err(|e| AppError::io(format!("创建存储目录 {}", d.display()), e))?;
    }

    let vanilla_version =
        ensure_vanilla_version_json_cached(net, paths, safe_mc, task_node).await?;

    let mut component_rows = db.list_instance_components(&instance.id).await?;
    if !component_rows
        .iter()
        .any(|c| c.component_uid == UID_MINECRAFT)
    {
        component_rows.insert(
            0,
            InstanceComponentRow {
                instance_id: instance.id.clone(),
                component_uid: UID_MINECRAFT.to_string(),
                component_name: "Minecraft".to_string(),
                version: safe_mc.to_string(),
                priority_order: PRIORITY_MC,
                important: true,
                dependency_only: false,
                enabled: true,
                custom_patch_json: None,
            },
        );
    }

    let lock_path = instance_root.join(".install-lock.json");
    let current_fingerprint = compute_components_lock_fingerprint(&component_rows);
    let existing_lock = read_install_lock_async(lock_path.clone()).await;

    let req_java_major = required_java_major(
        safe_mc,
        vanilla_version
            .java_version
            .as_ref()
            .map(|j| j.major_version),
    );
    let mut java_runtime = ensure_java_runtime(
        net,
        db,
        &runtimes_dir,
        req_java_major,
        instance.java_override_path.as_deref(),
        task_node,
    )
    .await?;

    let client_jar_filename = format!("{safe_mc}.jar");
    let client_jar = versions_dir.join(&client_jar_filename);

    let has_patcher_component = component_rows.iter().any(|c| {
        c.enabled
            && matches!(
                c.component_uid.as_str(),
                UID_FORGE | UID_NEOFORGE | UID_OPTIFINE
            )
    });
    let mut client_jar_already_verified = check_warm_client_jar_stamp(
        existing_lock.as_ref(),
        safe_mc,
        &current_fingerprint,
        &client_jar,
    )
    .await;
    if has_patcher_component
        && !client_jar_already_verified
        && let Some(client_dl) = vanilla_version
            .downloads
            .as_ref()
            .and_then(|d| d.client.as_ref())
    {
        if let Some(node) = task_node {
            node.set_message(format!(
                "正在校验纯净原版核心 {client_jar_filename}（供加载器安装修补）..."
            ));
        }
        let req = DownloadRequest::from_official(
            &client_dl.url,
            net.mirror_preference(),
            client_jar.clone(),
            non_empty_sha1(client_dl.sha1.as_deref()),
            client_dl.size,
        );
        net.download_file(&req, task_node.map(|n| (n.as_ref(), None)))
            .await?;
        client_jar_already_verified = true;
    }

    let (synth_mc_patch, synth_lwjgl_patch) = synthesize_vanilla_components(&vanilla_version);
    let mut patches: Vec<ComponentPatch> = Vec::new();

    let has_custom_lwjgl_row = component_rows
        .iter()
        .any(|c| c.enabled && (c.component_uid == UID_LWJGL2 || c.component_uid == UID_LWJGL3));
    if !has_custom_lwjgl_row && let Some(lwjgl_p) = synth_lwjgl_patch {
        patches.push(lwjgl_p);
    }

    for row in &component_rows {
        if !row.enabled {
            continue;
        }
        if row.component_uid == UID_MINECRAFT {
            if row
                .custom_patch_json
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            {
                if let Some(mut custom_mc) = resolve_component_row(paths, row)? {
                    if custom_mc.asset_index.is_none() {
                        custom_mc.asset_index = synth_mc_patch.asset_index.clone();
                    }
                    if custom_mc.assets.is_none() {
                        custom_mc.assets = synth_mc_patch.assets.clone();
                    }
                    if custom_mc.downloads.is_none() {
                        custom_mc.downloads = synth_mc_patch.downloads.clone();
                    }
                    if custom_mc.version_type.is_none() {
                        custom_mc.version_type = synth_mc_patch.version_type.clone();
                    }
                    patches.push(custom_mc);
                } else {
                    patches.push(synth_mc_patch.clone());
                }
            } else {
                patches.push(synth_mc_patch.clone());
            }
            continue;
        }

        let resolved = resolve_component_row(paths, row)?;
        let patch = match resolved {
            Some(existing) => {
                if row.component_uid == UID_OPTIFINE {
                    ensure_optifine_artifacts_ready(
                        net,
                        paths,
                        safe_mc,
                        &existing.version,
                        &client_jar,
                        &java_runtime,
                        task_node,
                    )
                    .await?;
                    existing
                } else if (row.component_uid == UID_FORGE || row.component_uid == UID_NEOFORGE)
                    && has_missing_local_processor_outputs(&existing, &libraries_dir)
                {
                    let loader_kind = if row.component_uid == UID_NEOFORGE {
                        LoaderKind::NeoForge
                    } else {
                        LoaderKind::Forge
                    };
                    info!(
                        uid = %row.component_uid,
                        version = %row.version,
                        "Detected missing Forge/NeoForge processor outputs on disk; regenerating"
                    );
                    install_forge_or_neoforge(
                        net,
                        paths,
                        safe_mc,
                        loader_kind,
                        &row.version,
                        None,
                        &vanilla_version,
                        &client_jar,
                        &java_runtime,
                        None,
                        task_node,
                    )
                    .await?
                } else {
                    existing
                }
            }
            None => match row.component_uid.as_str() {
                UID_FABRIC => {
                    install_fabric_or_quilt(
                        net,
                        paths,
                        safe_mc,
                        LoaderKind::Fabric,
                        &row.version,
                        task_node,
                    )
                    .await?
                }
                UID_QUILT => {
                    install_fabric_or_quilt(
                        net,
                        paths,
                        safe_mc,
                        LoaderKind::Quilt,
                        &row.version,
                        task_node,
                    )
                    .await?
                }
                UID_FORGE => {
                    install_forge_or_neoforge(
                        net,
                        paths,
                        safe_mc,
                        LoaderKind::Forge,
                        &row.version,
                        None,
                        &vanilla_version,
                        &client_jar,
                        &java_runtime,
                        None,
                        task_node,
                    )
                    .await?
                }
                UID_NEOFORGE => {
                    install_forge_or_neoforge(
                        net,
                        paths,
                        safe_mc,
                        LoaderKind::NeoForge,
                        &row.version,
                        None,
                        &vanilla_version,
                        &client_jar,
                        &java_runtime,
                        None,
                        task_node,
                    )
                    .await?
                }
                UID_OPTIFINE => {
                    let installed = install_optifine(
                        net,
                        paths,
                        safe_mc,
                        &row.version,
                        None,
                        None,
                        &client_jar,
                        &java_runtime,
                        None,
                        task_node,
                    )
                    .await?;
                    if installed.version != row.version {
                        let mut updated_row = row.clone();
                        updated_row.version = installed.version.clone();
                        let _ = db.upsert_instance_component(&updated_row).await;
                    }
                    installed
                }
                UID_LITELOADER => install_liteloader(paths, safe_mc, &row.version)?,
                other => {
                    return Err(AppError::Internal(format!(
                        "组件 {other} ({}) 缺少本地缓存补丁且不支持自动联网拉取",
                        row.version
                    )));
                }
            },
        };
        patches.push(patch);
    }

    let compat_tuple: Vec<(String, String, Option<String>)> = patches
        .iter()
        .map(|p| (p.uid.clone(), p.version.clone(), p.optifine_buildof.clone()))
        .collect();
    for warning in validate_component_compatibility(safe_mc, &compat_tuple)? {
        warn!(instance = %instance.name, %warning, "Component stack advisory warning");
    }

    let ctx = RuntimeContext::for_target_java(java_runtime.arch);
    let mut norm = normalize_manifest_for_launch(
        &patches,
        ctx,
        java_runtime.major_version,
        &client_jar_filename,
        &libraries_dir,
    )?;

    if instance
        .java_override_path
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
        && let Some(stack_java_major) = norm.resolved_java_major
        && stack_java_major != req_java_major
        && stack_java_major > java_runtime.major_version
    {
        info!(
            vanilla_java = req_java_major,
            stack_java = stack_java_major,
            "Component stack requires newer Java major version; upgrading managed runtime"
        );
        java_runtime =
            ensure_java_runtime(net, db, &runtimes_dir, stack_java_major, None, task_node).await?;
        let refreshed_ctx = RuntimeContext::for_target_java(java_runtime.arch);
        norm = normalize_manifest_for_launch(
            &patches,
            refreshed_ctx,
            java_runtime.major_version,
            &client_jar_filename,
            &libraries_dir,
        )?;
    }

    if norm.requires_transformer_discovery_bridge {
        ensure_transformer_discovery_bridge(&libraries_dir)?;
    }

    let asset_index_id = norm
        .merged_version
        .asset_index
        .as_ref()
        .map(|a| a.id.clone());
    let java_arch_str = format!("{:?}", java_runtime.arch);
    let warm_lock_matches = existing_lock.as_ref().is_some_and(|lock| {
        lock.mc_version == safe_mc
            && lock.components_fingerprint == current_fingerprint
            && lock.asset_index_id == asset_index_id
            && lock.java_arch == java_arch_str
    });

    // Gather all artifact destination paths first so warm launches can verify all `(size, mtime_ms)`
    // stamps in ONE `spawn_blocking` pass (`~1.2 ms` for 150 JARs) instead of re-reading 250+ MiB!
    let mut all_artifact_candidates: Vec<PathBuf> = vec![client_jar.clone()];
    for lib in &norm.active_libraries {
        if let Some(rel) = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.path.clone())
            .or_else(|| maven_coord_to_path(&lib.name))
            && let Ok(dst) = safe_join_under(&libraries_dir, &rel)
        {
            all_artifact_candidates.push(dst);
        }
    }
    for (lib, _key, native_art) in &norm.native_libraries {
        if let Some(rel) = native_art
            .path
            .clone()
            .or_else(|| maven_coord_to_path(&lib.name))
            && let Ok(dst) = safe_join_under(&libraries_dir, &rel)
        {
            all_artifact_candidates.push(dst);
        }
    }
    if !norm.legacy_fml_libs.is_empty() {
        let fml_lib_dir = game_dir.join("lib");
        for fml in &norm.legacy_fml_libs {
            if let Ok(dst) = safe_join_under(&fml_lib_dir, &fml.local_filename) {
                all_artifact_candidates.push(dst);
            }
        }
    }
    let warm_verified_artifacts = filter_verified_warm_artifacts(
        existing_lock.as_ref(),
        warm_lock_matches,
        all_artifact_candidates.clone(),
    )
    .await;

    let mut download_queue: Vec<DownloadRequest> = Vec::new();
    let mut queued_dests: HashSet<PathBuf> = HashSet::new();

    if !client_jar_already_verified
        && !warm_verified_artifacts.contains(&client_jar)
        && let Some(client_dl) = norm
            .merged_version
            .downloads
            .as_ref()
            .and_then(|d| d.client.as_ref())
    {
        let client_sha1 = non_empty_sha1(client_dl.sha1.as_deref());
        if client_sha1.is_some() || !existing_hashless_artifact_ready(&client_jar, client_dl.size) {
            queued_dests.insert(client_jar.clone());
            download_queue.push(DownloadRequest::from_official(
                &client_dl.url,
                net.mirror_preference(),
                client_jar.clone(),
                client_sha1,
                client_dl.size,
            ));
        }
    }

    let mut classpath_jars: Vec<PathBuf> = Vec::new();
    let mut seen_cp: HashSet<PathBuf> = HashSet::new();
    let mut checksum_guarded_jars: Vec<(PathBuf, Vec<String>)> = Vec::new();

    for lib in &norm.active_libraries {
        let rel_path = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.path.clone())
            .or_else(|| maven_coord_to_path(&lib.name));

        let Some(rel_path) = rel_path else {
            continue;
        };
        let dst = safe_join_under(&libraries_dir, &rel_path)?;
        let is_warm_verified = warm_verified_artifacts.contains(&dst);

        let is_local_generated =
            lib.name.starts_with("optifine:") || lib.name.starts_with(&format!("{BRIDGE_GROUP}:"));

        if !is_warm_verified {
            if let Some(art) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
                let art_sha1 = non_empty_sha1(art.sha1.as_deref());
                let skip_offline_cached =
                    art_sha1.is_none() && existing_hashless_artifact_ready(&dst, art.size);
                if !art.url.trim().is_empty()
                    && !skip_offline_cached
                    && queued_dests.insert(dst.clone())
                {
                    download_queue.push(DownloadRequest::from_official(
                        &art.url,
                        net.mirror_preference(),
                        dst.clone(),
                        art_sha1,
                        art.size,
                    ));
                }
            } else if !is_local_generated && !dst.is_file() && queued_dests.insert(dst.clone()) {
                let candidates = build_library_download_candidates(
                    &lib.name,
                    &rel_path,
                    lib.url.as_deref(),
                    net.mirror_preference(),
                );
                download_queue.push(DownloadRequest {
                    candidates,
                    destination: dst.clone(),
                    expected_hash: None,
                    expected_size: None,
                    is_long_tail: false,
                });
            }

            if let Some(cs) = &lib.checksums
                && !cs.is_empty()
            {
                checksum_guarded_jars.push((dst.clone(), cs.clone()));
            }
        }

        if seen_cp.insert(dst.clone()) {
            classpath_jars.push(dst);
        }
    }

    let mut native_jars: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for (lib, _key, native_art) in &norm.native_libraries {
        let rel = native_art
            .path
            .clone()
            .or_else(|| maven_coord_to_path(&lib.name));
        if let Some(rel_path) = rel {
            let dst = safe_join_under(&libraries_dir, &rel_path)?;
            if !warm_verified_artifacts.contains(&dst) {
                let native_sha1 = non_empty_sha1(native_art.sha1.as_deref());
                let skip_offline_cached = native_sha1.is_none()
                    && existing_hashless_artifact_ready(&dst, native_art.size);
                if !native_art.url.trim().is_empty()
                    && !skip_offline_cached
                    && queued_dests.insert(dst.clone())
                {
                    download_queue.push(DownloadRequest::from_official(
                        &native_art.url,
                        net.mirror_preference(),
                        dst.clone(),
                        native_sha1,
                        native_art.size,
                    ));
                }
            }
            let excludes = lib
                .extract
                .as_ref()
                .map(|e| e.exclude.clone())
                .unwrap_or_default();
            native_jars.push((dst, excludes));
        }
    }

    if !norm.legacy_fml_libs.is_empty() {
        let fml_lib_dir = game_dir.join("lib");
        fs::create_dir_all(&fml_lib_dir).map_err(|e| AppError::io("创建 1.5.2 lib 目录", e))?;
        for fml in &norm.legacy_fml_libs {
            let dst = safe_join_under(&fml_lib_dir, &fml.local_filename)?;
            if !warm_verified_artifacts.contains(&dst) && queued_dests.insert(dst.clone()) {
                download_queue.push(DownloadRequest::from_official(
                    &fml.official_url,
                    net.mirror_preference(),
                    dst,
                    Some(ExpectedHash::Sha1(fml.sha1.clone())),
                    None,
                ));
            }
        }
    }

    let asset_plan = enqueue_assets_with_warm_lock(
        net,
        &assets_dir,
        game_dir,
        norm.merged_version.asset_index.as_ref(),
        existing_lock.as_ref(),
        warm_lock_matches,
        &mut queued_dests,
        &mut download_queue,
        task_node,
    )
    .await?;

    if !download_queue.is_empty() {
        run_environment_download_batch(net, &instance.name, download_queue, task_node).await?;
    }

    if !checksum_guarded_jars.is_empty() {
        tokio::task::spawn_blocking(move || -> AppResult<()> {
            for (jar_path, checksums) in checksum_guarded_jars {
                if jar_path.is_file() && !validate_jar_internal_checksums(&jar_path, &checksums)? {
                    warn!(
                        jar = %jar_path.display(),
                        "Legacy library internal checksums.sha1 mismatch; continuing with warning"
                    );
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| AppError::Internal(format!("旧版库 checksum 校验线程异常: {e}")))??;
    }

    materialize_legacy_assets(&assets_dir, asset_plan.legacy_objects_to_materialize).await?;

    if !classpath_jars.iter().any(|p| p == &client_jar) {
        classpath_jars.push(client_jar.clone());
    }

    let _ = write_install_lock_with_stamps(
        lock_path,
        safe_mc.to_string(),
        current_fingerprint,
        asset_index_id,
        java_arch_str,
        client_jar.clone(),
        all_artifact_candidates,
        asset_plan.index_file_path,
        asset_plan.sample_object_paths,
        asset_plan.has_legacy_target,
    )
    .await;
    db.update_instance_install_stage(&instance.id, "ready")
        .await?;
    info!(
        instance = %instance.name, mc_version = %safe_mc, loader = %instance.primary_loader,
        components = patches.len(), java = %java_runtime.java_version,
        arch = ?java_runtime.arch, libs = classpath_jars.len(),
        "Instance environment verified and ready"
    );

    Ok(PreparedVanillaEnvironment {
        version_json: norm.merged_version,
        client_jar,
        client_jar_filename,
        java_runtime,
        classpath_jars,
        native_jars,
        assets_root: assets_dir,
        virtual_assets_dir: asset_plan.virtual_assets_dir,
        map_to_resources_dir: asset_plan.map_to_resources_dir,
        extra_jvm_args: norm.extra_jvm_args,
        strip_client_jar_signatures: norm.strip_client_jar_signatures,
    })
}
