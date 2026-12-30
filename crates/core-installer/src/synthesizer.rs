use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use core_db::InstanceComponentRow;
use core_types::{AppError, AppResult, ResolvedAppPaths};
use parking_lot::Mutex as SyncMutex;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

use crate::component::{
    ComponentPatch, MavenCoordinate, PRIORITY_LWJGL, PRIORITY_MC, UID_FORGE, UID_LWJGL2,
    UID_LWJGL3, UID_MINECRAFT, compare_versions, validate_component_uid,
};
use crate::version_json::{
    DownloadArtifact, LibrarySpec, OsRule, RuleSpec, VersionJson, maven_coord_to_path,
};

type ComponentInstallLockMap = HashMap<(String, String), Arc<AsyncMutex<()>>>;

static COMPONENT_INSTALL_LOCKS: OnceLock<SyncMutex<ComponentInstallLockMap>> = OnceLock::new();

/// Per-`(component_uid, version)` global async mutex preventing two instances concurrently
/// installing the exact same Forge/NeoForge/OptiFine version from racing on shared `store/` files.
pub fn component_install_lock(uid: &str, version: &str) -> Arc<AsyncMutex<()>> {
    let map = COMPONENT_INSTALL_LOCKS.get_or_init(|| SyncMutex::new(HashMap::new()));
    let mut guard = map.lock();
    guard
        .entry((uid.to_string(), version.to_string()))
        .or_insert_with(|| Arc::new(AsyncMutex::new(())))
        .clone()
}

const BUILTIN_PATCHES_RAW: &str = include_str!("../assets/builtin_patches.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyFmlLibSpec {
    pub local_filename: String,
    pub sha1: String,
    pub official_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuiltinPatchesTable {
    log4j2_affected_before: String,
    log4j2_jvm_args: Vec<String>,
    log4j2_java8_extra_args: Vec<String>,
    legacy_fml_libs_152: Vec<LegacyFmlLibSpec>,
}

fn builtin_table() -> BuiltinPatchesTable {
    serde_json::from_str(BUILTIN_PATCHES_RAW).expect("embedded builtin_patches.json is valid JSON")
}

/// Persists a declarative `ComponentPatch` atomically into `store/components/<uid>/<version>.json`.
pub fn save_component_patch(
    paths: &ResolvedAppPaths,
    patch: &ComponentPatch,
) -> AppResult<PathBuf> {
    validate_component_uid(&patch.uid)?;
    let safe_ver = sanitize_version_filename(&patch.version);
    let dir = paths.store_dir.join("components").join(&patch.uid);
    fs::create_dir_all(&dir).map_err(|e| AppError::io("创建组件补丁缓存目录", e))?;

    let target = dir.join(format!("{safe_ver}.json"));
    let tmp = dir.join(format!("{safe_ver}.{}.json.tmp", Uuid::now_v7().simple()));
    let bytes = serde_json::to_vec_pretty(patch)?;
    if let Err(e) = fs::write(&tmp, &bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::io("写入组件补丁临时文件", e));
    }
    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::io("原子提交组件补丁", e));
    }
    Ok(target)
}

/// Loads a cached `ComponentPatch` from `store/components/<uid>/<version>.json`.
pub fn load_cached_component_patch(
    paths: &ResolvedAppPaths,
    uid: &str,
    version: &str,
) -> AppResult<Option<ComponentPatch>> {
    validate_component_uid(uid)?;
    let safe_ver = sanitize_version_filename(version);
    let path = paths
        .store_dir
        .join("components")
        .join(uid)
        .join(format!("{safe_ver}.json"));
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| AppError::io("读取组件补丁缓存", e))?;
    let parsed: ComponentPatch = serde_json::from_str(&raw)?;
    Ok(Some(parsed))
}

/// Resolves an `InstanceComponentRow` into a `ComponentPatch`, applying L3 Geek `custom_patch_json`
/// override when present (automatically enabling `force_override_libraries = true` for intentional downgrades).
pub fn resolve_component_row(
    paths: &ResolvedAppPaths,
    row: &InstanceComponentRow,
) -> AppResult<Option<ComponentPatch>> {
    if !row.enabled {
        return Ok(None);
    }
    if let Some(custom_json) = row
        .custom_patch_json
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut custom: ComponentPatch = serde_json::from_str(custom_json).map_err(|e| {
            AppError::Validation(format!(
                "解析组件 {} 的自定义补丁 JSON 失败: {e}",
                row.component_uid
            ))
        })?;
        custom.uid = row.component_uid.clone();
        custom.priority_order = row.priority_order;
        if !custom.libraries.is_empty() {
            custom.force_override_libraries = true;
        }
        return Ok(Some(custom));
    }
    load_cached_component_patch(paths, &row.component_uid, &row.version)
}

