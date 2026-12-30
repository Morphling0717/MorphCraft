use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;

use core_db::Database;
use core_net::NetClient;
use core_types::{AppError, AppResult};
use tracing::debug;

use crate::curseforge::{
    CurseForgeClient, build_curseforge_download_page_url, cf_file_detail_to_version_dto,
};
use crate::mcmod_dict::McmodDictionary;
use crate::models::{
    PlatformDependencyKind, PlatformFileDto, PlatformSource, PlatformVersionDto,
    ResolvedDependencyItemDto, ResourceInstallPlanDto, ResourceKind,
};
use crate::modrinth::ModrinthClient;

use super::installed_index::InstalledIndex;

pub const MAX_DEPENDENCY_DEPTH: usize = 20;

pub const MR_FABRIC_API_ID: &str = "P7dR8mSH";
pub const MR_QFAPI_ID: &str = "qvIfYCYJ";
pub const MR_FABRIC_KOTLIN_ID: &str = "Ha28R6CL";
pub const MR_QKL_ID: &str = "lwVhp9o5";

pub const CF_FABRIC_API_ID: &str = "306612";
pub const CF_QFAPI_ID: &str = "634179";
pub const CF_FABRIC_KOTLIN_ID: &str = "308769";
pub const CF_QKL_ID: &str = "720410";

/// Derives the ordered list of compatible mod loader identifiers for `(mc_version, primary_loader)`.
pub fn compatible_loaders_for_instance(mc_version: &str, primary_loader: &str) -> Vec<String> {
    let loader = primary_loader.trim().to_ascii_lowercase();
    match loader.as_str() {
        "neoforge" => {
            if mc_version.trim() == "1.20.1" {
                vec!["neoforge".to_string(), "forge".to_string()]
            } else {
                vec!["neoforge".to_string()]
            }
        }
        "quilt" => vec!["quilt".to_string(), "fabric".to_string()],
        "fabric" => vec!["fabric".to_string()],
        "forge" => vec!["forge".to_string()],
        "liteloader" => vec!["liteloader".to_string()],
        "legacyfabric" => vec!["fabric".to_string()],
        _ => Vec::new(),
    }
}

