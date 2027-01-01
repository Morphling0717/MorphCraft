use std::fs;
use std::path::{Component, Path, PathBuf};

use tauri::http::{Request, Response, StatusCode};

use crate::state::AppState;
use crate::visual_assets::memory_lru::MAX_MCMEDIA_SINGLE_ITEM_BYTES;

const MAX_MEDIA_FILE_BYTES: u64 = 24 * 1024 * 1024;

pub fn is_safe_single_segment(seg: &str) -> bool {
    if seg.is_empty()
        || seg.len() > 200
        || seg == "."
        || seg == ".."
        || seg.contains('/')
        || seg.contains('\\')
        || seg.contains(':')
        || seg.chars().any(char::is_control)
    {
        return false;
    }
    let mut comps = Path::new(seg).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn detect_image_mime(file_name: &str) -> Option<&'static str> {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".png") {
        Some("image/png")
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        Some("image/jpeg")
    } else if lower.ends_with(".webp") {
        Some("image/webp")
    } else if lower.ends_with(".gif") {
        Some("image/gif")
    } else {
        None
    }
}

fn empty_response(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Access-Control-Allow-Origin", "*")
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(Vec::new())
        .expect("build status response")
}

pub fn internal_error_media_response() -> Response<Vec<u8>> {
    empty_response(StatusCode::INTERNAL_SERVER_ERROR)
}

fn normalize_mcmedia_cache_key(raw_uri_path: &str) -> Option<String> {
    let decoded = percent_decode_utf8(raw_uri_path.trim_start_matches('/'))?;
    let trimmed = decoded.trim_matches('/');
    let mut segs = trimmed.split('/');
    let kind = segs.next()?;
    let second = segs.next()?;
    match kind {
        "cas-icon" if segs.next().is_none() => (second.len() == 40
            && second.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("cas-icon/{}", second.to_ascii_lowercase())),
        "catalog-icon" if segs.next().is_none() => (second.len() == 64
            && second.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("catalog-icon/{}", second.to_ascii_lowercase())),
        "save-icon" => {
            let third = segs.next()?;
            (segs.next().is_none()
                && is_safe_single_segment(second)
                && is_safe_single_segment(third))
            .then(|| format!("save-icon/{second}/{third}"))
        }
        "screenshot" => {
            let third = segs.next()?;
            (segs.next().is_none()
                && is_safe_single_segment(second)
                && is_safe_single_segment(third))
            .then(|| format!("screenshot/{second}/{third}"))
        }
        _ => None,
    }
}

/// Zero-thread-switch, zero-disk-syscall `< 20 µs` RAM cache hit path called directly inside
/// `register_asynchronous_uri_scheme_protocol` before spawning any Tokio or blocking task.
pub fn try_handle_mcmedia_ram_hit(
    state: &AppState,
    request: &Request<Vec<u8>>,
) -> Option<Response<Vec<u8>>> {
    let key = normalize_mcmedia_cache_key(request.uri().path())?;
    let (bytes, mime, cache_ctrl) = state.visuals.media_bytes.get(&key)?;
    Response::builder()
        .status(StatusCode::OK)
        .header("Access-Control-Allow-Origin", "*")
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Type", mime)
        .header("Cache-Control", cache_ctrl)
        .body((*bytes).clone())
        .ok()
}

fn resolve_instance_media_base(
    instances_root: &Path,
    instance_id: &str,
    known_game_dir: Option<&Path>,
) -> PathBuf {
    if let Some(dir) = known_game_dir {
        return dir.to_path_buf();
    }
    let inst_root = instances_root.join(instance_id);
    let dot_mc = inst_root.join(".minecraft");
    if dot_mc.exists() { dot_mc } else { inst_root }
}

