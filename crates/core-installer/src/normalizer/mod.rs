mod coexistence;
mod jpms_bootstrap;
mod library_dedup;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use core_types::{AppError, AppResult};

use crate::component::{
    ComponentPatch, LibrarySlotKey, MavenCoordinate, UID_FORGE, UID_LEGACY_FABRIC, UID_LITELOADER,
    UID_MINECRAFT, UID_OPTIFINE,
};
use crate::synthesizer::{LegacyFmlLibSpec, synthesize_builtin_defenses};
use crate::version_json::{
    ArgumentEntry, DownloadArtifact, LibrarySpec, RuntimeContext, VersionArguments, VersionJson,
    evaluate_rules, resolve_native_classifier,
};

use self::coexistence::{
    apply_tweakers_tail_dedup, clear_tweak_classes_from_args, is_optifine_or_of_launchwrapper,
    make_optifine_installer_library, reorder_launchwrapper_tweakers,
    reorder_structured_game_tweakers, split_simple_tokens,
};
use self::jpms_bootstrap::{
    align_module_path_versions, find_library_version, sanitize_bootstraplauncher_ignore_list,
};
use self::library_dedup::{apply_cross_era_coordinate_supersession, should_replace_library};

pub const MAIN_LAUNCHWRAPPER: &str = "net.minecraft.launchwrapper.Launch";
pub const MAIN_MODLAUNCHER: &str = "cpw.mods.modlauncher.Launcher";
pub const MAIN_BOOTSTRAPLAUNCHER: &str = "cpw.mods.bootstraplauncher.BootstrapLauncher";

pub const TWEAKER_FML: &str = "net.minecraftforge.fml.common.launcher.FMLTweaker";
pub const TWEAKER_FML_LEGACY: &str = "cpw.mods.fml.common.launcher.FMLTweaker";
pub const TWEAKER_OPTIFINE: &str = "optifine.OptiFineTweaker";
pub const TWEAKER_OPTIFINE_FORGE: &str = "optifine.OptiFineForgeTweaker";
pub const TWEAKER_LITELOADER: &str = "com.mumfrey.liteloader.launch.LiteLoaderTweaker";

pub const BRIDGE_GROUP: &str = "org.morphcraft.bridge";
pub const BRIDGE_ARTIFACT: &str = "transformer-discovery-service";
pub const BRIDGE_VERSION: &str = "1.0";
pub const BRIDGE_COORDINATE: &str = "org.morphcraft.bridge:transformer-discovery-service:1.0";

/// Result of pure-function launch normalization across an instance's ordered component stack.
#[derive(Debug, Clone)]
pub struct NormalizedLaunchManifest {
    pub merged_version: VersionJson,
    /// Ordered deduplicated active classpath libraries (OptiFine `-installer.jar` moved to end when composite).
    pub active_libraries: Vec<LibrarySpec>,
    /// Active native jars matching target JVM `RuntimeContext` (ARM64 firewall already enforced).
    pub native_libraries: Vec<(LibrarySpec, String, DownloadArtifact)>,
    /// Extra JVM arguments injected by L2 defenses, `ModLauncher` OptiFine discovery bridge, or component patches.
    pub extra_jvm_args: Vec<String>,
    /// True when `MorphTransformerDiscoveryService-1.0.jar` must be materialized under `store/libraries/`.
    pub requires_transformer_discovery_bridge: bool,
    /// True when `< 1.6` Forge requires an instance-local signature-stripped copy of `client.jar`.
    pub strip_client_jar_signatures: bool,
    /// `1.5.2` dead-host FML dependencies to materialize into `<gameDir>/lib/`.
    pub legacy_fml_libs: Vec<LegacyFmlLibSpec>,
    /// Target Java major version resolved from the component stack.
    pub resolved_java_major: Option<u32>,
}

