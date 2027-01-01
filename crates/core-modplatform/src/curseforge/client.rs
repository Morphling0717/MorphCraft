use std::collections::HashMap;
use std::time::Duration;

use core_net::{
    CandidateUrl, NetClient, RequestHeader, UpstreamPool, build_curseforge_api_candidates,
};
use core_types::{AppError, AppResult};
use futures_util::stream::{self, StreamExt};
use serde::Serialize;
use url::Url;

use crate::models::{PlatformProjectSummaryDto, PlatformVersionDto, ResourceKind, SearchSortOrder};

use super::mapper::{
    CfFileRaw, CfFingerprintResult, CfListData, CfModRaw, CfSearchResponse, CfSingleData,
    cf_file_detail_to_version_dto, cf_file_raw_to_detail, cf_mod_to_detail, cf_mod_to_summary_dto,
    loader_to_cf_enum,
};

pub(super) const MINECRAFT_GAME_ID: u32 = 432;
const PLATFORM_TIMEOUT: Duration = Duration::from_secs(12);
const PLATFORM_BATCH_TIMEOUT: Duration = Duration::from_secs(25);
const FINGERPRINT_CHUNK_SIZE: usize = 60;

#[derive(Clone)]
pub struct CurseForgeClient<'a> {
    net: &'a NetClient,
    api_key: Option<String>,
    api_base_override: Option<String>,
    dual_bases_override: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct CfModDetail {
    pub id: u64,
    pub class_id: Option<u32>,
    pub name: String,
    pub slug: String,
    pub summary: String,
    pub author: String,
    pub website_url: Option<String>,
    pub icon_url: Option<String>,
    pub downloads: u64,
}

#[derive(Debug, Clone)]
pub struct CfFileDetail {
    pub id: u64,
    pub mod_id: u64,
    pub display_name: String,
    pub file_name: String,
    pub release_type: u32,
    pub file_date: String,
    pub file_length: u64,
    pub download_url: Option<String>,
    pub download_count: u64,
    pub game_versions: Vec<String>,
    pub sha1: Option<String>,
    pub md5: Option<String>,
    pub murmur2: Option<u32>,
    pub dependencies: Vec<(u64, u32)>,
}

impl<'a> CurseForgeClient<'a> {
    pub fn new(net: &'a NetClient, api_key: Option<String>) -> Self {
        Self {
            net,
            api_key: api_key
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            api_base_override: None,
            dual_bases_override: None,
        }
    }

    pub fn with_base_url(
        net: &'a NetClient,
        base_url: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        Self {
            net,
            api_key: api_key
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            api_base_override: Some(base_url.into().trim_end_matches('/').to_string()),
            dual_bases_override: None,
        }
    }

    pub(crate) fn cache_scope(&self) -> String {
        if let Some((mcim, off)) = &self.dual_bases_override {
            format!("dual:{mcim}|{off}")
        } else if let Some(base) = &self.api_base_override {
            format!("base:{base}")
        } else {
            format!(
                "prod:{:?}:k{}",
                self.net.mirror_preference(),
                u8::from(self.api_key.is_some())
            )
        }
    }

    /// Creates a client routing `[MCIM, Official]` to explicit base URLs (preserving `official_only`
    /// `x-api-key` secret isolation on `UpstreamPool::Official` during deterministic chaos tests).
    pub fn with_dual_bases(
        net: &'a NetClient,
        mcim_base: impl Into<String>,
        official_base: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        Self {
            net,
            api_key: api_key
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            api_base_override: None,
            dual_bases_override: Some((
                mcim_base.into().trim_end_matches('/').to_string(),
                official_base.into().trim_end_matches('/').to_string(),
            )),
        }
    }

    fn build_candidates(&self, path_and_query: &str) -> Vec<CandidateUrl> {
        if let Some((mcim, official)) = &self.dual_bases_override {
            let mut out = vec![CandidateUrl {
                url: format!("{mcim}{path_and_query}"),
                pool: UpstreamPool::Mcim,
            }];
            if self.api_key.is_some() {
                out.push(CandidateUrl {
                    url: format!("{official}{path_and_query}"),
                    pool: UpstreamPool::Official,
                });
            }
            return out;
        }
        if let Some(base) = &self.api_base_override {
            return vec![CandidateUrl {
                url: format!("{base}{path_and_query}"),
                pool: UpstreamPool::Official,
            }];
        }
        build_curseforge_api_candidates(
            path_and_query,
            self.api_key.is_some(),
            self.net.mirror_preference(),
        )
    }