/// Resolves a whitelisted `mcmedia` path (`screenshot/<inst>/<file>`, `save-icon/<inst>/<world>`,
/// `cas-icon/<sha1>`, or `catalog-icon/<sha256>`) strictly to a verified non-symlink raster image
/// file contained within its canonical root directory.
pub fn resolve_whitelisted_media_path(
    raw_uri_path: &str,
    instances_root: &Path,
    store_root: &Path,
    known_game_dir: Option<&Path>,
) -> Result<(PathBuf, &'static str), StatusCode> {
    let decoded =
        percent_decode_utf8(raw_uri_path.trim_start_matches('/')).ok_or(StatusCode::BAD_REQUEST)?;
    let trimmed = decoded.trim_matches('/');
    let parts: Vec<&str> = trimmed.split('/').collect();

    let (target_path, expected_root, extra_inst_root, mime) = match parts.as_slice() {
        ["screenshot", instance_id, file_name] => {
            if !is_safe_single_segment(instance_id) || !is_safe_single_segment(file_name) {
                return Err(StatusCode::FORBIDDEN);
            }
            let mime = detect_image_mime(file_name).ok_or(StatusCode::FORBIDDEN)?;
            let base = resolve_instance_media_base(instances_root, instance_id, known_game_dir);
            let inst_guard = known_game_dir
                .is_none()
                .then(|| instances_root.join(instance_id));
            (
                base.join("screenshots").join(file_name),
                base,
                inst_guard,
                mime,
            )
        }
        ["save-icon", instance_id, world_folder] => {
            if !is_safe_single_segment(instance_id) || !is_safe_single_segment(world_folder) {
                return Err(StatusCode::FORBIDDEN);
            }
            let base = resolve_instance_media_base(instances_root, instance_id, known_game_dir);
            let inst_guard = known_game_dir
                .is_none()
                .then(|| instances_root.join(instance_id));
            (
                base.join("saves").join(world_folder).join("icon.png"),
                base,
                inst_guard,
                "image/png",
            )
        }
        ["cas-icon", sha1_hex] => {
            if sha1_hex.len() != 40 || !sha1_hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(StatusCode::FORBIDDEN);
            }
            (
                store_root
                    .join("icons")
                    .join(format!("{}.png", sha1_hex.to_ascii_lowercase())),
                store_root.to_path_buf(),
                None,
                "image/png",
            )
        }
        ["catalog-icon", sha256_hex] => {
            if sha256_hex.len() != 64 || !sha256_hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(StatusCode::FORBIDDEN);
            }
            (
                store_root
                    .join("caches")
                    .join("catalog_icons_v1")
                    .join(format!("{}.bin", sha256_hex.to_ascii_lowercase())),
                store_root.to_path_buf(),
                None,
                "image/png",
            )
        }
        _ => return Err(StatusCode::NOT_FOUND),
    };

    let meta = fs::symlink_metadata(&target_path).map_err(|_| StatusCode::NOT_FOUND)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(StatusCode::FORBIDDEN);
    }
    if meta.len() == 0 || meta.len() > MAX_MEDIA_FILE_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }

    let is_strict_hex_store_asset =
        matches!(parts.as_slice(), ["cas-icon", _] | ["catalog-icon", _]);

    if is_strict_hex_store_asset {
        // Internal `store/icons/<40hex>.png` and `store/caches/catalog_icons_v1/<64hex>.bin`:
        // verify intermediate folders are real non-symlink directories without repeating two
        // expensive Win32 `GetFinalPathNameByHandleW` (`dunce::canonicalize`) syscalls per icon!
        let mut cur = target_path.parent();
        while let Some(dir) = cur {
            if dir == store_root {
                break;
            }
            let dir_meta = fs::symlink_metadata(dir).map_err(|_| StatusCode::NOT_FOUND)?;
            if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
                return Err(StatusCode::FORBIDDEN);
            }
            cur = dir.parent();
        }
    } else {
        // Defeat intermediate directory symlinks or NTFS directory junctions via canonical containment
        let canon_root = dunce::canonicalize(&expected_root).map_err(|_| StatusCode::NOT_FOUND)?;
        let canon_target = dunce::canonicalize(&target_path).map_err(|_| StatusCode::NOT_FOUND)?;
        if !canon_target.starts_with(&canon_root) {
            return Err(StatusCode::FORBIDDEN);
        }
        if let Some(inst_root) = extra_inst_root {
            let canon_inst = dunce::canonicalize(&inst_root).map_err(|_| StatusCode::NOT_FOUND)?;
            if !canon_target.starts_with(&canon_inst) {
                return Err(StatusCode::FORBIDDEN);
            }
        }
    }

    Ok((target_path, mime))
}

