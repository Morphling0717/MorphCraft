use core_net::{MirrorPreference, rewrite_icon_url_for_mirror};
use core_types::SafeJsUint;
use serde::Deserialize;
use url::Url;

use crate::models::{
    PlatformDependencyDto, PlatformDependencyKind, PlatformFileDto, PlatformProjectSummaryDto,
    PlatformSource, PlatformVersionDto,
};

use super::client::{CfFileDetail, CfModDetail};

/// Cleans CurseForge `/linkout?remoteUrl=...` double-encoded redirects and enforces `http/https`.
pub fn sanitize_curseforge_external_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Ok(parsed) = Url::parse(trimmed) {
        if parsed.path().eq_ignore_ascii_case("/linkout") {
            let extracted = parsed
                .query_pairs()
                .find(|(k, _)| k.eq_ignore_ascii_case("remoteUrl"))
                .map(|(_, v)| v.into_owned())?;
            percent_decode_once(&extracted)
        } else {
            trimmed.to_string()
        }
    } else {
        return None;
    };

    let final_url = Url::parse(candidate.trim()).ok()?;
    if matches!(final_url.scheme(), "http" | "https") {
        Some(final_url.to_string())
    } else {
        None
    }
}

/// Builds the official CurseForge single-file landing page URL for blocked downloads,
/// enforcing `https://www.curseforge.com` / `legacy.curseforge.com` host validation and
/// stripping `?query`/`#fragment`/trailing slashes before appending `/download/{file_id}`.
pub fn build_curseforge_download_page_url(
    website_url: Option<&str>,
    slug: Option<&str>,
    class_id: Option<u32>,
    file_id: u64,
) -> String {
    if let Some(url) = website_url.and_then(sanitize_curseforge_external_url)
        && let Ok(mut parsed) = Url::parse(&url)
    {
        let host_ok = parsed.scheme() == "https"
            && parsed.host_str().is_some_and(|h| {
                h.eq_ignore_ascii_case("www.curseforge.com")
                    || h.eq_ignore_ascii_case("legacy.curseforge.com")
            });
        let path_ok = parsed.path().starts_with("/minecraft/");
        if host_ok && path_ok {
            parsed.set_query(None);
            parsed.set_fragment(None);
            let base = parsed.as_str().trim_end_matches('/');
            if let Some(stripped) = base.strip_suffix("/files") {
                return format!("{stripped}/download/{file_id}");
            }
            return format!("{base}/download/{file_id}");
        }
    }
    let category_segment = match class_id.unwrap_or(6) {
        4471 => "modpacks",
        12 => "texture-packs",
        6552 | 4546 => "shaders",
        17 => "worlds",
        _ => "mc-mods",
    };
    let clean_slug = slug
        .unwrap_or("project")
        .trim_matches('/')
        .split(['?', '#', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("project");
    format!(
        "https://www.curseforge.com/minecraft/{category_segment}/{clean_slug}/download/{file_id}"
    )
}

fn percent_decode_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

pub fn loader_to_cf_enum(loader: &str) -> Option<u32> {
    match loader.trim().to_ascii_lowercase().as_str() {
        "forge" => Some(1),
        "cauldron" => Some(2),
        "liteloader" => Some(3),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

pub(super) fn cf_mod_to_detail(m: CfModRaw, pref: MirrorPreference) -> CfModDetail {
    let author = m
        .authors
        .first()
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let website_url = m
        .links
        .as_ref()
        .and_then(|l| l.website_url.as_deref())
        .and_then(sanitize_curseforge_external_url);
    let icon_url = m
        .logo
        .and_then(|l| {
            let thumb = l.thumbnail_url.filter(|s| !s.trim().is_empty());
            let full = l.url.filter(|s| !s.trim().is_empty());
            thumb.or(full)
        })
        .map(|s| rewrite_icon_url_for_mirror(&s, pref));
    CfModDetail {
        id: m.id,
        class_id: m.class_id,
        name: m.name,
        slug: m.slug,
        summary: m.summary,
        author,
        website_url,
        icon_url,
        downloads: m.download_count,
    }
}

pub(super) fn cf_mod_to_summary_dto(
    m: CfModRaw,
    pref: MirrorPreference,
) -> PlatformProjectSummaryDto {
    let mut loaders = Vec::new();
    let mut mc_versions = Vec::new();
    for idx in &m.latest_files_indexes {
        if !idx.game_version.is_empty() && !mc_versions.contains(&idx.game_version) {
            mc_versions.push(idx.game_version.clone());
        }
        if let Some(code) = idx.mod_loader
            && let Some(name) = cf_enum_to_loader(code)
            && !loaders.contains(&name.to_string())
        {
            loaders.push(name.to_string());
        }
    }
    let categories = m.categories.into_iter().map(|c| c.name).collect();
    let detail = cf_mod_to_detail(
        CfModRaw {
            latest_files_indexes: Vec::new(),
            categories: Vec::new(),
            ..m
        },
        pref,
    );
    PlatformProjectSummaryDto {
        platform: PlatformSource::CurseForge,
        project_id: detail.id.to_string(),
        slug: detail.slug,
        title: detail.name,
        zh_title: None,
        abbr: None,
        author: detail.author,
        summary: detail.summary,
        zh_summary: None,
        icon_url: detail.icon_url,
        cached_icon_media_key: None,
        downloads: SafeJsUint::new_saturating(detail.downloads),
        categories,
        loaders,
        mc_versions,
        mcmod_url: None,
        website_url: detail.website_url,
        installed_in_target: false,
        installed_version: None,
    }
}

fn cf_enum_to_loader(code: u32) -> Option<&'static str> {
    match code {
        1 => Some("forge"),
        3 => Some("liteloader"),
        4 => Some("fabric"),
        5 => Some("quilt"),
        6 => Some("neoforge"),
        _ => None,
    }
}

pub fn cf_file_raw_to_detail(f: CfFileRaw) -> CfFileDetail {
    let mut sha1 = None;
    let mut md5 = None;
    for h in f.hashes {
        let trimmed = h.value.trim().to_ascii_lowercase();
        match h.algo {
            1 if trimmed.len() == 40 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) => {
                sha1 = Some(trimmed);
            }
            2 if trimmed.len() == 32 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) => {
                md5 = Some(trimmed);
            }
            _ => {}
        }
    }
    CfFileDetail {
        id: f.id,
        mod_id: f.mod_id,
        display_name: f.display_name,
        file_name: f.file_name,
        release_type: f.release_type,
        file_date: f.file_date,
        file_length: f.file_length,
        download_url: f.download_url.filter(|s| !s.trim().is_empty()),
        download_count: f.download_count,
        game_versions: f.game_versions,
        sha1,
        md5,
        murmur2: (f.file_fingerprint != 0).then_some(f.file_fingerprint),
        dependencies: f
            .dependencies
            .into_iter()
            .map(|d| (d.mod_id, d.relation_type))
            .collect(),
    }
}

pub fn cf_file_detail_to_version_dto(f: CfFileDetail) -> PlatformVersionDto {
    let mut mc_versions = Vec::new();
    let mut loaders = Vec::new();
    for gv in &f.game_versions {
        let lower = gv.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "forge" | "fabric" | "neoforge" | "quilt" | "liteloader" | "rift"
        ) {
            if !loaders.contains(&lower) {
                loaders.push(lower);
            }
        } else if gv.chars().next().is_some_and(|c| c.is_ascii_digit()) && !mc_versions.contains(gv)
        {
            mc_versions.push(gv.clone());
        }
    }

    let blocked = f.download_url.is_none();
    let release_channel = match f.release_type {
        1 => "release",
        2 => "beta",
        _ => "alpha",
    }
    .to_string();

    PlatformVersionDto {
        platform: PlatformSource::CurseForge,
        project_id: f.mod_id.to_string(),
        version_id: f.id.to_string(),
        version_number: f.display_name.clone(),
        name: f.display_name,
        release_channel,
        published_at: f.file_date,
        mc_versions,
        loaders,
        files: vec![PlatformFileDto {
            file_name: f.file_name,
            download_url: f.download_url,
            size_bytes: SafeJsUint::new_saturating(f.file_length),
            primary: true,
            sha1: f.sha1,
            sha512: None,
            md5: f.md5,
            murmur2: f.murmur2,
            blocked_distribution: blocked,
        }],
        dependencies: f
            .dependencies
            .into_iter()
            .map(|(dep_mod_id, rel)| PlatformDependencyDto {
                project_id: Some(dep_mod_id.to_string()),
                version_id: None,
                file_name: None,
                kind: match rel {
                    3 => PlatformDependencyKind::Required,
                    1 => PlatformDependencyKind::Embedded,
                    5 => PlatformDependencyKind::Incompatible,
                    _ => PlatformDependencyKind::Optional,
                },
            })
            .collect(),
        download_count: SafeJsUint::new_saturating(f.download_count),
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct CfSearchResponse {
    #[serde(default)]
    pub(super) data: Vec<CfModRaw>,
    #[serde(default)]
    pub(super) pagination: Option<CfPagination>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CfPagination {
    #[serde(default)]
    pub(super) total_count: u64,
}

#[derive(Debug, Deserialize)]
pub(super) struct CfSingleData<T> {
    pub(super) data: T,
}

#[derive(Debug, Deserialize)]
pub(super) struct CfListData<T> {
    #[serde(default = "Vec::new")]
    pub(super) data: Vec<T>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CfModRaw {
    pub(super) id: u64,
    #[serde(default)]
    pub(super) class_id: Option<u32>,
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) slug: String,
    #[serde(default)]
    pub(super) summary: String,
    #[serde(default)]
    pub(super) download_count: u64,
    #[serde(default)]
    pub(super) links: Option<CfLinks>,
    #[serde(default)]
    pub(super) logo: Option<CfLogo>,
    #[serde(default)]
    pub(super) authors: Vec<CfAuthor>,
    #[serde(default)]
    pub(super) categories: Vec<CfCategory>,
    #[serde(default)]
    pub(super) latest_files_indexes: Vec<CfFileIndex>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CfLinks {
    #[serde(default)]
    pub(super) website_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CfLogo {
    #[serde(default)]
    pub(super) thumbnail_url: Option<String>,
    #[serde(default)]
    pub(super) url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct CfAuthor {
    #[serde(default)]
    pub(super) name: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct CfCategory {
    #[serde(default)]
    pub(super) name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CfFileIndex {
    #[serde(default)]
    pub(super) game_version: String,
    #[serde(default)]
    pub(super) mod_loader: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFileRaw {
    pub id: u64,
    pub mod_id: u64,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub release_type: u32,
    #[serde(default)]
    pub file_date: String,
    #[serde(default)]
    pub file_length: u64,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub hashes: Vec<CfFileHash>,
    #[serde(default)]
    pub file_fingerprint: u32,
    #[serde(default)]
    pub dependencies: Vec<CfFileDependency>,
}

#[derive(Debug, Deserialize)]
pub struct CfFileHash {
    pub value: String,
    pub algo: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFileDependency {
    pub mod_id: u64,
    pub relation_type: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CfFingerprintResult {
    #[serde(default)]
    pub(super) exact_matches: Vec<CfFingerprintMatch>,
}

#[derive(Debug, Deserialize)]
pub(super) struct CfFingerprintMatch {
    pub(super) file: CfFileRaw,
}