pub fn quilt_replacement_project_id(
    platform: PlatformSource,
    project_id: &str,
) -> Option<&'static str> {
    match (platform, project_id) {
        (PlatformSource::Modrinth, MR_FABRIC_API_ID) => Some(MR_QFAPI_ID),
        (PlatformSource::Modrinth, MR_FABRIC_KOTLIN_ID) => Some(MR_QKL_ID),
        (PlatformSource::CurseForge, CF_FABRIC_API_ID) => Some(CF_QFAPI_ID),
        (PlatformSource::CurseForge, CF_FABRIC_KOTLIN_ID) => Some(CF_QKL_ID),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedDownloadEntry {
    pub dto: ResolvedDependencyItemDto,
    pub version: PlatformVersionDto,
    pub primary_file: PlatformFileDto,
}

#[derive(Debug, Clone)]
pub struct ResolvedInstallGraph {
    pub plan: ResourceInstallPlanDto,
    pub entries: Vec<ResolvedDownloadEntry>,
}

#[allow(clippy::too_many_arguments)]
pub async fn resolve_resource_install_plan(
    db: &Database,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    instance_id: &str,
    platform: PlatformSource,
    kind: ResourceKind,
    project_id: &str,
    version_id: &str,
    include_dependencies: bool,
) -> AppResult<ResolvedInstallGraph> {
    let mr = ModrinthClient::new(net);
    let cf = CurseForgeClient::new(net, curseforge_api_key);
    resolve_resource_install_plan_with_clients(
        db,
        &mr,
        &cf,
        instance_id,
        platform,
        kind,
        project_id,
        version_id,
        include_dependencies,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn resolve_resource_install_plan_with_clients(
    db: &Database,
    mr: &ModrinthClient<'_>,
    cf: &CurseForgeClient<'_>,
    instance_id: &str,
    platform: PlatformSource,
    kind: ResourceKind,
    project_id: &str,
    version_id: &str,
    include_dependencies: bool,
) -> AppResult<ResolvedInstallGraph> {
    let inst = db
        .get_instance(instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到目标实例 ({instance_id})")))?;

    let target_domain = kind
        .content_domain()
        .ok_or_else(|| AppError::Validation("整合包请使用专用整合包部署向导安装".to_string()))?;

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
        entries: Vec::new(),
        warnings: Vec::new(),
        resolve_deps: include_dependencies && kind == ResourceKind::Mod,
    };

    ctx.visit_node(
        platform,
        project_id.to_string(),
        Some(version_id.to_string()),
        true,
        0,
    )
    .await?;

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

struct ResolveContext<'a> {
    mr: &'a ModrinthClient<'a>,
    cf: &'a CurseForgeClient<'a>,
    mc_version: String,
    loaders: Vec<String>,
    is_quilt: bool,
    installed_index: InstalledIndex,
    visited: HashSet<(PlatformSource, String)>,
    entries: Vec<ResolvedDownloadEntry>,
    warnings: Vec<String>,
    resolve_deps: bool,
}

impl<'a> ResolveContext<'a> {
    fn visit_node<'b>(
        &'b mut self,
        platform: PlatformSource,
        raw_project_id: String,
        pinned_version_id: Option<String>,
        is_root: bool,
        depth: usize,
    ) -> Pin<Box<dyn Future<Output = AppResult<()>> + Send + 'b>> {
        Box::pin(async move {
            if depth > MAX_DEPENDENCY_DEPTH {
                self.warnings.push(format!(
                    "依赖层级超过 {MAX_DEPENDENCY_DEPTH} 层安全上限，已熔断项目 {raw_project_id}"
                ));
                return Ok(());
            }

            let mut effective_project_id = raw_project_id.clone();
            let mut effective_version_id = pinned_version_id;
            let mut swapped_from: Option<String> = None;

            if !is_root
                && self.is_quilt
                && let Some(quilt_alt) = quilt_replacement_project_id(platform, &raw_project_id)
            {
                let orig_slug_hint = match (platform, raw_project_id.as_str()) {
                    (PlatformSource::Modrinth, MR_FABRIC_API_ID)
                    | (PlatformSource::CurseForge, CF_FABRIC_API_ID) => "fabric-api",
                    (PlatformSource::Modrinth, MR_FABRIC_KOTLIN_ID)
                    | (PlatformSource::CurseForge, CF_FABRIC_KOTLIN_ID) => "fabric-language-kotlin",
                    _ => "",
                };
                let original_already_present = self
                    .installed_index
                    .check_match(platform, &raw_project_id, orig_slug_hint, None)
                    .is_some();
                if !original_already_present {
                    swapped_from = Some(raw_project_id.clone());
                    effective_project_id = quilt_alt.to_string();
                    effective_version_id = None;
                }
            }

            if !self
                .visited
                .insert((platform, effective_project_id.clone()))
            {
                debug!(
                    platform = ?platform,
                    project_id = %effective_project_id,
                    "Skipped already-visited dependency node (cycle/diamond dedup)"
                );
                return Ok(());
            }

            let fetched = self
                .fetch_project_and_version(
                    platform,
                    &effective_project_id,
                    effective_version_id.as_deref(),
                    is_root,
                )
                .await;

            let (title, slug, website_url, version) = match fetched {
                Ok(res) => res,
                Err(_err) if swapped_from.is_some() => {
                    let orig_id = swapped_from.take().unwrap_or(raw_project_id);
                    if !self.visited.insert((platform, orig_id.clone())) {
                        return Ok(());
                    }
                    self.warnings.push(format!(
                        "Quilt 优先替代库 {effective_project_id} 在 {} 下无适配版本，已自动回退标准 Fabric API ({orig_id})",
                        self.mc_version
                    ));
                    effective_project_id = orig_id;
                    match self
                        .fetch_project_and_version(platform, &effective_project_id, None, is_root)
                        .await
                    {
                        Ok(res) => res,
                        Err(fallback_err) => {
                            if is_root {
                                return Err(fallback_err);
                            }
                            self.warnings.push(format!(
                                "回退标准 Fabric API ({effective_project_id}) 亦失败: {fallback_err}"
                            ));
                            return Ok(());
                        }
                    }
                }
                Err(err) => {
                    if is_root {
                        return Err(err);
                    }
                    self.warnings
                        .push(format!("无法解析前置依赖 ({effective_project_id}): {err}"));
                    return Ok(());
                }
            };

            let Some(primary_file) = version
                .files
                .iter()
                .find(|f| f.primary)
                .or_else(|| version.files.first())
                .cloned()
            else {
                if is_root {
                    return Err(AppError::Validation(
                        "该资源版本不包含可下载文件".to_string(),
                    ));
                }
                return Ok(());
            };

            let dict = McmodDictionary::global();
            let zh_title = dict
                .enrich(false, platform, &slug, None)
                .and_then(|e| e.display_zh_title())
                .map(ToString::to_string);

            let (already_installed, matched_reason) = if is_root {
                (false, None)
            } else if let Some((reason, _ver)) = self.installed_index.check_match(
                platform,
                &effective_project_id,
                &slug,
                Some(&primary_file.file_name),
            ) {
                (true, Some(reason))
            } else {
                (false, None)
            };

            let deps = version.dependencies.clone();
            let dto = ResolvedDependencyItemDto {
                platform,
                project_id: effective_project_id.clone(),
                slug,
                version_id: version.version_id.clone(),
                title,
                zh_title,
                version_number: version.version_number.clone(),
                file_name: primary_file.file_name.clone(),
                size_bytes: primary_file.size_bytes,
                is_root,
                already_installed,
                matched_reason,
                blocked_distribution: primary_file.blocked_distribution,
                website_url,
            };

            self.entries.push(ResolvedDownloadEntry {
                dto,
                version,
                primary_file,
            });

            if self.resolve_deps && !already_installed {
                for dep in deps {
                    if dep.kind != PlatformDependencyKind::Required {
                        continue;
                    }
                    let dep_pid = match dep.project_id {
                        Some(pid) if !pid.trim().is_empty() => pid,
                        _ => {
                            if platform == PlatformSource::Modrinth
                                && let Some(vid) = dep.version_id.as_deref()
                                && let Ok(ver) = self.mr.get_version(vid).await
                            {
                                ver.project_id
                            } else {
                                continue;
                            }
                        }
                    };
                    self.visit_node(platform, dep_pid, dep.version_id, false, depth + 1)
                        .await?;
                }
            }

            Ok(())
        })
    }

    async fn fetch_project_and_version(
        &self,
        platform: PlatformSource,
        project_id: &str,
        pinned_version_id: Option<&str>,
        is_root: bool,
    ) -> AppResult<(String, String, Option<String>, PlatformVersionDto)> {
        match platform {
            PlatformSource::Modrinth => {
                let proj = self.mr.get_project(project_id).await?;
                let ver = if let Some(vid) = pinned_version_id {
                    if is_root {
                        let v = self.mr.get_version(vid).await?;
                        if !v.project_id.is_empty() && v.project_id != proj.project_id {
                            return Err(AppError::Validation(format!(
                                "Modrinth 版本 {vid} 不属于项目 {}（实际属于 {}）",
                                proj.project_id, v.project_id
                            )));
                        }
                        v
                    } else {
                        let pinned_ok = match self.mr.get_version(vid).await {
                            Ok(v)
                                if (v.project_id.is_empty() || v.project_id == proj.project_id)
                                    && (v.mc_versions.is_empty()
                                        || v.mc_versions
                                            .iter()
                                            .any(|mc| mc == &self.mc_version))
                                    && (self.loaders.is_empty()
                                        || v.loaders.is_empty()
                                        || v.loaders.iter().any(|l| {
                                            self.loaders.iter().any(|a| a.eq_ignore_ascii_case(l))
                                        })) =>
                            {
                                Some(v)
                            }
                            _ => None,
                        };
                        if let Some(v) = pinned_ok {
                            v
                        } else {
                            let versions = self
                                .mr
                                .get_project_versions(
                                    project_id,
                                    Some(&self.mc_version),
                                    &self.loaders,
                                )
                                .await?;
                            pick_best_version(versions, &self.loaders).ok_or_else(|| {
                                AppError::Validation(format!(
                                    "Modrinth 前置 {} 暂无匹配 MC {} ({:?}) 的版本",
                                    proj.title, self.mc_version, self.loaders
                                ))
                            })?
                        }
                    }
                } else {
                    let versions = self
                        .mr
                        .get_project_versions(project_id, Some(&self.mc_version), &self.loaders)
                        .await?;
                    pick_best_version(versions, &self.loaders).ok_or_else(|| {
                        AppError::Validation(format!(
                            "Modrinth 前置 {} 暂无匹配 MC {} ({:?}) 的版本",
                            proj.title, self.mc_version, self.loaders
                        ))
                    })?
                };
                Ok((proj.title, proj.slug, proj.website_url, ver))
            }
            PlatformSource::CurseForge => {
                let numeric_id: u64 = project_id.parse().map_err(|_| {
                    AppError::Validation(format!("无效的 CurseForge 项目 ID: {project_id}"))
                })?;
                let detail = self.cf.get_mod(numeric_id).await?;
                let ver = if let Some(vid) = pinned_version_id {
                    let numeric_fid: u64 = vid.parse().map_err(|_| {
                        AppError::Validation(format!("无效的 CurseForge 文件 ID: {vid}"))
                    })?;
                    let f = self.cf.get_file(numeric_id, numeric_fid).await?;
                    if f.mod_id != 0 && f.mod_id != numeric_id {
                        return Err(AppError::Validation(format!(
                            "CurseForge 文件 #{numeric_fid} 不属于项目 #{numeric_id}（实际属于 #{}）",
                            f.mod_id
                        )));
                    }
                    cf_file_detail_to_version_dto(f)
                } else {
                    let versions = self
                        .cf
                        .get_mod_files(numeric_id, Some(&self.mc_version), &self.loaders)
                        .await?;
                    pick_best_version(versions, &self.loaders).ok_or_else(|| {
                        AppError::Validation(format!(
                            "CurseForge 前置 {} 暂无匹配 MC {} ({:?}) 的版本",
                            detail.name, self.mc_version, self.loaders
                        ))
                    })?
                };
                let download_page = ver.version_id.parse::<u64>().ok().map(|fid| {
                    build_curseforge_download_page_url(
                        detail.website_url.as_deref(),
                        Some(&detail.slug),
                        detail.class_id,
                        fid,
                    )
                });
                Ok((
                    detail.name,
                    detail.slug,
                    download_page.or(detail.website_url),
                    ver,
                ))
            }
        }
    }
}

pub fn pick_best_version(
    mut versions: Vec<PlatformVersionDto>,
    preferred_loaders: &[String],
) -> Option<PlatformVersionDto> {
    if versions.is_empty() {
        return None;
    }
    let primary_loader = preferred_loaders.first().map(|s| s.to_ascii_lowercase());
    versions.sort_by(|a, b| {
        let rank_loader = |v: &PlatformVersionDto| -> u8 {
            if let Some(ref primary) = primary_loader
                && v.loaders.iter().any(|l| l.eq_ignore_ascii_case(primary))
            {
                0
            } else {
                1
            }
        };
        let rank_channel = |v: &PlatformVersionDto| -> u8 {
            match v.release_channel.as_str() {
                "release" => 0,
                "beta" => 1,
                _ => 2,
            }
        };
        rank_loader(a)
            .cmp(&rank_loader(b))
            .then_with(|| rank_channel(a).cmp(&rank_channel(b)))
            .then_with(|| b.published_at.cmp(&a.published_at))
    });
    versions.into_iter().next()
}