/// Pure-function launch normalizer:
/// Folds immutable `ComponentPatch` entries in ascending `priority_order` without mutating
/// on-disk component JSONs, enforcing:
/// 1. `assetIndex` / `downloads` locked exclusively to `net.minecraft`;
/// 2. 5-tuple in-place library deduplication (`HigherVersionWins` + `metadata_score` tie-break)
///    and 5 cross-era Maven coordinate supersession rules;
/// 3. Four-generation `Forge + OptiFine + LiteLoader` coexistence state machine;
/// 4. `BootstrapLauncher` dual-era `-DignoreList` sanitizer & `-p` (`--module-path`) alignment.
pub fn normalize_manifest_for_launch(
    raw_patches: &[ComponentPatch],
    runtime_ctx: RuntimeContext,
    java_major_hint: u32,
    primary_jar_filename: &str,
    libraries_dir: &Path,
) -> AppResult<NormalizedLaunchManifest> {
    if raw_patches.is_empty() {
        return Err(AppError::Internal(
            "实例组件栈为空，无法构建启动配置".to_string(),
        ));
    }

    let mut patches: Vec<ComponentPatch> = raw_patches.to_vec();
    patches.sort_by(|a, b| {
        a.priority_order
            .cmp(&b.priority_order)
            .then_with(|| a.uid.cmp(&b.uid))
    });

    let mc_patch = patches
        .iter()
        .find(|p| p.uid == UID_MINECRAFT)
        .ok_or_else(|| AppError::Internal("实例缺少核心主组件 net.minecraft".to_string()))?;
    let mc_version = mc_patch.version.clone();

    let has_forge = patches.iter().any(|p| p.uid == UID_FORGE);
    let has_optifine = patches.iter().any(|p| p.uid == UID_OPTIFINE);
    let has_liteloader = patches.iter().any(|p| p.uid == UID_LITELOADER);
    let has_legacy_fabric = patches.iter().any(|p| p.uid == UID_LEGACY_FABRIC);
    let optifine_version = patches
        .iter()
        .find(|p| p.uid == UID_OPTIFINE)
        .map(|p| p.version.clone());

    let mut main_class = String::new();
    let mut minecraft_arguments: Option<String> = None;
    let mut merged_game_args: Vec<ArgumentEntry> = Vec::new();
    let mut merged_jvm_args: Vec<ArgumentEntry> = Vec::new();
    let mut extra_jvm_args: Vec<String> = Vec::new();
    let mut merged_tweakers: Vec<String> = Vec::new();
    let mut clear_logging = false;
    let mut resolved_java_major: Option<u32> = None;

    for patch in &patches {
        if let Some(mc) = patch
            .main_class
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            main_class = mc.to_string();
        }
        if let Some(legacy_args) = &patch.minecraft_arguments {
            minecraft_arguments = Some(legacy_args.clone());
        }
        if let Some(args) = &patch.arguments {
            merged_game_args.extend(args.game.iter().cloned());
            merged_jvm_args.extend(args.jvm.iter().cloned());
        }
        if !patch.jvm_args.is_empty() {
            extra_jvm_args.extend(patch.jvm_args.iter().cloned());
        }
        if !patch.tweakers.is_empty() {
            apply_tweakers_tail_dedup(&mut merged_tweakers, &patch.tweakers);
        }
        if patch.clear_logging {
            clear_logging = true;
        }
        if let Some(jm) = patch.java_major {
            resolved_java_major = Some(jm);
        }
    }

    let mut excluded_ga: HashSet<String> = HashSet::new();
    for patch in &patches {
        for rem in &patch.remove_libraries {
            excluded_ga.insert(rem.trim().to_ascii_lowercase());
        }
    }

    let active_features = HashMap::new();
    let mut deduped_libs: Vec<(LibrarySlotKey, LibrarySpec, bool)> = Vec::new();
    let mut slot_index: HashMap<LibrarySlotKey, usize> = HashMap::new();
    let mut native_map: HashMap<LibrarySlotKey, (LibrarySpec, String, DownloadArtifact, bool)> =
        HashMap::new();
    let mut native_order: Vec<LibrarySlotKey> = Vec::new();

    for patch in patches.iter().rev() {
        for lib in &patch.libraries {
            if !evaluate_rules(lib.rules.as_deref(), runtime_ctx, &active_features) {
                continue;
            }
            if let Some(coord) = MavenCoordinate::parse(&lib.name) {
                let ga = format!("{}:{}", coord.group_id, coord.artifact_id).to_ascii_lowercase();
                if excluded_ga.contains(&ga) {
                    continue;
                }
            }

            if let Some((cls_key, art)) = resolve_native_classifier(lib, runtime_ctx)
                && let Some(coord) = MavenCoordinate::parse(&lib.name)
            {
                let key = coord.slot_key(true);
                if let Some(existing) = native_map.get(&key) {
                    if !existing.3
                        && should_replace_library(&existing.0, lib, patch.force_override_libraries)
                    {
                        native_map.insert(
                            key,
                            (
                                lib.clone(),
                                cls_key,
                                art.clone(),
                                existing.3 || patch.force_override_libraries,
                            ),
                        );
                    }
                } else {
                    native_order.push(key.clone());
                    native_map.insert(
                        key,
                        (
                            lib.clone(),
                            cls_key,
                            art.clone(),
                            patch.force_override_libraries,
                        ),
                    );
                }
            }

            // Skip libraries that are purely native-only (no primary artifact & has `natives` map),
            // including legacy pre-`downloads` manifests where `downloads` is `None`.
            let is_pure_native = lib.natives.is_some()
                && lib.downloads.as_ref().is_none_or(|d| d.artifact.is_none());
            if is_pure_native {
                continue;
            }

            let Some(coord) = MavenCoordinate::parse(&lib.name) else {
                let fallback_key = LibrarySlotKey {
                    group_id: lib.name.clone(),
                    artifact_id: String::new(),
                    classifier: None,
                    extension: "jar".to_string(),
                    is_native: false,
                };
                if !slot_index.contains_key(&fallback_key) {
                    slot_index.insert(fallback_key.clone(), deduped_libs.len());
                    deduped_libs.push((fallback_key, lib.clone(), patch.force_override_libraries));
                }
                continue;
            };

            let key = coord.slot_key(false);
            if let Some(&idx) = slot_index.get(&key) {
                let (_, ref existing_lib, existing_forced) = deduped_libs[idx];
                if !existing_forced
                    && should_replace_library(existing_lib, lib, patch.force_override_libraries)
                {
                    deduped_libs[idx].1 = lib.clone();
                    deduped_libs[idx].2 |= patch.force_override_libraries;
                }
            } else {
                slot_index.insert(key.clone(), deduped_libs.len());
                deduped_libs.push((key, lib.clone(), patch.force_override_libraries));
            }
        }
    }

    let mut active_libraries: Vec<LibrarySpec> =
        deduped_libs.into_iter().map(|(_, lib, _)| lib).collect();
    let mut native_libraries: Vec<(LibrarySpec, String, DownloadArtifact)> = native_order
        .into_iter()
        .filter_map(|k| native_map.remove(&k).map(|(l, c, a, _)| (l, c, a)))
        .collect();

    apply_cross_era_coordinate_supersession(
        &mut active_libraries,
        &mut native_libraries,
        has_legacy_fabric,
    );

    let mut requires_transformer_discovery_bridge = false;
    let is_modlauncher = main_class == MAIN_MODLAUNCHER;
    let is_bootstraplauncher = main_class == MAIN_BOOTSTRAPLAUNCHER;
    let is_launchwrapper = main_class == MAIN_LAUNCHWRAPPER;

    if has_optifine {
        if is_modlauncher {
            clear_tweak_classes_from_args(&mut minecraft_arguments, &mut merged_game_args);
            merged_tweakers.clear();
            active_libraries.retain(|l| !is_optifine_or_of_launchwrapper(&l.name));
            active_libraries.push(LibrarySpec {
                name: BRIDGE_COORDINATE.to_string(),
                downloads: None,
                url: None,
                natives: None,
                extract: None,
                rules: None,
                checksums: None,
                clientreq: None,
            });
            requires_transformer_discovery_bridge = true;

            if let Some(of_ver) = &optifine_version {
                let of_jar = libraries_dir
                    .join("optifine")
                    .join("OptiFine")
                    .join(of_ver)
                    .join(format!("OptiFine-{of_ver}.jar"));
                extra_jvm_args.push(format!(
                    "-Dmorphcraft.transformer.candidates={}",
                    dunce::simplified(&of_jar).display()
                ));
            }
        } else if is_bootstraplauncher {
            clear_tweak_classes_from_args(&mut minecraft_arguments, &mut merged_game_args);
            merged_tweakers.clear();
            active_libraries.retain(|l| !is_optifine_or_of_launchwrapper(&l.name));
            if let Some(of_ver) = &optifine_version {
                active_libraries.push(make_optifine_installer_library(of_ver));
            }
        } else if has_forge || has_liteloader {
            if main_class.is_empty() {
                main_class = MAIN_LAUNCHWRAPPER.to_string();
            }
            active_libraries.retain(|l| !is_optifine_or_of_launchwrapper(&l.name));
            if let Some(of_ver) = &optifine_version {
                active_libraries.push(make_optifine_installer_library(of_ver));
            }
        } else {
            if main_class.is_empty() {
                main_class = MAIN_LAUNCHWRAPPER.to_string();
            }
            for tw in &mut merged_tweakers {
                if tw == TWEAKER_OPTIFINE_FORGE {
                    *tw = TWEAKER_OPTIFINE.to_string();
                }
            }
            if !merged_tweakers.iter().any(|t| t == TWEAKER_OPTIFINE) {
                merged_tweakers.push(TWEAKER_OPTIFINE.to_string());
            }
        }
    }

    if is_launchwrapper || (!is_modlauncher && !is_bootstraplauncher && !merged_tweakers.is_empty())
    {
        if let Some(ref mut legacy_str) = minecraft_arguments {
            let mut flat_tokens = split_simple_tokens(legacy_str);
            for entry in merged_game_args.drain(..) {
                match entry {
                    ArgumentEntry::Simple(s) => flat_tokens.push(s),
                    ArgumentEntry::Conditional { rules, value } => {
                        if evaluate_rules(Some(&rules), runtime_ctx, &active_features) {
                            flat_tokens.extend(value.as_slice_owned());
                        }
                    }
                }
            }
            for tw in &merged_tweakers {
                flat_tokens.push("--tweakClass".to_string());
                flat_tokens.push(tw.clone());
            }
            let ordered = reorder_launchwrapper_tweakers(
                flat_tokens,
                has_forge,
                has_optifine,
                has_liteloader,
            );
            *legacy_str = ordered
                .into_iter()
                .map(|tok| {
                    if tok.chars().any(char::is_whitespace) {
                        format!("\"{}\"", tok.replace('\\', "\\\\").replace('"', "\\\""))
                    } else {
                        tok
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
        } else if !merged_tweakers.is_empty() {
            for tw in &merged_tweakers {
                merged_game_args.push(ArgumentEntry::Simple("--tweakClass".to_string()));
                merged_game_args.push(ArgumentEntry::Simple(tw.clone()));
            }
            merged_game_args = reorder_structured_game_tweakers(
                merged_game_args,
                has_forge,
                has_optifine,
                has_liteloader,
            );
        }
    }

    let bootstrap_ver = find_library_version(&active_libraries, "cpw.mods", "bootstraplauncher");
    if let Some(bs_ver) = bootstrap_ver {
        align_module_path_versions(&mut merged_jvm_args, &active_libraries);
        sanitize_bootstraplauncher_ignore_list(
            &mut merged_jvm_args,
            &bs_ver,
            &active_libraries,
            primary_jar_filename,
            libraries_dir,
        );
    }

    let effective_java_major = resolved_java_major.unwrap_or(java_major_hint);
    let defenses = synthesize_builtin_defenses(&mc_version, effective_java_major, &patches);
    extra_jvm_args.extend(defenses.extra_jvm_args);

    let final_arguments = if !merged_game_args.is_empty() || !merged_jvm_args.is_empty() {
        Some(VersionArguments {
            game: merged_game_args,
            jvm: merged_jvm_args,
        })
    } else {
        None
    };

    if clear_logging {
        extra_jvm_args.retain(|arg| !arg.starts_with("-Dlog4j.configurationFile="));
    }

    let merged_version = VersionJson {
        id: mc_version,
        inherits_from: None,
        main_class,
        assets: mc_patch.assets.clone(),
        asset_index: mc_patch.asset_index.clone(),
        downloads: mc_patch.downloads.clone(),
        java_version: resolved_java_major.map(|major_version| {
            crate::version_json::JavaVersionSpec {
                component: "java-runtime".to_string(),
                major_version,
            }
        }),
        libraries: active_libraries.clone(),
        minecraft_arguments,
        arguments: final_arguments,
        logging: None,
        version_type: mc_patch.version_type.clone(),
    };

    Ok(NormalizedLaunchManifest {
        merged_version,
        active_libraries,
        native_libraries,
        extra_jvm_args,
        requires_transformer_discovery_bridge,
        strip_client_jar_signatures: defenses.strip_client_jar_signatures,
        legacy_fml_libs: defenses.legacy_fml_libs,
        resolved_java_major,
    })
}
