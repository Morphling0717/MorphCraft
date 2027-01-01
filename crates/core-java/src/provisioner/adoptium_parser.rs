use std::path::PathBuf;

use core_net::{CandidateUrl, DownloadRequest, ExpectedHash, MirrorPreference, UpstreamPool};
use core_types::{AppError, AppResult};

/// Validates and extracts a lowercase 64-character hexadecimal SHA-256 digest from `.sha256.txt`
/// sidecar content or an API checksum field.
pub fn parse_sha256_checksum_file(raw: &str) -> Option<String> {
    let token = raw.split_whitespace().next()?.trim();
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

/// Constructs a verified Tsinghua TUNA JRE/JDK download request, refusing any archive lacking
/// a valid 64-hex SHA-256 checksum.
pub fn build_tuna_download_request(
    tuna_archive_url: String,
    raw_sha256_txt: Option<&str>,
    destination: PathBuf,
) -> AppResult<DownloadRequest> {
    let sha256_hex = raw_sha256_txt
        .and_then(parse_sha256_checksum_file)
        .ok_or_else(|| AppError::Network {
            context: format!("校验清华 TUNA Java 归档摘要 ({tuna_archive_url})"),
            detail: "安全拦截：未能获取合法的 64 位 SHA-256 校验值，已拒绝下载未校验运行时"
                .to_string(),
        })?;

    Ok(DownloadRequest {
        candidates: vec![CandidateUrl {
            url: tuna_archive_url,
            pool: UpstreamPool::JavaMirror,
        }],
        destination,
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex)),
        expected_size: None,
        is_long_tail: false,
    })
}

/// Constructs a verified Adoptium v3 asset download request, refusing any asset lacking a valid
/// 64-hex SHA-256 checksum.
pub fn build_adoptium_asset_download_request(
    package_link: &str,
    package_checksum: &str,
    package_size: u64,
    direct_fallback_url: &str,
    mirror_pref: MirrorPreference,
    destination: PathBuf,
) -> AppResult<DownloadRequest> {
    let trimmed_link = package_link.trim();
    if trimmed_link.is_empty() {
        return Err(AppError::Network {
            context: "解析 Adoptium v3 运行时下载地址".to_string(),
            detail: "安全拦截：Adoptium 元数据缺少有效的归档下载链接".to_string(),
        });
    }
    let sha256_hex =
        parse_sha256_checksum_file(package_checksum).ok_or_else(|| AppError::Network {
            context: format!("校验 Adoptium v3 运行时摘要 ({trimmed_link})"),
            detail: "安全拦截：Adoptium 元数据缺少合法的 64 位 SHA-256 校验值，已拒绝无校验下载"
                .to_string(),
        })?;

    let mut req = DownloadRequest::from_official(
        trimmed_link,
        mirror_pref,
        destination,
        Some(ExpectedHash::Sha256(sha256_hex)),
        (package_size > 0).then_some(package_size),
    );
    if !direct_fallback_url.trim().is_empty() {
        let fallback_cand = CandidateUrl {
            url: direct_fallback_url.to_string(),
            pool: UpstreamPool::Official,
        };
        if mirror_pref == MirrorPreference::OfficialFirst
            && let Some(pos) = req
                .candidates
                .iter()
                .position(|c| c.pool == UpstreamPool::JavaMirror)
        {
            req.candidates.insert(pos, fallback_cand);
        } else {
            req.candidates.push(fallback_cand);
        }
    }
    Ok(req)
}

