use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::time::Duration;

use core_types::{AppError, AppResult, TaskNode};
use flate2::read::DeflateDecoder;
use reqwest::StatusCode;
use reqwest::header::RANGE;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use super::super::{CANONICAL_VOXEL_BLOCKS, PNG_MAGIC};
use super::{ALEX_ENTRY, MAX_SINGLE_ENTRY_BYTES, STEVE_ENTRY};

const MAX_FULL_JAR_FALLBACK_BYTES: usize = 36 * 1024 * 1024;

pub(super) fn is_target_entry_name(name: &str) -> bool {
    if name == STEVE_ENTRY || name == ALEX_ENTRY {
        return true;
    }
    let Some(rest) = name.strip_prefix("assets/minecraft/textures/block/") else {
        return false;
    };
    let stem = rest
        .strip_suffix(".png.mcmeta")
        .or_else(|| rest.strip_suffix(".png"));
    let Some(block_id) = stem else {
        return false;
    };
    CANONICAL_VOXEL_BLOCKS
        .iter()
        .any(|(canonical, _)| *canonical == block_id)
}

pub(super) fn has_all_required_entries(entries: &BTreeMap<String, Vec<u8>>) -> bool {
    for &(canonical_id, _) in CANONICAL_VOXEL_BLOCKS {
        let key = format!("assets/minecraft/textures/block/{canonical_id}.png");
        let Some(bytes) = entries.get(&key) else {
            return false;
        };
        if !bytes.starts_with(PNG_MAGIC) {
            return false;
        }
    }
    entries
        .get(STEVE_ENTRY)
        .is_some_and(|b| b.starts_with(PNG_MAGIC))
        && entries
            .get(ALEX_ENTRY)
            .is_some_and(|b| b.starts_with(PNG_MAGIC))
}

pub(crate) fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

pub fn compute_canonical_bundle_sha256(entries: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hasher = Sha256::new();
    for (name, bytes) in entries {
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        hasher.update((bytes.len() as u32).to_le_bytes());
        hasher.update(bytes);
    }
    hex::encode(hasher.finalize())
}

pub(super) fn try_extract_complete_bundle_from_reader<R: Read + std::io::Seek>(
    reader: R,
) -> Option<BTreeMap<String, Vec<u8>>> {
    let mut archive = ZipArchive::new(reader).ok()?;
    let mut map = BTreeMap::new();

    for &(canonical_id, _) in CANONICAL_VOXEL_BLOCKS {
        let png_name = format!("assets/minecraft/textures/block/{canonical_id}.png");
        let bytes = read_archive_entry(&mut archive, &png_name)?;
        if !bytes.starts_with(PNG_MAGIC) {
            return None;
        }
        map.insert(png_name.clone(), bytes);

        let meta_name = format!("{png_name}.mcmeta");
        if let Some(meta_bytes) = read_archive_entry(&mut archive, &meta_name) {
            map.insert(meta_name, meta_bytes);
        }
    }

    for skin_entry in [STEVE_ENTRY, ALEX_ENTRY] {
        let bytes = read_archive_entry(&mut archive, skin_entry)?;
        if !bytes.starts_with(PNG_MAGIC) {
            return None;
        }
        map.insert(skin_entry.to_string(), bytes);
    }
    Some(map)
}

fn read_archive_entry<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(name).ok()?;
    if entry.size() == 0 || (entry.size() as usize) > MAX_SINGLE_ENTRY_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry
        .by_ref()
        .take((MAX_SINGLE_ENTRY_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() <= MAX_SINGLE_ENTRY_BYTES).then_some(buf)
}

struct CdEntryRecord {
    name: String,
    method: u16,
    crc32: u32,
    comp_size: usize,
    uncomp_size: usize,
    local_offset: u64,
}

