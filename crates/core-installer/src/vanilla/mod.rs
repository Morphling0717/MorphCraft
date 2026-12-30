mod assets_and_lock;
mod download_batch;
mod environment;
mod instance_init;

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use core_db::{Database, InstanceRow};
use core_java::{JavaArch, JavaRuntimeInfo};
use core_net::{ExpectedHash, NetClient};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};

use crate::component::LoaderKind;
use crate::version_json::VersionJson;

pub use self::assets_and_lock::invalidate_instance_install_lock;
pub use self::environment::{ensure_vanilla_files_ready, ensure_vanilla_version_json_cached};
pub use self::instance_init::{
    create_modded_instance_record, create_modded_instance_record_with_id,
    create_vanilla_instance_record,
};

#[derive(Debug, Clone)]
pub struct PreparedVanillaEnvironment {
    pub version_json: VersionJson,
    pub client_jar: PathBuf,
    pub client_jar_filename: String,
    pub java_runtime: JavaRuntimeInfo,
    pub classpath_jars: Vec<PathBuf>,
    pub native_jars: Vec<(PathBuf, Vec<String>)>,
    pub assets_root: PathBuf,
    pub virtual_assets_dir: Option<PathBuf>,
    pub map_to_resources_dir: Option<PathBuf>,
    /// Extra JVM arguments produced by L2 static defenses (Log4j2, pre-1.6 FML) & ModLauncher bridge.
    pub extra_jvm_args: Vec<String>,
    /// True when `< 1.6` Forge requires an instance-local copy of `client.jar` with Mojang certs stripped.
    pub strip_client_jar_signatures: bool,
}

#[derive(Debug, Clone)]
pub struct ModdedInstanceSpec {
    pub name: String,
    pub mc_version: String,
    pub primary_loader: LoaderKind,
    pub primary_version: Option<String>,
    pub optifine_version: Option<String>,
    pub liteloader_version: Option<String>,
}

/// Unified instance environment preparer (alias of `ensure_vanilla_files_ready`):
/// Handles both Vanilla and arbitrary composite component stacks (`Fabric`, `Quilt`, `Forge`,
/// `NeoForge`, `OptiFine`, `LiteLoader`, L3 custom overrides) with zero mutation of cached manifests.
pub async fn prepare_instance_environment(
    net: &NetClient,
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<PreparedVanillaEnvironment> {
    ensure_vanilla_files_ready(net, db, paths, instance, game_dir, task_node).await
}

pub fn expected_java_arch_for_instance(arch: JavaArch) -> JavaArch {
    arch
}

/// Validates and converts an optional SHA-1 hex string into `ExpectedHash::Sha1`,
/// safely ignoring empty strings (`""`) or malformed placeholders from L3 custom patches.
pub(crate) fn non_empty_sha1(raw: Option<&str>) -> Option<ExpectedHash> {
    raw.map(str::trim)
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|s| ExpectedHash::Sha1(s.to_ascii_lowercase()))
}

pub(super) fn existing_hashless_artifact_ready(dst: &Path, expected_size: Option<u64>) -> bool {
    let Ok(meta) = fs::metadata(dst) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    expected_size.is_none_or(|sz| sz == 0 || meta.len() == sz)
}

/// Validates a single path segment (such as `mc_version`, `instance_id`, or loader artifact version)
/// so it cannot traverse directories or inject drive prefixes.
pub(crate) fn validate_safe_single_segment<'a>(raw: &'a str, label: &str) -> AppResult<&'a str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 160
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.chars().any(char::is_control)
    {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: format!("非法的 {label} 路径段，已拦截路径穿越"),
        });
    }
    let mut comps = Path::new(trimmed).components();
    if !matches!(comps.next(), Some(Component::Normal(_))) || comps.next().is_some() {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: format!("非法的 {label} 路径段，已拦截路径穿越"),
        });
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_empty_sha1_rejects_empty_and_malformed_hashes() {
        assert!(non_empty_sha1(None).is_none());
        assert!(non_empty_sha1(Some("")).is_none());
        assert!(non_empty_sha1(Some("   ")).is_none());
        assert!(non_empty_sha1(Some("deadbeef")).is_none());
        assert!(non_empty_sha1(Some("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz")).is_none());
        let valid = "0123456789ABCDEF0123456789abcdef01234567";
        assert!(matches!(
            non_empty_sha1(Some(valid)),
            Some(ExpectedHash::Sha1(ref h)) if h == &valid.to_ascii_lowercase()
        ));
    }

    #[test]
    fn existing_hashless_artifact_ready_allows_warm_offline_launch() {
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("lib.jar");
        assert!(!existing_hashless_artifact_ready(&jar, None));

        fs::write(&jar, b"").unwrap();
        assert!(!existing_hashless_artifact_ready(&jar, None));

        fs::write(&jar, b"12345678").unwrap();
        assert!(existing_hashless_artifact_ready(&jar, None));
        assert!(existing_hashless_artifact_ready(&jar, Some(8)));
        assert!(!existing_hashless_artifact_ready(&jar, Some(16)));
    }

    #[test]
    fn validate_safe_single_segment_blocks_traversal_and_allows_all_mc_eras() {
        for valid in [
            "1.21.4",
            "26.4.1",
            "24w14potato",
            "b1.7.3",
            "rd-132211",
            "1.7.10-pre4",
        ] {
            assert_eq!(
                validate_safe_single_segment(valid, "mc_version").unwrap(),
                valid
            );
        }
        for bad in ["", "..", "../evil", "1.20/../../etc", "C:evil", "a\\b"] {
            assert!(validate_safe_single_segment(bad, "mc_version").is_err());
        }
    }
}
