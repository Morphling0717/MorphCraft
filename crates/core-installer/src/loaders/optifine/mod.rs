mod adloadx;
mod class_parser;
mod patcher;
mod zip_strip;

use std::fs;
use std::path::Path;
use std::sync::Arc;

use core_java::{JavaRuntimeInfo, safe_join_under};
use core_net::{
    CandidateUrl, DownloadRequest, MirrorPreference, NetClient, UpstreamPool,
    bmclapi_optifine_mc_version, build_optifine_installer_candidates_with_pref,
};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use tracing::info;
use uuid::Uuid;

use crate::component::{ComponentPatch, UID_OPTIFINE};
use crate::synthesizer::component_install_lock;
use crate::vanilla::validate_safe_single_segment;

pub use self::adloadx::extract_optifine_adloadx_url;
pub use self::class_parser::{parse_optifine_config_class, parse_optifine_installer_jar};
pub use self::zip_strip::strip_zip_entries_raw_copy;

use self::adloadx::resolve_official_optifine_download_url;
use self::patcher::materialize_optifine_dual_artifacts;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptiFineInstallerMeta {
    pub mc_version: String,
    pub of_edition: String,
    pub of_release: String,
    pub buildof: Option<String>,
}

impl OptiFineInstallerMeta {
    /// Returns standardized OptiFine artifact version string: e.g. `1.12.2_HD_U_G5`.
    pub fn full_version_id(&self) -> String {
        format!(
            "{}_{}_{}",
            self.mc_version, self.of_edition, self.of_release
        )
    }
}

struct TempInstallerFileGuard(Option<std::path::PathBuf>);
impl Drop for TempInstallerFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