/// L1 Deterministic Synthesizer (Stage 3-A):
/// Splits Mojang's vanilla `VersionJson` into an independent LWJGL component (`org.lwjgl` or `org.lwjgl3`,
/// `priority = -20`) and a clean `net.minecraft` component (`priority = 0`), with zero overseas Meta SPOF.
pub fn synthesize_vanilla_components(
    vanilla: &VersionJson,
) -> (ComponentPatch, Option<ComponentPatch>) {
    let mut mc_libs = Vec::with_capacity(vanilla.libraries.len());
    let mut lwjgl_libs = Vec::new();
    let mut lwjgl_is_v3 = false;
    let mut lwjgl_version: Option<String> = None;

    for lib in &vanilla.libraries {
        if is_lwjgl_family_library(&lib.name) {
            if let Some(coord) = MavenCoordinate::parse(&lib.name) {
                if coord.group_id == "org.lwjgl" {
                    lwjgl_is_v3 = true;
                    if coord.artifact_id == "lwjgl" && coord.classifier.is_none() {
                        lwjgl_version = Some(coord.version.clone());
                    }
                } else if coord.group_id == "org.lwjgl.lwjgl" && coord.artifact_id == "lwjgl" {
                    lwjgl_version = Some(coord.version.clone());
                }
            }
            lwjgl_libs.push(lib.clone());
        } else {
            mc_libs.push(lib.clone());
        }
    }

    let lwjgl_patch = if lwjgl_libs.is_empty() {
        None
    } else {
        let uid = if lwjgl_is_v3 { UID_LWJGL3 } else { UID_LWJGL2 };
        let name = if lwjgl_is_v3 { "LWJGL 3" } else { "LWJGL 2" };
        let ver = lwjgl_version.unwrap_or_else(|| {
            if lwjgl_is_v3 {
                "3.3.3".to_string()
            } else {
                "2.9.4".to_string()
            }
        });
        Some(ComponentPatch {
            uid: uid.to_string(),
            name: name.to_string(),
            version: ver,
            priority_order: PRIORITY_LWJGL,
            main_class: None,
            minecraft_arguments: None,
            arguments: None,
            libraries: lwjgl_libs,
            remove_libraries: Vec::new(),
            force_override_libraries: false,
            jvm_args: Vec::new(),
            tweakers: Vec::new(),
            traits: Vec::new(),
            clear_logging: false,
            java_major: None,
            asset_index: None,
            assets: None,
            downloads: None,
            version_type: None,
            optifine_buildof: None,
            processor_outputs: Vec::new(),
        })
    };

    let mc_patch = ComponentPatch {
        uid: UID_MINECRAFT.to_string(),
        name: "Minecraft".to_string(),
        version: vanilla.id.clone(),
        priority_order: PRIORITY_MC,
        main_class: (!vanilla.main_class.is_empty()).then(|| vanilla.main_class.clone()),
        minecraft_arguments: vanilla.minecraft_arguments.clone(),
        arguments: vanilla.arguments.clone(),
        libraries: mc_libs,
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: Vec::new(),
        traits: derive_builtin_mc_traits(&vanilla.id),
        clear_logging: false,
        java_major: vanilla.java_version.as_ref().map(|j| j.major_version),
        asset_index: vanilla.asset_index.clone(),
        assets: vanilla.assets.clone(),
        downloads: vanilla.downloads.clone(),
        version_type: vanilla.version_type.clone(),
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };

    (mc_patch, lwjgl_patch)
}

