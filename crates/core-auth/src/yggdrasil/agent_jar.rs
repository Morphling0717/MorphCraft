use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use core_net::{
    CandidateUrl, DownloadRequest, ExpectedHash, MirrorPreference, NetClient, UpstreamPool,
};
use core_types::{AppError, AppResult};
use serde::Deserialize;
use tracing::{info, warn};

pub use super::springboard::*;

const AUTHLIB_INJECTOR_BMCLAPI_LATEST: &str =
    "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/artifact/latest.json";
const AUTHLIB_INJECTOR_OFFICIAL_LATEST: &str =
    "https://authlib-injector.yushi.moe/artifact/latest.json";

#[derive(Debug, Deserialize)]
struct AuthlibArtifactLatest {
    version: String,
    download_url: String,
    checksums: Option<AuthlibChecksums>,
}

#[derive(Debug, Deserialize)]
struct AuthlibChecksums {
    sha256: Option<String>,
}

/// Builds `latest.json` metadata candidates honoring `MirrorPreference::OfficialOnly`.
pub fn build_authlib_injector_metadata_candidates(
    mirror_pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    match mirror_pref {
        MirrorPreference::OfficialOnly => vec![CandidateUrl {
            url: AUTHLIB_INJECTOR_OFFICIAL_LATEST.to_string(),
            pool: UpstreamPool::Official,
        }],
        MirrorPreference::SmartDomestic => vec![
            CandidateUrl {
                url: AUTHLIB_INJECTOR_BMCLAPI_LATEST.to_string(),
                pool: UpstreamPool::Bmclapi,
            },
            CandidateUrl {
                url: AUTHLIB_INJECTOR_OFFICIAL_LATEST.to_string(),
                pool: UpstreamPool::Official,
            },
        ],
    }
}

/// Builds `[Bmclapi, Official]` candidates preserving the `/artifact/<build_number>/...` path segment.
pub fn build_authlib_injector_download_candidates(raw_download_url: &str) -> Vec<CandidateUrl> {
    build_authlib_injector_download_candidates_with_pref(
        raw_download_url,
        MirrorPreference::SmartDomestic,
    )
}

/// Builds `authlib-injector` JAR download candidates honoring `MirrorPreference::OfficialOnly`
/// (omitting `bmclapi2.bangbang93.com` completely when `OfficialOnly` is selected).
pub fn build_authlib_injector_download_candidates_with_pref(
    raw_download_url: &str,
    mirror_pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    const OFFICIAL_PREFIX: &str = "https://authlib-injector.yushi.moe/";
    const BMCL_PREFIX: &str = "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/";

    if mirror_pref == MirrorPreference::OfficialOnly {
        let official_url = if let Some(rel) = raw_download_url.strip_prefix(BMCL_PREFIX) {
            format!("{OFFICIAL_PREFIX}{rel}")
        } else {
            raw_download_url.to_string()
        };
        return vec![CandidateUrl {
            url: official_url,
            pool: UpstreamPool::Official,
        }];
    }

    let mut out = Vec::with_capacity(2);
    if let Some(rel) = raw_download_url.strip_prefix(BMCL_PREFIX) {
        out.push(CandidateUrl {
            url: raw_download_url.to_string(),
            pool: UpstreamPool::Bmclapi,
        });
        out.push(CandidateUrl {
            url: format!("{OFFICIAL_PREFIX}{rel}"),
            pool: UpstreamPool::Official,
        });
    } else if let Some(rel) = raw_download_url.strip_prefix(OFFICIAL_PREFIX) {
        out.push(CandidateUrl {
            url: format!("{BMCL_PREFIX}{rel}"),
            pool: UpstreamPool::Bmclapi,
        });
        out.push(CandidateUrl {
            url: raw_download_url.to_string(),
            pool: UpstreamPool::Official,
        });
    } else {
        out.push(CandidateUrl {
            url: raw_download_url.to_string(),
            pool: UpstreamPool::Official,
        });
    }
    out
}

