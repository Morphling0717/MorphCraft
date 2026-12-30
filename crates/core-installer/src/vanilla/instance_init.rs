use std::fs;

use core_db::{Database, InstanceComponentRow, InstanceRow};
use core_java::safe_join_under;
use core_types::{AppError, AppResult, ResolvedAppPaths, unix_timestamp_ms};
use uuid::Uuid;

use crate::component::{
    LoaderKind, PRIORITY_LITELOADER, PRIORITY_MC, PRIORITY_OPTIFINE, UID_LITELOADER, UID_MINECRAFT,
    UID_OPTIFINE, validate_component_compatibility,
};

use super::{ModdedInstanceSpec, validate_safe_single_segment};

/// Creates a new Vanilla instance DB record + `instance_components` (`net.minecraft`) and initializes its folder.
pub async fn create_vanilla_instance_record(
    db: &Database,
    paths: &ResolvedAppPaths,
    name: &str,
    mc_version: &str,
) -> AppResult<InstanceRow> {
    create_modded_instance_record(
        db,
        paths,
        &ModdedInstanceSpec {
            name: name.to_string(),
            mc_version: mc_version.to_string(),
            primary_loader: LoaderKind::Vanilla,
            primary_version: None,
            optifine_version: None,
            liteloader_version: None,
        },
    )
    .await
}

/// Creates a new Vanilla or Modded/Composite instance DB record + ordered `instance_components`
/// after strictly enforcing the component compatibility & mutual-exclusion matrix.
pub async fn create_modded_instance_record(
    db: &Database,
    paths: &ResolvedAppPaths,
    spec: &ModdedInstanceSpec,
) -> AppResult<InstanceRow> {
    create_modded_instance_record_with_id(db, paths, spec, None).await
}