/// Rewrites a vanilla-synthesized `org.lwjgl` (v2) or `org.lwjgl3` (v3) `ComponentPatch` to target
/// `new_ver` cleanly across all 3 Minecraft LWJGL eras:
/// - **MC `1.7.10~1.12.2` (`org.lwjgl.lwjgl` v2)**: NEVER fabricates a missing base artifact on
///   pure-native `lwjgl-platform` entries; rewrites only `classifiers` + Maven/Mojang fallback URLs.
/// - **MC `1.13~1.18.2` & `1.19+` (`org.lwjgl` v3) targeting `>= 3.3.0`**: normalizes every LWJGL
///   module into modern split-native `LibrarySpec` entries gated by exact `(os.name, os.arch)` rules
///   so LWJGL 3.3+'s nested `windows/x64/org/lwjgl/*.dll` layout loads cleanly from `-cp` via
///   `SharedLibraryLoader` across x64, x86, and ARM64 (Windows/macOS/Linux)!
/// - **MC `1.19+` (`org.lwjgl` v3) downgrading to `< 3.3.0`**: drops `lwjgl-freetype` and
///   post-3.3.0 `*-arm64`/`*-x86` split artifacts while preserving clean Maven resolution.
pub fn rewrite_lwjgl_patch_version(patch: &mut ComponentPatch, new_ver: &str) {
    patch.version = new_ver.to_string();
    patch.force_override_libraries = true;

    if patch.uid == UID_LWJGL3 && compare_versions(new_ver, "3.3.0") != Ordering::Less {
        let mut preserved_other = Vec::new();
        let mut modules: Vec<String> = Vec::new();
        for lib in &patch.libraries {
            if let Some(coord) = MavenCoordinate::parse(&lib.name)
                && coord.group_id == "org.lwjgl"
            {
                if !modules.iter().any(|m| m == &coord.artifact_id) {
                    modules.push(coord.artifact_id);
                }
            } else {
                preserved_other.push(lib.clone());
            }
        }
        if modules.is_empty() {
            modules = vec![
                "lwjgl".to_string(),
                "lwjgl-jemalloc".to_string(),
                "lwjgl-openal".to_string(),
                "lwjgl-opengl".to_string(),
                "lwjgl-glfw".to_string(),
                "lwjgl-stb".to_string(),
                "lwjgl-tinyfd".to_string(),
            ];
        }
        let has_windows_arm64 = compare_versions(new_ver, "3.3.1") != Ordering::Less;
        let has_freetype_in_target = compare_versions(new_ver, "3.3.3") != Ordering::Less;
        if !has_freetype_in_target {
            modules.retain(|m| m != "lwjgl-freetype");
            if !patch
                .remove_libraries
                .iter()
                .any(|r| r.eq_ignore_ascii_case("org.lwjgl:lwjgl-freetype"))
            {
                patch
                    .remove_libraries
                    .push("org.lwjgl:lwjgl-freetype".to_string());
            }
        }

        let mut next_libs = preserved_other;
        for artifact in &modules {
            // Main platform-independent LWJGL module JAR
            next_libs.push(LibrarySpec {
                name: format!("org.lwjgl:{artifact}:{new_ver}"),
                downloads: None,
                url: Some("https://repo1.maven.org/maven2/".to_string()),
                natives: None,
                extract: None,
                rules: None,
                checksums: None,
                clientreq: None,
            });

            // Split-native JARs placed on `-cp` for LWJGL 3.3+ `SharedLibraryLoader`
            let mut native_targets: Vec<(&str, &str, &str)> = vec![
                ("windows", "x64", "natives-windows"),
                ("windows", "x86", "natives-windows-x86"),
                ("linux", "x64", "natives-linux"),
                ("linux", "arm64", "natives-linux-arm64"),
                ("osx", "x64", "natives-macos"),
                ("osx", "arm64", "natives-macos-arm64"),
            ];
            if has_windows_arm64 {
                native_targets.push(("windows", "arm64", "natives-windows-arm64"));
            }
            for (os_name, os_arch, classifier) in native_targets {
                next_libs.push(LibrarySpec {
                    name: format!("org.lwjgl:{artifact}:{new_ver}:{classifier}"),
                    downloads: None,
                    url: Some("https://repo1.maven.org/maven2/".to_string()),
                    natives: None,
                    extract: None,
                    rules: Some(vec![RuleSpec {
                        action: "allow".to_string(),
                        os: Some(OsRule {
                            name: Some(os_name.to_string()),
                            arch: Some(os_arch.to_string()),
                            version: None,
                        }),
                        features: None,
                    }]),
                    checksums: None,
                    clientreq: None,
                });
            }
        }
        patch.libraries = next_libs;
        return;
    }

    // LWJGL 2 (`org.lwjgl.lwjgl`) OR LWJGL 3 downgrading to `< 3.3.0`:
    let is_v3_legacy =
        patch.uid == UID_LWJGL3 && compare_versions(new_ver, "3.3.0") == Ordering::Less;
    if is_v3_legacy {
        if !patch
            .remove_libraries
            .iter()
            .any(|r| r.eq_ignore_ascii_case("org.lwjgl:lwjgl-freetype"))
        {
            patch
                .remove_libraries
                .push("org.lwjgl:lwjgl-freetype".to_string());
        }
        patch.libraries.retain(|lib| {
            let Some(coord) = MavenCoordinate::parse(&lib.name) else {
                return true;
            };
            if coord.group_id != "org.lwjgl" {
                return true;
            }
            if coord.artifact_id == "lwjgl-freetype" {
                return false;
            }
            if let Some(cls) = coord.classifier.as_deref() {
                let low = cls.to_ascii_lowercase();
                if low.contains("arm64") || low.contains("aarch64") || low.ends_with("-x86") {
                    return false;
                }
            }
            true
        });
    }

    for lib in &mut patch.libraries {
        let Some(mut coord) = MavenCoordinate::parse(&lib.name) else {
            continue;
        };
        if coord.group_id != "org.lwjgl" && coord.group_id != "org.lwjgl.lwjgl" {
            continue;
        }
        coord.version = new_ver.to_string();
        let next_name = coord.to_descriptor();
        let is_pure_native =
            lib.natives.is_some() && lib.downloads.as_ref().is_none_or(|d| d.artifact.is_none());

        lib.name = next_name;
        lib.url = Some("https://repo1.maven.org/maven2/".to_string());

        if is_pure_native {
            // CRITICAL: NEVER fabricate `downloads.artifact` for pure-native libs (`lwjgl-platform`)!
            if let Some(ref mut dls) = lib.downloads {
                dls.artifact = None;
                if let Some(ref mut cls_map) = dls.classifiers {
                    for (cls_key, cls_art) in cls_map {
                        let cls_coord = format!(
                            "{}:{}:{}:{}",
                            coord.group_id, coord.artifact_id, coord.version, cls_key
                        );
                        if let Some(cls_rel) = maven_coord_to_path(&cls_coord) {
                            *cls_art = DownloadArtifact {
                                path: Some(cls_rel.clone()),
                                sha1: None,
                                size: None,
                                url: format!("https://repo1.maven.org/maven2/{cls_rel}"),
                            };
                        }
                    }
                }
            }
        } else {
            // Clear stale Mojang SHA-1/URL so `vanilla.rs` uses `build_library_download_candidates`
            // (Maven mirrors + libraries.minecraft.net fallback for Mojang-only nightly builds).
            lib.downloads = None;
            lib.natives = None;
        }
    }
}

