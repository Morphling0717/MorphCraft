use core_db::Database;
use core_net::NetClient;
use core_types::{AppError, AppResult};

use crate::curseforge::CurseForgeClient;
use crate::models::{
    InstanceModpackMeta, InstanceModpackUpdateCheckDto, PlatformSource, PlatformVersionDto,
};
use crate::modrinth::ModrinthClient;

fn matches_version_label_or_boundary_suffix(candidate: &str, cur_ver: &str) -> bool {
    let cand = candidate.trim();
    let cur = cur_ver.trim();
    if cand.is_empty() || cur.is_empty() {
        return false;
    }
    let cur_bare = cur
        .strip_prefix('v')
        .or_else(|| cur.strip_prefix('V'))
        .filter(|rest| rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .unwrap_or(cur);

    if cand.eq_ignore_ascii_case(cur) || cand.eq_ignore_ascii_case(cur_bare) {
        return true;
    }

    let cand_lower = cand.to_ascii_lowercase();
    let bare_lower = cur_bare.to_ascii_lowercase();
    for suffix in [
        format!(" {bare_lower}"),
        format!("-{bare_lower}"),
        format!("_{bare_lower}"),
        format!(" v{bare_lower}"),
        format!("-v{bare_lower}"),
        format!("_v{bare_lower}"),
        format!("v{bare_lower}"),
    ] {
        if let Some(prefix) = cand_lower.strip_suffix(&suffix)
            && (suffix != format!("v{bare_lower}")
                || prefix.is_empty()
                || prefix.ends_with([' ', '-', '_', '(']))
        {
            return true;
        }
    }
    false
}

fn version_matches_pack_version(v: &PlatformVersionDto, cur_ver: &str) -> bool {
    matches_version_label_or_boundary_suffix(&v.version_number, cur_ver)
        || matches_version_label_or_boundary_suffix(&v.name, cur_ver)
}

/// Checks whether a modpack-managed instance has newer versions published on Modrinth or CurseForge.
/// Uses `published_at` timestamps and prefers matching `mc_version` releases so backported old-MC
/// patches are never falsely advertised as newer than the installed pack version.
pub async fn check_instance_modpack_updates(
    db: &Database,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    instance_id: &str,
) -> AppResult<InstanceModpackUpdateCheckDto> {
    let inst = db
        .get_instance(instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到实例 ({instance_id})")))?;

    let meta: Option<InstanceModpackMeta> = inst
        .modpack_meta_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok());

    let Some(meta_ref) = meta.as_ref() else {
        return Ok(InstanceModpackUpdateCheckDto {
            instance_id: instance_id.to_string(),
            meta: None,
            available_versions: Vec::new(),
            has_newer_version: false,
            latest_version: None,
        });
    };

    let (Some(platform), Some(project_id)) = (meta_ref.platform, meta_ref.project_id.as_deref())
    else {
        return Ok(InstanceModpackUpdateCheckDto {
            instance_id: instance_id.to_string(),
            meta,
            available_versions: Vec::new(),
            has_newer_version: false,
            latest_version: None,
        });
    };

    let mut versions = match platform {
        PlatformSource::Modrinth => {
            let mr = ModrinthClient::new(net);
            mr.get_project_versions(project_id, None, &[]).await?
        }
        PlatformSource::CurseForge => {
            let numeric_id: u64 = project_id.parse().map_err(|_| {
                AppError::Validation(format!("无效的 CurseForge 整合包 ID: {project_id}"))
            })?;
            let cf = CurseForgeClient::new(net, curseforge_api_key);
            cf.get_mod_files(numeric_id, None, &[]).await?
        }
    };

    versions.sort_by(|a, b| b.published_at.cmp(&a.published_at));

    let current_published = meta_ref.version_id.as_deref().and_then(|cur_vid| {
        versions
            .iter()
            .find(|v| v.version_id == cur_vid)
            .map(|v| v.published_at.as_str())
    });

    // Prefer the newest version supporting the current MC version; otherwise pick overall newest
    let latest_version = versions
        .iter()
        .find(|v| v.mc_versions.iter().any(|mc| mc == &inst.mc_version))
        .or_else(|| versions.first())
        .cloned();

    let has_newer_version = match (&latest_version, meta_ref.version_id.as_deref()) {
        (Some(latest), Some(cur_vid)) if latest.version_id == cur_vid => false,
        (Some(latest), Some(cur_vid)) => match current_published {
            Some(cur_ts) if !cur_ts.is_empty() && !latest.published_at.is_empty() => {
                latest.published_at.as_str() > cur_ts
            }
            _ => {
                if platform == PlatformSource::CurseForge
                    && let (Ok(latest_fid), Ok(cur_fid)) =
                        (latest.version_id.parse::<u64>(), cur_vid.parse::<u64>())
                {
                    latest_fid > cur_fid
                } else {
                    true
                }
            }
        },
        (Some(latest), None) => {
            let cur_ver = meta_ref.pack_version.trim();
            if cur_ver.is_empty() {
                true
            } else if version_matches_pack_version(latest, cur_ver) {
                false
            } else if let Some(matched_cur) = versions
                .iter()
                .find(|v| {
                    v.mc_versions.iter().any(|mc| mc == &inst.mc_version)
                        && version_matches_pack_version(v, cur_ver)
                })
                .or_else(|| {
                    versions
                        .iter()
                        .find(|v| version_matches_pack_version(v, cur_ver))
                })
            {
                if !matched_cur.published_at.is_empty() && !latest.published_at.is_empty() {
                    latest.published_at.as_str() > matched_cur.published_at.as_str()
                } else {
                    matched_cur.version_id != latest.version_id
                }
            } else {
                true
            }
        }
        _ => false,
    };

    Ok(InstanceModpackUpdateCheckDto {
        instance_id: instance_id.to_string(),
        meta,
        available_versions: versions,
        has_newer_version,
        latest_version,
    })
}
