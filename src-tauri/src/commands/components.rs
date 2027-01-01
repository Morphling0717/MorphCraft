use std::fs;
use std::sync::Arc;

use core_db::InstanceComponentRow;
use core_installer::{
    ComponentPatch, LoaderKind, PRIORITY_LWJGL, UID_LWJGL2, UID_LWJGL3, UID_MINECRAFT, VersionJson,
    ensure_vanilla_version_json_cached, invalidate_instance_install_lock,
    load_cached_component_patch, rewrite_lwjgl_patch_version, synthesize_vanilla_components,
    validate_component_compatibility, validate_component_uid,
};
use core_types::{AppError, AppResult, UiErrorPayload};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use uuid::Uuid;

use crate::commands::instances::spawn_background_vanilla_install_with_guard;
use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceComponentDto {
    pub instance_id: String,
    pub component_uid: String,
    pub component_name: String,
    pub version: String,
    pub priority_order: i32,
    pub important: bool,
    pub dependency_only: bool,
    pub enabled: bool,
    pub has_custom_patch: bool,
    pub custom_patch_json: Option<String>,
    pub default_patch_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AttachComponentReq {
    pub instance_id: String,
    pub loader: LoaderKind,
    pub version: String,
}

fn component_row_to_dto(
    r: InstanceComponentRow,
    default_patch_json: Option<String>,
) -> InstanceComponentDto {
    let has_custom = r
        .custom_patch_json
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    InstanceComponentDto {
        instance_id: r.instance_id,
        component_uid: r.component_uid,
        component_name: r.component_name,
        version: r.version,
        priority_order: r
            .priority_order
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        important: r.important,
        dependency_only: r.dependency_only,
        enabled: r.enabled,
        has_custom_patch: has_custom,
        custom_patch_json: r.custom_patch_json,
        default_patch_json,
    }
}

pub(crate) async fn build_component_dtos(
    state: &Arc<AppState>,
    rows: Vec<InstanceComponentRow>,
) -> Vec<InstanceComponentDto> {
    build_component_dtos_opts(state, rows, false).await
}

pub(crate) async fn build_component_dtos_opts(
    state: &Arc<AppState>,
    rows: Vec<InstanceComponentRow>,
    include_default_patch: bool,
) -> Vec<InstanceComponentDto> {
    if !include_default_patch {
        return rows
            .into_iter()
            .map(|r| component_row_to_dto(r, None))
            .collect();
    }
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .map(|r| {
                let default_patch =
                    load_component_default_patch_sync(&paths, &r.component_uid, &r.version);
                let default_json =
                    default_patch.and_then(|p| serde_json::to_string_pretty(&p).ok());
                component_row_to_dto(r, default_json)
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

fn load_component_default_patch_sync(
    paths: &core_types::ResolvedAppPaths,
    component_uid: &str,
    version: &str,
) -> Option<ComponentPatch> {
    if component_uid == UID_MINECRAFT {
        let vj_path = paths
            .store_dir
            .join("versions")
            .join(version)
            .join(format!("{version}.json"));
        fs::read_to_string(&vj_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<VersionJson>(&raw).ok())
            .map(|vj| synthesize_vanilla_components(&vj).0)
    } else {
        load_cached_component_patch(paths, component_uid, version)
            .ok()
            .flatten()
    }
}

#[tauri::command]
pub async fn get_instance_components(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<Vec<InstanceComponentDto>, UiErrorPayload> {
    let rows = state
        .db
        .list_instance_components(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?;
    Ok(build_component_dtos(state.inner(), rows).await)
}

#[tauri::command]
pub async fn get_component_default_patch_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    component_uid: String,
) -> Result<Option<String>, UiErrorPayload> {
    validate_component_uid(&component_uid).map_err(UiErrorPayload::from)?;
    let rows = state
        .db
        .list_instance_components(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?;
    let Some(target) = rows.into_iter().find(|r| r.component_uid == component_uid) else {
        return Ok(None);
    };
    let paths = state.paths.clone();
    let uid = target.component_uid;
    let ver = target.version;
    tokio::task::spawn_blocking(move || {
        load_component_default_patch_sync(&paths, &uid, &ver)
            .and_then(|p| serde_json::to_string_pretty(&p).ok())
    })
    .await
    .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("读取组件默认补丁线程异常: {e}"))))
}

#[tauri::command]
pub async fn attach_or_update_component(
    state: State<'_, Arc<AppState>>,
    req: AttachComponentReq,
) -> Result<Vec<InstanceComponentDto>, UiErrorPayload> {
    attach_or_update_component_inner(state.inner().clone(), req)
        .await
        .map_err(UiErrorPayload::from)
}

async fn attach_or_update_component_inner(
    state: Arc<AppState>,
    req: AttachComponentReq,
) -> AppResult<Vec<InstanceComponentDto>> {
    if req.loader == LoaderKind::Vanilla {
        return Err(AppError::Validation(
            "不能直接附加 Vanilla 组件，请修改其它加载器组件。".to_string(),
        ));
    }
    let clean_ver = req.version.trim().to_string();
    if clean_ver.is_empty() {
        return Err(AppError::Validation("组件版本号不能为空。".to_string()));
    }

    let (updated_inst, lock_guard) = state
        .instance_locks
        .scope_owner(Uuid::now_v7(), async {
            let lock = state
                .instance_locks
                .try_acquire(&req.instance_id, "修改组件")?;
            if state.processes.is_running(&req.instance_id) {
                return Err(AppError::InstanceBusy {
                    instance_id: req.instance_id.clone(),
                    reason: "游戏正在运行中，请先停止游戏再修改组件".to_string(),
                });
            }

            let inst = state
                .db
                .get_instance(&req.instance_id)
                .await?
                .ok_or_else(|| AppError::Validation(format!("找不到实例 {}", req.instance_id)))?;

            let existing = state.db.list_instance_components(&req.instance_id).await?;
            let target_uid = req.loader.component_uid().to_string();

            let mut projected: Vec<(String, String, Option<String>)> = existing
                .iter()
                .filter(|c| c.enabled && c.component_uid != target_uid)
                .map(|c| (c.component_uid.clone(), c.version.clone(), None))
                .collect();
            projected.push((target_uid.clone(), clean_ver.clone(), None));

            let _warnings = validate_component_compatibility(&inst.mc_version, &projected)?;

            let comp = InstanceComponentRow {
                instance_id: req.instance_id.clone(),
                component_uid: target_uid,
                component_name: req.loader.display_name().to_string(),
                version: clean_ver,
                priority_order: req.loader.default_priority(),
                important: false,
                dependency_only: false,
                enabled: true,
                custom_patch_json: None,
            };

            state.db.upsert_instance_component(&comp).await?;
            invalidate_instance_install_lock(&state.paths, &req.instance_id);

            let updated = state
                .db
                .get_instance(&req.instance_id)
                .await?
                .ok_or_else(|| AppError::Internal(format!("找不到实例 {}", req.instance_id)))?;
            Ok((updated, lock))
        })
        .await?;

    spawn_background_vanilla_install_with_guard(state.clone(), updated_inst, lock_guard)?;

    let rows = state.db.list_instance_components(&req.instance_id).await?;
    Ok(build_component_dtos(&state, rows).await)
}

#[tauri::command]
pub async fn remove_instance_component(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    component_uid: String,
) -> Result<Vec<InstanceComponentDto>, UiErrorPayload> {
    remove_instance_component_inner(state.inner().clone(), &instance_id, &component_uid)
        .await
        .map_err(UiErrorPayload::from)
}

async fn remove_instance_component_inner(
    state: Arc<AppState>,
    instance_id: &str,
    component_uid: &str,
) -> AppResult<Vec<InstanceComponentDto>> {
    validate_component_uid(component_uid)?;
    if component_uid == UID_MINECRAFT {
        return Err(AppError::Validation(
            "禁止卸载核心主组件 net.minecraft。".to_string(),
        ));
    }

    let rows = state
        .instance_locks
        .scope_owner(Uuid::now_v7(), async {
            let _lock = state.instance_locks.try_acquire(instance_id, "卸载组件")?;
            if state.processes.is_running(instance_id) {
                return Err(AppError::InstanceBusy {
                    instance_id: instance_id.to_string(),
                    reason: "游戏正在运行中，请先停止游戏再修改组件".to_string(),
                });
            }
            state
                .db
                .remove_instance_component(instance_id, component_uid)
                .await?;
            invalidate_instance_install_lock(&state.paths, instance_id);
            state.db.list_instance_components(instance_id).await
        })
        .await?;

    Ok(build_component_dtos(&state, rows).await)
}

#[tauri::command]
pub async fn update_component_custom_patch(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    component_uid: String,
    custom_patch_json: Option<String>,
) -> Result<Vec<InstanceComponentDto>, UiErrorPayload> {
    update_component_custom_patch_inner(
        state.inner().clone(),
        &instance_id,
        &component_uid,
        custom_patch_json,
    )
    .await
    .map_err(UiErrorPayload::from)
}

async fn update_component_custom_patch_inner(
    state: Arc<AppState>,
    instance_id: &str,
    component_uid: &str,
    custom_patch_json: Option<String>,
) -> AppResult<Vec<InstanceComponentDto>> {
    validate_component_uid(component_uid)?;

    let cleaned = custom_patch_json
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(json_text) = cleaned.as_deref() {
        let _: ComponentPatch = serde_json::from_str(json_text).map_err(|e| {
            AppError::Validation(format!(
                "自定义组件补丁 JSON 格式无效，请检查字段后重试: {e}"
            ))
        })?;
    }

    let rows = state
        .instance_locks
        .scope_owner(Uuid::now_v7(), async {
            let _lock = state
                .instance_locks
                .try_acquire(instance_id, "保存组件配置")?;
            if state.processes.is_running(instance_id) {
                return Err(AppError::InstanceBusy {
                    instance_id: instance_id.to_string(),
                    reason: "游戏正在运行中，请先停止游戏再修改组件".to_string(),
                });
            }
            state
                .db
                .update_instance_component_custom_patch(
                    instance_id,
                    component_uid,
                    cleaned.as_deref(),
                )
                .await?;
            invalidate_instance_install_lock(&state.paths, instance_id);
            state.db.list_instance_components(instance_id).await
        })
        .await?;

    Ok(build_component_dtos(&state, rows).await)
}

#[tauri::command]
pub async fn switch_instance_lwjgl_version_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    lwjgl_version: Option<String>,
) -> Result<Vec<InstanceComponentDto>, UiErrorPayload> {
    let target_ver = lwjgl_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if let Some(ref v) = target_ver
        && (v.len() > 32
            || !v
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
    {
        return Err(UiErrorPayload::from(AppError::Validation(format!(
            "非法的 LWJGL 版本号: {v}"
        ))));
    }

    let rows = state
        .instance_locks
        .scope_owner(Uuid::now_v7(), async {
            let _guard = state
                .instance_locks
                .try_acquire(&instance_id, "切换实例 LWJGL 运行库版本")?;
            if state.processes.is_running(&instance_id) {
                return Err(AppError::InstanceBusy {
                    instance_id: instance_id.clone(),
                    reason: "游戏正在运行中，请先停止游戏再切换 LWJGL 版本".to_string(),
                });
            }

            let inst = state
                .db
                .get_instance(&instance_id)
                .await?
                .ok_or_else(|| AppError::Validation(format!("找不到实例: {instance_id}")))?;

            let vanilla = ensure_vanilla_version_json_cached(
                &state.net,
                &state.paths,
                &inst.mc_version,
                None,
            )
            .await?;
            let (_, synth_lwjgl) = synthesize_vanilla_components(&vanilla);
            let mut base_lwjgl = synth_lwjgl.ok_or_else(|| {
                AppError::Validation("该 Minecraft 版本清单未包含可覆盖的 LWJGL 库".to_string())
            })?;

            match target_ver {
                None => {
                    let _ = state
                        .db
                        .remove_instance_component(&instance_id, UID_LWJGL3)
                        .await;
                    let _ = state
                        .db
                        .remove_instance_component(&instance_id, UID_LWJGL2)
                        .await;
                }
                Some(new_ver) => {
                    rewrite_lwjgl_patch_version(&mut base_lwjgl, &new_ver);
                    let custom_json = serde_json::to_string_pretty(&base_lwjgl)?;
                    let comp = InstanceComponentRow {
                        instance_id: instance_id.clone(),
                        component_uid: base_lwjgl.uid.clone(),
                        component_name: base_lwjgl.name.clone(),
                        version: new_ver,
                        priority_order: PRIORITY_LWJGL,
                        important: false,
                        dependency_only: false,
                        enabled: true,
                        custom_patch_json: Some(custom_json),
                    };
                    state.db.upsert_instance_component(&comp).await?;
                }
            }

            invalidate_instance_install_lock(&state.paths, &instance_id);
            state.db.list_instance_components(&instance_id).await
        })
        .await
        .map_err(UiErrorPayload::from)?;

    Ok(build_component_dtos(state.inner(), rows).await)
}
