use core_types::{AppError, AppResult, ResolvedAppPaths};
use serde::Deserialize;

use crate::component::{ComponentPatch, LoaderKind, PRIORITY_LITELOADER, UID_LITELOADER};
use crate::loaders::catalog::LoaderVersionSummary;
use crate::normalizer::MAIN_LAUNCHWRAPPER;
use crate::synthesizer::save_component_patch;
use crate::version_json::LibrarySpec;

const BUILTIN_LITELOADER_JSON: &str = include_str!("../../assets/liteloader_versions.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuiltinLiteLoaderEntry {
    mc_version: String,
    version: String,
    tweak_class: String,
    libraries: Vec<LibrarySpec>,
}

fn all_builtin_entries() -> Vec<BuiltinLiteLoaderEntry> {
    serde_json::from_str(BUILTIN_LITELOADER_JSON)
        .expect("embedded liteloader_versions.json is valid JSON")
}

pub fn builtin_liteloader_versions_for_mc(mc_version: &str) -> Vec<LoaderVersionSummary> {
    all_builtin_entries()
        .into_iter()
        .filter(|e| e.mc_version == mc_version)
        .enumerate()
        .map(|(idx, e)| LoaderVersionSummary {
            version: e.version,
            mc_version: e.mc_version,
            loader: LoaderKind::LiteLoader,
            recommended: idx == 0,
            release_time: None,
            branch: None,
            of_type: None,
            of_patch: None,
        })
        .collect()
}

/// Persists an immutable LiteLoader `ComponentPatch` (`priority = 60000`, `clear_logging = true`
/// to prevent legacy LiteMod malformed log output from crashing Mojang's Log4j XML layout!).
pub fn install_liteloader(
    paths: &ResolvedAppPaths,
    mc_version: &str,
    version: &str,
) -> AppResult<ComponentPatch> {
    let entry = all_builtin_entries()
        .into_iter()
        .find(|e| e.mc_version == mc_version && e.version == version)
        .ok_or_else(|| {
            AppError::Internal(format!(
                "内置清单中未找到适用于 Minecraft {mc_version} 的 LiteLoader {version}"
            ))
        })?;

    let patch = ComponentPatch {
        uid: UID_LITELOADER.to_string(),
        name: "LiteLoader".to_string(),
        version: entry.version,
        priority_order: PRIORITY_LITELOADER,
        main_class: Some(MAIN_LAUNCHWRAPPER.to_string()),
        minecraft_arguments: None,
        arguments: None,
        libraries: entry.libraries,
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: vec![entry.tweak_class],
        traits: Vec::new(),
        clear_logging: true,
        java_major: None,
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };

    save_component_patch(paths, &patch)?;
    Ok(patch)
}
