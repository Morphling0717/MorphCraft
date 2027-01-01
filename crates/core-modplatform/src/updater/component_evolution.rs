use std::collections::HashMap;

use core_db::{Database, InstanceComponentRow, InstanceRow};
use core_installer::{
    LoaderKind, PRIORITY_LITELOADER, PRIORITY_LOADER, PRIORITY_MC, PRIORITY_OPTIFINE,
    UID_LITELOADER, UID_LWJGL2, UID_LWJGL3, UID_MINECRAFT, UID_OPTIFINE,
    invalidate_instance_install_lock, validate_component_compatibility,
};
use core_types::{AppResult, ResolvedAppPaths};

use super::common::normalize_optifine_version_for_compare;
use crate::modpack::NormalizedModpackSpec;

/// Pre-validates composite loader + Minecraft compatibility BEFORE downloading or mutating
/// `mods/` and `config/` during an in-place modpack update so incompatible component upgrades
/// fail fast without touching player files.
pub(super) async fn prevalidate_component_evolution(
    db: &Database,
    inst: &InstanceRow,
    spec: &NormalizedModpackSpec,
) -> AppResult<()> {
    let existing_comps = db.list_instance_components(&inst.id).await?;
    let mut entries: Vec<(String, String, Option<String>)> =
        vec![(UID_MINECRAFT.to_string(), spec.mc_version.clone(), None)];
    if inst.mc_version == spec.mc_version {
        for comp in &existing_comps {
            if comp.component_uid == UID_LWJGL2 || comp.component_uid == UID_LWJGL3 {
                entries.push((comp.component_uid.clone(), comp.version.clone(), None));
            }
        }
    }
    if spec.primary_loader != LoaderKind::Vanilla
        && let Some(ver) = spec.primary_loader_version.as_deref()
    {
        entries.push((
            spec.primary_loader.component_uid().to_string(),
            ver.to_string(),
            None,
        ));
    }
    if let Some(of_ver) = spec.optifine_version.as_deref() {
        entries.push((UID_OPTIFINE.to_string(), of_ver.to_string(), None));
    }
    if let Some(ll_ver) = spec.liteloader_version.as_deref() {
        entries.push((UID_LITELOADER.to_string(), ll_ver.to_string(), None));
    }
    let _ = validate_component_compatibility(&spec.mc_version, &entries)?;
    Ok(())
}