/// L2 Built-in Static Defense Synthesizer: computes Log4j2 CVE-2021-44228 JVM flags,
/// `< 1.6` Forge certificate bypass flags, and `1.5.2` dead-host `fmllibs` 6-jar list.
pub struct BuiltinDefenses {
    pub extra_jvm_args: Vec<String>,
    pub strip_client_jar_signatures: bool,
    pub legacy_fml_libs: Vec<LegacyFmlLibSpec>,
}

pub fn synthesize_builtin_defenses(
    mc_version: &str,
    java_major: u32,
    patches: &[ComponentPatch],
) -> BuiltinDefenses {
    let table = builtin_table();
    let mut extra_jvm_args = Vec::new();
    let mut strip_client_jar_signatures = false;
    let mut legacy_fml_libs = Vec::new();

    // 1. Log4j2 CVE-2021-44228 immunity for MC < 1.18.1 (excluding 26.x+ calendar versions)
    if is_affected_by_log4j2(mc_version, &table.log4j2_affected_before) {
        extra_jvm_args.extend(table.log4j2_jvm_args);
        if java_major <= 8 {
            extra_jvm_args.extend(table.log4j2_java8_extra_args);
        }
    }

    // 2. Pre-1.6 Forge certificate stripping & 1.5.2 FML 7.8.1.* dead-host `fmllibs` rescue
    let has_forge = patches.iter().any(|p| p.uid == UID_FORGE);
    if has_forge && is_pre_1_6(mc_version) {
        strip_client_jar_signatures = true;
        extra_jvm_args.push("-Dfml.ignoreInvalidMinecraftCertificates=true".to_string());
        extra_jvm_args.push("-Dfml.ignorePatchDiscrepancies=true".to_string());
        if mc_version == "1.5.2" {
            legacy_fml_libs = table.legacy_fml_libs_152;
        }
    }

    BuiltinDefenses {
        extra_jvm_args,
        strip_client_jar_signatures,
        legacy_fml_libs,
    }
}

