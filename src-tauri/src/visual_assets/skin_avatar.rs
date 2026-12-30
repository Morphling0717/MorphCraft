use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use core_db::AccountRow;
use core_net::NetClient;
use core_types::{AppError, ResolvedAppPaths};
use serde::Deserialize;
use zip::ZipArchive;

use super::bootstrap::{discover_all_local_version_roots, is_sealed_visual_cache_intact};
use super::media_protocol::is_safe_single_segment;
use super::procedural_blocks::generate_procedural_skin_data_url;
use super::{AccountSkinAvatarDto, PNG_MAGIC, find_best_local_client_jar};
const MAX_SKIN_BYTES: usize = 512 * 1024;

#[derive(Debug, Deserialize)]
struct SessionProfileResponse {
    #[serde(default)]
    properties: Vec<SessionProperty>,
}

#[derive(Debug, Deserialize)]
struct SessionProperty {
    name: String,
    value: String,
}

#[derive(Debug, Deserialize)]
struct DecodedTexturesPayload {
    textures: Option<TexturesMap>,
}

#[derive(Debug, Deserialize)]
struct TexturesMap {
    #[serde(rename = "SKIN")]
    skin: Option<SkinDescriptor>,
    #[serde(rename = "CAPE")]
    cape: Option<CapeDescriptor>,
}

#[derive(Debug, Deserialize)]
struct SkinDescriptor {
    url: String,
    metadata: Option<SkinMetadata>,
}

#[derive(Debug, Deserialize)]
struct CapeDescriptor {
    url: String,
}

#[derive(Debug, Deserialize)]
struct SkinMetadata {
    model: Option<String>,
}

struct RemoteSkinBundle {
    skin_png: Vec<u8>,
    cape_png: Option<Vec<u8>>,
    slim: bool,
}

fn is_warm_alex_uuid(uuid: &str) -> bool {
    uuid.bytes()
        .rfind(u8::is_ascii_hexdigit)
        .and_then(|b| (b as char).to_digit(16))
        .is_some_and(|n| n % 2 == 1)
}

fn parse_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_MAGIC) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

/// Validates that a PNG is a valid Minecraft skin texture (64x64, legacy 64x32, or HD 1:1 / 2:1).
pub fn validate_skin_png_bytes(bytes: &[u8]) -> Result<(u32, u32), AppError> {
    if bytes.len() > MAX_SKIN_BYTES {
        return Err(AppError::Validation(
            "皮肤 PNG 文件过大（上限 512 KiB）".to_string(),
        ));
    }
    let Some((w, h)) = parse_png_dimensions(bytes) else {
        return Err(AppError::Validation("不是有效的 PNG 图片文件".to_string()));
    };
    let valid_ratio = (w == h || w == h * 2) && (64..=1024).contains(&w) && w % 64 == 0;
    if !valid_ratio {
        return Err(AppError::Validation(format!(
            "皮肤尺寸 {w}×{h} 不符合 Minecraft 皮肤规范（需为 64×64、64×32 或同比例高清皮肤）"
        )));
    }
    Ok((w, h))
}

fn build_session_profile_url(account: &AccountRow) -> Option<String> {
    let clean_uuid: String = account.uuid.chars().filter(|c| *c != '-').collect();
    if clean_uuid.is_empty() || !clean_uuid.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match account.account_type.as_str() {
        "microsoft" => Some(format!(
            "https://sessionserver.mojang.com/session/minecraft/profile/{clean_uuid}"
        )),
        "yggdrasil" => {
            let root = account.yggdrasil_api_root.as_deref()?.trim_end_matches('/');
            Some(format!(
                "{root}/sessionserver/session/minecraft/profile/{clean_uuid}"
            ))
        }
        _ => None,
    }
}

