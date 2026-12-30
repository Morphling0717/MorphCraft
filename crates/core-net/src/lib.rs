//! `core-net`: Domestic multi-source mirror racing, BMCLAPI/MCIM URL rewriting,
//! AIMD polite throttling, stall-aware failover, and streaming hash verification.

pub mod breaker;
pub mod downloader;
pub mod mirror;
pub mod proxy;
pub mod stall_reader;

pub use breaker::{PoolGateManager, PoolHealthSnapshot};
pub use downloader::{
    DownloadRequest, ExpectedHash, IN_MEMORY_FAST_PATH_MAX_BYTES, MAX_METADATA_RESPONSE_BYTES,
    MAX_UNBOUNDED_DOWNLOAD_BYTES, MetadataVerdict, NetClient, RequestHeader, read_bounded_bytes,
    verify_file_matches, verify_file_sha1, verify_file_sha256, verify_file_sha512,
};
pub use mirror::{
    ALIYUN_MAVEN_MIRROR, BMCLAPI_ROOT, CandidateUrl, HMCL_META_MIRROR_ROOT, MCIM_ROOT,
    MirrorPreference, NEOFORGE_FORGECDN_ROOT, TENCENT_MAVEN_MIRROR, TUNA_ADOPTIUM_MIRROR,
    UpstreamPool, bmclapi_forge_lookup_mc, bmclapi_optifine_mc_version, build_candidate_urls,
    build_curseforge_api_candidates, build_forge_installer_candidates,
    build_neoforge_installer_candidates, build_optifine_installer_candidates,
    build_optifine_installer_candidates_with_pref, is_dns_resolved_ip_safe,
    is_lan_permitted_dns_ip_safe, is_public_ip, is_safe_public_https_url, is_safe_redirect_hop,
    prepend_mcim_candidates_for_urls, rewrite_icon_url_for_mirror,
    try_recover_official_url_from_bmclapi, try_rewrite_adoptium_github_to_tuna,
};
pub use proxy::{HttpClientPair, MORPHCRAFT_USER_AGENT, ensure_rustls_ring_provider};
pub use stall_reader::{GlobalBandwidthTracker, StallGuard};
