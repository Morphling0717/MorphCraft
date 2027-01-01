use core_storage::ContentDomain;
use core_types::SafeJsUint;
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PlatformSource {
    Modrinth,
    CurseForge,
}

impl PlatformSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Modrinth => "modrinth",
            Self::CurseForge => "curseforge",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Modrinth => "Modrinth",
            Self::CurseForge => "CurseForge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ResourceKind {
    Mod,
    Modpack,
    ResourcePack,
    ShaderPack,
}

impl ResourceKind {
    pub fn as_modrinth_project_type(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Modpack => "modpack",
            Self::ResourcePack => "resourcepack",
            Self::ShaderPack => "shader",
        }
    }

    pub fn curseforge_class_id(self) -> u32 {
        match self {
            Self::Mod => 6,
            Self::Modpack => 4471,
            Self::ResourcePack => 12,
            Self::ShaderPack => 6552,
        }
    }

    pub fn from_curseforge_class_id(class_id: u32) -> Option<Self> {
        match class_id {
            6 => Some(Self::Mod),
            4471 => Some(Self::Modpack),
            12 => Some(Self::ResourcePack),
            6552 | 4546 => Some(Self::ShaderPack),
            _ => None,
        }
    }

    pub fn content_domain(self) -> Option<ContentDomain> {
        match self {
            Self::Mod => Some(ContentDomain::Mods),
            Self::ResourcePack => Some(ContentDomain::ResourcePacks),
            Self::ShaderPack => Some(ContentDomain::ShaderPacks),
            Self::Modpack => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SearchSortOrder {
    #[default]
    Relevance,
    Downloads,
    Updated,
    Newest,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSearchReq {
    pub platform: PlatformSource,
    pub kind: ResourceKind,
    pub query: String,
    pub mc_version: Option<String>,
    pub loader: Option<String>,
    pub sort: SearchSortOrder,
    pub offset: u32,
    pub limit: u32,
    pub target_instance_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlatformProjectSummaryDto {
    pub platform: PlatformSource,
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub zh_title: Option<String>,
    pub abbr: Option<String>,
    pub author: String,
    pub summary: String,
    pub zh_summary: Option<String>,
    pub icon_url: Option<String>,
    #[serde(default)]
    pub cached_icon_media_key: Option<String>,
    pub downloads: SafeJsUint,
    pub categories: Vec<String>,
    pub loaders: Vec<String>,
    pub mc_versions: Vec<String>,
    pub mcmod_url: Option<String>,
    pub website_url: Option<String>,
    pub installed_in_target: bool,
    pub installed_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSearchResultDto {
    pub items: Vec<PlatformProjectSummaryDto>,
    pub total_hits: u32,
    pub offset: u32,
    pub limit: u32,
    pub translated_query: Option<String>,
    pub used_mcmod_dict: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlatformFileDto {
    pub file_name: String,
    pub download_url: Option<String>,
    pub size_bytes: SafeJsUint,
    pub primary: bool,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub md5: Option<String>,
    pub murmur2: Option<u32>,
    pub blocked_distribution: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PlatformDependencyKind {
    Required,
    Optional,
    Incompatible,
    Embedded,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlatformDependencyDto {
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub file_name: Option<String>,
    pub kind: PlatformDependencyKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlatformVersionDto {
    pub platform: PlatformSource,
    pub project_id: String,
    pub version_id: String,
    pub version_number: String,
    pub name: String,
    pub release_channel: String,
    pub published_at: String,
    pub mc_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub files: Vec<PlatformFileDto>,
    pub dependencies: Vec<PlatformDependencyDto>,
    pub download_count: SafeJsUint,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedDependencyItemDto {
    pub platform: PlatformSource,
    pub project_id: String,
    pub slug: String,
    pub version_id: String,
    pub title: String,
    pub zh_title: Option<String>,
    pub version_number: String,
    pub file_name: String,
    pub size_bytes: SafeJsUint,
    pub is_root: bool,
    pub already_installed: bool,
    pub matched_reason: Option<String>,
    pub blocked_distribution: bool,
    pub website_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResourceInstallPlanDto {
    pub instance_id: String,
    pub target_domain: String,
    pub items: Vec<ResolvedDependencyItemDto>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInspectionDto {
    pub versions: Vec<PlatformVersionDto>,
    pub recommended_version_id: Option<String>,
    pub default_install_plan: Option<ResourceInstallPlanDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlatformResourceReq {
    pub instance_id: String,
    pub platform: PlatformSource,
    pub kind: ResourceKind,
    pub project_id: String,
    pub version_id: String,
    pub include_dependencies: bool,
    pub replace_existing_relative_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BatchResourceSelectionItem {
    pub platform: PlatformSource,
    pub project_id: String,
    pub title_hint: Option<String>,
    pub version_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstallBatchPlatformResourcesReq {
    pub instance_id: String,
    pub kind: ResourceKind,
    pub items: Vec<BatchResourceSelectionItem>,
    pub include_dependencies: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlatformResourceReportDto {
    pub installed_count: u32,
    pub skipped_already_installed: u32,
    pub queued_for_exit: u32,
    pub migrated_shader_config: bool,
    pub blocked_session_id: Option<String>,
    pub blocked_items: Vec<BlockedModItemDto>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ModpackFormat {
    Mrpack,
    Mcbbs,
    CurseForge,
    MultiMc,
    Hmcl,
}

impl ModpackFormat {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Mrpack => "Modrinth (.mrpack)",
            Self::Mcbbs => "MCBBS 整合包",
            Self::CurseForge => "CurseForge 整合包",
            Self::MultiMc => "MultiMC / Prism 整合包",
            Self::Hmcl => "HMCL 整合包",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModpackOptionalFileDto {
    pub path: String,
    pub name: String,
    pub summary: Option<String>,
    pub size_bytes: SafeJsUint,
    pub default_selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LocalModpackInspectionDto {
    pub archive_path: String,
    pub format: ModpackFormat,
    pub name: String,
    pub version: String,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub mc_version: String,
    pub primary_loader: String,
    pub primary_loader_version: Option<String>,
    pub optifine_version: Option<String>,
    pub liteloader_version: Option<String>,
    pub remote_file_count: u32,
    pub bundled_override_count: u32,
    pub optional_files: Vec<ModpackOptionalFileDto>,
    pub min_memory_mb: Option<u32>,
    pub extra_jvm_args: Option<String>,
    pub warnings: Vec<String>,
}

/// Persisted in `instances.modpack_meta_json` so any modpack-derived instance knows its upstream
/// origin and installed version for one-click update checks and 3-way in-place upgrades.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceModpackMeta {
    pub format: ModpackFormat,
    pub platform: Option<PlatformSource>,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub pack_name: String,
    pub pack_version: String,
    pub author: Option<String>,
    pub icon_url: Option<String>,
    pub updated_at_ms: SafeJsUint,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum InstallModpackSource {
    LocalArchive {
        archive_path: String,
    },
    OnlinePlatform {
        platform: PlatformSource,
        project_id: String,
        version_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstallModpackReq {
    pub source: InstallModpackSource,
    pub instance_name: Option<String>,
    /// `None` uses each optional file's `default_selected` value; `Some(paths)` (including empty `[]`)
    /// applies the user's explicit selection verbatim.
    #[serde(default)]
    pub selected_optional_paths: Option<Vec<String>>,
    pub auto_prepare_runtime: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstallModpackResultDto {
    pub instance_id: String,
    pub instance_name: String,
    pub installed_cas_files: u32,
    pub extracted_overrides: u32,
    pub blocked_session_id: Option<String>,
    pub blocked_items: Vec<BlockedModItemDto>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewModpackUpdateReq {
    pub instance_id: String,
    pub source: InstallModpackSource,
    #[serde(default)]
    pub selected_optional_paths: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteModpackUpdateReq {
    pub instance_id: String,
    pub source: InstallModpackSource,
    #[serde(default)]
    pub selected_optional_paths: Option<Vec<String>>,
    pub auto_prepare_runtime: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ModpackOverrideDiffKind {
    FastForwardToNew,
    KeepUserModified,
    CleanRemovedUpstream,
    DetachToUserFile,
    ConflictBackupUserAndApplyNew,
    ConflictKeepUserAndWritePackNew,
    AddNew,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModpackOverrideDiffItemDto {
    pub relative_path: String,
    pub action: ModpackOverrideDiffKind,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModpackUpdatePlanDto {
    pub instance_id: String,
    pub current_pack_name: String,
    pub current_pack_version: String,
    pub target_pack_name: String,
    pub target_pack_version: String,
    pub current_mc_version: String,
    pub target_mc_version: String,
    pub current_loader: String,
    pub target_loader: String,
    pub target_loader_version: Option<String>,
    pub mods_to_add: u32,
    pub mods_to_update: u32,
    pub mods_to_remove: u32,
    pub user_files_preserved: u32,
    pub locked_files_preserved: u32,
    pub disabled_states_preserved: u32,
    pub overrides_fast_forward: u32,
    pub overrides_keep_user_modified: u32,
    pub overrides_conflicts: Vec<ModpackOverrideDiffItemDto>,
    pub overrides_added: u32,
    pub overrides_removed: u32,
    pub saves_protected: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModpackUpdateResultDto {
    pub instance_id: String,
    pub backup_snapshot_id: String,
    pub applied_version: String,
    pub mods_added: u32,
    pub mods_updated: u32,
    pub mods_removed: u32,
    pub user_files_preserved: u32,
    pub locked_files_preserved: u32,
    pub disabled_states_preserved: u32,
    pub overrides_updated: u32,
    pub overrides_preserved_user: u32,
    pub conflict_backup_files: Vec<String>,
    pub saves_untouched: bool,
    pub blocked_session_id: Option<String>,
    pub blocked_items: Vec<BlockedModItemDto>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BlockedModItemDto {
    pub key: String,
    pub project_id: String,
    pub file_id: String,
    pub file_name: String,
    pub expected_size: SafeJsUint,
    pub expected_sha1: Option<String>,
    pub expected_md5: Option<String>,
    pub download_page_url: String,
    pub captured: bool,
    pub captured_path: Option<String>,
    pub status_message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BlockedDownloadSessionDto {
    pub session_id: String,
    pub instance_id: Option<String>,
    pub watched_dirs: Vec<String>,
    pub items: Vec<BlockedModItemDto>,
    pub completed_count: u32,
    pub total_count: u32,
    pub all_captured: bool,
    pub canceled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceModpackUpdateCheckDto {
    pub instance_id: String,
    pub meta: Option<InstanceModpackMeta>,
    pub available_versions: Vec<PlatformVersionDto>,
    pub has_newer_version: bool,
    pub latest_version: Option<PlatformVersionDto>,
}
