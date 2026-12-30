use std::fs;
use std::path::PathBuf;

use core_net::{DownloadRequest, ExpectedHash, NetClient, prepend_mcim_candidates_for_urls};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use uuid::Uuid;

use super::common::{OnlineOriginInfo, ResolvedArchiveHandle, TempFileDrop};
use crate::curseforge::{CurseForgeClient, build_curseforge_download_page_url};
use crate::models::{InstallModpackSource, PlatformSource};
use crate::modrinth::ModrinthClient;

pub(super) async fn resolve_modpack_source_to_archive(
    paths: &ResolvedAppPaths,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    source: &InstallModpackSource,
    task_node: Option<&TaskNode>,
) -> AppResult<ResolvedArchiveHandle> {
    match source {
        InstallModpackSource::LocalArchive { archive_path } => {
            let p = PathBuf::from(archive_path.trim());
            if !p.is_file() {
                return Err(AppError::Validation(format!(
                    "整合包文件不存在: {}",
                    p.display()
                )));
            }
            Ok(ResolvedArchiveHandle {
                path: p,
                _temp_cleanup: None,
                online_meta: None,
            })
        }
        InstallModpackSource::OnlinePlatform {
            platform,
            project_id,
            version_id,
        } => {
            let tmp_dir = paths.store_dir.join(".tmp");
            fs::create_dir_all(&tmp_dir).map_err(|e| AppError::io("创建整合包临时目录", e))?;
            let dst = tmp_dir.join(format!("modpack_{}.zip", Uuid::now_v7().simple()));
            let cleanup = TempFileDrop(dst.clone());

            let (download_urls, expected_hash, expected_size, origin_info) = match platform {
                PlatformSource::Modrinth => {
                    let mr = ModrinthClient::new(net);
                    let proj = mr.get_project(project_id).await?;
                    let ver = mr.get_version(version_id).await?;
                    let file = ver
                        .files
                        .iter()
                        .find(|f| f.primary)
                        .or_else(|| ver.files.first())
                        .ok_or_else(|| {
                            AppError::Validation("该 Modrinth 整合包版本缺少下载文件".to_string())
                        })?;
                    let url = file.download_url.clone().ok_or_else(|| {
                        AppError::Validation("该 Modrinth 整合包版本缺少下载地址".to_string())
                    })?;
                    let hash = file
                        .sha512
                        .as_deref()
                        .filter(|h| h.len() == 128)
                        .map(|h| ExpectedHash::Sha512(h.to_ascii_lowercase()))
                        .or_else(|| {
                            file.sha1
                                .as_deref()
                                .filter(|h| h.len() == 40)
                                .map(|h| ExpectedHash::Sha1(h.to_ascii_lowercase()))
                        });
                    (
                        vec![url],
                        hash,
                        (file.size_bytes.get() > 0).then_some(file.size_bytes.get()),
                        OnlineOriginInfo {
                            platform: PlatformSource::Modrinth,
                            project_id: proj.project_id,
                            version_id: ver.version_id,
                            pack_name: proj.title,
                            pack_version: ver.version_number,
                            author: (!proj.author.is_empty()).then_some(proj.author),
                            icon_url: proj.icon_url,
                        },
                    )
                }
                PlatformSource::CurseForge => {
                    let pid: u64 = project_id.parse().map_err(|_| {
                        AppError::Validation(format!("无效的 CurseForge 整合包 ID: {project_id}"))
                    })?;
                    let fid: u64 = version_id.parse().map_err(|_| {
                        AppError::Validation(format!("无效的 CurseForge 文件 ID: {version_id}"))
                    })?;
                    let cf = CurseForgeClient::new(net, curseforge_api_key);
                    let detail = cf.get_mod(pid).await?;
                    let file = cf.get_file(pid, fid).await?;
                    let url = file.download_url.ok_or_else(|| {
                        AppError::Validation(format!(
                            "该 CurseForge 整合包主文件禁用了三方下载，请在官网下载后直接拖入启动器: {}",
                            build_curseforge_download_page_url(
                                detail.website_url.as_deref(),
                                Some(&detail.slug),
                                detail.class_id,
                                fid
                            )
                        ))
                    })?;
                    let hash = file
                        .sha1
                        .as_deref()
                        .filter(|h| h.len() == 40)
                        .map(|h| ExpectedHash::Sha1(h.to_ascii_lowercase()));
                    (
                        vec![url],
                        hash,
                        (file.file_length > 0).then_some(file.file_length),
                        OnlineOriginInfo {
                            platform: PlatformSource::CurseForge,
                            project_id: detail.id.to_string(),
                            version_id: fid.to_string(),
                            pack_name: detail.name,
                            pack_version: file.display_name,
                            author: (!detail.author.is_empty()).then_some(detail.author),
                            icon_url: detail.icon_url,
                        },
                    )
                }
            };

            let req = DownloadRequest {
                candidates: prepend_mcim_candidates_for_urls(
                    &download_urls,
                    net.mirror_preference(),
                ),
                destination: dst.clone(),
                expected_hash,
                expected_size,
                is_long_tail: false,
            };
            net.download_file(&req, task_node.map(|n| (n, None)))
                .await?;

            Ok(ResolvedArchiveHandle {
                path: dst,
                _temp_cleanup: Some(cleanup),
                online_meta: Some(origin_info),
            })
        }
    }
}