fn parse_cd_slice(cd_bytes: &[u8]) -> AppResult<Vec<CdEntryRecord>> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    while pos + 46 <= cd_bytes.len() {
        let sig = u32::from_le_bytes(cd_bytes[pos..pos + 4].try_into().unwrap());
        if sig != 0x0201_4B50 {
            break;
        }
        let method = u16::from_le_bytes(cd_bytes[pos + 10..pos + 12].try_into().unwrap());
        let crc32 = u32::from_le_bytes(cd_bytes[pos + 16..pos + 20].try_into().unwrap());
        let comp_size =
            u32::from_le_bytes(cd_bytes[pos + 20..pos + 24].try_into().unwrap()) as usize;
        let uncomp_size =
            u32::from_le_bytes(cd_bytes[pos + 24..pos + 28].try_into().unwrap()) as usize;
        let name_len =
            u16::from_le_bytes(cd_bytes[pos + 28..pos + 30].try_into().unwrap()) as usize;
        let extra_len =
            u16::from_le_bytes(cd_bytes[pos + 30..pos + 32].try_into().unwrap()) as usize;
        let comment_len =
            u16::from_le_bytes(cd_bytes[pos + 32..pos + 34].try_into().unwrap()) as usize;
        let local_offset = u64::from(u32::from_le_bytes(
            cd_bytes[pos + 42..pos + 46].try_into().unwrap(),
        ));

        let rec_end = pos + 46 + name_len + extra_len + comment_len;
        if rec_end > cd_bytes.len() {
            return Err(AppError::Validation("ZIP 中央目录切片边界截断".to_string()));
        }
        if let Ok(name) = std::str::from_utf8(&cd_bytes[pos + 46..pos + 46 + name_len])
            && is_target_entry_name(name)
        {
            if comp_size > MAX_SINGLE_ENTRY_BYTES || uncomp_size > MAX_SINGLE_ENTRY_BYTES {
                return Err(AppError::Validation(format!(
                    "贴图条目尺寸超出安全上限: {name}"
                )));
            }
            out.push(CdEntryRecord {
                name: name.to_string(),
                method,
                crc32,
                comp_size,
                uncomp_size,
                local_offset,
            });
        }
        pos = rec_end;
    }
    Ok(out)
}

fn extract_entries_from_data_slice(
    records: &[CdEntryRecord],
    data_slice: &[u8],
    data_base_offset: u64,
) -> AppResult<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    for rec in records {
        if rec.local_offset < data_base_offset {
            return Err(AppError::Validation(format!(
                "条目偏移低于切片起点: {}",
                rec.name
            )));
        }
        let rel = (rec.local_offset - data_base_offset) as usize;
        if rel + 30 > data_slice.len() {
            return Err(AppError::Validation(format!(
                "本地文件头超出数据切片: {}",
                rec.name
            )));
        }
        let lfh_sig = u32::from_le_bytes(data_slice[rel..rel + 4].try_into().unwrap());
        if lfh_sig != 0x0403_4B50 {
            return Err(AppError::Validation(format!(
                "本地文件头签名非法: {}",
                rec.name
            )));
        }
        let lfh_name_len =
            u16::from_le_bytes(data_slice[rel + 26..rel + 28].try_into().unwrap()) as usize;
        let lfh_extra_len =
            u16::from_le_bytes(data_slice[rel + 28..rel + 30].try_into().unwrap()) as usize;
        let payload_start = rel + 30 + lfh_name_len + lfh_extra_len;
        let payload_end = payload_start.saturating_add(rec.comp_size);
        if payload_end > data_slice.len() {
            return Err(AppError::Validation(format!(
                "压缩载荷超出数据切片边界: {}",
                rec.name
            )));
        }
        let comp_payload = &data_slice[payload_start..payload_end];
        let raw = match rec.method {
            0 => comp_payload.to_vec(),
            8 => {
                let mut decoder = DeflateDecoder::new(comp_payload);
                let mut buf = Vec::with_capacity(rec.uncomp_size);
                decoder
                    .by_ref()
                    .take((MAX_SINGLE_ENTRY_BYTES + 1) as u64)
                    .read_to_end(&mut buf)
                    .map_err(|e| {
                        AppError::Validation(format!("解压贴图 {} 失败: {e}", rec.name))
                    })?;
                buf
            }
            other => {
                return Err(AppError::Validation(format!(
                    "不支持的 ZIP 压缩算法 {other}: {}",
                    rec.name
                )));
            }
        };

        if raw.len() != rec.uncomp_size {
            return Err(AppError::Validation(format!(
                "贴图解压长度不匹配: {}",
                rec.name
            )));
        }
        if crc32_ieee(&raw) != rec.crc32 {
            return Err(AppError::Validation(format!(
                "贴图 CRC-32 校验失败: {}",
                rec.name
            )));
        }
        if rec.name.ends_with(".png") && !raw.starts_with(PNG_MAGIC) {
            return Err(AppError::Validation(format!(
                "贴图 PNG 头签名非法: {}",
                rec.name
            )));
        }
        out.insert(rec.name.clone(), raw);
    }
    Ok(out)
}