async fn download_bounded_png(net: &NetClient, url: &str) -> Option<Vec<u8>> {
    let resp = tokio::time::timeout(Duration::from_secs(5), net.raw_http().get(url).send())
        .await
        .ok()?
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = tokio::time::timeout(Duration::from_secs(5), resp.bytes())
        .await
        .ok()?
        .ok()?;
    if bytes.len() < 64 || bytes.len() > MAX_SKIN_BYTES || !bytes.starts_with(PNG_MAGIC) {
        return None;
    }
    Some(bytes.to_vec())
}

async fn fetch_remote_skin_bundle(net: &NetClient, profile_url: &str) -> Option<RemoteSkinBundle> {
    let profile_resp = tokio::time::timeout(
        Duration::from_secs(5),
        net.raw_http().get(profile_url).send(),
    )
    .await
    .ok()?
    .ok()?;
    if !profile_resp.status().is_success() {
        return None;
    }
    let profile_bytes = tokio::time::timeout(Duration::from_secs(5), profile_resp.bytes())
        .await
        .ok()?
        .ok()?;
    if profile_bytes.len() > MAX_SKIN_BYTES {
        return None;
    }

    let parsed: SessionProfileResponse = serde_json::from_slice(&profile_bytes).ok()?;
    let tex_prop = parsed
        .properties
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case("textures"))?;
    let decoded_json = BASE64_STD.decode(tex_prop.value.trim()).ok()?;
    let payload: DecodedTexturesPayload = serde_json::from_slice(&decoded_json).ok()?;
    let textures = payload.textures?;
    let skin = textures.skin?;
    let slim = skin
        .metadata
        .and_then(|m| m.model)
        .is_some_and(|m| m.eq_ignore_ascii_case("slim"));

    let skin_png = download_bounded_png(net, &skin.url).await?;
    let cape_png = if let Some(cape) = textures.cape {
        download_bounded_png(net, &cape.url).await
    } else {
        None
    };

    Some(RemoteSkinBundle {
        skin_png,
        cape_png,
        slim,
    })
}

fn to_png_data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", BASE64_STD.encode(bytes))
}

