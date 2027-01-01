use std::collections::HashMap;
use std::time::Duration;

use core_net::{
    CandidateUrl, MirrorPreference, NetClient, build_candidate_urls, rewrite_icon_url_for_mirror,
};
use core_types::{AppError, AppResult, SafeJsUint};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::models::{
    PlatformDependencyDto, PlatformDependencyKind, PlatformFileDto, PlatformProjectSummaryDto,
    PlatformSource, PlatformVersionDto, ResourceKind, SearchSortOrder,
};

const MODRINTH_API_ROOT: &str = "https://api.modrinth.com/v2";
const PLATFORM_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone)]
pub struct ModrinthClient<'a> {
    net: &'a NetClient,
    api_base_override: Option<String>,
    dual_bases_override: Option<(String, String)>,
}

impl<'a> ModrinthClient<'a> {
    pub fn new(net: &'a NetClient) -> Self {
        Self {
            net,
            api_base_override: None,
            dual_bases_override: None,
        }
    }

    pub fn with_base_url(net: &'a NetClient, base_url: impl Into<String>) -> Self {
        Self {
            net,
            api_base_override: Some(base_url.into().trim_end_matches('/').to_string()),
            dual_bases_override: None,
        }
    }

    /// Creates a client routing `[MCIM, Official]` to explicit base URLs (for deterministic
    /// dual-upstream network chaos testing without mutating global DNS/hosts).
    pub fn with_dual_bases(
        net: &'a NetClient,
        mcim_base: impl Into<String>,
        official_base: impl Into<String>,
    ) -> Self {
        Self {
            net,
            api_base_override: None,
            dual_bases_override: Some((
                mcim_base.into().trim_end_matches('/').to_string(),
                official_base.into().trim_end_matches('/').to_string(),
            )),
        }
    }

    fn build_candidates(&self, path_and_query: &str) -> Vec<CandidateUrl> {
        if let Some((mcim, official)) = &self.dual_bases_override {
            return vec![
                CandidateUrl {
                    url: format!("{mcim}{path_and_query}"),
                    pool: core_net::UpstreamPool::Mcim,
                },
                CandidateUrl {
                    url: format!("{official}{path_and_query}"),
                    pool: core_net::UpstreamPool::Official,
                },
            ];
        }
        if let Some(base) = &self.api_base_override {
            return vec![CandidateUrl {
                url: format!("{base}{path_and_query}"),
                pool: core_net::UpstreamPool::Official,
            }];
        }
        let official = format!("{MODRINTH_API_ROOT}{path_and_query}");
        build_candidate_urls(&official, self.net.mirror_preference())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn search(
        &self,
        kind: ResourceKind,
        query: &str,
        mc_version: Option<&str>,
        loaders: &[String],
        sort: SearchSortOrder,
        offset: u32,
        limit: u32,
    ) -> AppResult<(Vec<PlatformProjectSummaryDto>, u32)> {
        let mut facets: Vec<Vec<String>> = vec![vec![format!(
            "project_type:{}",
            kind.as_modrinth_project_type()
        )]];
        if let Some(mc) = mc_version.map(str::trim).filter(|s| !s.is_empty()) {
            facets.push(vec![format!("versions:{mc}")]);
        }
        if matches!(kind, ResourceKind::Mod | ResourceKind::Modpack) && !loaders.is_empty() {
            let loader_or: Vec<String> = loaders
                .iter()
                .map(|l| format!("categories:{}", l.to_ascii_lowercase()))
                .collect();
            facets.push(loader_or);
        }
        let facets_json = serde_json::to_string(&facets)?;

        let index = match sort {
            SearchSortOrder::Relevance => "relevance",
            SearchSortOrder::Downloads => "downloads",
            SearchSortOrder::Updated => "updated",
            SearchSortOrder::Newest => "newest",
        };

        let mut url = Url::parse("https://api.modrinth.com/v2/search")
            .map_err(|e| AppError::Internal(format!("构造 Modrinth 搜索 URL 失败: {e}")))?;
        {
            let mut pairs = url.query_pairs_mut();
            if !query.trim().is_empty() {
                pairs.append_pair("query", query.trim());
            }
            pairs.append_pair("facets", &facets_json);
            pairs.append_pair("index", index);
            pairs.append_pair("offset", &offset.to_string());
            pairs.append_pair("limit", &limit.clamp(1, 50).to_string());
        }
        let path_and_query = format!("/search?{}", url.query().unwrap_or_default());
        let candidates = self.build_candidates(&path_and_query);
        let resp: MrSearchResponse = self
            .net
            .fetch_json_with_headers(&candidates, &[], PLATFORM_TIMEOUT)
            .await?;

        let pref = self.net.mirror_preference();
        let items = resp
            .hits
            .into_iter()
            .map(|h| {
                let web_type = kind.as_modrinth_project_type();
                let slug = h.slug.clone();
                PlatformProjectSummaryDto {
                    platform: PlatformSource::Modrinth,
                    project_id: h.project_id,
                    slug: h.slug,
                    title: h.title,
                    zh_title: None,
                    abbr: None,
                    author: h.author,
                    summary: h.description,
                    zh_summary: None,
                    icon_url: h
                        .icon_url
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| rewrite_icon_url_for_mirror(&s, pref)),
                    cached_icon_media_key: None,
                    downloads: SafeJsUint::new_saturating(h.downloads),
                    categories: h.categories,
                    loaders: extract_loaders_from_categories(&h.display_categories),
                    mc_versions: h.versions,
                    mcmod_url: None,
                    website_url: Some(format!("https://modrinth.com/{web_type}/{slug}")),
                    installed_in_target: false,
                    installed_version: None,
                }
            })
            .collect();

        Ok((items, resp.total_hits.min(u32::MAX as u64) as u32))
    }

