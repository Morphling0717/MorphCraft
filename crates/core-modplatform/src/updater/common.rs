use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use core_db::{CasBlobRow, InstanceRow};
use core_storage::ContentDomain;
use core_types::{ResolvedAppPaths, SafeJsUint, unix_timestamp_ms};

use crate::models::{InstanceModpackMeta, PlatformSource};
use crate::modpack::{ModpackRemoteFile, ModpackRemoteSource, NormalizedModpackSpec};

pub(super) struct ResolvedArchiveHandle {
    pub(super) path: PathBuf,
    pub(super) _temp_cleanup: Option<TempFileDrop>,
    pub(super) online_meta: Option<OnlineOriginInfo>,
}

pub(super) struct TempFileDrop(pub(super) PathBuf);
impl Drop for TempFileDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) struct TempDirDrop(pub(super) PathBuf);
impl Drop for TempDirDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone)]
pub(super) struct OnlineOriginInfo {
    pub(super) platform: PlatformSource,
    pub(super) project_id: String,
    pub(super) version_id: String,
    pub(super) pack_name: String,
    pub(super) pack_version: String,
    pub(super) author: Option<String>,
    pub(super) icon_url: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct ModpackCasTarget {
    /// Clean enabled relative path (e.g. `mods/create-1.20.1.jar`, without `.disabled`)
    pub(super) relative_path: String,
    pub(super) domain: ContentDomain,
    pub(super) file_name: String,
    pub(super) blob: CasBlobRow,
    pub(super) default_enabled: bool,
}

#[derive(Debug, Clone)]
pub(super) struct StagedRemoteOverride {
    pub(super) relative_path: String,
    pub(super) staged_path: PathBuf,
    pub(super) sha256: String,
    pub(super) size: u64,
}

pub(super) fn optional_file_key(rf: &ModpackRemoteFile) -> String {
    if !rf.target_relative_path.is_empty() {
        rf.target_relative_path.clone()
    } else if let ModpackRemoteSource::CurseForgeFile {
        project_id,
        file_id,
    } = rf.source
    {
        format!("curseforge:{project_id}:{file_id}")
    } else {
        String::new()
    }
}

pub(super) fn should_include_remote_file(
    rf: &ModpackRemoteFile,
    selected_optional_paths: Option<&HashSet<String>>,
) -> bool {
    if !rf.optional {
        return true;
    }
    match selected_optional_paths {
        Some(explicit) => explicit.contains(&optional_file_key(rf)),
        None => rf.default_enabled,
    }
}

pub(super) fn domain_and_file_from_rel_path(rel_path: &str) -> (ContentDomain, String) {
    let norm = rel_path.replace('\\', "/");
    let (dir, rest) = norm.split_once('/').unwrap_or(("mods", norm.as_str()));
    let domain = match dir.to_ascii_lowercase().as_str() {
        "resourcepacks" => ContentDomain::ResourcePacks,
        "shaderpacks" => ContentDomain::ShaderPacks,
        _ => ContentDomain::Mods,
    };
    let file_name = rest.rsplit('/').next().unwrap_or(rest).to_string();
    (domain, file_name)
}

/// Normalizes OptiFine version strings for equivalence checks so `"1.20.1_HD_U_I6"`
/// and `"HD_U_I6"` match cleanly instead of triggering bogus loader-change warnings.
pub(super) fn normalize_optifine_version_for_compare(mc_version: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    let prefix = format!("{}_", mc_version.trim());
    if !mc_version.trim().is_empty()
        && trimmed.len() >= prefix.len()
        && trimmed.is_char_boundary(prefix.len())
        && trimmed[..prefix.len()].eq_ignore_ascii_case(&prefix)
    {
        trimmed[prefix.len()..].trim().to_ascii_lowercase()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

/// Computes a non-clobbering `.user.bak` relative path (`<rel>.user.bak`, `<rel>.user.1.bak`, ...)
/// so repeated modpack updates with config conflicts never overwrite an earlier player backup.
pub(super) fn allocate_non_clobbering_user_backup_rel(game_dir: &Path, rel_path: &str) -> String {
    let primary = format!("{rel_path}.user.bak");
    if !game_dir.join(&primary).exists() {
        return primary;
    }
    for n in 1..=999u32 {
        let candidate = format!("{rel_path}.user.{n}.bak");
        if !game_dir.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("{rel_path}.user.{}.bak", unix_timestamp_ms())
}

/// Builds updated `InstanceModpackMeta`, preserving `platform`, `project_id`, and `icon_url`
/// when an online-installed modpack is upgraded via a local archive.
pub(super) fn build_instance_modpack_meta(
    spec: &NormalizedModpackSpec,
    online: Option<&OnlineOriginInfo>,
    previous: Option<&InstanceModpackMeta>,
) -> InstanceModpackMeta {
    InstanceModpackMeta {
        format: spec.format,
        platform: online
            .map(|o| o.platform)
            .or_else(|| previous.and_then(|p| p.platform)),
        project_id: online
            .map(|o| o.project_id.clone())
            .or_else(|| previous.and_then(|p| p.project_id.clone())),
        version_id: online.map(|o| o.version_id.clone()),
        pack_name: online
            .map(|o| o.pack_name.clone())
            .unwrap_or_else(|| spec.name.clone()),
        pack_version: online
            .map(|o| o.pack_version.clone())
            .unwrap_or_else(|| spec.version.clone()),
        author: online
            .and_then(|o| o.author.clone())
            .or_else(|| spec.author.clone())
            .or_else(|| previous.and_then(|p| p.author.clone())),
        icon_url: online
            .and_then(|o| o.icon_url.clone())
            .or_else(|| previous.and_then(|p| p.icon_url.clone())),
        updated_at_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
    }
}

pub fn instance_game_dir(inst: &InstanceRow, paths: &ResolvedAppPaths) -> PathBuf {
    inst.custom_game_dir
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.instances_dir.join(&inst.id).join(".minecraft"))
}

/// Extracts `(project_id, version_id)` from `https://cdn.modrinth.com/data/<pid>/versions/<vid>/...`.
pub(super) fn extract_modrinth_ids_from_cdn_url(raw: &str) -> Option<(String, String)> {
    let parsed = url::Url::parse(raw).ok()?;
    let mut segs = parsed.path_segments()?;
    if segs.next()? != "data" {
        return None;
    }
    let pid = segs.next()?.trim();
    if segs.next()? != "versions" {
        return None;
    }
    let vid = segs.next()?.trim();
    if pid.is_empty() || vid.is_empty() {
        return None;
    }
    Some((pid.to_string(), vid.to_string()))
}