pub fn is_lwjgl_family_library(maven_name: &str) -> bool {
    let Some(coord) = MavenCoordinate::parse(maven_name) else {
        return false;
    };
    matches!(
        coord.group_id.as_str(),
        "org.lwjgl" | "org.lwjgl.lwjgl" | "net.java.jinput" | "net.java.jutils"
    )
}

fn is_affected_by_log4j2(mc_version: &str, threshold: &str) -> bool {
    let trimmed = mc_version.trim();
    // Weekly snapshots `YYwWWa`: Log4j 2 was introduced in 13w39a and patched in 1.18.1 (after 21w44a)
    if let Some((yy_str, rest)) = trimmed.split_once('w')
        && yy_str.len() == 2
        && let Ok(yy) = yy_str.parse::<u32>()
    {
        let ww_digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(ww) = ww_digits.parse::<u32>() {
            return (yy > 13 || (yy == 13 && ww >= 39)) && (yy < 21 || (yy == 21 && ww < 49));
        }
    }

    let first: u32 = trimmed
        .split(['.', '-', 'w'])
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    if first >= 26 {
        return false;
    }
    if first == 1 {
        return compare_versions(trimmed, threshold) == Ordering::Less;
    }
    false
}

fn is_pre_1_6(mc_version: &str) -> bool {
    let mut parts = mc_version.split(['.', '-']);
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(20);
    major == 1 && minor < 6
}

fn derive_builtin_mc_traits(mc_version: &str) -> Vec<String> {
    let mut traits = Vec::new();
    if is_pre_1_6(mc_version) {
        traits.push("legacyFML".to_string());
    }
    traits
}