    pub async fn get_project(&self, id_or_slug: &str) -> AppResult<PlatformProjectSummaryDto> {
        let encoded = encode_path_segment(id_or_slug);
        let candidates = self.build_candidates(&format!("/project/{encoded}"));
        let p: MrProject = self
            .net
            .fetch_json_with_headers(&candidates, &[], PLATFORM_TIMEOUT)
            .await?;
        let web_type = if p.project_type.is_empty() {
            "mod"
        } else {
            p.project_type.as_str()
        };
        Ok(PlatformProjectSummaryDto {
            platform: PlatformSource::Modrinth,
            project_id: p.id,
            slug: p.slug.clone(),
            title: p.title,
            zh_title: None,
            abbr: None,
            author: String::new(),
            summary: p.description,
            zh_summary: None,
            icon_url: p
                .icon_url
                .filter(|s| !s.trim().is_empty())
                .map(|s| rewrite_icon_url_for_mirror(&s, self.net.mirror_preference())),
            cached_icon_media_key: None,
            downloads: SafeJsUint::new_saturating(p.downloads),
            categories: p.categories,
            loaders: p.loaders,
            mc_versions: p.game_versions,
            mcmod_url: None,
            website_url: Some(format!("https://modrinth.com/{web_type}/{}", p.slug)),
            installed_in_target: false,
            installed_version: None,
        })
    }

