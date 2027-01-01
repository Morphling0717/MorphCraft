use std::collections::HashSet;

use core_db::Database;
use core_net::NetClient;
use core_types::{AppError, AppResult};
use futures_util::stream::{self, StreamExt};

use crate::curseforge::CurseForgeClient;
use crate::mcmod_dict::McmodDictionary;
use crate::models::{
    BatchResourceSelectionItem, PlatformSource, ProjectInspectionDto, ResolvedDependencyItemDto,
    ResourceInstallPlanDto, ResourceKind,
};
use crate::modrinth::ModrinthClient;

use super::dependency_graph::{
    ResolveContext, ResolvedInstallGraph, canonical_cross_platform_keys,
    compatible_loaders_for_instance, pick_best_version, resolve_resource_install_plan_with_clients,
};
use super::installed_index::InstalledIndex;
use super::meta_cache::{
    get_cf_mod_cached, get_cf_mod_files_cached, get_mr_project_cached,
    get_mr_project_versions_cached, warm_node_into_cache,
};

/// Resolves a unified install graph across `1..=N` queued resources in the Enchanting Staging Tray:
/// - Auto-selects the top compatible release version for any item whose `version_id` is `None`;
/// - Shares one `InstalledIndex` and deduplicates shared `Required` dependencies both within
///   the same platform AND across Modrinth <-> CurseForge via `McmodDictionary` & core library IDs.
pub async fn resolve_batch_resource_install_plan(
    db: &Database,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    instance_id: &str,
    kind: ResourceKind,
    selections: &[BatchResourceSelectionItem],
    include_dependencies: bool,
) -> AppResult<ResolvedInstallGraph> {
    let mr = ModrinthClient::new(net);
    let cf = CurseForgeClient::new(net, curseforge_api_key);
    resolve_batch_resource_install_plan_with_clients(
        db,
        &mr,
        &cf,
        instance_id,
        kind,
        selections,
        include_dependencies,
    )
    .await
}