fn extract_vanilla_entity_skin(paths: &ResolvedAppPaths, slim_alex: bool) -> Option<Vec<u8>> {
    let cache_dir = paths.store_dir.join("caches").join("skins");
    let cache_file = cache_dir.join(if slim_alex {
        "_vanilla_alex.png"
    } else {
        "_vanilla_steve.png"
    });
    if let Ok(cached) = fs::read(&cache_file)
        && cached.starts_with(PNG_MAGIC)
        && cached.len() <= MAX_SKIN_BYTES
    {
        return Some(cached);
    }

    // Self-heal `_vanilla_steve.png` / `_vanilla_alex.png` from sealed official bundle if present
    if is_sealed_visual_cache_intact(paths)
        && let Ok(healed) = fs::read(&cache_file)
        && healed.starts_with(PNG_MAGIC)
        && healed.len() <= MAX_SKIN_BYTES
    {
        return Some(healed);
    }

    let roots = discover_all_local_version_roots(paths);
    let (_, jar_path) = find_best_local_client_jar(&roots)?;
    let file = File::open(jar_path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;

    let candidates: &[&str] = if slim_alex {
        &[
            "assets/minecraft/textures/entity/player/slim/alex.png",
            "assets/minecraft/textures/entity/alex.png",
        ]
    } else {
        &[
            "assets/minecraft/textures/entity/player/wide/steve.png",
            "assets/minecraft/textures/entity/steve.png",
        ]
    };

    for entry_name in candidates {
        let Ok(mut entry) = archive.by_name(entry_name) else {
            continue;
        };
        if entry.size() == 0 || (entry.size() as usize) > MAX_SKIN_BYTES {
            continue;
        }
        let mut buf = Vec::with_capacity(entry.size() as usize);
        if entry
            .by_ref()
            .take((MAX_SKIN_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .is_ok()
            && buf.len() <= MAX_SKIN_BYTES
            && buf.starts_with(PNG_MAGIC)
        {
            let _ = fs::create_dir_all(&cache_dir);
            let _ = fs::write(&cache_file, &buf);
            return Some(buf);
        }
    }
    None
}

pub fn set_account_custom_local_skin(
    account: &AccountRow,
    paths: &ResolvedAppPaths,
    source_png_path: Option<&Path>,
    slim_arms: bool,
) -> Result<(), AppError> {
    if !is_safe_single_segment(&account.id) {
        return Err(AppError::Validation("账号 ID 非法".to_string()));
    }
    let cache_dir = paths.store_dir.join("caches").join("skins");
    fs::create_dir_all(&cache_dir).map_err(|source| AppError::Io {
        context: "创建皮肤缓存目录失败".to_string(),
        source,
    })?;

    let custom_png = cache_dir.join(format!("{}.custom.png", account.id));
    let custom_slim = cache_dir.join(format!("{}.custom.slim", account.id));

    match source_png_path {
        Some(src) => {
            let bytes = fs::read(src).map_err(|source| AppError::Io {
                context: "读取皮肤图片失败".to_string(),
                source,
            })?;
            validate_skin_png_bytes(&bytes)?;
            fs::write(&custom_png, &bytes).map_err(|source| AppError::Io {
                context: "写入本地皮肤缓存失败".to_string(),
                source,
            })?;
            if slim_arms {
                let _ = fs::write(&custom_slim, b"1");
            } else {
                let _ = fs::remove_file(&custom_slim);
            }
        }
        None => {
            let _ = fs::remove_file(&custom_png);
            let _ = fs::remove_file(&custom_slim);
        }
    }
    Ok(())
}

pub async fn resolve_active_or_default_skin(
    account: Option<&AccountRow>,
    paths: &ResolvedAppPaths,
    net: &NetClient,
) -> AccountSkinAvatarDto {
    let Some(account) = account else {
        if let Some(steve_bytes) = extract_vanilla_entity_skin(paths, false) {
            return AccountSkinAvatarDto {
                account_id: "default-steve".to_string(),
                character_name: "Steve".to_string(),
                skin_data_url: to_png_data_url(&steve_bytes),
                cape_data_url: None,
                slim_arms: false,
                is_fallback: false,
            };
        }
        return AccountSkinAvatarDto {
            account_id: "default-steve".to_string(),
            character_name: "Steve".to_string(),
            skin_data_url: generate_procedural_skin_data_url("default-steve", false),
            cape_data_url: None,
            slim_arms: false,
            is_fallback: true,
        };
    };

    let warm = is_warm_alex_uuid(&account.uuid);
    let cache_dir = paths.store_dir.join("caches").join("skins");
    let safe_id = if is_safe_single_segment(&account.id) {
        Some(account.id.as_str())
    } else {
        None
    };

    // 1. User-equipped local custom skin override (0ms)
    if let Some(id) = safe_id {
        let custom_png = cache_dir.join(format!("{id}.custom.png"));
        let custom_slim = cache_dir.join(format!("{id}.custom.slim"));
        if let Ok(bytes) = fs::read(&custom_png)
            && validate_skin_png_bytes(&bytes).is_ok()
        {
            return AccountSkinAvatarDto {
                account_id: account.id.clone(),
                character_name: account.username.clone(),
                skin_data_url: to_png_data_url(&bytes),
                cape_data_url: None,
                slim_arms: custom_slim.exists(),
                is_fallback: false,
            };
        }

        // 2. Disk-cached Mojang / Yggdrasil / LittleSkin skin & cape (0ms cold boot)
        let cached_png = cache_dir.join(format!("{id}.png"));
        let cached_cape = cache_dir.join(format!("{id}.cape.png"));
        let cached_meta = cache_dir.join(format!("{id}.slim"));
        if let Ok(bytes) = fs::read(&cached_png)
            && bytes.starts_with(PNG_MAGIC)
            && bytes.len() <= MAX_SKIN_BYTES
        {
            let cape_data_url = fs::read(&cached_cape)
                .ok()
                .filter(|b| b.starts_with(PNG_MAGIC) && b.len() <= MAX_SKIN_BYTES)
                .map(|b| to_png_data_url(&b));
            return AccountSkinAvatarDto {
                account_id: account.id.clone(),
                character_name: account.username.clone(),
                skin_data_url: to_png_data_url(&bytes),
                cape_data_url,
                slim_arms: cached_meta.exists(),
                is_fallback: false,
            };
        }
    }

    // 3. Remote Mojang / Yggdrasil / LittleSkin fetch & cache persistence
    if let Some(profile_url) = build_session_profile_url(account)
        && let Some(bundle) = fetch_remote_skin_bundle(net, &profile_url).await
    {
        if let Some(id) = safe_id {
            let _ = fs::create_dir_all(&cache_dir);
            let _ = fs::write(cache_dir.join(format!("{id}.png")), &bundle.skin_png);
            let cape_path = cache_dir.join(format!("{id}.cape.png"));
            if let Some(ref cape_bytes) = bundle.cape_png {
                let _ = fs::write(cape_path, cape_bytes);
            } else {
                let _ = fs::remove_file(cape_path);
            }
            let slim_marker = cache_dir.join(format!("{id}.slim"));
            if bundle.slim {
                let _ = fs::write(slim_marker, b"1");
            } else {
                let _ = fs::remove_file(slim_marker);
            }
        }
        return AccountSkinAvatarDto {
            account_id: account.id.clone(),
            character_name: account.username.clone(),
            skin_data_url: to_png_data_url(&bundle.skin_png),
            cape_data_url: bundle.cape_png.as_deref().map(to_png_data_url),
            slim_arms: bundle.slim,
            is_fallback: false,
        };
    }

    // 4. Authentic local Minecraft `.jar` Steve / Alex skin
    if let Some(vanilla_bytes) = extract_vanilla_entity_skin(paths, warm) {
        return AccountSkinAvatarDto {
            account_id: account.id.clone(),
            character_name: account.username.clone(),
            skin_data_url: to_png_data_url(&vanilla_bytes),
            cape_data_url: None,
            slim_arms: warm,
            is_fallback: false,
        };
    }

    // 5. Complete full-body clean-room procedural Steve / Alex skin
    AccountSkinAvatarDto {
        account_id: account.id.clone(),
        character_name: account.username.clone(),
        skin_data_url: generate_procedural_skin_data_url(&account.uuid, warm),
        cape_data_url: None,
        slim_arms: warm,
        is_fallback: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_assets::procedural_blocks::encode_rgba_png;

    #[test]
    fn validates_skin_dimensions_and_generates_full_body_skin() {
        let valid_64 = encode_rgba_png(64, 64, &[255u8; 64 * 64 * 4]);
        let valid_legacy = encode_rgba_png(64, 32, &[255u8; 64 * 32 * 4]);
        let valid_hd = encode_rgba_png(128, 128, &[255u8; 128 * 128 * 4]);
        let invalid_odd = encode_rgba_png(50, 50, &[255u8; 50 * 50 * 4]);

        assert_eq!(validate_skin_png_bytes(&valid_64).unwrap(), (64, 64));
        assert_eq!(validate_skin_png_bytes(&valid_legacy).unwrap(), (64, 32));
        assert_eq!(validate_skin_png_bytes(&valid_hd).unwrap(), (128, 128));
        assert!(validate_skin_png_bytes(&invalid_odd).is_err());

        let steve_url = generate_procedural_skin_data_url("steve-seed", false);
        let b64 = steve_url.strip_prefix("data:image/png;base64,").unwrap();
        let png_bytes = BASE64_STD.decode(b64).unwrap();
        assert_eq!(parse_png_dimensions(&png_bytes), Some((64, 64)));
    }
}
