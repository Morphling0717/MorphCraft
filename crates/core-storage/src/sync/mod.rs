pub mod content_list;
pub mod dir_probe;
pub mod importer;
pub mod scanner;

use std::path::{Path, PathBuf};

use core_types::SafeJsUint;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::linker::LinkMode;
use crate::mutations::PendingMutationDto;
use crate::parsers::sniffer::DroppedPathAction;

pub use content_list::list_instance_content_dtos;
pub use dir_probe::{invalidate_synced_dir_fingerprint, peek_clean_synced_dir_report};
pub use importer::{import_local_paths_to_instance, inspect_dropped_paths_batch};
pub use scanner::sync_instance_content;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ContentDomain {
    Mods,
    ResourcePacks,
    ShaderPacks,
}

impl ContentDomain {
    pub const fn as_dir_name(self) -> &'static str {
        match self {
            Self::Mods => "mods",
            Self::ResourcePacks => "resourcepacks",
            Self::ShaderPacks => "shaderpacks",
        }
    }

    pub const fn all() -> [Self; 3] {
        [Self::Mods, Self::ResourcePacks, Self::ShaderPacks]
    }

    pub fn from_relative_path(rel: &str) -> Option<Self> {
        let lower = rel.to_ascii_lowercase();
        if lower.starts_with("mods/") {
            Some(Self::Mods)
        } else if lower.starts_with("resourcepacks/") {
            Some(Self::ResourcePacks)
        } else if lower.starts_with("shaderpacks/") {
            Some(Self::ShaderPacks)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceContentItemDto {
    pub relative_path: String,
    pub domain: ContentDomain,
    pub file_name: String,
    pub enabled: bool,
    pub link_mode: LinkMode,
    pub origin: String,
    pub version_locked: bool,
    pub blob_sha256: String,
    pub sha1: String,
    pub file_size: SafeJsUint,
    pub resource_type: String,
    pub mod_id: Option<String>,
    pub display_name: String,
    pub mod_version: Option<String>,
    pub loader_flags: Vec<String>,
    pub provided_mod_ids: Vec<String>,
    pub mixin_configs: Vec<String>,
    pub max_class_major: Option<u32>,
    pub icon_media_key: Option<String>,
    pub icon_data_uri: Option<String>,
    pub updated_at_ms: SafeJsUint,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceContentListDto {
    pub items: Vec<InstanceContentItemDto>,
    pub pending_mutations: Vec<PendingMutationDto>,
    pub is_running: bool,
    pub has_copied_items: bool,
    pub total_bytes: SafeJsUint,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSyncReport {
    pub scanned_files: u32,
    pub cache_hits: u32,
    pub newly_ingested: u32,
    pub removed_records: u32,
    #[serde(default)]
    pub updated_records: u32,
    pub skipped_errors: u32,
    pub hardlinked_count: u32,
    pub copied_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportedItemSummary {
    pub source_path: String,
    pub action: DroppedPathAction,
    pub target_label: String,
    pub status: String,
    pub detail: String,
    pub link_mode: Option<LinkMode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportPathsReport {
    pub installed_count: u32,
    pub queued_count: u32,
    pub skipped_count: u32,
    pub warning_count: u32,
    pub error_count: u32,
    pub auto_snapshot_id: Option<String>,
    pub vanilla_mod_warning: bool,
    pub items: Vec<ImportedItemSummary>,
}

/// Computes the physical disk path inside `<game_dir>` for a logical `relative_path` + `enabled` state.
pub fn disk_path_for_instance_file(game_dir: &Path, relative_path: &str, enabled: bool) -> PathBuf {
    if enabled {
        game_dir.join(relative_path)
    } else {
        game_dir.join(format!("{relative_path}.disabled"))
    }
}

/// Returns true if a base filename (with `.disabled` already stripped) belongs to CAS-managed content.
pub fn is_managed_filename(domain: ContentDomain, base_name: &str) -> bool {
    let trimmed = base_name.trim();
    if trimmed.is_empty() || trimmed.starts_with('.') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "desktop.ini" | "thumbs.db" | ".ds_store" | "readme.txt"
    ) {
        return false;
    }
    match domain {
        ContentDomain::Mods => {
            lower.ends_with(".jar")
                || lower.ends_with(".litemod")
                || lower.ends_with(".jar.zip")
                || lower.ends_with(".jar.1")
                || lower.ends_with(".apk")
                || lower.ends_with(".zip")
        }
        ContentDomain::ResourcePacks | ContentDomain::ShaderPacks => lower.ends_with(".zip"),
    }
}

pub(crate) const fn default_resource_type_for_domain(domain: ContentDomain) -> &'static str {
    match domain {
        ContentDomain::Mods => "mod",
        ContentDomain::ResourcePacks => "resourcepack",
        ContentDomain::ShaderPacks => "shaderpack",
    }
}