/// Parses Tsinghua TUNA's `/Adoptium/{major}/{jre|jdk}/{arch}/{os}/` HTML directory listing
/// and returns the highest-version portable archive filename matching `archive_ext` (`zip` or `tar.gz`).
pub fn parse_latest_tuna_adoptium_archive(html: &str, archive_ext: &str) -> Option<String> {
    let suffix = format!(".{archive_ext}");
    let mut candidates: Vec<String> = Vec::new();
    let mut rest = html;

    while let Some(pos) = rest.find("href=\"") {
        rest = &rest[pos + 6..];
        let Some(end) = rest.find('"') else {
            break;
        };
        let raw_href = rest[..end].trim();
        rest = &rest[end + 1..];

        let cleaned = raw_href.strip_prefix("./").unwrap_or(raw_href);
        if cleaned.is_empty()
            || cleaned.contains('/')
            || cleaned.contains('\\')
            || cleaned.contains("..")
            || cleaned.contains('?')
            || cleaned.contains('#')
        {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        if !lower.starts_with("openjdk") || !lower.ends_with(&suffix) {
            continue;
        }
        if lower.contains("debugimage")
            || lower.contains("testimage")
            || lower.contains("static-libs")
            || lower.contains("sources")
        {
            continue;
        }
        candidates.push(cleaned.to_string());
    }

    candidates.sort_by(|a, b| compare_natural_filename(a, b));
    candidates.pop()
}

fn compare_natural_filename(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.as_bytes().iter().peekable();
    let mut ib = b.as_bytes().iter().peekable();
    while let (Some(&ca), Some(&cb)) = (ia.peek(), ib.peek()) {
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let mut na: u64 = 0;
            while let Some(&d) = ia.peek()
                && d.is_ascii_digit()
            {
                na = na.saturating_mul(10).saturating_add((d - b'0') as u64);
                ia.next();
            }
            let mut nb: u64 = 0;
            while let Some(&d) = ib.peek()
                && d.is_ascii_digit()
            {
                nb = nb.saturating_mul(10).saturating_add((d - b'0') as u64);
                ib.next();
            }
            match na.cmp(&nb) {
                std::cmp::Ordering::Equal => continue,
                ord => return ord,
            }
        } else {
            ia.next();
            ib.next();
            match ca.cmp(cb) {
                std::cmp::Ordering::Equal => continue,
                ord => return ord,
            }
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adoptium_asset_request_tags_fallback_official_and_orders_official_first() {
        let gh = "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.5%2B11/OpenJDK21U-jre_x64_windows_hotspot_21.0.5_11.zip";
        let fallback = "https://api.adoptium.net/v3/binary/latest/21/ga/windows/x64/jre/hotspot/normal/eclipse";
        let sha = "c".repeat(64);

        let off_first = build_adoptium_asset_download_request(
            gh,
            &sha,
            1024,
            fallback,
            MirrorPreference::OfficialFirst,
            PathBuf::from("jre.zip"),
        )
        .expect("OfficialFirst request");
        assert_eq!(off_first.candidates.len(), 3);
        assert_eq!(off_first.candidates[0].pool, UpstreamPool::Official);
        assert_eq!(off_first.candidates[1].pool, UpstreamPool::Official);
        assert_eq!(off_first.candidates[1].url, fallback);
        assert_eq!(off_first.candidates[2].pool, UpstreamPool::JavaMirror);

        let smart = build_adoptium_asset_download_request(
            gh,
            &sha,
            1024,
            fallback,
            MirrorPreference::SmartDomestic,
            PathBuf::from("jre.zip"),
        )
        .expect("SmartDomestic request");
        assert_eq!(smart.candidates.len(), 3);
        assert_eq!(smart.candidates[0].pool, UpstreamPool::JavaMirror);
        assert_eq!(smart.candidates[1].pool, UpstreamPool::Official);
        assert_eq!(smart.candidates[2].pool, UpstreamPool::Official);
        assert_eq!(smart.candidates[2].url, fallback);

        let off_only = build_adoptium_asset_download_request(
            gh,
            &sha,
            1024,
            fallback,
            MirrorPreference::OfficialOnly,
            PathBuf::from("jre.zip"),
        )
        .expect("OfficialOnly request");
        assert_eq!(off_only.candidates.len(), 2);
        assert!(
            off_only
                .candidates
                .iter()
                .all(|c| c.pool == UpstreamPool::Official)
        );
    }
}
