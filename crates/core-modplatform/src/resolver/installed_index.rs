use std::collections::HashMap;

use core_db::InstanceContentJoinedRow;
use core_storage::strip_disabled_suffix;

use crate::mcmod_dict::McmodDictionary;
use crate::models::PlatformSource;

fn is_resolution_token(part: &str) -> bool {
    if let Some(num) = part.strip_suffix('x')
        && let Ok(val) = num.parse::<u32>()
    {
        return matches!(val, 8 | 16 | 32 | 64 | 128 | 256 | 512 | 1024 | 2048);
    }
    if let Some((a, b)) = part.split_once('x')
        && !a.is_empty()
        && !b.is_empty()
        && a.bytes().all(|c| c.is_ascii_digit())
        && b.bytes().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    false
}

fn is_version_like_token(part: &str) -> bool {
    if is_resolution_token(part) {
        return false;
    }
    if part.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if part.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let rest = part.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest.is_empty() {
            return true;
        }
        if rest.len() == 1 && !rest.eq_ignore_ascii_case("d") {
            return true;
        }
        if rest.starts_with('w') && rest[1..].bytes().next().is_some_and(|b| b.is_ascii_digit()) {
            return true;
        }
        if matches!(
            rest,
            "beta" | "alpha" | "rc" | "pre" | "dev" | "forge" | "fabric" | "neoforge" | "quilt"
        ) || rest.starts_with("rc")
            || rest.starts_with("pre")
            || rest.starts_with("beta")
            || rest.starts_with("alpha")
            || rest.starts_with("build")
        {
            return true;
        }
        return false;
    }
    for prefix in [
        "mc", "v", "r", "b", "rc", "pre", "beta", "alpha", "build", "rev", "dev", "patch", "forge",
        "fabric", "neoforge", "quilt",
    ] {
        if let Some(rest) = part.strip_prefix(prefix)
            && !rest.is_empty()
            && rest.as_bytes()[0].is_ascii_digit()
        {
            return true;
        }
    }
    false
}

/// Extracts a version-and-loader-stripped, lowercase filename skeleton for 4th-dimension deduplication
/// while preserving trailing sub-module / addon / resolution tokens.
pub fn filename_skeleton(file_name: &str) -> String {
    let (base, _) = strip_disabled_suffix(file_name);
    let stem = base.rsplit_once('.').map(|(s, _)| s).unwrap_or(base);
    let lower = stem.to_ascii_lowercase();
    let mut tokens = Vec::new();
    let mut seen_version = false;

    for part in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        if is_version_like_token(part) {
            seen_version = true;
            continue;
        }
        if matches!(
            part,
            "fabric"
                | "forge"
                | "neoforge"
                | "quilt"
                | "mc"
                | "mod"
                | "client"
                | "universal"
                | "snapshot"
                | "beta"
                | "alpha"
                | "release"
                | "rc"
                | "build"
                | "final"
                | "hotfix"
        ) {
            continue;
        }
        if seen_version && part.len() == 1 && !tokens.is_empty() {
            continue;
        }
        tokens.push(part);
    }
    tokens.join("")
}

/// 4-Dimensional installed content index for an instance:
/// 1. Same-platform `upstream_project_id`
/// 2. MCMOD bilingual cross-platform `mcmod_id` / paired slug
/// 3. Installed JAR `mod_id` & `provided_mod_ids_json` (including Jar-in-Jar sub-mods)
/// 4. Digit-stripped filename skeleton (length >= 4)
#[derive(Debug, Default)]
pub struct InstalledIndex {
    by_platform_project: HashMap<(String, String), String>,
    by_mcmod_id: HashMap<u32, String>,
    by_mod_id: HashMap<String, String>,
    by_skeleton: HashMap<String, String>,
}

