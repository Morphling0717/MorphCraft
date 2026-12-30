//! Guest-side 3-Tier Room Environment Differential Sync:
//! - Tier 1 (0 bytes): Local read-only CAS hardlink reuse (`store/blobs/<xx>/<sha256>`)
//! - Tier 2 (0 host uplink): Independent Guest-side Modrinth SHA-1 + CurseForge Murmur2 lookup via MCIM
//! - Tier 3 (P2P resumable chunks): `morphcraft:blob_chunk_v1` with streaming SHA-256 verification,
//!   explicit confirmation gate for unverified custom `.jar` mods, pre-sync Time Machine snapshot,
//!   transient `install_job_blob_refs` GC pin protection, and atomic instance commit.

mod executor;
mod io_helpers;
mod planner;

pub use executor::execute_p2p_environment_sync;
pub use planner::preview_p2p_environment_sync;

use std::future::Future;
use std::pin::Pin;

use core_types::{AppResult, SafeJsUint};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::scaffolding::BlobChunkRequest;

pub type BoxChunkFuture<'a> = Pin<Box<dyn Future<Output = AppResult<Vec<u8>>> + Send + 'a>>;

/// Transport abstraction for Tier 3 chunk streaming (SOCKS5 in production, loopback in tests).
pub trait P2pChunkFetcher: Send + Sync {
    fn fetch_chunk<'a>(&'a self, req: BlobChunkRequest) -> BoxChunkFuture<'a>;
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UnverifiedCustomJarDto {
    pub relative_path: String,
    pub file_name: String,
    pub file_size: SafeJsUint,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct P2pSyncPreviewDto {
    pub host_instance_name: String,
    pub mc_version: String,
    pub primary_loader: String,
    pub primary_loader_version: Option<String>,
    pub fingerprint_sha256: String,
    pub matched_local_instance_id: Option<String>,
    pub matched_local_instance_name: Option<String>,
    pub already_synced: bool,
    pub total_files: u32,
    pub cas_reusable_files: u32,
    pub cas_reusable_bytes: SafeJsUint,
    pub public_mirror_files: u32,
    pub public_mirror_bytes: SafeJsUint,
    pub p2p_config_files: u32,
    pub p2p_config_bytes: SafeJsUint,
    pub unchanged_config_files: u32,
    pub to_remove_files: u32,
    pub unverified_custom_jars: Vec<UnverifiedCustomJarDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteP2pSyncReq {
    /// `None` creates a brand-new isolated multiplayer instance; `Some(id)` syncs into an existing instance (with auto backup).
    pub target_instance_id: Option<String>,
    /// Optional custom name when creating a new instance.
    pub new_instance_name: Option<String>,
    /// Explicit Guest confirmation required when `unverified_custom_jars` is non-empty (Gate 4).
    pub allow_unverified_jars: bool,
    /// When `true` (default in UI), prepares Vanilla + Loader + Java runtime after file sync.
    pub prepare_game_runtime: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct P2pSyncResultDto {
    pub instance_id: String,
    pub instance_name: String,
    pub created_new_instance: bool,
    pub backup_snapshot_id: Option<String>,
    pub cas_reused_files: u32,
    pub mirror_downloaded_files: u32,
    pub p2p_transferred_files: u32,
    pub removed_files: u32,
    pub fingerprint_sha256: String,
}
