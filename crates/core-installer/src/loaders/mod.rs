pub mod catalog;
pub mod detector;
pub mod fabric_quilt;
pub mod forge_neoforge;
pub mod liteloader;
pub mod optifine;

pub use catalog::{LoaderVersionSummary, fetch_loader_versions, neoforge_version_to_mc_version};
pub use detector::{DetectedLocalLoader, detect_local_loader_jar};
pub use fabric_quilt::install_fabric_or_quilt;
pub use forge_neoforge::{install_forge_or_neoforge, validate_jar_internal_checksums};
pub use liteloader::install_liteloader;
pub use optifine::{
    OptiFineInstallerMeta, ensure_optifine_artifacts_ready, install_optifine,
    parse_optifine_config_class, strip_zip_entries_raw_copy,
};