    pub async fn get_project_versions(
        &self,
        id_or_slug: &str,
        mc_version: Option<&str>,
        loaders: &[String],
    ) -> AppResult<Vec<PlatformVersionDto>> {
        let encoded = encode_path_segment(id_or_slug);
        let mut url = Url::parse(&format!(
            "https://api.modrinth.com/v2/project/{encoded}/version"
        ))
        .map_err(|e| AppError::Internal(format!("构造 Modrinth 版本 URL 失败: {e}")))?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(mc) = mc_version.map(str::trim).filter(|s| !s.is_empty()) {
                let arr = serde_json::to_string(&[mc])?;
                pairs.append_pair("game_versions", &arr);
            }
            if !loaders.is_empty() {
                let lower: Vec<String> = loaders.iter().map(|l| l.to_ascii_lowercase()).collect();
                let arr = serde_json::to_string(&lower)?;
                pairs.append_pair("loaders", &arr);
            }
        }
        let path_and_query = match url.query() {
            Some(q) if !q.is_empty() => format!("/project/{encoded}/version?{q}"),
            _ => format!("/project/{encoded}/version"),
        };
        let candidates = self.build_candidates(&path_and_query);
        let raw_versions: Vec<MrVersion> = self
            .net
            .fetch_json_with_headers(&candidates, &[], PLATFORM_TIMEOUT)
            .await?;

        Ok(raw_versions.into_iter().map(mr_version_to_dto).collect())
    }

    pub async fn get_version(&self, version_id: &str) -> AppResult<PlatformVersionDto> {
        let encoded = encode_path_segment(version_id);
        let candidates = self.build_candidates(&format!("/version/{encoded}"));
        let v: MrVersion = self
            .net
            .fetch_json_with_headers(&candidates, &[], PLATFORM_TIMEOUT)
            .await?;
        Ok(mr_version_to_dto(v))
    }

    /// Batch lookup of Modrinth versions by SHA-1 hashes (`POST /v2/version_files`).
    /// Powers Level-2 silent cross-seeding for CurseForge blocked files (`downloadUrl == null`).
    /// Chunks requests into 50-hash batches to avoid upstream payload / URL limits on mega-modpacks.
    pub async fn lookup_versions_by_sha1(
        &self,
        sha1_hashes: &[String],
    ) -> AppResult<HashMap<String, PlatformVersionDto>> {
        if sha1_hashes.is_empty() {
            return Ok(HashMap::new());
        }
        let candidates = self.build_candidates("/version_files");
        #[derive(Serialize)]
        struct Body<'a> {
            hashes: &'a [String],
            algorithm: &'static str,
        }
        let mut out = HashMap::new();
        for chunk in sha1_hashes.chunks(50) {
            let raw: HashMap<String, MrVersion> = self
                .net
                .post_json_candidates(
                    &candidates,
                    &Body {
                        hashes: chunk,
                        algorithm: "sha1",
                    },
                    &[],
                    PLATFORM_TIMEOUT,
                )
                .await?;
            for (hash, ver) in raw {
                out.insert(hash.to_ascii_lowercase(), mr_version_to_dto(ver));
            }
        }
        Ok(out)
    }

    pub fn mirror_preference(&self) -> MirrorPreference {
        self.net.mirror_preference()
    }

    pub(crate) fn cache_scope(&self) -> String {
        if let Some((mcim, off)) = &self.dual_bases_override {
            format!("dual:{mcim}|{off}")
        } else if let Some(base) = &self.api_base_override {
            format!("base:{base}")
        } else {
            format!("prod:{:?}", self.net.mirror_preference())
        }
    }

    /// Batch lookup of Modrinth project icon URLs (`GET /v2/projects?ids=[...]`),
    /// routed through domestic `MCIM` mirror first under `SmartDomestic`.
    pub async fn get_project_icons_batch(
        &self,
        project_ids: &[String],
    ) -> AppResult<HashMap<String, Option<String>>> {
        if project_ids.is_empty() {
            return Ok(HashMap::new());
        }
        #[derive(Deserialize)]
        struct MrProjectIconStub {
            id: String,
            #[serde(default)]
            slug: String,
            #[serde(default)]
            icon_url: Option<String>,
        }

        let pref = self.net.mirror_preference();
        let mut out = HashMap::with_capacity(project_ids.len());
        for chunk in project_ids.chunks(60) {
            let ids_json = serde_json::to_string(chunk)?;
            let mut url = Url::parse("https://api.modrinth.com/v2/projects")
                .map_err(|e| AppError::Internal(format!("构造 Modrinth 批量项目 URL 失败: {e}")))?;
            url.query_pairs_mut().append_pair("ids", &ids_json);
            let path_and_query = format!("/projects?{}", url.query().unwrap_or_default());
            let candidates = self.build_candidates(&path_and_query);
            let list: Vec<MrProjectIconStub> = self
                .net
                .fetch_json_with_headers(&candidates, &[], PLATFORM_TIMEOUT)
                .await?;
            for item in list {
                let clean_icon = item
                    .icon_url
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .map(|s| rewrite_icon_url_for_mirror(&s, pref));
                if !item.slug.is_empty() {
                    out.insert(item.slug.to_ascii_lowercase(), clean_icon.clone());
                }
                out.insert(item.id, clean_icon);
            }
        }
        Ok(out)
    }
}

