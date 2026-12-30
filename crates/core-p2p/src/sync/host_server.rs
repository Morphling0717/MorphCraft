//! Host-side read-only allowlisted manifest & chunk server for `morphcraft:room_manifest_v1`
//! and `morphcraft:blob_chunk_v1`.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use core_types::{AppError, AppResult, ResolvedAppPaths};

use crate::scaffolding::{
    BlobChunkRequest, HostSyncProvider, MAX_BLOB_CHUNK_BYTES, STATUS_BAD_REQUEST, STATUS_FORBIDDEN,
    STATUS_INTERNAL_ERROR, STATUS_NOT_FOUND,
};
use crate::sync::manifest::RoomSyncManifest;

/// Serves ONLY files explicitly present in the active Host `RoomSyncManifest`, enforcing
/// `dunce::canonicalize` root containment on every chunk read to defeat symlink swaps.
pub struct HostFileSyncProvider {
    manifest: RoomSyncManifest,
    manifest_json: Vec<u8>,
    allowlist: HashMap<String, (PathBuf, u64)>,
    allowed_roots: Vec<PathBuf>,
}

impl HostFileSyncProvider {
    pub fn new(
        manifest: RoomSyncManifest,
        allowlist: HashMap<String, (PathBuf, u64)>,
        game_dir: &Path,
        paths: &ResolvedAppPaths,
    ) -> AppResult<Self> {
        let manifest_json = serde_json::to_vec(&manifest)?;
        let mut allowed_roots = Vec::new();
        if let Ok(canon_game) = dunce::canonicalize(game_dir) {
            allowed_roots.push(canon_game);
        }
        if let Ok(canon_store) = dunce::canonicalize(&paths.store_dir) {
            allowed_roots.push(canon_store);
        }
        if allowed_roots.is_empty() {
            return Err(AppError::Internal(
                "无法解析房主版本目录或 CAS 目录的规范路径".to_string(),
            ));
        }
        Ok(Self {
            manifest,
            manifest_json,
            allowlist,
            allowed_roots,
        })
    }

    pub fn manifest(&self) -> &RoomSyncManifest {
        &self.manifest
    }
}

impl HostSyncProvider for HostFileSyncProvider {
    fn manifest_json_bytes(&self) -> Vec<u8> {
        self.manifest_json.clone()
    }

    fn read_blob_chunk(&self, req: &BlobChunkRequest) -> Result<Vec<u8>, (u8, String)> {
        let Some((disk_path, declared_size)) = self.allowlist.get(&req.relative_path) else {
            return Err((
                STATUS_FORBIDDEN,
                format!("path not in room manifest allowlist: {}", req.relative_path),
            ));
        };

        let max_len = req.max_bytes.min(MAX_BLOB_CHUNK_BYTES) as usize;
        if max_len == 0 {
            return Err((STATUS_BAD_REQUEST, "max_bytes cannot be 0".to_string()));
        }

        let canonical = dunce::canonicalize(disk_path)
            .map_err(|_| (STATUS_NOT_FOUND, "target file missing on host".to_string()))?;
        if !self.allowed_roots.iter().any(|r| canonical.starts_with(r)) {
            return Err((
                STATUS_FORBIDDEN,
                "canonical path escaped allowed host roots".to_string(),
            ));
        }

        let mut f = File::open(&canonical).map_err(|_| {
            (
                STATUS_NOT_FOUND,
                "failed to open allowlisted file".to_string(),
            )
        })?;
        let actual_len = f.metadata().map(|m| m.len()).unwrap_or(*declared_size);
        if req.offset >= actual_len {
            return Ok(Vec::new());
        }

        f.seek(SeekFrom::Start(req.offset)).map_err(|e| {
            (
                STATUS_INTERNAL_ERROR,
                format!("seek failed at offset {}: {e}", req.offset),
            )
        })?;

        let remaining = (actual_len - req.offset).min(max_len as u64) as usize;
        let mut buf = vec![0u8; remaining];
        let mut filled = 0usize;
        while filled < remaining {
            let n = f
                .read(&mut buf[filled..])
                .map_err(|e| (STATUS_INTERNAL_ERROR, format!("chunk read failed: {e}")))?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        buf.truncate(filled);
        Ok(buf)
    }
}
