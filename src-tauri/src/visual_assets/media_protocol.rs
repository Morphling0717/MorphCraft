use std::fs;
use std::path::{Component, Path, PathBuf};

use tauri::http::{Request, Response, StatusCode};

use crate::state::AppState;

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
    } else {
        None
    }
}

fn empty_response(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Access-Control-Allow-Origin", "*")
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(Vec::new())
        .expect("build status response")
}

/// Resolves a whitelisted `mcmedia` path (`screenshot/<inst>/<file>`, `save-icon/<inst>/<world>`,
/// or `cas-icon/<sha1>`) strictly to a verified non-symlink image file on disk.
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

    let (target_path, mime) = match parts.as_slice() {
        ["screenshot", instance_id, file_name] => {
            if !is_safe_single_segment(instance_id) || !is_safe_single_segment(file_name) {
                return Err(StatusCode::FORBIDDEN);
            }
            let mime = detect_image_mime(file_name).ok_or(StatusCode::FORBIDDEN)?;
            let base = known_game_dir
                .map(Path::to_path_buf)
                .unwrap_or_else(|| instances_root.join(instance_id));
            (base.join("screenshots").join(file_name), mime)
        }
        ["save-icon", instance_id, world_folder] => {
            if !is_safe_single_segment(instance_id) || !is_safe_single_segment(world_folder) {
                return Err(StatusCode::FORBIDDEN);
            }
            let base = known_game_dir
                .map(Path::to_path_buf)
                .unwrap_or_else(|| instances_root.join(instance_id));
            (
                base.join("saves").join(world_folder).join("icon.png"),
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
    Ok((target_path, mime))
}

pub fn handle_mcmedia_request(state: &AppState, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let raw_path = request.uri().path();
    let decoded_probe = percent_decode_utf8(raw_path.trim_start_matches('/')).unwrap_or_default();
    let segs: Vec<&str> = decoded_probe.trim_matches('/').split('/').collect();
    let known_dir = if segs.len() >= 2 {
        state.visuals.lookup_instance_game_dir(segs[1])
    } else {
        None
    };

    let (file_path, mime) = match resolve_whitelisted_media_path(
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

    Response::builder()
        .status(StatusCode::OK)
        .header("Access-Control-Allow-Origin", "*")
        .header("Content-Type", mime)
        .header("Cache-Control", "public, max-age=300")
        .body(bytes)
        .unwrap_or_else(|_| empty_response(StatusCode::INTERNAL_SERVER_ERROR))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_assets::procedural_blocks::encode_rgba_png;

    #[test]
    fn blocks_path_traversal_and_serves_only_whitelisted_instance_media() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let instances_root = tmp.path().join("instances");
        let store_root = tmp.path().join("store");
        let shot_dir = instances_root.join("inst-1").join("screenshots");
        let save_dir = instances_root.join("inst-1").join("saves").join("My World");
        let icons_dir = store_root.join("icons");
        fs::create_dir_all(&shot_dir).unwrap();
        fs::create_dir_all(&save_dir).unwrap();
        fs::create_dir_all(&icons_dir).unwrap();

        let png = encode_rgba_png(2, 2, &[255u8; 16]);
        fs::write(shot_dir.join("2026-12-30.png"), &png).unwrap();
        fs::write(save_dir.join("icon.png"), &png).unwrap();
        fs::write(tmp.path().join("db.sqlite"), b"secret").unwrap();
        let sha1 = "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2";
        fs::write(icons_dir.join(format!("{sha1}.png")), &png).unwrap();

        // Valid convertFileSrc-encoded path (%2F separators)
        assert!(
            resolve_whitelisted_media_path(
                "/screenshot%2Finst-1%2F2026-12-30.png",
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

        // Red-team traversal attempts MUST fail
        for bad in [
            "/screenshot/../db.sqlite",
            "/screenshot/inst-1/../../db.sqlite",
            "/screenshot%2Finst-1%2F..%2F..%2Fdb.sqlite",
            "/screenshot/inst-1/evil.exe",
            "/save-icon/..%2Finst-1/My%20World",
            "/cas-icon/../../db.sqlite",
            "/unknown/inst-1/2026-12-30.png",
        ] {
            assert!(
                resolve_whitelisted_media_path(bad, &instances_root, &store_root, None).is_err(),
                "must block malicious media URI: {bad}"
            );
        }
    }
}
