#![warn(clippy::large_futures)]

//! `core-installer`: Mojang version catalog classification, target-JVM-aware Rules engine,
//! immutable ordered component stack synthesis & pure-function launch normalization,
//! Java 8 micro-bridges & single-JVM processor pipeline, and all 6 mod loaders
//! (`Fabric`, `Quilt`, `Forge`, `NeoForge`, `OptiFine`, `LiteLoader`).

pub mod catalog_disk_cache;
pub mod component;
pub mod loaders;
pub mod manifest;
pub mod normalizer;
pub mod processors;
pub mod synthesizer;
pub mod vanilla;
pub mod version_json;

pub use catalog_disk_cache::set_installer_catalog_cache_dir;
pub use component::{
    ComponentPatch, LibrarySlotKey, LoaderKind, MavenCoordinate, PRIORITY_LITELOADER,
    PRIORITY_LOADER, PRIORITY_LWJGL, PRIORITY_MC, PRIORITY_OPTIFINE, UID_CLEANROOM, UID_FABRIC,
    UID_FORGE, UID_LEGACY_FABRIC, UID_LITELOADER, UID_LWJGL2, UID_LWJGL3, UID_MINECRAFT,
    UID_NEOFORGE, UID_OPTIFINE, UID_QUILT, compare_versions, is_primary_loader_uid,
    validate_component_compatibility, validate_component_uid,
};
pub use loaders::{
    DetectedLocalLoader, LoaderVersionSummary, OptiFineInstallerMeta, detect_local_loader_jar,
    ensure_optifine_artifacts_ready, fetch_loader_versions, install_fabric_or_quilt,
    install_forge_or_neoforge, install_liteloader, install_optifine,
    neoforge_version_to_mc_version, parse_optifine_config_class, strip_zip_entries_raw_copy,
    validate_jar_internal_checksums,
};
pub use manifest::{
    LatestVersions, MOJANG_VERSION_MANIFEST_V2_URL, MinecraftVersionSummary, VersionCatalog,
    VersionCategory, derive_major_group, fetch_version_catalog,
};
pub use normalizer::{
    BRIDGE_COORDINATE, MAIN_BOOTSTRAPLAUNCHER, MAIN_LAUNCHWRAPPER, MAIN_MODLAUNCHER,
    NormalizedLaunchManifest, TWEAKER_FML, TWEAKER_LITELOADER, TWEAKER_OPTIFINE,
    TWEAKER_OPTIFINE_FORGE, normalize_manifest_for_launch,
};
pub use processors::{
    MULTI_JAR_LAUNCHER_CLASS, ModernInstallProfile, ProcessorSpec, TRANSFORMER_DISCOVERY_JAR,
    ensure_transformer_discovery_bridge, is_empty_or_corrupt_zip, is_processor_output_directory,
    run_modern_install_processors, try_handle_download_mojmaps, verify_zip_entries_crc32,
};
pub use synthesizer::{
    BuiltinDefenses, LegacyFmlLibSpec, component_patch_file_path, is_lwjgl_family_library,
    load_cached_component_patch, resolve_component_row, rewrite_lwjgl_patch_version,
    sanitize_version_filename, save_component_patch, synthesize_builtin_defenses,
    synthesize_vanilla_components,
};
pub use vanilla::{
    ModdedInstanceSpec, PreparedVanillaEnvironment, create_modded_instance_record,
    create_modded_instance_record_with_id, create_vanilla_instance_record,
    ensure_vanilla_files_ready, ensure_vanilla_version_json_cached,
    invalidate_instance_install_lock, prepare_instance_environment,
};
pub use version_json::{
    ArgumentEntry, AssetIndexRef, DownloadArtifact, LibrarySpec, RuleSpec, RuntimeContext,
    StringOrVec, VersionArguments, VersionDownloads, VersionJson, evaluate_rules,
    maven_coord_to_path, resolve_native_classifier,
};