/// Full headless OptiFine dual-artifact installer:
/// 1. Downloads OptiFine honoring `net.mirror_preference()` (or uses local JAR) & verifies `MC_VERSION` via `Config.class`;
/// 2. Copies raw installer to `store/libraries/optifine/OptiFine/<ver>/OptiFine-<ver>-installer.jar`
///    and proactively strips `/META-INF/mods.toml`;
/// 3. Invokes headless `java -cp <installer> optifine.Patcher` into a temp file and atomically renames to `OptiFine-<ver>.jar`,
///    then strips `/META-INF/mods.toml`;
/// 4. Extracts embedded `launchwrapper-2.0.jar` or `launchwrapper-of-<ver>.jar` (or falls back to `launchwrapper:1.12`);
/// 5. Persists standardized `ComponentPatch` (`priority = 10000`, `UID_OPTIFINE`).
#[allow(clippy::too_many_arguments)]
pub async fn install_optifine(
    net: &NetClient,
    paths: &ResolvedAppPaths,
    mc_version: &str,
    of_version_or_pair: &str,
    of_type_opt: Option<&str>,
    of_patch_opt: Option<&str>,
    vanilla_client_jar: &Path,
    java_runtime: &JavaRuntimeInfo,
    local_installer_jar: Option<&Path>,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<ComponentPatch> {
    let safe_mc = validate_safe_single_segment(mc_version, "Minecraft 版本号")?;
    let installers_dir = paths.store_dir.join(".tmp").join("installers");
    fs::create_dir_all(&installers_dir).map_err(|e| AppError::io("创建临时目录", e))?;

    let (installer_src, _temp_guard) = match local_installer_jar {
        Some(p) => (p.to_path_buf(), TempInstallerFileGuard(None)),
        None => {
            let (of_type, of_patch) = split_optifine_type_and_patch(
                safe_mc,
                of_version_or_pair,
                of_type_opt,
                of_patch_opt,
            )?;
            let dst = installers_dir.join(format!("OptiFine-{}.jar", Uuid::now_v7().simple()));
            let guard = TempInstallerFileGuard(Some(dst.clone()));

            let pref = net.mirror_preference();
            match pref {
                MirrorPreference::OfficialOnly => {
                    download_optifine_from_official(
                        net, safe_mc, &of_type, &of_patch, &dst, task_node,
                    )
                    .await?;
                }
                MirrorPreference::OfficialFirst => {
                    match download_optifine_from_official(
                        net, safe_mc, &of_type, &of_patch, &dst, task_node,
                    )
                    .await
                    {
                        Ok(()) => {}
                        Err(AppError::Canceled) => return Err(AppError::Canceled),
                        Err(off_err) => {
                            download_optifine_from_mirror(
                                net, safe_mc, &of_type, &of_patch, pref, &dst, task_node,
                            )
                            .await
                            .map_err(|m_err| match m_err {
                                AppError::Canceled => AppError::Canceled,
                                other => AppError::Internal(format!(
                                    "OptiFine 官方源与镜像源均下载失败 (Official: {off_err}; Mirror: {other})"
                                )),
                            })?;
                        }
                    }
                }
                MirrorPreference::SmartDomestic => {
                    match download_optifine_from_mirror(
                        net, safe_mc, &of_type, &of_patch, pref, &dst, task_node,
                    )
                    .await
                    {
                        Ok(()) => {}
                        Err(AppError::Canceled) => return Err(AppError::Canceled),
                        Err(m_err) => {
                            download_optifine_from_official(
                                net, safe_mc, &of_type, &of_patch, &dst, task_node,
                            )
                            .await
                            .map_err(|off_err| match off_err {
                                AppError::Canceled => AppError::Canceled,
                                other => AppError::Internal(format!(
                                    "镜像源与 OptiFine 官方源均下载失败 (Mirror: {m_err}; Official: {other})"
                                )),
                            })?;
                        }
                    }
                }
            }
            (dst, guard)
        }
    };

    materialize_optifine_dual_artifacts(
        paths,
        safe_mc,
        &installer_src,
        vanilla_client_jar,
        java_runtime,
        task_node,
    )
    .await
}

/// Auto-healing check invoked before launch: if `OptiFine-<ver>.jar` or `-installer.jar` was
/// removed from `store/libraries/`, silently re-runs `optifine.Patcher` from the surviving installer
/// or re-downloads!
pub async fn ensure_optifine_artifacts_ready(
    net: &NetClient,
    paths: &ResolvedAppPaths,
    mc_version: &str,
    optifine_version: &str,
    vanilla_client_jar: &Path,
    java_runtime: &JavaRuntimeInfo,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    let safe_mc = validate_safe_single_segment(mc_version, "Minecraft 版本号")?;
    let safe_of = validate_safe_single_segment(optifine_version, "OptiFine 版本号")?;
    let of_root = paths
        .store_dir
        .join("libraries")
        .join("optifine")
        .join("OptiFine");
    let of_dir = safe_join_under(&of_root, safe_of)?;
    let installer_jar = of_dir.join(format!("OptiFine-{safe_of}-installer.jar"));
    let patched_jar = of_dir.join(format!("OptiFine-{safe_of}.jar"));

    if installer_jar.is_file() && patched_jar.is_file() {
        let lock = component_install_lock(UID_OPTIFINE, safe_of);
        let _guard = lock.lock().await;
        let inst_c = installer_jar.clone();
        let pat_c = patched_jar.clone();
        tokio::task::spawn_blocking(move || -> AppResult<()> {
            strip_zip_entries_raw_copy(&inst_c, &["META-INF/mods.toml"])?;
            strip_zip_entries_raw_copy(&pat_c, &["META-INF/mods.toml"])?;
            Ok(())
        })
        .await
        .map_err(|e| AppError::Internal(format!("校验 OptiFine 剥离线程异常: {e}")))??;
        return Ok(());
    }

    if installer_jar.is_file() {
        info!(version = %safe_of, "Self-healing missing OptiFine patched library offline from installer");
        materialize_optifine_dual_artifacts(
            paths,
            safe_mc,
            &installer_jar,
            vanilla_client_jar,
            java_runtime,
            task_node,
        )
        .await?;
        return Ok(());
    }

    info!(version = %safe_of, "Self-healing missing OptiFine artifacts");
    install_optifine(
        net,
        paths,
        safe_mc,
        safe_of,
        None,
        None,
        vanilla_client_jar,
        java_runtime,
        None,
        task_node,
    )
    .await?;
    Ok(())
}

async fn download_optifine_from_mirror(
    net: &NetClient,
    safe_mc: &str,
    of_type: &str,
    of_patch: &str,
    pref: MirrorPreference,
    dst: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    let mirror_candidates =
        build_optifine_installer_candidates_with_pref(safe_mc, of_type, of_patch, pref);
    if mirror_candidates.is_empty() {
        return Err(AppError::Validation("未启用镜像源候选".to_string()));
    }
    if let Some(node) = task_node {
        node.set_message(format!(
            "正在从镜像源下载 OptiFine {safe_mc} {of_type} {of_patch}..."
        ));
    }
    let req = DownloadRequest {
        candidates: mirror_candidates,
        destination: dst.to_path_buf(),
        expected_hash: None,
        expected_size: None,
        is_long_tail: true,
    };
    net.download_file(&req, task_node.map(|n| (n.as_ref(), None)))
        .await?;
    Ok(())
}

async fn download_optifine_from_official(
    net: &NetClient,
    safe_mc: &str,
    of_type: &str,
    of_patch: &str,
    dst: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    if let Some(node) = task_node {
        node.set_message(format!(
            "正在从 OptiFine 官方源下载 {safe_mc} {of_type} {of_patch}..."
        ));
    }
    let official_url =
        resolve_official_optifine_download_url(net, safe_mc, of_type, of_patch).await?;
    let official_req = DownloadRequest {
        candidates: vec![CandidateUrl {
            url: official_url,
            pool: UpstreamPool::Official,
        }],
        destination: dst.to_path_buf(),
        expected_hash: None,
        expected_size: None,
        is_long_tail: true,
    };
    net.download_file(&official_req, task_node.map(|n| (n.as_ref(), None)))
        .await?;
    Ok(())
}

fn split_optifine_type_and_patch(
    mc_version: &str,
    raw: &str,
    of_type_opt: Option<&str>,
    of_patch_opt: Option<&str>,
) -> AppResult<(String, String)> {
    if let (Some(t), Some(p)) = (of_type_opt, of_patch_opt) {
        let st = validate_safe_single_segment(t, "OptiFine 类型")?;
        let sp = validate_safe_single_segment(p, "OptiFine 补丁号")?;
        return Ok((st.to_string(), sp.to_string()));
    }
    let lookup_mc = bmclapi_optifine_mc_version(mc_version);
    let canon_mc = match mc_version {
        "1.8.0" => "1.8",
        "1.9.0" => "1.9",
        other => other,
    };
    let stripped = raw
        .strip_prefix(&format!("{mc_version}_"))
        .or_else(|| raw.strip_prefix(&format!("{lookup_mc}_")))
        .or_else(|| raw.strip_prefix(&format!("{canon_mc}_")))
        .unwrap_or(raw)
        .trim();
    if let Some(rest) = stripped.strip_prefix("HD_U_") {
        let sp = validate_safe_single_segment(rest, "OptiFine 补丁号")?;
        return Ok(("HD_U".to_string(), sp.to_string()));
    }
    if let Some((t, p)) = stripped.rsplit_once('_') {
        let st = validate_safe_single_segment(t, "OptiFine 类型")?;
        let sp = validate_safe_single_segment(p, "OptiFine 补丁号")?;
        return Ok((st.to_string(), sp.to_string()));
    }
    Err(AppError::Validation(format!(
        "无法解析 OptiFine 版本号（期望如 HD_U_G5 或 1.12.2_HD_U_G5）：{raw}"
    )))
}