/// Ensures versioned `authlib-injector-<ver>.jar` exists under `store/libraries/cn/yushi/authlib-injector/`
/// (versioned path avoids Windows `os error 32` file locks when dual-launching).
pub async fn ensure_authlib_injector_jar(
    net: &NetClient,
    store_libraries_dir: &Path,
) -> AppResult<PathBuf> {
    let dir = store_libraries_dir
        .join("cn")
        .join("yushi")
        .join("authlib-injector");
    fs::create_dir_all(&dir).map_err(|e| AppError::io("创建 authlib-injector 目录", e))?;

    let pref = net.mirror_preference();
    let candidates = build_authlib_injector_metadata_candidates(pref);

    match net
        .fetch_json_candidates::<AuthlibArtifactLatest, _>(
            &candidates,
            std::sync::Arc::new(|_: &AuthlibArtifactLatest| core_net::MetadataVerdict::Accept),
        )
        .await
    {
        Ok(latest) => {
            let safe_ver = latest.version.trim();
            if safe_ver.is_empty()
                || safe_ver.len() > 64
                || !safe_ver
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            {
                return Err(AppError::Validation(format!(
                    "authlib-injector 元数据版本号包含非法字符: {}",
                    latest.version
                )));
            }
            let jar_name = format!("authlib-injector-{safe_ver}.jar");
            let dst = dir.join(&jar_name);

            let sha256_hex = latest
                .checksums
                .and_then(|c| c.sha256)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| {
                    AppError::Validation(
                        "authlib-injector 元数据缺少合法 SHA-256 校验值，已拒绝下载未知执行体"
                            .to_string(),
                    )
                })?;

            let raw_dl = latest.download_url.trim();
            if !core_net::is_safe_public_https_url(raw_dl) {
                return Err(AppError::Validation(format!(
                    "authlib-injector 下载地址未通过 HTTPS 安全校验: {raw_dl}"
                )));
            }

            let dl_candidates = build_authlib_injector_download_candidates_with_pref(raw_dl, pref);

            let req = DownloadRequest {
                candidates: dl_candidates,
                destination: dst.clone(),
                expected_hash: Some(ExpectedHash::Sha256(sha256_hex)),
                expected_size: None,
                is_long_tail: false,
            };
            net.download_file(&req, None).await?;
            info!(version = %latest.version, path = %dst.display(), "authlib-injector ready");
            Ok(dst)
        }
        Err(err) => {
            // Offline fallback: reuse highest semantic version cached jar in the directory
            if let Some(existing) = find_latest_local_authlib_jar(&dir) {
                warn!(error = %err, fallback = %existing.display(), "Using cached authlib-injector offline");
                return Ok(existing);
            }
            Err(AppError::Internal(format!(
                "无法获取 authlib-injector 组件且本地无缓存: {err}"
            )))
        }
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct AuthlibJarVersionKey {
    segments: Vec<u64>,
    is_stable: bool,
    prerelease: String,
}

fn parse_authlib_jar_version_key(file_name: &str) -> Option<AuthlibJarVersionKey> {
    let raw_ver = file_name
        .strip_prefix("authlib-injector-")?
        .strip_suffix(".jar")?;
    if raw_ver.is_empty() {
        return None;
    }
    let (core, prerelease) = match raw_ver.find(['-', '_']) {
        Some(idx) => (&raw_ver[..idx], Some(&raw_ver[idx + 1..])),
        None => (raw_ver, None),
    };
    let segments: Vec<u64> = core
        .split('.')
        .map(|seg| {
            seg.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect();
    Some(AuthlibJarVersionKey {
        segments,
        is_stable: prerelease.is_none(),
        prerelease: prerelease.unwrap_or("").to_string(),
    })
}

/// Finds the highest semantic version `authlib-injector-<ver>.jar` in `dir`
/// (e.g. `1.2.10` -> `[1, 2, 10] > [1, 2, 5]`, and stable `1.2.6 > 1.2.6-beta.1`).
pub fn find_latest_local_authlib_jar(dir: &Path) -> Option<PathBuf> {
    let mut jars: Vec<(AuthlibJarVersionKey, PathBuf)> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter_map(|p| {
            let name = p.file_name()?.to_str()?;
            let key = parse_authlib_jar_version_key(name)?;
            Some((key, p))
        })
        .collect();
    jars.sort_by(|a, b| a.0.cmp(&b.0));
    jars.pop().map(|(_, path)| path)
}

/// Builds `-javaagent`, `-Dauthlibinjector.side=client`, and zero-jitter `prefetched` Base64 JVM args.
/// Defends against JVM C++ `strchr(tail, '=')` splitting `-javaagent:<jar>=<opt>`, `JarURLConnection` `!`
/// truncation, and Windows ANSI non-ASCII path failures.
pub fn build_authlib_injector_jvm_args(
    jar_path: &Path,
    api_root: &str,
    raw_metadata_json: &str,
) -> AppResult<Vec<String>> {
    let safe_jar = resolve_javaagent_safe_path(jar_path)?;
    let prefetched_b64 = BASE64_STD.encode(raw_metadata_json.as_bytes());
    Ok(vec![
        format!("-javaagent:{}={}", safe_jar.display(), api_root),
        "-Dauthlibinjector.side=client".to_string(),
        format!("-Dauthlibinjector.yggdrasil.prefetched={prefetched_b64}"),
    ])
}