impl InstalledIndex {
    pub fn from_rows(rows: &[InstanceContentJoinedRow], enabled_only: bool) -> Self {
        let dict = McmodDictionary::global();
        let mut idx = Self::default();

        for row in rows {
            if enabled_only && !row.file.enabled {
                continue;
            }
            let ver_label = row
                .blob
                .mod_version
                .clone()
                .unwrap_or_else(|| "已安装".to_string());

            if let (Some(src), Some(pid)) = (
                row.blob.upstream_source.as_deref(),
                row.blob.upstream_project_id.as_deref(),
            ) {
                idx.by_platform_project.insert(
                    (src.to_ascii_lowercase(), pid.to_string()),
                    ver_label.clone(),
                );
            }

            if let Some(mid) = row.blob.mod_id.as_deref() {
                let lower = mid.trim().to_ascii_lowercase();
                if !lower.is_empty() {
                    idx.by_mod_id.insert(lower.clone(), ver_label.clone());
                    if let Some(entry) = dict.find_by_mod_id(&lower) {
                        idx.by_mcmod_id
                            .entry(entry.mcmod_id)
                            .or_insert_with(|| ver_label.clone());
                    }
                }
            }
            if let Some(prov_json) = row.blob.provided_mod_ids_json.as_deref()
                && let Ok(list) = serde_json::from_str::<Vec<String>>(prov_json)
            {
                for pid in list {
                    let lower = pid.trim().to_ascii_lowercase();
                    if !lower.is_empty() {
                        idx.by_mod_id
                            .entry(lower.clone())
                            .or_insert_with(|| ver_label.clone());
                        if let Some(entry) = dict.find_by_mod_id(&lower) {
                            idx.by_mcmod_id
                                .entry(entry.mcmod_id)
                                .or_insert_with(|| ver_label.clone());
                        }
                    }
                }
            }

            let file_name = row
                .file
                .relative_path
                .rsplit('/')
                .next()
                .unwrap_or(&row.file.relative_path);
            let skel = filename_skeleton(file_name);
            if skel.len() >= 4 {
                idx.by_skeleton
                    .entry(skel.clone())
                    .or_insert_with(|| file_name.to_string());
            }

            if row.blob.mod_id.is_none()
                && let Some(entry) = dict.enrich(false, PlatformSource::Modrinth, &skel, None)
            {
                idx.by_mcmod_id
                    .entry(entry.mcmod_id)
                    .or_insert_with(|| ver_label.clone());
            }
        }

        idx
    }

    pub fn check_match(
        &self,
        platform: PlatformSource,
        project_id: &str,
        slug: &str,
        file_name: Option<&str>,
    ) -> Option<(String, String)> {
        if let Some(ver) = self
            .by_platform_project
            .get(&(platform.as_str().to_string(), project_id.to_string()))
        {
            return Some(("同平台项目已安装".to_string(), ver.clone()));
        }

        let dict = McmodDictionary::global();
        let slug_lower = slug.trim().to_ascii_lowercase();
        if let Some(entry) = dict.enrich(false, platform, &slug_lower, None) {
            if let Some(ver) = self.by_mcmod_id.get(&entry.mcmod_id) {
                return Some((
                    format!("MC百科跨平台识别已安装 ({})", entry.zh_name),
                    ver.clone(),
                ));
            }
            for mid in &entry.mod_ids {
                if let Some(ver) = self.by_mod_id.get(mid) {
                    return Some((format!("已安装同 mod_id ({mid})"), ver.clone()));
                }
            }
        }

        if !slug_lower.is_empty() {
            let slug_underscore = slug_lower.replace('-', "_");
            let slug_compact = slug_lower.replace(['-', '_'], "");
            for candidate_id in [&slug_lower, &slug_underscore, &slug_compact] {
                if let Some(ver) = self.by_mod_id.get(candidate_id.as_str()) {
                    return Some((
                        format!("实例内已有 mod_id / JiJ 内嵌包 ({candidate_id})"),
                        ver.clone(),
                    ));
                }
            }
        }

        if let Some(fname) = file_name {
            let skel = filename_skeleton(fname);
            if skel.len() >= 4
                && let Some(existing_name) = self.by_skeleton.get(&skel)
            {
                return Some((
                    format!("文件名骨架匹配已有文件 ({existing_name})"),
                    "已安装".to_string(),
                ));
            }
        }

        None
    }
}
