mod png_inspect;
mod remote;

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use core_auth::yggdrasil::ssrf::validate_yggdrasil_url_base;
use core_db::AccountRow;
use core_net::NetClient;
use core_types::{AppError, ResolvedAppPaths};
use url::Url;
use zip::ZipArchive;

pub use self::png_inspect::{infer_skin_png_is_slim, validate_skin_png_bytes};
use self::remote::{
    MAX_SKIN_BYTES, SkinRemoteOrigin, build_session_profile_request, fetch_remote_skin_bundle,
};
use super::bootstrap::{discover_all_local_version_roots, is_sealed_visual_cache_intact};
use super::media_protocol::is_safe_single_segment;
use super::procedural_blocks::generate_procedural_skin_data_url;
use super::{AccountSkinAvatarDto, PNG_MAGIC, VisualAssetCache, find_best_local_client_jar};

fn is_warm_alex_uuid(uuid: &str) -> bool {
    uuid.bytes()
        .rfind(u8::is_ascii_hexdigit)
        .and_then(|b| (b as char).to_digit(16))
        .is_some_and(|n| n % 2 == 1)
}

fn read_account_model_override(cache_dir: &Path, safe_id: &str) -> Option<bool> {
    let raw = fs::read_to_string(cache_dir.join(format!("{safe_id}.model"))).ok()?;
    match raw.trim() {
        "slim" => Some(true),
        "wide" => Some(false),
        _ => None,
    }
}