/// Evolves `instance_components` during an in-place modpack update when MC or any loader
/// (`Fabric`/`Quilt`/`Forge`/`NeoForge`/`OptiFine`/`LiteLoader`) changed:
/// - Preserves custom LWJGL component overrides if `mc_version` stays identical;
/// - Preserves L3 `custom_patch_json` ONLY when that specific component's version did not change;
/// - Validates composite compatibility and invalidates `.install-lock.json`.
pub(super) async fn evolve_instance_components_if_changed(
    db: &Database,
    paths: &ResolvedAppPaths,
    inst: &InstanceRow,
    spec: &NormalizedModpackSpec,
    warnings: &mut Vec<String>,
) -> AppResult<bool> {
    let existing_comps = db.list_instance_components(&inst.id).await?;
    let old_optifine = existing_comps
        .iter()
        .find(|c| c.component_uid == UID_OPTIFINE)
        .map(|c| c.version.clone());
    let old_liteloader = existing_comps
        .iter()
        .find(|c| c.component_uid == UID_LITELOADER)
        .map(|c| c.version.clone());

    let (eff_loader, eff_loader_ver) = spec.effective_primary_loader();
    let optifine_changed = match (old_optifine.as_deref(), spec.optifine_version.as_deref()) {
        (Some(a), Some(b)) => {
            normalize_optifine_version_for_compare(&spec.mc_version, a)
                != normalize_optifine_version_for_compare(&spec.mc_version, b)
        }
        (None, None) => false,
        _ => true,
    };
    let primary_ver_changed = if eff_loader == "optifine" {
        optifine_changed
    } else {
        inst.primary_loader_version != eff_loader_ver
    };

    let mc_or_loader_changed = inst.mc_version != spec.mc_version
        || !inst.primary_loader.eq_ignore_ascii_case(eff_loader)
        || primary_ver_changed
        || optifine_changed
        || old_liteloader != spec.liteloader_version;

    if !mc_or_loader_changed {
        return Ok(false);
    }

    let old_by_uid: HashMap<String, (String, Option<String>)> = existing_comps
        .iter()
        .map(|c| {
            (
                c.component_uid.clone(),
                (c.version.clone(), c.custom_patch_json.clone()),
            )
        })
        .collect();

    let mut cleared_patch_uids = Vec::new();
    let mut dropped_lwjgl_notes = Vec::new();
    let mut preserve_patch_if_same_version = |uid: &str, new_ver: &str| -> Option<String> {
        if let Some((old_ver, patch)) = old_by_uid.get(uid)
            && let Some(p) = patch
        {
            if old_ver == new_ver {
                return Some(p.clone());
            }
            cleared_patch_uids.push(format!("{uid} ({old_ver} -> {new_ver})"));
        }
        None
    };

    let mut new_comps = vec![InstanceComponentRow {
        instance_id: inst.id.clone(),
        component_uid: UID_MINECRAFT.to_string(),
        component_name: "Minecraft".to_string(),
        version: spec.mc_version.clone(),
        priority_order: PRIORITY_MC,
        important: true,
        dependency_only: false,
        enabled: true,
        custom_patch_json: preserve_patch_if_same_version(UID_MINECRAFT, &spec.mc_version),
    }];

    if inst.mc_version == spec.mc_version {
        for comp in &existing_comps {
            if comp.component_uid == UID_LWJGL2 || comp.component_uid == UID_LWJGL3 {
                new_comps.push(comp.clone());
            }
        }
    } else {
        for comp in &existing_comps {
            if comp.component_uid == UID_LWJGL2 || comp.component_uid == UID_LWJGL3 {
                dropped_lwjgl_notes.push(format!(
                    "{} ({} -> 随 MC {} 重置)",
                    comp.component_name, comp.version, spec.mc_version
                ));
            }
        }
    }

    if spec.primary_loader != LoaderKind::Vanilla
        && let Some(ver) = spec.primary_loader_version.as_deref()
    {
        let uid = spec.primary_loader.component_uid();
        new_comps.push(InstanceComponentRow {
            instance_id: inst.id.clone(),
            component_uid: uid.to_string(),
            component_name: spec.primary_loader.display_name().to_string(),
            version: ver.to_string(),
            priority_order: PRIORITY_LOADER,
            important: false,
            dependency_only: false,
            enabled: true,
            custom_patch_json: preserve_patch_if_same_version(uid, ver),
        });
    }
    if let Some(of_ver) = spec.optifine_version.as_deref() {
        new_comps.push(InstanceComponentRow {
            instance_id: inst.id.clone(),
            component_uid: UID_OPTIFINE.to_string(),
            component_name: "OptiFine".to_string(),
            version: of_ver.to_string(),
            priority_order: PRIORITY_OPTIFINE,
            important: false,
            dependency_only: false,
            enabled: true,
            custom_patch_json: preserve_patch_if_same_version(UID_OPTIFINE, of_ver),
        });
    }
    if let Some(ll_ver) = spec.liteloader_version.as_deref() {
        new_comps.push(InstanceComponentRow {
            instance_id: inst.id.clone(),
            component_uid: UID_LITELOADER.to_string(),
            component_name: "LiteLoader".to_string(),
            version: ll_ver.to_string(),
            priority_order: PRIORITY_LITELOADER,
            important: false,
            dependency_only: false,
            enabled: true,
            custom_patch_json: preserve_patch_if_same_version(UID_LITELOADER, ll_ver),
        });
    }

    let compat_entries: Vec<(String, String, Option<String>)> = new_comps
        .iter()
        .map(|c| (c.component_uid.clone(), c.version.clone(), None))
        .collect();
    let compat_warnings = validate_component_compatibility(&spec.mc_version, &compat_entries)?;
    warnings.extend(compat_warnings);
    cleared_patch_uids.extend(dropped_lwjgl_notes);
    if !cleared_patch_uids.is_empty() {
        warnings.push(format!(
            "以下组件版本已变化，已重置自定义配置: {}",
            cleared_patch_uids.join(", ")
        ));
    }

    db.replace_instance_components(&inst.id, &new_comps).await?;
    invalidate_instance_install_lock(paths, &inst.id);
    Ok(true)
}