pub fn handle_mcmedia_request(state: &AppState, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    if let Some(hit) = try_handle_mcmedia_ram_hit(state, &request) {
        return hit;
    }

    let raw_path = request.uri().path();
    let cache_key_opt = normalize_mcmedia_cache_key(raw_path);
    let decoded_probe = percent_decode_utf8(raw_path.trim_start_matches('/')).unwrap_or_default();
    let segs: Vec<&str> = decoded_probe.trim_matches('/').split('/').collect();
    let known_dir = if segs.len() >= 2 {
        state.visuals.lookup_instance_game_dir(segs[1])
    } else {
        None
    };

    let (file_path, _ext_mime) = match resolve_whitelisted_media_path(
        raw_path,
        &state.paths.instances_dir,
        &state.paths.store_dir,
        known_dir.as_deref(),
    ) {
        Ok(ok) => ok,
        Err(status) => return empty_response(status),
    };

    let Ok(bytes) = fs::read(&file_path) else {
        return empty_response(StatusCode::NOT_FOUND);
    };
    let Some(detected_mime) = core_storage::detect_raster_icon_mime(&bytes) else {
        return empty_response(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    };
    let is_content_addressed = matches!(segs.first().copied(), Some("cas-icon" | "catalog-icon"));
    let cache_ctrl = if is_content_addressed {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=300"
    };

    if bytes.len() <= MAX_MCMEDIA_SINGLE_ITEM_BYTES
        && let Some(cache_key) = cache_key_opt
    {
        state
            .visuals
            .media_bytes
            .insert(cache_key, bytes.clone(), detected_mime, cache_ctrl);
    }

    Response::builder()
        .status(StatusCode::OK)
        .header("Access-Control-Allow-Origin", "*")
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Type", detected_mime)
        .header("Cache-Control", cache_ctrl)
        .body(bytes)
        .unwrap_or_else(|_| empty_response(StatusCode::INTERNAL_SERVER_ERROR))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_assets::procedural_blocks::encode_rgba_png;

    #[test]
    fn blocks_path_traversal_and_serves_both_flat_and_dot_minecraft_layouts() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let instances_root = tmp.path().join("instances");
        let store_root = tmp.path().join("store");
        let shot_dir = instances_root.join("inst-1").join("screenshots");
        let save_dir = instances_root.join("inst-1").join("saves").join("My World");
        let dot_mc_shot_dir = instances_root
            .join("inst-dotmc")
            .join(".minecraft")
            .join("screenshots");
        let icons_dir = store_root.join("icons");
        fs::create_dir_all(&shot_dir).unwrap();
        fs::create_dir_all(&save_dir).unwrap();
        fs::create_dir_all(&dot_mc_shot_dir).unwrap();
        fs::create_dir_all(&icons_dir).unwrap();

        let png = encode_rgba_png(2, 2, &[255u8; 16]);
        fs::write(shot_dir.join("2026-12-30.png"), &png).unwrap();
        fs::write(save_dir.join("icon.png"), &png).unwrap();
        fs::write(dot_mc_shot_dir.join("real-layout.png"), &png).unwrap();
        fs::write(tmp.path().join("db.sqlite"), b"secret").unwrap();
        let sha1 = "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2";
        fs::write(icons_dir.join(format!("{sha1}.png")), &png).unwrap();

        // Valid convertFileSrc-encoded path (%2F separators) on flat test layout
        assert!(
            resolve_whitelisted_media_path(
                "/screenshot%2Finst-1%2F2026-12-30.png",
                &instances_root,
                &store_root,
                None,
            )
            .is_ok()
        );
        // Valid `.minecraft/screenshots` cold-boot fallback when `known_game_dir` is `None`
        assert!(
            resolve_whitelisted_media_path(
                "/screenshot/inst-dotmc/real-layout.png",
                &instances_root,
                &store_root,
                None,
            )
            .is_ok()
        );
        // Valid save icon with spaces
        assert!(
            resolve_whitelisted_media_path(
                "/save-icon/inst-1/My%20World",
                &instances_root,
                &store_root,
                None,
            )
            .is_ok()
        );
        // Valid SHA-1 CAS icon
        assert!(
            resolve_whitelisted_media_path(
                &format!("/cas-icon/{sha1}"),
                &instances_root,
                &store_root,
                None,
            )
            .is_ok()
        );
        // Valid 64-char SHA-256 catalog icon
        let catalog_icons_dir = store_root.join("caches").join("catalog_icons_v1");
        fs::create_dir_all(&catalog_icons_dir).unwrap();
        let sha256 = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        fs::write(catalog_icons_dir.join(format!("{sha256}.bin")), &png).unwrap();
        assert!(
            resolve_whitelisted_media_path(
                &format!("/catalog-icon/{sha256}"),
                &instances_root,
                &store_root,
                None,
            )
            .is_ok()
        );

        // Red-team traversal attempts MUST fail
        for bad in [
            "/screenshot/../db.sqlite",
            "/screenshot/inst-1/../../db.sqlite",
            "/screenshot%2Finst-1%2F..%2F..%2Fdb.sqlite",
            "/screenshot/inst-1/evil.exe",
            "/save-icon/..%2Finst-1/My%20World",
            "/cas-icon/../../db.sqlite",
            "/catalog-icon/../../db.sqlite",
            "/catalog-icon/not-64-hex",
            "/unknown/inst-1/2026-12-30.png",
        ] {
            assert!(
                resolve_whitelisted_media_path(bad, &instances_root, &store_root, None).is_err(),
                "must block malicious media URI: {bad}"
            );
        }
    }
}