pub fn sanitize_version_filename(version: &str) -> String {
    version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn component_patch_file_path(store_dir: &Path, uid: &str, version: &str) -> PathBuf {
    store_dir
        .join("components")
        .join(uid)
        .join(format!("{}.json", sanitize_version_filename(version)))
}

/// Ensures a library entry carries an explicit download artifact or URL so downstream downloaders never stall.
pub fn library_has_download_url(lib: &LibrarySpec) -> bool {
    if let Some(dl) = &lib.downloads
        && let Some(art) = &dl.artifact
        && !art.url.trim().is_empty()
    {
        return true;
    }
    lib.url.as_deref().is_some_and(|u| !u.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version_json::{LibraryDownloads, RuntimeContext, evaluate_rules};
    use core_java::JavaArch;
    use std::collections::HashMap;

    #[test]
    fn log4j2_defense_covers_weekly_snapshots_and_java8_ldap_flag() {
        let snap_def = synthesize_builtin_defenses("21w44a", 8, &[]);
        assert!(
            snap_def
                .extra_jvm_args
                .iter()
                .any(|a| a == "-Dcom.sun.jndi.ldap.object.trustURLCodebase=false")
        );
        assert!(
            snap_def
                .extra_jvm_args
                .iter()
                .any(|a| a == "-Dlog4j2.formatMsgNoLookups=true")
        );

        let safe_snap = synthesize_builtin_defenses("22w11a", 17, &[]);
        assert!(safe_snap.extra_jvm_args.is_empty());
        let safe_26 = synthesize_builtin_defenses("26.1", 25, &[]);
        assert!(safe_26.extra_jvm_args.is_empty());
    }

    #[test]
    fn rewrite_lwjgl_preserves_pure_native_v2_and_synthesizes_split_natives_for_v3_3_3() {
        // 1. Legacy 1.12.2 pure-native `lwjgl-platform` MUST NOT fabricate `downloads.artifact`
        let mut classifiers = HashMap::new();
        classifiers.insert(
            "natives-windows".to_string(),
            DownloadArtifact {
                path: Some("org/lwjgl/lwjgl/lwjgl-platform/2.9.4-nightly-20150209/lwjgl-platform-2.9.4-nightly-20150209-natives-windows.jar".into()),
                sha1: Some("old".into()),
                size: Some(123),
                url: "https://libraries.minecraft.net/old.jar".into(),
            },
        );
        let mut natives = HashMap::new();
        natives.insert("windows".to_string(), "natives-windows".to_string());
        let mut v2_patch = ComponentPatch {
            uid: UID_LWJGL2.to_string(),
            name: "LWJGL 2".to_string(),
            version: "2.9.4-nightly-20150209".to_string(),
            priority_order: PRIORITY_LWJGL,
            main_class: None,
            minecraft_arguments: None,
            arguments: None,
            libraries: vec![LibrarySpec {
                name: "org.lwjgl.lwjgl:lwjgl-platform:2.9.4-nightly-20150209".to_string(),
                downloads: Some(LibraryDownloads {
                    artifact: None,
                    classifiers: Some(classifiers),
                }),
                url: None,
                natives: Some(natives),
                extract: None,
                rules: None,
                checksums: None,
                clientreq: None,
            }],
            remove_libraries: Vec::new(),
            force_override_libraries: false,
            jvm_args: Vec::new(),
            tweakers: Vec::new(),
            traits: Vec::new(),
            clear_logging: false,
            java_major: None,
            asset_index: None,
            assets: None,
            downloads: None,
            version_type: None,
            optifine_buildof: None,
            processor_outputs: Vec::new(),
        };

        rewrite_lwjgl_patch_version(&mut v2_patch, "2.9.3");
        assert!(v2_patch.force_override_libraries);
        let plat = &v2_patch.libraries[0];
        assert_eq!(plat.name, "org.lwjgl.lwjgl:lwjgl-platform:2.9.3");
        assert!(
            plat.downloads.as_ref().unwrap().artifact.is_none(),
            "pure-native lwjgl-platform must NEVER fabricate a nonexistent base artifact"
        );
        assert!(
            plat.downloads
                .as_ref()
                .unwrap()
                .classifiers
                .as_ref()
                .unwrap()
                .get("natives-windows")
                .unwrap()
                .url
                .contains("2.9.3-natives-windows.jar")
        );

        // 2. Pre-1.19 MC 1.16.5 LWJGL 3.2.2 upgraded to 3.3.3 -> split-natives on `-cp` with ARM64!
        let mut v3_patch = ComponentPatch {
            uid: UID_LWJGL3.to_string(),
            name: "LWJGL 3".to_string(),
            version: "3.2.2".to_string(),
            priority_order: PRIORITY_LWJGL,
            main_class: None,
            minecraft_arguments: None,
            arguments: None,
            libraries: vec![LibrarySpec {
                name: "org.lwjgl:lwjgl:3.2.2".to_string(),
                downloads: None,
                url: None,
                natives: Some(HashMap::from([(
                    "windows".to_string(),
                    "natives-windows".to_string(),
                )])),
                extract: None,
                rules: None,
                checksums: None,
                clientreq: None,
            }],
            remove_libraries: Vec::new(),
            force_override_libraries: false,
            jvm_args: Vec::new(),
            tweakers: Vec::new(),
            traits: Vec::new(),
            clear_logging: false,
            java_major: None,
            asset_index: None,
            assets: None,
            downloads: None,
            version_type: None,
            optifine_buildof: None,
            processor_outputs: Vec::new(),
        };

        rewrite_lwjgl_patch_version(&mut v3_patch, "3.3.3");
        let empty = HashMap::new();
        let win_arm64 = RuntimeContext {
            os_name: "windows",
            java_arch: JavaArch::Aarch64,
        };
        let active_arm64: Vec<&str> = v3_patch
            .libraries
            .iter()
            .filter(|l| evaluate_rules(l.rules.as_deref(), win_arm64, &empty))
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(
            active_arm64,
            vec![
                "org.lwjgl:lwjgl:3.3.3",
                "org.lwjgl:lwjgl:3.3.3:natives-windows-arm64"
            ]
        );
        assert!(v3_patch.libraries.iter().all(|l| l.natives.is_none()));
    }
}