fn decode_skin_base64_payload(raw: &str) -> Result<Vec<u8>, AppError> {
    let trimmed = raw.trim();
    let payload = trimmed
        .strip_prefix("data:image/png;base64,")
        .or_else(|| trimmed.split_once(";base64,").map(|(_, b)| b))
        .unwrap_or(trimmed);
    if payload.len() > MAX_SKIN_BYTES * 2 {
        return Err(AppError::Validation(
            "皮肤 PNG 文件过大（上限 512 KiB）".to_string(),
        ));
    }
    let bytes = BASE64_STD
        .decode(payload)
        .map_err(|_| AppError::Validation("皮肤 Base64 数据格式无效".to_string()))?;
    validate_skin_png_bytes(&bytes)?;
    Ok(bytes)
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

pub async fn set_account_custom_local_skin(
    account: &AccountRow,
    paths: &ResolvedAppPaths,
    source_png_path: Option<&Path>,
    slim_arms: Option<bool>,
) -> Result<(), AppError> {
    if !is_safe_single_segment(&account.id) {
        return Err(AppError::Validation("账号 ID 非法".to_string()));
    }
    let account_id = account.id.clone();
    let cache_dir = paths.store_dir.join("caches").join("skins");
    let src_opt = source_png_path.map(Path::to_path_buf);

    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        fs::create_dir_all(&cache_dir).map_err(|source| AppError::Io {
            context: "创建皮肤缓存目录失败".to_string(),
            source,
        })?;

        let custom_png = cache_dir.join(format!("{account_id}.custom.png"));
        let custom_slim = cache_dir.join(format!("{account_id}.custom.slim"));
        let model_file = cache_dir.join(format!("{account_id}.model"));

        match src_opt {
            Some(ref src) => {
                let meta = fs::symlink_metadata(src).map_err(|source| AppError::Io {
                    context: "读取皮肤图片属性失败".to_string(),
                    source,
                })?;
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(AppError::Validation(
                        "安全拦截：皮肤路径必须为普通本地文件，拒绝符号链接或目录".to_string(),
                    ));
                }
                if meta.len() > MAX_SKIN_BYTES as u64 {
                    return Err(AppError::Validation(
                        "皮肤 PNG 文件过大（上限 512 KiB）".to_string(),
                    ));
                }
                let mut f = File::open(src).map_err(|source| AppError::Io {
                    context: "打开皮肤图片失败".to_string(),
                    source,
                })?;
                let mut bytes = Vec::with_capacity(meta.len() as usize);
                f.by_ref()
                    .take((MAX_SKIN_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)
                    .map_err(|source| AppError::Io {
                        context: "读取皮肤图片失败".to_string(),
                        source,
                    })?;
                validate_skin_png_bytes(&bytes)?;
                let effective_slim = slim_arms.unwrap_or_else(|| infer_skin_png_is_slim(&bytes));
                fs::write(&custom_png, &bytes).map_err(|source| AppError::Io {
                    context: "写入本地皮肤缓存失败".to_string(),
                    source,
                })?;
                if effective_slim {
                    fs::write(&custom_slim, b"1").map_err(|source| AppError::Io {
                        context: "写入本地皮肤模型标记失败".to_string(),
                        source,
                    })?;
                } else {
                    let _ = fs::remove_file(&custom_slim);
                }
                if let Some(explicit) = slim_arms {
                    let _ = fs::write(&model_file, if explicit { b"slim" } else { b"wide" });
                } else {
                    let _ = fs::remove_file(&model_file);
                }
            }
            None => {
                let _ = fs::remove_file(&custom_png);
                let _ = fs::remove_file(&custom_slim);
                let _ = fs::remove_file(&model_file);
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("设置本地皮肤线程异常: {e}")))?
}

pub fn update_account_skin_appearance(
    account: &AccountRow,
    paths: &ResolvedAppPaths,
    png_base64: Option<&str>,
    slim_arms: Option<bool>,
    clear_custom: bool,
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
    let model_file = cache_dir.join(format!("{}.model", account.id));

    if clear_custom {
        let _ = fs::remove_file(&custom_png);
        let _ = fs::remove_file(&custom_slim);
        if account.account_type != "offline" {
            let _ = fs::remove_file(&model_file);
        }
        return Ok(());
    }

    let effective_slim = if let Some(raw_b64) = png_base64.map(str::trim).filter(|s| !s.is_empty())
    {
        let bytes = decode_skin_base64_payload(raw_b64)?;
        let detected = slim_arms.unwrap_or_else(|| infer_skin_png_is_slim(&bytes));
        fs::write(&custom_png, &bytes).map_err(|source| AppError::Io {
            context: "写入本地皮肤缓存失败".to_string(),
            source,
        })?;
        detected
    } else {
        slim_arms.unwrap_or(false)
    };

    fs::write(&model_file, if effective_slim { b"slim" } else { b"wide" }).map_err(|source| {
        AppError::Io {
            context: "写入角色手臂模型配置失败".to_string(),
            source,
        }
    })?;

    if custom_png.is_file() {
        if effective_slim {
            fs::write(&custom_slim, b"1").map_err(|source| AppError::Io {
                context: "写入本地皮肤纤细手臂标记失败".to_string(),
                source,
            })?;
        } else {
            let _ = fs::remove_file(&custom_slim);
        }
    }

    Ok(())
}

/// Clears ONLY remote Mojang / Yggdrasil cached files (`png`, `cape.png`, `slim`),
/// preserving any user-equipped local custom skin (`custom.png`, `custom.slim`, `model`).
pub fn clear_account_remote_skin_cache(
    account: &AccountRow,
    paths: &ResolvedAppPaths,
) -> Result<(), AppError> {
    if !is_safe_single_segment(&account.id) {
        return Err(AppError::Validation("账号 ID 非法".to_string()));
    }
    let cache_dir = paths.store_dir.join("caches").join("skins");
    for suffix in ["png", "cape.png", "slim"] {
        let _ = fs::remove_file(cache_dir.join(format!("{}.{suffix}", account.id)));
    }
    if !cache_dir
        .join(format!("{}.custom.png", account.id))
        .is_file()
    {
        let _ = fs::remove_file(cache_dir.join(format!("{}.model", account.id)));
    }
    Ok(())
}

/// Purges ALL cached and custom skin files for a deleted account across all 6 suffixes.
pub fn purge_all_account_skin_files(account_id: &str, paths: &ResolvedAppPaths) {
    if !is_safe_single_segment(account_id) {
        return;
    }
    let cache_dir = paths.store_dir.join("caches").join("skins");
    for suffix in [
        "png",
        "cape.png",
        "slim",
        "custom.png",
        "custom.slim",
        "model",
    ] {
        let _ = fs::remove_file(cache_dir.join(format!("{account_id}.{suffix}")));
    }
}

pub async fn preview_yggdrasil_profile_skin(
    api_root: &str,
    profile_uuid: &str,
    profile_name: &str,
    paths: &ResolvedAppPaths,
    net: &NetClient,
) -> Result<AccountSkinAvatarDto, AppError> {
    let normalized = core_auth::normalize_api_root(api_root)?;
    let api_root_url = Url::parse(&normalized)
        .map_err(|e| AppError::Validation(format!("皮肤站地址格式无效: {e}")))?;
    validate_yggdrasil_url_base(&api_root_url)?;

    let clean_uuid: String = profile_uuid.chars().filter(|c| *c != '-').collect();
    if clean_uuid.is_empty() || !clean_uuid.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::Validation("角色 UUID 格式无效".to_string()));
    }

    let profile_url = format!(
        "{}/sessionserver/session/minecraft/profile/{clean_uuid}",
        normalized.trim_end_matches('/')
    );
    let origin = SkinRemoteOrigin::Yggdrasil {
        api_root: api_root_url,
    };
    if let Some(bundle) = fetch_remote_skin_bundle(net, &profile_url, &origin).await {
        return Ok(AccountSkinAvatarDto {
            account_id: format!("preview:{clean_uuid}"),
            character_name: profile_name.to_string(),
            skin_data_url: to_png_data_url(&bundle.skin_png),
            cape_data_url: bundle.cape_png.as_deref().map(to_png_data_url),
            slim_arms: bundle.slim,
            has_custom_skin: false,
            is_fallback: false,
        });
    }

    let warm = is_warm_alex_uuid(&clean_uuid);
    let paths_c = paths.clone();
    if let Ok(Some(vanilla_bytes)) =
        tokio::task::spawn_blocking(move || extract_vanilla_entity_skin(&paths_c, warm)).await
    {
        return Ok(AccountSkinAvatarDto {
            account_id: format!("preview:{clean_uuid}"),
            character_name: profile_name.to_string(),
            skin_data_url: to_png_data_url(&vanilla_bytes),
            cape_data_url: None,
            slim_arms: warm,
            has_custom_skin: false,
            is_fallback: false,
        });
    }

    Ok(AccountSkinAvatarDto {
        account_id: format!("preview:{clean_uuid}"),
        character_name: profile_name.to_string(),
        skin_data_url: generate_procedural_skin_data_url(&clean_uuid, warm),
        cape_data_url: None,
        slim_arms: warm,
        has_custom_skin: false,
        is_fallback: true,
    })
}