async fn read_response_stream_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
    task_node: Option<&TaskNode>,
    reported_so_far: &mut u64,
) -> AppResult<Vec<u8>> {
    let mut buf = Vec::new();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(12), resp.chunk())
        .await
        .map_err(|_| AppError::Network {
            context: "下载官方界面材质".to_string(),
            detail: "网络流读取超时".to_string(),
        })?
        .map_err(|e| AppError::Network {
            context: "下载官方界面材质".to_string(),
            detail: e.to_string(),
        })?
    {
        if buf.len() + chunk.len() > max_bytes {
            return Err(AppError::Validation("响应体积超过安全上限".to_string()));
        }
        buf.extend_from_slice(&chunk);
        let len = chunk.len() as u64;
        *reported_so_far += len;
        if let Some(node) = task_node {
            node.add_bytes(len);
        }
    }
    Ok(buf)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn fetch_bundle_from_candidates(
    client: &reqwest::Client,
    urls: &[&str],
    cd_range: (u64, u64),
    data_range: (u64, u64),
    expected_bundle_sha256: Option<&str>,
    expected_full_sha1: Option<&str>,
    task_node: Option<&TaskNode>,
) -> AppResult<BTreeMap<String, Vec<u8>>> {
    let expected_cd_len = (cd_range.1 - cd_range.0 + 1) as usize;
    let expected_data_len = (data_range.1 - data_range.0 + 1) as usize;
    let mut last_err: Option<AppError> = None;

    for &url in urls {
        let mut reported_bytes = 0u64;
        let attempt: AppResult<BTreeMap<String, Vec<u8>>> = async {
            let cd_header = format!("bytes={}-{}", cd_range.0, cd_range.1);
            let resp1 = tokio::time::timeout(
                Duration::from_secs(10),
                client.get(url).header(RANGE, cd_header).send(),
            )
            .await
            .map_err(|_| AppError::Internal(format!("连接材质源超时: {url}")))?
            .map_err(|e| AppError::Internal(format!("请求材质源失败 ({url}): {e}")))?;

            let entries = if resp1.status() == StatusCode::PARTIAL_CONTENT {
                let cd_bytes = read_response_stream_bounded(
                    resp1,
                    expected_cd_len + 64,
                    task_node,
                    &mut reported_bytes,
                )
                .await?;
                if cd_bytes.len() != expected_cd_len {
                    return Err(AppError::Validation(format!(
                        "中央目录切片长度异常: {} != {}",
                        cd_bytes.len(),
                        expected_cd_len
                    )));
                }
                let records = parse_cd_slice(&cd_bytes)?;

                let data_header = format!("bytes={}-{}", data_range.0, data_range.1);
                let resp2 = tokio::time::timeout(
                    Duration::from_secs(12),
                    client.get(url).header(RANGE, data_header).send(),
                )
                .await
                .map_err(|_| AppError::Internal(format!("拉取材质数据切片超时: {url}")))?
                .map_err(|e| AppError::Internal(format!("请求材质数据切片失败 ({url}): {e}")))?;

                if resp2.status() != StatusCode::PARTIAL_CONTENT {
                    return Err(AppError::Internal(format!(
                        "材质数据切片未返回 206 ({})",
                        resp2.status()
                    )));
                }
                let data_bytes = read_response_stream_bounded(
                    resp2,
                    expected_data_len + 64,
                    task_node,
                    &mut reported_bytes,
                )
                .await?;
                if data_bytes.len() != expected_data_len {
                    return Err(AppError::Validation(format!(
                        "材质数据切片长度异常: {} != {}",
                        data_bytes.len(),
                        expected_data_len
                    )));
                }
                extract_entries_from_data_slice(&records, &data_bytes, data_range.0)?
            } else if resp1.status() == StatusCode::OK {
                if let Some(node) = task_node {
                    node.add_total_bytes(28_335_587);
                }
                let full_bytes = read_response_stream_bounded(
                    resp1,
                    MAX_FULL_JAR_FALLBACK_BYTES,
                    task_node,
                    &mut reported_bytes,
                )
                .await?;
                if let Some(exp_sha1) = expected_full_sha1 {
                    let mut sha1 = Sha1::new();
                    sha1.update(&full_bytes);
                    let got = hex::encode(sha1.finalize());
                    if !got.eq_ignore_ascii_case(exp_sha1) {
                        return Err(AppError::Validation(format!(
                            "整包 SHA-1 校验失败: {got} != {exp_sha1}"
                        )));
                    }
                }
                try_extract_complete_bundle_from_reader(Cursor::new(full_bytes)).ok_or_else(
                    || AppError::Validation("整包回退中未找到完整官方贴图".to_string()),
                )?
            } else {
                return Err(AppError::Internal(format!(
                    "材质源返回 HTTP {}",
                    resp1.status()
                )));
            };

            if !has_all_required_entries(&entries) {
                return Err(AppError::Validation(
                    "提取出的官方贴图数量不完整".to_string(),
                ));
            }
            if let Some(exp_sha256) = expected_bundle_sha256 {
                let actual = compute_canonical_bundle_sha256(&entries);
                if !actual.eq_ignore_ascii_case(exp_sha256) {
                    return Err(AppError::Validation(format!(
                        "官方材质包 SHA-256 指纹不匹配: {actual}"
                    )));
                }
            }
            Ok(entries)
        }
        .await;

        match attempt {
            Ok(bundle) => return Ok(bundle),
            Err(err) => {
                if let Some(node) = task_node {
                    node.rollback_bytes(reported_bytes);
                }
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| AppError::Internal("无可用官方材质下载源".to_string())))
}