pub async fn resolve_batch_resource_install_plan_with_clients(
    db: &Database,
    mr: &ModrinthClient<'_>,
    cf: &CurseForgeClient<'_>,
    instance_id: &str,
    kind: ResourceKind,
    selections: &[BatchResourceSelectionItem],
    include_dependencies: bool,
) -> AppResult<ResolvedInstallGraph> {
    if selections.is_empty() {
        return Err(AppError::Validation("请至少选择一项待安装资源".to_string()));
    }

    let inst = db
        .get_instance(instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到目标版本 ({instance_id})")))?;

    let target_domain = kind
        .content_domain()
        .ok_or_else(|| AppError::Validation("整合包请单独点击安装".to_string()))?;

    let loaders = compatible_loaders_for_instance(&inst.mc_version, &inst.primary_loader);
    let is_quilt = inst.primary_loader.eq_ignore_ascii_case("quilt");

    let rows = db
        .list_instance_files_with_blobs(instance_id, Some(target_domain.as_dir_name()))
        .await?;
    let installed_index = InstalledIndex::from_rows(&rows, true);

    let mut ctx = ResolveContext {
        mr,
        cf,
        mc_version: inst.mc_version.clone(),
        loaders,
        is_quilt,
        installed_index,
        visited: HashSet::new(),
        visited_canonical: HashSet::new(),
        entries: Vec::new(),
        warnings: Vec::new(),
        resolve_deps: include_dependencies && kind == ResourceKind::Mod,
    };

    if selections.len() >= 2 {
        let mr_ref = ctx.mr;
        let cf_ref = ctx.cf;
        let mc_ref = ctx.mc_version.clone();
        let loaders_ref = ctx.loaders.clone();
        let is_quilt = ctx.is_quilt;
        stream::iter(selections.iter().cloned())
            .for_each_concurrent(8, |sel| {
                let mc = mc_ref.clone();
                let loaders = loaders_ref.clone();
                async move {
                    let pid = sel.project_id.trim();
                    if pid.is_empty() {
                        return;
                    }
                    let pinned = sel
                        .version_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    warm_node_into_cache(
                        mr_ref,
                        cf_ref,
                        sel.platform,
                        pid,
                        pinned,
                        &mc,
                        &loaders,
                        is_quilt,
                        true,
                    )
                    .await;
                }
            })
            .await;
    }

    for sel in selections {
        let pid = sel.project_id.trim();
        if pid.is_empty() {
            continue;
        }
        let pinned = sel
            .version_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        if let Err(err) = ctx
            .visit_node(sel.platform, pid.to_string(), pinned, true, 0)
            .await
        {
            if selections.len() == 1 {
                return Err(err);
            }
            let label = sel.title_hint.as_deref().unwrap_or(pid);
            ctx.warnings.push(format!("已跳过「{label}」：{err}"));
        }
    }

    if ctx.entries.is_empty() {
        let detail = ctx
            .warnings
            .first()
            .cloned()
            .unwrap_or_else(|| "所选资源在当前版本下均无可用文件".to_string());
        return Err(AppError::Validation(detail));
    }

    let items: Vec<ResolvedDependencyItemDto> = ctx.entries.iter().map(|e| e.dto.clone()).collect();
    Ok(ResolvedInstallGraph {
        plan: ResourceInstallPlanDto {
            instance_id: instance_id.to_string(),
            target_domain: target_domain.as_dir_name().to_string(),
            items,
            warnings: ctx.warnings,
        },
        entries: ctx.entries,
    })
}

/// Combined 1-shot inspection for `OpenBookInspector` & `80ms` catalog row hover prefetch:
/// - Concurrently fetches & caches project detail + compatible versions;
/// - Picks `recommended_version_id`;
/// - Immediately resolves `default_install_plan` (reusing the cached project & version in 0 extra RTT
///   for the root item and parallel BFS prefetching for any dependencies) so clicking a catalog row
///   flips open the book with BOTH version list and dependency summary ready in one pass!
#[allow(clippy::too_many_arguments)]
pub async fn inspect_project_for_instance(
    db: &Database,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    instance_id: Option<&str>,
    platform: PlatformSource,
    kind: ResourceKind,
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> AppResult<ProjectInspectionDto> {
    let mr = ModrinthClient::new(net);
    let cf = CurseForgeClient::new(net, curseforge_api_key);
    inspect_project_for_instance_with_clients(
        db,
        &mr,
        &cf,
        instance_id,
        platform,
        kind,
        project_id,
        mc_version,
        loader,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn inspect_project_for_instance_with_clients(
    db: &Database,
    mr: &ModrinthClient<'_>,
    cf: &CurseForgeClient<'_>,
    instance_id: Option<&str>,
    platform: PlatformSource,
    kind: ResourceKind,
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> AppResult<ProjectInspectionDto> {
    let inst_opt = match instance_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => db.get_instance(id).await?,
        None => None,
    };

    let (eff_mc, loaders): (Option<String>, Vec<String>) = if let Some(ref inst) = inst_opt {
        let compat = if matches!(kind, ResourceKind::Mod | ResourceKind::Modpack) {
            compatible_loaders_for_instance(&inst.mc_version, &inst.primary_loader)
        } else {
            Vec::new()
        };
        (Some(inst.mc_version.clone()), compat)
    } else {
        let mc = mc_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let lds = loader
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("vanilla"))
            .map(|l| compatible_loaders_for_instance(mc.as_deref().unwrap_or(""), l))
            .unwrap_or_default();
        (mc, lds)
    };

    let versions = match platform {
        PlatformSource::Modrinth => {
            if inst_opt.is_some() && kind != ResourceKind::Modpack {
                let (_, vers) = tokio::try_join!(
                    get_mr_project_cached(mr, project_id),
                    get_mr_project_versions_cached(mr, project_id, eff_mc.as_deref(), &loaders),
                )?;
                vers
            } else {
                get_mr_project_versions_cached(mr, project_id, eff_mc.as_deref(), &loaders).await?
            }
        }
        PlatformSource::CurseForge => {
            let numeric_id: u64 = project_id.trim().parse().map_err(|_| {
                AppError::Validation(format!("无效的 CurseForge 项目 ID: {project_id}"))
            })?;
            if inst_opt.is_some() && kind != ResourceKind::Modpack {
                let (_, vers) = tokio::try_join!(
                    get_cf_mod_cached(cf, numeric_id),
                    get_cf_mod_files_cached(cf, numeric_id, eff_mc.as_deref(), &loaders),
                )?;
                vers
            } else {
                get_cf_mod_files_cached(cf, numeric_id, eff_mc.as_deref(), &loaders).await?
            }
        }
    };

    let recommended = pick_best_version(versions.clone(), &loaders);
    let recommended_version_id = recommended.as_ref().map(|v| v.version_id.clone());

    let default_install_plan = if let (Some(inst), Some(rec_vid)) =
        (inst_opt.as_ref(), recommended_version_id.as_deref())
        && kind != ResourceKind::Modpack
    {
        resolve_resource_install_plan_with_clients(
            db,
            mr,
            cf,
            &inst.id,
            platform,
            kind,
            project_id,
            rec_vid,
            kind == ResourceKind::Mod,
        )
        .await
        .ok()
        .map(|g| g.plan)
    } else {
        None
    };

    Ok(ProjectInspectionDto {
        versions,
        recommended_version_id,
        default_install_plan,
    })
}

/// Helper verifying whether two `(PlatformSource, project_id, slug)` descriptors map to the
/// same canonical project across Modrinth and CurseForge.
pub fn shares_canonical_project_identity(
    a: (PlatformSource, &str, &str),
    b: (PlatformSource, &str, &str),
) -> bool {
    if a.0 == b.0 && a.1 == b.1 {
        return true;
    }
    let dict = McmodDictionary::global();
    let ka = canonical_cross_platform_keys(a.0, a.1, a.2, dict);
    let kb = canonical_cross_platform_keys(b.0, b.1, b.2, dict);
    ka.iter().any(|k| kb.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::{CF_FABRIC_API_ID, MR_FABRIC_API_ID};

    #[test]
    fn deduplicates_same_platform_and_cross_platform_shared_dependencies() {
        // 1. Core Fabric API on Modrinth (`P7dR8mSH`) vs CurseForge (`306612`, slug `fabric-api`)
        assert!(shares_canonical_project_identity(
            (PlatformSource::Modrinth, MR_FABRIC_API_ID, "fabric-api"),
            (PlatformSource::CurseForge, CF_FABRIC_API_ID, "fabric-api"),
        ));

        // 2. Cloth Config on Modrinth (`cloth-config`) vs CurseForge (`cloth-config` via MCMOD dictionary)
        assert!(shares_canonical_project_identity(
            (PlatformSource::Modrinth, "9s6osm5g", "cloth-config"),
            (PlatformSource::CurseForge, "348521", "cloth-config"),
        ));

        // 3. Distinct projects (`sodium` vs `lithium`) never collide
        assert!(!shares_canonical_project_identity(
            (PlatformSource::Modrinth, "AANobbMI", "sodium"),
            (PlatformSource::Modrinth, "gvQqBUqZ", "lithium"),
        ));
    }
}