/// Same as [`create_modded_instance_record`], allowing callers (such as modpack deployment) to
/// pre-generate and lock an `instance_id` before the DB row and directory are created.
pub async fn create_modded_instance_record_with_id(
    db: &Database,
    paths: &ResolvedAppPaths,
    spec: &ModdedInstanceSpec,
    preset_id: Option<String>,
) -> AppResult<InstanceRow> {
    let clean_name = spec.name.trim();
    if clean_name.is_empty() {
        return Err(AppError::Validation("实例名称不能为空".to_string()));
    }
    let safe_mc = validate_safe_single_segment(&spec.mc_version, "Minecraft 版本号")?.to_string();

    let mut compat_entries: Vec<(String, String, Option<String>)> =
        vec![(UID_MINECRAFT.to_string(), safe_mc.clone(), None)];

    let mut primary_loader_str = "vanilla".to_string();
    let mut primary_loader_ver: Option<String> = None;

    if spec.primary_loader != LoaderKind::Vanilla {
        let ver = spec
            .primary_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::Validation(format!(
                    "请选择 {} 的具体版本号",
                    spec.primary_loader.display_name()
                ))
            })?
            .to_string();
        compat_entries.push((
            spec.primary_loader.component_uid().to_string(),
            ver.clone(),
            None,
        ));
        primary_loader_str = match spec.primary_loader {
            LoaderKind::Fabric => "fabric",
            LoaderKind::NeoForge => "neoforge",
            LoaderKind::Forge => "forge",
            LoaderKind::Quilt => "quilt",
            LoaderKind::OptiFine => "optifine",
            LoaderKind::LiteLoader => "liteloader",
            LoaderKind::Vanilla => "vanilla",
        }
        .to_string();
        primary_loader_ver = Some(ver);
    }

    if let Some(of_ver) = spec
        .optifine_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && spec.primary_loader != LoaderKind::OptiFine
    {
        compat_entries.push((UID_OPTIFINE.to_string(), of_ver.to_string(), None));
        if primary_loader_str == "vanilla" {
            primary_loader_str = "optifine".to_string();
            primary_loader_ver = Some(of_ver.to_string());
        }
    }

    if let Some(ll_ver) = spec
        .liteloader_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && spec.primary_loader != LoaderKind::LiteLoader
    {
        compat_entries.push((UID_LITELOADER.to_string(), ll_ver.to_string(), None));
        if primary_loader_str == "vanilla" {
            primary_loader_str = "liteloader".to_string();
            primary_loader_ver = Some(ll_ver.to_string());
        }
    }

    let _warnings = validate_component_compatibility(&safe_mc, &compat_entries)?;

    let raw_id = preset_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| Uuid::now_v7().to_string());
    let id = validate_safe_single_segment(&raw_id, "实例 ID")?.to_string();
    let now = unix_timestamp_ms() as i64;

    let instance_root = safe_join_under(&paths.instances_dir, &id)?;
    let game_dir = instance_root.join(".minecraft");
    fs::create_dir_all(&game_dir)
        .map_err(|e| AppError::io(format!("创建实例目录 {}", game_dir.display()), e))?;

    let inst = InstanceRow {
        id: id.clone(),
        name: clean_name.to_string(),
        mc_version: safe_mc.clone(),
        primary_loader: primary_loader_str,
        primary_loader_version: primary_loader_ver,
        install_stage: "installing".to_string(),
        custom_game_dir: None,
        icon_path: None,
        bound_account_id: None,
        java_override_path: None,
        jvm_memory_mode: "auto".to_string(),
        jvm_max_mb: None,
        jvm_gc_preset: "auto".to_string(),
        extra_jvm_args: None,
        gpu_preference: "high_performance".to_string(),
        ime_guard_policy: "auto".to_string(),
        pre_load_hook: None,
        pre_launch_hook: None,
        wrapper_command: None,
        post_exit_hook: None,
        post_exit_policy: "always".to_string(),
        modpack_meta_json: None,
        peer_sync_fingerprint: None,
        registered_shortcuts_json: None,
        last_exit_abnormal: false,
        last_played_at: None,
        total_playtime_sec: 0,
        created_at: now,
    };

    let mut components = vec![InstanceComponentRow {
        instance_id: id.clone(),
        component_uid: UID_MINECRAFT.to_string(),
        component_name: "Minecraft".to_string(),
        version: safe_mc,
        priority_order: PRIORITY_MC,
        important: true,
        dependency_only: false,
        enabled: true,
        custom_patch_json: None,
    }];

    if spec.primary_loader != LoaderKind::Vanilla
        && let Some(ver) = spec
            .primary_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        components.push(InstanceComponentRow {
            instance_id: id.clone(),
            component_uid: spec.primary_loader.component_uid().to_string(),
            component_name: spec.primary_loader.display_name().to_string(),
            version: ver.to_string(),
            priority_order: spec.primary_loader.default_priority(),
            important: false,
            dependency_only: false,
            enabled: true,
            custom_patch_json: None,
        });
    }

    if let Some(of_ver) = spec
        .optifine_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && spec.primary_loader != LoaderKind::OptiFine
    {
        components.push(InstanceComponentRow {
            instance_id: id.clone(),
            component_uid: UID_OPTIFINE.to_string(),
            component_name: "OptiFine".to_string(),
            version: of_ver.to_string(),
            priority_order: PRIORITY_OPTIFINE,
            important: false,
            dependency_only: false,
            enabled: true,
            custom_patch_json: None,
        });
    }

    if let Some(ll_ver) = spec
        .liteloader_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && spec.primary_loader != LoaderKind::LiteLoader
    {
        components.push(InstanceComponentRow {
            instance_id: id.clone(),
            component_uid: UID_LITELOADER.to_string(),
            component_name: "LiteLoader".to_string(),
            version: ll_ver.to_string(),
            priority_order: PRIORITY_LITELOADER,
            important: false,
            dependency_only: false,
            enabled: true,
            custom_patch_json: None,
        });
    }

    db.create_instance_with_components(&inst, &components)
        .await?;
    Ok(inst)
}