pub async fn resolve_skin_cached(
    account: Option<&AccountRow>,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    visuals: &VisualAssetCache,
) -> AccountSkinAvatarDto {
    let cache_key = account.map(|a| a.id.as_str()).unwrap_or("default-steve");
    if let Some(hit) = visuals.skin_avatars.get(cache_key)
        && account.is_none_or(|a| a.username == hit.character_name)
    {
        return hit;
    }
    let resolved = resolve_active_or_default_skin(account, paths, net).await;
    visuals
        .skin_avatars
        .insert(cache_key.to_string(), resolved.clone());
    resolved
}

pub async fn resolve_active_or_default_skin(
    account: Option<&AccountRow>,
    paths: &ResolvedAppPaths,
    net: &NetClient,
) -> AccountSkinAvatarDto {
    let Some(account) = account else {
        let paths_c = paths.clone();
        if let Ok(Some(steve_bytes)) =
            tokio::task::spawn_blocking(move || extract_vanilla_entity_skin(&paths_c, false)).await
        {
            return AccountSkinAvatarDto {
                account_id: "default-steve".to_string(),
                character_name: "Steve".to_string(),
                skin_data_url: to_png_data_url(&steve_bytes),
                cape_data_url: None,
                slim_arms: false,
                has_custom_skin: false,
                is_fallback: false,
            };
        }
        return AccountSkinAvatarDto {
            account_id: "default-steve".to_string(),
            character_name: "Steve".to_string(),
            skin_data_url: generate_procedural_skin_data_url("default-steve", false),
            cape_data_url: None,
            slim_arms: false,
            has_custom_skin: false,
            is_fallback: true,
        };
    };

    let acc_probe = account.clone();
    let cache_dir_probe = paths.store_dir.join("caches").join("skins");
    let (warm, disk_hit) = tokio::task::spawn_blocking(move || {
        let safe_id = is_safe_single_segment(&acc_probe.id).then_some(acc_probe.id.as_str());
        let model_override =
            safe_id.and_then(|id| read_account_model_override(&cache_dir_probe, id));
        let warm = model_override.unwrap_or_else(|| is_warm_alex_uuid(&acc_probe.uuid));

        if let Some(id) = safe_id {
            let custom_png = cache_dir_probe.join(format!("{id}.custom.png"));
            let custom_slim = cache_dir_probe.join(format!("{id}.custom.slim"));
            if let Ok(bytes) = fs::read(&custom_png)
                && validate_skin_png_bytes(&bytes).is_ok()
            {
                let slim_arms = model_override
                    .unwrap_or_else(|| custom_slim.exists() || infer_skin_png_is_slim(&bytes));
                return (
                    warm,
                    Some(AccountSkinAvatarDto {
                        account_id: acc_probe.id.clone(),
                        character_name: acc_probe.username.clone(),
                        skin_data_url: to_png_data_url(&bytes),
                        cape_data_url: None,
                        slim_arms,
                        has_custom_skin: true,
                        is_fallback: false,
                    }),
                );
            }

            let cached_png = cache_dir_probe.join(format!("{id}.png"));
            let cached_cape = cache_dir_probe.join(format!("{id}.cape.png"));
            let cached_meta = cache_dir_probe.join(format!("{id}.slim"));
            if let Ok(bytes) = fs::read(&cached_png)
                && bytes.starts_with(PNG_MAGIC)
                && bytes.len() <= MAX_SKIN_BYTES
            {
                let cape_data_url = fs::read(&cached_cape)
                    .ok()
                    .filter(|b| b.starts_with(PNG_MAGIC) && b.len() <= MAX_SKIN_BYTES)
                    .map(|b| to_png_data_url(&b));
                let inferred_or_cached = cached_meta.exists() || infer_skin_png_is_slim(&bytes);
                if inferred_or_cached && !cached_meta.exists() {
                    let _ = fs::write(&cached_meta, b"1");
                }
                let slim_arms = model_override.unwrap_or(inferred_or_cached);
                return (
                    warm,
                    Some(AccountSkinAvatarDto {
                        account_id: acc_probe.id.clone(),
                        character_name: acc_probe.username.clone(),
                        skin_data_url: to_png_data_url(&bytes),
                        cape_data_url,
                        slim_arms,
                        has_custom_skin: false,
                        is_fallback: false,
                    }),
                );
            }
        }
        (warm, None)
    })
    .await
    .unwrap_or_else(|_| (is_warm_alex_uuid(&account.uuid), None));

    if let Some(hit) = disk_hit {
        return hit;
    }

    // 3. Remote Mojang / Yggdrasil / LittleSkin fetch & cache persistence
    if let Some((profile_url, origin)) = build_session_profile_request(account)
        && let Some(bundle) = fetch_remote_skin_bundle(net, &profile_url, &origin).await
    {
        if is_safe_single_segment(&account.id) {
            let cache_dir_w = paths.store_dir.join("caches").join("skins");
            let id_w = account.id.clone();
            let skin_w = bundle.skin_png.clone();
            let cape_w = bundle.cape_png.clone();
            let slim_w = bundle.slim;
            let _ = tokio::task::spawn_blocking(move || {
                let _ = fs::create_dir_all(&cache_dir_w);
                let _ = fs::write(cache_dir_w.join(format!("{id_w}.png")), &skin_w);
                let cape_path = cache_dir_w.join(format!("{id_w}.cape.png"));
                if let Some(ref cb) = cape_w {
                    let _ = fs::write(cape_path, cb);
                } else {
                    let _ = fs::remove_file(cape_path);
                }
                let slim_marker = cache_dir_w.join(format!("{id_w}.slim"));
                if slim_w {
                    let _ = fs::write(slim_marker, b"1");
                } else {
                    let _ = fs::remove_file(slim_marker);
                }
            })
            .await;
        }
        let model_override = is_safe_single_segment(&account.id)
            .then(|| {
                read_account_model_override(
                    &paths.store_dir.join("caches").join("skins"),
                    &account.id,
                )
            })
            .flatten();
        return AccountSkinAvatarDto {
            account_id: account.id.clone(),
            character_name: account.username.clone(),
            skin_data_url: to_png_data_url(&bundle.skin_png),
            cape_data_url: bundle.cape_png.as_deref().map(to_png_data_url),
            slim_arms: model_override.unwrap_or(bundle.slim),
            has_custom_skin: false,
            is_fallback: false,
        };
    }

    // 4. Authentic local Minecraft `.jar` Steve / Alex skin
    let paths_c = paths.clone();
    if let Ok(Some(vanilla_bytes)) =
        tokio::task::spawn_blocking(move || extract_vanilla_entity_skin(&paths_c, warm)).await
    {
        return AccountSkinAvatarDto {
            account_id: account.id.clone(),
            character_name: account.username.clone(),
            skin_data_url: to_png_data_url(&vanilla_bytes),
            cape_data_url: None,
            slim_arms: warm,
            has_custom_skin: false,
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
        has_custom_skin: false,
        is_fallback: true,
    }
}

#[cfg(test)]
mod tests {
    use super::remote::{validate_microsoft_skin_url, validate_yggdrasil_target_url};
    use super::*;
    use crate::visual_assets::procedural_blocks::encode_rgba_png;
    use core_types::{BootstrapConfig, LaunchStorageMode};

    fn dummy_paths(root: &Path) -> ResolvedAppPaths {
        let p = root.to_path_buf();
        ResolvedAppPaths {
            mode: LaunchStorageMode::Portable,
            exe_dir: p.clone(),
            bootstrap_dir: p.clone(),
            bootstrap_file: root.join("bootstrap.json"),
            data_dir: p.clone(),
            canonical_data_dir: p,
            db_file: root.join("db.sqlite"),
            logs_dir: root.join("logs"),
            backups_dir: root.join("backups"),
            store_dir: root.join("store"),
            instances_dir: root.join("instances"),
            bootstrap_config: BootstrapConfig::default(),
        }
    }

    fn dummy_account(id: &str) -> AccountRow {
        AccountRow {
            id: id.to_string(),
            account_type: "microsoft".to_string(),
            username: "Player".to_string(),
            uuid: "0123456789abcdef0123456789abcdef".to_string(),
            login_identifier: None,
            yggdrasil_api_root: None,
            offline_skin_json: None,
            skin_cache_path: None,
            is_default: true,
            created_at: 100,
        }
    }

    #[test]
    fn validates_ssrf_url_guards() {
        assert!(
            validate_microsoft_skin_url(
                "https://sessionserver.mojang.com/session/minecraft/profile/abc",
                false
            )
            .is_some()
        );
        assert!(
            validate_microsoft_skin_url("http://textures.minecraft.net/texture/abc", true)
                .is_some_and(|u| u.scheme() == "https")
        );
        assert!(validate_microsoft_skin_url("https://evil.com/skin.png", true).is_none());
        assert!(validate_microsoft_skin_url("https://127.0.0.1/skin.png", true).is_none());
        assert!(validate_microsoft_skin_url("http://sessionserver.mojang.com/x", false).is_none());

        let public_ygg = Url::parse("https://littleskin.cn/api/yggdrasil/").unwrap();
        assert!(
            validate_yggdrasil_target_url(&public_ygg, "https://csl.littleskin.cn/textures/a.png")
                .is_some()
        );
        for bad in [
            "http://127.0.0.1:8080/skin.png",
            "http://localhost/skin.png",
            "http://[::1]/skin.png",
            "http://192.168.1.1/skin.png",
            "http://169.254.169.254/latest/meta-data",
            "file:///etc/passwd",
        ] {
            assert!(validate_yggdrasil_target_url(&public_ygg, bad).is_none());
        }
    }

    #[tokio::test]
    async fn remote_cache_clear_preserves_custom_skin_and_heals_slim_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = dummy_paths(tmp.path());
        let acc = dummy_account("acc-1");
        let valid_64 = encode_rgba_png(64, 64, &[180u8; 64 * 64 * 4]);
        let src_png = tmp.path().join("my_skin.png");
        fs::write(&src_png, &valid_64).unwrap();
        set_account_custom_local_skin(&acc, &paths, Some(&src_png), Some(true))
            .await
            .unwrap();

        let skins_dir = paths.store_dir.join("caches").join("skins");
        for suffix in ["png", "cape.png", "slim", "model"] {
            fs::write(skins_dir.join(format!("acc-1.{suffix}")), b"1").unwrap();
        }
        clear_account_remote_skin_cache(&acc, &paths).unwrap();
        assert!(!skins_dir.join("acc-1.png").exists());
        assert!(skins_dir.join("acc-1.custom.png").is_file());
        assert!(skins_dir.join("acc-1.custom.slim").is_file());
        assert!(skins_dir.join("acc-1.model").is_file());

        purge_all_account_skin_files("acc-1", &paths);
        assert!(!skins_dir.join("acc-1.custom.png").exists());

        let alex_url = generate_procedural_skin_data_url("alex-seed", true);
        let alex_b64 = alex_url.strip_prefix("data:image/png;base64,").unwrap();
        fs::write(
            skins_dir.join("acc-1.png"),
            BASE64_STD.decode(alex_b64).unwrap(),
        )
        .unwrap();
        let net = NetClient::new(
            &core_types::NetworkProxyConfig::default(),
            core_net::MirrorPreference::default(),
            4,
        )
        .unwrap();
        let dto = resolve_active_or_default_skin(Some(&acc), &paths, &net).await;
        assert!(dto.slim_arms && skins_dir.join("acc-1.slim").is_file());
    }
}