    fn build_headers(&self) -> Vec<RequestHeader> {
        let mut headers = vec![RequestHeader::always("Accept", "application/json")];
        if let Some(key) = &self.api_key {
            headers.push(RequestHeader::official_only("x-api-key", key.clone()));
        }
        headers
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
        let mut url = Url::parse("https://api.curseforge.com/v1/mods/search")
            .map_err(|e| AppError::Internal(format!("构造 CurseForge 搜索 URL 失败: {e}")))?;

        let sort_field = match sort {
            SearchSortOrder::Relevance => "1",
            SearchSortOrder::Downloads => "6",
            SearchSortOrder::Updated => "3",
            SearchSortOrder::Newest => "11",
        };
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("gameId", &MINECRAFT_GAME_ID.to_string());
            pairs.append_pair("classId", &kind.curseforge_class_id().to_string());
            if !query.trim().is_empty() {
                pairs.append_pair("searchFilter", query.trim());
            }
            if let Some(mc) = mc_version.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("gameVersion", mc);
            }
            if matches!(kind, ResourceKind::Mod | ResourceKind::Modpack) {
                let codes: Vec<u32> = loaders
                    .iter()
                    .filter_map(|l| loader_to_cf_enum(l))
                    .collect();
                if codes.len() == 1 {
                    pairs.append_pair("modLoaderType", &codes[0].to_string());
                } else if codes.len() > 1 {
                    let arr = format!(
                        "[{}]",
                        codes
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(",")
                    );
                    pairs.append_pair("modLoaderTypes", &arr);
                }
            }
            pairs.append_pair("sortField", sort_field);
            pairs.append_pair("sortOrder", "desc");
            pairs.append_pair("index", &offset.to_string());
            pairs.append_pair("pageSize", &limit.clamp(1, 50).to_string());
        }

        let path_and_query = format!("/v1/mods/search?{}", url.query().unwrap_or_default());
        let candidates = self.build_candidates(&path_and_query);
        let headers = self.build_headers();
        let resp: CfSearchResponse = self
            .net
            .fetch_json_with_headers(&candidates, &headers, PLATFORM_TIMEOUT)
            .await?;

        let pref = self.net.mirror_preference();
        let items = resp
            .data
            .into_iter()
            .map(|m| cf_mod_to_summary_dto(m, pref))
            .collect();
        let total = resp
            .pagination
            .map(|p| p.total_count.min(u32::MAX as u64) as u32)
            .unwrap_or(0);
        Ok((items, total))
    }

    pub async fn get_mod(&self, mod_id: u64) -> AppResult<CfModDetail> {
        let candidates = self.build_candidates(&format!("/v1/mods/{mod_id}"));
        let headers = self.build_headers();
        let resp: CfSingleData<CfModRaw> = self
            .net
            .fetch_json_with_headers(&candidates, &headers, PLATFORM_TIMEOUT)
            .await?;
        Ok(cf_mod_to_detail(resp.data, self.net.mirror_preference()))
    }

    pub async fn get_mods_batch(&self, mod_ids: &[u64]) -> AppResult<Vec<CfModDetail>> {
        if mod_ids.is_empty() {
            return Ok(Vec::new());
        }
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            mod_ids: &'a [u64],
            filter_pc_only: bool,
        }
        let candidates = self.build_candidates("/v1/mods");
        let headers = self.build_headers();
        let pref = self.net.mirror_preference();
        let chunks: Vec<Vec<u64>> = mod_ids.chunks(40).map(|c| c.to_vec()).collect();
        let results: Vec<AppResult<Vec<CfModDetail>>> = stream::iter(chunks)
            .map(|chunk| {
                let candidates = candidates.clone();
                let headers = headers.clone();
                let net = self.net;
                async move {
                    match net
                        .post_json_candidates::<_, CfListData<CfModRaw>>(
                            &candidates,
                            &Body {
                                mod_ids: &chunk,
                                filter_pc_only: true,
                            },
                            &headers,
                            PLATFORM_BATCH_TIMEOUT,
                        )
                        .await
                    {
                        Ok(resp) => Ok(resp
                            .data
                            .into_iter()
                            .map(|m| cf_mod_to_detail(m, pref))
                            .collect()),
                        Err(_) if chunk.len() > 12 => {
                            let mut sub_out = Vec::with_capacity(chunk.len());
                            for sub in chunk.chunks(12) {
                                let resp: CfListData<CfModRaw> = net
                                    .post_json_candidates(
                                        &candidates,
                                        &Body {
                                            mod_ids: sub,
                                            filter_pc_only: true,
                                        },
                                        &headers,
                                        PLATFORM_BATCH_TIMEOUT,
                                    )
                                    .await?;
                                sub_out.extend(
                                    resp.data.into_iter().map(|m| cf_mod_to_detail(m, pref)),
                                );
                            }
                            Ok(sub_out)
                        }
                        Err(err) => Err(err),
                    }
                }
            })
            .buffer_unordered(6)
            .collect()
            .await;

        let mut out = Vec::with_capacity(mod_ids.len());
        for res in results {
            out.extend(res?);
        }
        Ok(out)
    }

    pub async fn get_mod_files(
        &self,
        mod_id: u64,
        mc_version: Option<&str>,
        loaders: &[String],
    ) -> AppResult<Vec<PlatformVersionDto>> {
        let loader_queries: Vec<(Option<String>, Option<u32>)> = {
            let valid: Vec<(String, u32)> = loaders
                .iter()
                .filter_map(|l| loader_to_cf_enum(l).map(|code| (l.to_ascii_lowercase(), code)))
                .collect();
            if valid.is_empty() {
                vec![(None, None)]
            } else {
                valid
                    .into_iter()
                    .map(|(name, code)| (Some(name), Some(code)))
                    .collect()
            }
        };

        let headers = self.build_headers();
        let mc_owned = mc_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let batch_results: Vec<AppResult<Vec<PlatformVersionDto>>> = stream::iter(loader_queries)
            .map(|(loader_name, loader_code)| {
                let mc_owned = mc_owned.clone();
                let headers = headers.clone();
                async move {
                    let mut url = Url::parse(&format!(
                        "https://api.curseforge.com/v1/mods/{mod_id}/files"
                    ))
                    .map_err(|e| {
                        AppError::Internal(format!("构造 CurseForge 文件列表 URL 失败: {e}"))
                    })?;
                    {
                        let mut pairs = url.query_pairs_mut();
                        if let Some(mc) = mc_owned.as_deref() {
                            pairs.append_pair("gameVersion", mc);
                        }
                        if let Some(code) = loader_code {
                            pairs.append_pair("modLoaderType", &code.to_string());
                        }
                        pairs.append_pair("pageSize", "50");
                    }
                    let path_and_query = format!(
                        "/v1/mods/{mod_id}/files?{}",
                        url.query().unwrap_or_default()
                    );
                    let candidates = self.build_candidates(&path_and_query);
                    let resp: CfListData<CfFileRaw> = self
                        .net
                        .fetch_json_with_headers(&candidates, &headers, PLATFORM_TIMEOUT)
                        .await?;
                    let mut list: Vec<PlatformVersionDto> = resp
                        .data
                        .into_iter()
                        .map(cf_file_raw_to_detail)
                        .map(cf_file_detail_to_version_dto)
                        .collect();
                    if let Some(ldr) = loader_name {
                        for v in &mut list {
                            if !v.loaders.iter().any(|l| l.eq_ignore_ascii_case(&ldr)) {
                                v.loaders.push(ldr.clone());
                            }
                        }
                    }
                    Ok(list)
                }
            })
            .buffer_unordered(4)
            .collect()
            .await;

        let mut by_id: HashMap<String, PlatformVersionDto> = HashMap::new();
        for res in batch_results {
            for mut v in res? {
                if let Some(existing) = by_id.get_mut(&v.version_id) {
                    for l in v.loaders.drain(..) {
                        if !existing.loaders.iter().any(|e| e.eq_ignore_ascii_case(&l)) {
                            existing.loaders.push(l);
                        }
                    }
                } else {
                    by_id.insert(v.version_id.clone(), v);
                }
            }
        }

        let mut versions: Vec<PlatformVersionDto> = by_id.into_values().collect();
        versions.sort_by(|a, b| b.published_at.cmp(&a.published_at));
        Ok(versions)
    }

    pub async fn get_file(&self, mod_id: u64, file_id: u64) -> AppResult<CfFileDetail> {
        let candidates = self.build_candidates(&format!("/v1/mods/{mod_id}/files/{file_id}"));
        let headers = self.build_headers();
        let resp: CfSingleData<CfFileRaw> = self
            .net
            .fetch_json_with_headers(&candidates, &headers, PLATFORM_TIMEOUT)
            .await?;
        Ok(cf_file_raw_to_detail(resp.data))
    }

    pub async fn get_files_batch(&self, file_ids: &[u64]) -> AppResult<Vec<CfFileDetail>> {
        self.get_files_batch_with_progress(file_ids, |_, _| {})
            .await
    }

    pub async fn get_files_batch_with_progress<F>(
        &self,
        file_ids: &[u64],
        on_progress: F,
    ) -> AppResult<Vec<CfFileDetail>>
    where
        F: Fn(usize, usize) + Send + Sync,
    {
        if file_ids.is_empty() {
            return Ok(Vec::new());
        }
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            file_ids: &'a [u64],
        }
        let candidates = self.build_candidates("/v1/mods/files");
        let headers = self.build_headers();
        let total = file_ids.len();
        let resolved_count = std::sync::atomic::AtomicUsize::new(0);
        let on_progress_ref = &on_progress;
        let resolved_ref = &resolved_count;
        let chunks: Vec<Vec<u64>> = file_ids.chunks(40).map(|c| c.to_vec()).collect();
        let results: Vec<AppResult<Vec<CfFileDetail>>> = stream::iter(chunks)
            .map(|chunk| {
                let candidates = candidates.clone();
                let headers = headers.clone();
                let net = self.net;
                async move {
                    let chunk_len = chunk.len();
                    let res = match net
                        .post_json_candidates::<_, CfListData<CfFileRaw>>(
                            &candidates,
                            &Body { file_ids: &chunk },
                            &headers,
                            PLATFORM_BATCH_TIMEOUT,
                        )
                        .await
                    {
                        Ok(resp) => Ok(resp.data.into_iter().map(cf_file_raw_to_detail).collect()),
                        Err(_) if chunk.len() > 12 => {
                            let mut sub_out = Vec::with_capacity(chunk.len());
                            for sub in chunk.chunks(12) {
                                let resp: CfListData<CfFileRaw> = net
                                    .post_json_candidates(
                                        &candidates,
                                        &Body { file_ids: sub },
                                        &headers,
                                        PLATFORM_BATCH_TIMEOUT,
                                    )
                                    .await?;
                                sub_out.extend(resp.data.into_iter().map(cf_file_raw_to_detail));
                            }
                            Ok(sub_out)
                        }
                        Err(err) => Err(err),
                    };
                    if res.is_ok() {
                        let done = resolved_ref
                            .fetch_add(chunk_len, std::sync::atomic::Ordering::Relaxed)
                            + chunk_len;
                        on_progress_ref(done.min(total), total);
                    }
                    res
                }
            })
            .buffer_unordered(6)
            .collect()
            .await;

        let mut out = Vec::with_capacity(file_ids.len());
        for res in results {
            out.extend(res?);
        }
        Ok(out)
    }

    /// Queries CurseForge `/v1/fingerprints/{gameId}` in bounded 60-item batches so mega-modpacks
    /// (> 700 files) never exceed MCIM/TencentEdgeOne gateway body or origin timeouts.
    pub async fn lookup_fingerprints(&self, fingerprints: &[u32]) -> AppResult<Vec<CfFileDetail>> {
        if fingerprints.is_empty() {
            return Ok(Vec::new());
        }
        #[derive(Serialize)]
        struct Body<'a> {
            fingerprints: &'a [u32],
        }
        let candidates = self.build_candidates(&format!("/v1/fingerprints/{MINECRAFT_GAME_ID}"));
        let headers = self.build_headers();
        let chunks: Vec<Vec<u32>> = fingerprints
            .chunks(FINGERPRINT_CHUNK_SIZE)
            .map(|c| c.to_vec())
            .collect();

        let results: Vec<AppResult<Vec<CfFileDetail>>> = stream::iter(chunks)
            .map(|chunk| {
                let candidates = candidates.clone();
                let headers = headers.clone();
                let net = self.net;
                async move {
                    let resp: CfSingleData<CfFingerprintResult> = net
                        .post_json_candidates(
                            &candidates,
                            &Body {
                                fingerprints: &chunk,
                            },
                            &headers,
                            PLATFORM_BATCH_TIMEOUT,
                        )
                        .await?;
                    Ok(resp
                        .data
                        .exact_matches
                        .into_iter()
                        .map(|m| cf_file_raw_to_detail(m.file))
                        .collect())
                }
            })
            .buffer_unordered(4)
            .collect()
            .await;

        let mut out = Vec::with_capacity(fingerprints.len());
        for res in results {
            out.extend(res?);
        }
        Ok(out)
    }
}
