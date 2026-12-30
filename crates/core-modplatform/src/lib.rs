//! `core-modplatform`: Four-in-one Chinese Minecraft resource ecosystem
//! (Modrinth + CurseForge + MCIM domestic mirror + embedded MCMOD bilingual dictionary),
//! 4-dimensional recursive `Required` dependency resolver, 5-format modpack importer,
//! 4-tier CurseForge blocked-file resolver + watcher, and true 3-way lossless in-place modpack updater.

#![warn(clippy::large_futures)]

pub mod blocked_watcher;
pub mod curseforge;
pub mod installer;
pub mod mcim_translate;
pub mod mcmod_dict;
pub mod models;
pub mod modpack;
pub mod modrinth;
pub mod resolver;
pub mod updater;

pub use blocked_watcher::{
    BlockedCaptureCallback, BlockedDownloadRegistry, BlockedFileSpec, ResolvedBlockedBlob,
    Tier12ResolutionReport, is_browser_temp_download, make_instance_capture_callback,
    resolve_blocked_files_tier1_and_2,
};
pub use curseforge::{
    CfFileDetail, CfModDetail, CurseForgeClient, build_curseforge_download_page_url,
    cf_file_detail_to_version_dto, loader_to_cf_enum, sanitize_curseforge_external_url,
};
pub use installer::{
    download_and_ingest_platform_file, install_platform_resource, sanitize_platform_filename,
    sanitize_platform_filename_for_domain,
};
pub use mcim_translate::fetch_mcim_zh_summaries;
pub use mcmod_dict::{
    McmodDictionary, McmodEntry, TranslatedSearchQuery, contains_cjk, decode_hmcl_csv_field,
    extract_ascii_query_tokens,
};
pub use models::{
    BlockedDownloadSessionDto, BlockedModItemDto, ExecuteModpackUpdateReq, InstallModpackReq,
    InstallModpackResultDto, InstallModpackSource, InstallPlatformResourceReportDto,
    InstallPlatformResourceReq, InstanceModpackMeta, InstanceModpackUpdateCheckDto,
    LocalModpackInspectionDto, ModpackFormat, ModpackOptionalFileDto, ModpackOverrideDiffItemDto,
    ModpackOverrideDiffKind, ModpackUpdatePlanDto, ModpackUpdateResultDto, PlatformDependencyDto,
    PlatformDependencyKind, PlatformFileDto, PlatformProjectSummaryDto, PlatformSearchReq,
    PlatformSearchResultDto, PlatformSource, PlatformVersionDto, PreviewModpackUpdateReq,
    ResolvedDependencyItemDto, ResourceInstallPlanDto, ResourceKind, SearchSortOrder,
};
pub use modpack::{
    ModpackOverrideEntry, ModpackRemoteFile, ModpackRemoteSource, NormalizedModpackSpec,
    archive_guard::{
        classify_cas_domain_for_override, decode_zip_entry_name, is_protected_user_save_path,
        is_user_preference_override, sanitize_archive_rel_path,
    },
    normalize_modpack_loader_version, parse_modpack_archive, sanitize_modpack_jvm_args,
};
pub use modrinth::ModrinthClient;
pub use resolver::{
    CF_FABRIC_API_ID, CF_QFAPI_ID, InstalledIndex, MAX_DEPENDENCY_DEPTH, MR_FABRIC_API_ID,
    MR_QFAPI_ID, ResolvedDownloadEntry, ResolvedInstallGraph, compatible_loaders_for_instance,
    filename_skeleton, pick_best_version, quilt_replacement_project_id,
    resolve_resource_install_plan, resolve_resource_install_plan_with_clients,
    search_platform_resources,
};
pub use updater::{
    check_instance_modpack_updates, execute_modpack_in_place_update, install_modpack_as_instance,
    instance_game_dir, preview_modpack_update,
};
