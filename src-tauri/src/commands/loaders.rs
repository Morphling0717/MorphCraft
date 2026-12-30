use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::InstanceComponentRow;
use core_installer::{
    ComponentPatch, DetectedLocalLoader, LoaderKind, LoaderVersionSummary, ModdedInstanceSpec,
    VersionJson, create_modded_instance_record, detect_local_loader_jar,
    fetch_loader_versions as fetch_loader_versions_core, fetch_version_catalog,
    install_forge_or_neoforge, install_optifine, invalidate_instance_install_lock,
    validate_component_compatibility,
};
use core_java::{ensure_java_runtime, required_java_major};
use core_net::{DownloadRequest, ExpectedHash};
use core_types::{AppError, AppResult, TaskKind, UiErrorPayload};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use uuid::Uuid;

use crate::commands::components::{InstanceComponentDto, build_component_dtos};
use crate::commands::instances::{
    InstanceDto, instance_row_to_dto, spawn_background_vanilla_install,
    spawn_background_vanilla_install_with_guard,
};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateModdedInstanceReq {
    pub name: String,
    pub mc_version: String,
    pub primary_loader: LoaderKind,
    pub primary_version: Option<String>,
    pub optifine_version: Option<String>,
    pub liteloader_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DetectedLocalLoaderDto {
    pub loader: LoaderKind,
    pub mc_version: String,
    pub loader_version: String,
    pub is_modern_spec: bool,
    pub components: Vec<InstanceComponentDto>,
}

#[tauri::command]
pub async fn fetch_loader_versions(
    state: State<'_, Arc<AppState>>,
    mc_version: String,
    loader: LoaderKind,
) -> Result<Vec<LoaderVersionSummary>, UiErrorPayload> {
    fetch_loader_versions_core(&state.net, &mc_version, loader)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn create_modded_instance(
    state: State<'_, Arc<AppState>>,
    req: CreateModdedInstanceReq,
) -> Result<InstanceDto, UiErrorPayload> {
    let spec = ModdedInstanceSpec {
        name: req.name,
        mc_version: req.mc_version,
        primary_loader: req.primary_loader,
        primary_version: req.primary_version,
        optifine_version: req.optifine_version,
        liteloader_version: req.liteloader_version,
    };
    let row = create_modded_instance_record(&state.db, &state.paths, &spec)
        .await
        .map_err(UiErrorPayload::from)?;

    spawn_background_vanilla_install(state.inner().clone(), row.clone())
        .map_err(UiErrorPayload::from)?;
    Ok(instance_row_to_dto(row, &[]))
}

#[tauri::command]
pub async fn install_local_loader_jar(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    jar_path: String,
) -> Result<DetectedLocalLoaderDto, UiErrorPayload> {
    Box::pin(install_local_loader_jar_inner(
        state.inner().clone(),
        &instance_id,
        &jar_path,
    ))
    .await
    .map_err(UiErrorPayload::from)
}

async fn install_local_loader_jar_inner(
    state: Arc<AppState>,
    instance_id: &str,
    jar_path: &str,
) -> AppResult<DetectedLocalLoaderDto> {
    let cleaned_path = jar_path.trim().trim_matches('"');
    let path_buf = PathBuf::from(cleaned_path);
    if !path_buf.is_file() {
        return Err(AppError::Validation(format!(
            "找不到指定的本地安装包文件: {}",
            path_buf.display()
        )));
    }

    let detect_path = path_buf.clone();
    let detected: DetectedLocalLoader =
        tokio::task::spawn_blocking(move || detect_local_loader_jar(&detect_path))
            .await
            .map_err(|e| AppError::Internal(format!("离线安装包嗅探线程异常: {e}")))??;

    let (updated_inst_opt, lock_guard) = state
        .instance_locks
        .scope_owner(Uuid::now_v7(), async {
            let lock = state
                .instance_locks
                .try_acquire(instance_id, "正在安装离线模组加载器")?;
            if state.processes.is_running(instance_id) {
                return Err(AppError::InstanceBusy {
                    instance_id: instance_id.to_string(),
                    reason: "游戏正在运行中，请先停止游戏再修改组件栈".to_string(),
                });
            }

            let inst = state
                .db
                .get_instance(instance_id)
                .await?
                .ok_or_else(|| AppError::Validation(format!("找不到实例 {instance_id}")))?;

            if detected.mc_version != inst.mc_version {
                return Err(AppError::IncompatibleComponents {
                    reason: format!(
                        "离线安装包目标版本为 Minecraft {}，与当前实例版本 ({}) 不匹配。",
                        detected.mc_version, inst.mc_version
                    ),
                    suggestion: Some(format!(
                        "请导入适配 Minecraft {} 的安装包，或先新建对应版本的游戏实例。",
                        inst.mc_version
                    )),
                });
            }

            let existing = state.db.list_instance_components(instance_id).await?;
            let target_uid = detected.loader.component_uid().to_string();
            let mut projected: Vec<(String, String, Option<String>)> = existing
                .iter()
                .filter(|c| c.enabled && c.component_uid != target_uid)
                .map(|c| (c.component_uid.clone(), c.version.clone(), None))
                .collect();
            projected.push((
                target_uid.clone(),
                detected.loader_version.clone(),
                detected.optifine_buildof.clone(),
            ));
            let _warnings = validate_component_compatibility(&inst.mc_version, &projected)?;

            let task_node = state.tasks.create_task(
                format!(
                    "离线安装 {} {} ({})",
                    detected.loader.display_name(),
                    detected.loader_version,
                    inst.name
                ),
                TaskKind::DownloadAssets,
                1,
                0,
            );

            let res =
                run_offline_installer_into_store(&state, &inst, &detected, &path_buf, &task_node)
                    .await;
            match res {
                Ok(patch) => {
                    task_node.mark_completed(format!(
                        "离线 {} {} 安装完成！",
                        detected.loader.display_name(),
                        patch.version
                    ));
                    let comp = InstanceComponentRow {
                        instance_id: instance_id.to_string(),
                        component_uid: target_uid,
                        component_name: detected.loader.display_name().to_string(),
                        version: patch.version.clone(),
                        priority_order: detected.loader.default_priority(),
                        important: false,
                        dependency_only: false,
                        enabled: true,
                        custom_patch_json: None,
                    };
                    state.db.upsert_instance_component(&comp).await?;
                    invalidate_instance_install_lock(&state.paths, instance_id);
                    let updated = state.db.get_instance(instance_id).await?;
                    Ok((updated, lock))
                }
                Err(AppError::Canceled) => {
                    task_node.mark_canceled("已取消离线模组加载器安装");
                    Err(AppError::Canceled)
                }
                Err(err) => {
                    task_node.mark_failed(err.to_string());
                    Err(err)
                }
            }
        })
        .await?;

    if let Some(updated_inst) = updated_inst_opt {
        let _ =
            spawn_background_vanilla_install_with_guard(state.clone(), updated_inst, lock_guard);
    }

    let rows = state.db.list_instance_components(instance_id).await?;
    Ok(DetectedLocalLoaderDto {
        loader: detected.loader,
        mc_version: detected.mc_version,
        loader_version: detected.loader_version,
        is_modern_spec: detected.is_modern_spec,
        components: build_component_dtos(&state, rows).await,
    })
}

async fn run_offline_installer_into_store(
    state: &Arc<AppState>,
    inst: &core_db::InstanceRow,
    detected: &DetectedLocalLoader,
    jar_path: &Path,
    task_node: &Arc<core_types::TaskNode>,
) -> AppResult<ComponentPatch> {
    let versions_dir = state
        .paths
        .store_dir
        .join("versions")
        .join(&inst.mc_version);
    let runtimes_dir = state.paths.store_dir.join("runtimes");
    fs::create_dir_all(&versions_dir).map_err(|e| AppError::io("创建版本目录", e))?;
    fs::create_dir_all(&runtimes_dir).map_err(|e| AppError::io("创建运行时目录", e))?;

    let vj_path = versions_dir.join(format!("{}.json", inst.mc_version));
    let vanilla_version: VersionJson = if vj_path.is_file() {
        let raw = fs::read_to_string(&vj_path).map_err(|e| AppError::io("读取 version.json", e))?;
        serde_json::from_str(&raw)?
    } else {
        let catalog = fetch_version_catalog(&state.net).await?;
        let entry = catalog
            .versions
            .iter()
            .find(|v| v.id == inst.mc_version)
            .ok_or_else(|| AppError::Internal(format!("找不到 Minecraft {}", inst.mc_version)))?;
        let valid_sha1 = entry
            .sha1
            .as_deref()
            .map(str::trim)
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|s| ExpectedHash::Sha1(s.to_ascii_lowercase()));
        let req = DownloadRequest::from_official(
            &entry.url,
            state.net.mirror_preference(),
            vj_path.clone(),
            valid_sha1,
            None,
        );
        state
            .net
            .download_file(&req, Some((task_node.as_ref(), None)))
            .await?;
        let raw = fs::read_to_string(&vj_path).map_err(|e| AppError::io("读取 version.json", e))?;
        serde_json::from_str(&raw)?
    };

    let client_jar = versions_dir.join(format!("{}.jar", inst.mc_version));
    if let Some(client_dl) = vanilla_version
        .downloads
        .as_ref()
        .and_then(|d| d.client.as_ref())
    {
        let valid_sha1 = client_dl
            .sha1
            .as_deref()
            .map(str::trim)
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|s| ExpectedHash::Sha1(s.to_ascii_lowercase()));
        let req = DownloadRequest::from_official(
            &client_dl.url,
            state.net.mirror_preference(),
            client_jar.clone(),
            valid_sha1,
            client_dl.size,
        );
        state
            .net
            .download_file(&req, Some((task_node.as_ref(), None)))
            .await?;
    }

    let req_java = required_java_major(
        &inst.mc_version,
        vanilla_version
            .java_version
            .as_ref()
            .map(|j| j.major_version),
    );
    let java_runtime = ensure_java_runtime(
        &state.net,
        &state.db,
        &runtimes_dir,
        req_java,
        inst.java_override_path.as_deref(),
        Some(task_node),
    )
    .await?;

    match detected.loader {
        LoaderKind::Forge | LoaderKind::NeoForge => {
            install_forge_or_neoforge(
                &state.net,
                &state.paths,
                &inst.mc_version,
                detected.loader,
                &detected.loader_version,
                None,
                &vanilla_version,
                &client_jar,
                &java_runtime,
                Some(jar_path),
                Some(task_node),
            )
            .await
        }
        LoaderKind::OptiFine => {
            install_optifine(
                &state.net,
                &state.paths,
                &inst.mc_version,
                &detected.loader_version,
                None,
                None,
                &client_jar,
                &java_runtime,
                Some(jar_path),
                Some(task_node),
            )
            .await
        }
        other => Err(AppError::Internal(format!(
            "离线 JAR 安装暂不支持 {:?} 类型",
            other
        ))),
    }
}