fn mr_version_to_dto(v: MrVersion) -> PlatformVersionDto {
    PlatformVersionDto {
        platform: PlatformSource::Modrinth,
        project_id: v.project_id,
        version_id: v.id,
        version_number: v.version_number,
        name: v.name,
        release_channel: v.version_type,
        published_at: v.date_published,
        mc_versions: v.game_versions,
        loaders: v.loaders,
        files: v
            .files
            .into_iter()
            .map(|f| PlatformFileDto {
                file_name: f.filename,
                download_url: Some(f.url),
                size_bytes: SafeJsUint::new_saturating(f.size),
                primary: f.primary,
                sha1: f
                    .hashes
                    .sha1
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())),
                sha512: f
                    .hashes
                    .sha512
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| s.len() == 128 && s.bytes().all(|b| b.is_ascii_hexdigit())),
                md5: None,
                murmur2: None,
                blocked_distribution: false,
            })
            .collect(),
        dependencies: v
            .dependencies
            .into_iter()
            .map(|d| PlatformDependencyDto {
                project_id: d.project_id,
                version_id: d.version_id,
                file_name: d.file_name,
                kind: match d.dependency_type.as_str() {
                    "required" => PlatformDependencyKind::Required,
                    "incompatible" => PlatformDependencyKind::Incompatible,
                    "embedded" => PlatformDependencyKind::Embedded,
                    _ => PlatformDependencyKind::Optional,
                },
            })
            .collect(),
        download_count: SafeJsUint::new_saturating(v.downloads),
    }
}

fn extract_loaders_from_categories(cats: &[String]) -> Vec<String> {
    const KNOWN: &[&str] = &[
        "fabric",
        "forge",
        "neoforge",
        "quilt",
        "liteloader",
        "iris",
        "optifine",
    ];
    cats.iter()
        .filter(|c| KNOWN.contains(&c.to_ascii_lowercase().as_str()))
        .cloned()
        .collect()
}

pub(crate) fn encode_path_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Debug, Deserialize)]
struct MrSearchResponse {
    #[serde(default)]
    hits: Vec<MrSearchHit>,
    #[serde(default)]
    total_hits: u64,
}

#[derive(Debug, Deserialize)]
struct MrSearchHit {
    project_id: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    display_categories: Vec<String>,
    #[serde(default)]
    versions: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct MrProject {
    id: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    project_type: String,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    game_versions: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct MrVersion {
    id: String,
    project_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version_number: String,
    #[serde(default)]
    version_type: String,
    #[serde(default)]
    date_published: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    files: Vec<MrFile>,
    #[serde(default)]
    dependencies: Vec<MrDependency>,
}

#[derive(Debug, Deserialize)]
struct MrFile {
    filename: String,
    url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    hashes: MrFileHashes,
}

#[derive(Debug, Default, Deserialize)]
struct MrFileHashes {
    #[serde(default)]
    sha1: Option<String>,
    #[serde(default)]
    sha512: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MrDependency {
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    version_id: Option<String>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    dependency_type: String,
}
