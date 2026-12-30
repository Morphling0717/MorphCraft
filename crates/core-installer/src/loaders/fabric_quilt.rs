use std::sync::Arc;

use core_net::NetClient;
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use serde::Deserialize;

use crate::component::{
    ComponentPatch, LoaderKind, MavenCoordinate, PRIORITY_LOADER, UID_FABRIC, UID_QUILT,
};
use crate::synthesizer::save_component_patch;
use crate::version_json::{LibrarySpec, VersionArguments};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FabricQuiltProfileJson {
    main_class: String,
    #[serde(default)]
    arguments: Option<VersionArguments>,
    #[serde(default)]
    libraries: Vec<LibrarySpec>,
}

/// Fetches a Fabric or Quilt loader profile JSON, splits Quilt libraries by Maven group
/// (`net.fabricmc` -> BMCLAPI-accelerated `maven.fabricmc.net`; `org.quiltmc` -> direct official
/// `maven.quiltmc.org/repository/release/` per Blacklist #2), and persists an immutable `ComponentPatch`.
pub async fn install_fabric_or_quilt(
    net: &NetClient,
    paths: &ResolvedAppPaths,
    mc_version: &str,
    loader: LoaderKind,
    loader_version: &str,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<ComponentPatch> {
    let (profile_url, uid, name) = match loader {
        LoaderKind::Fabric => (
            format!(
                "https://meta.fabricmc.net/v2/versions/loader/{mc_version}/{loader_version}/profile/json"
            ),
            UID_FABRIC,
            "Fabric",
        ),
        LoaderKind::Quilt => (
            format!(
                "https://meta.quiltmc.org/v3/versions/loader/{mc_version}/{loader_version}/profile/json"
            ),
            UID_QUILT,
            "Quilt",
        ),
        _ => {
            return Err(AppError::Internal(format!(
                "install_fabric_or_quilt 不支持的加载器类型: {loader:?}"
            )));
        }
    };

    if let Some(node) = task_node {
        node.set_message(format!(
            "正在拉取 {name} {loader_version} (MC {mc_version}) 组件清单..."
        ));
    }

    let mut profile: FabricQuiltProfileJson = net
        .fetch_json(&profile_url)
        .await
        .map_err(|e| AppError::Internal(format!("拉取 {name} {loader_version} 元数据失败: {e}")))?;

    // Per-Maven-group repository assignment (Stage 4-A Blacklist #2: zero 404 on Quilt!)
    for lib in &mut profile.libraries {
        if lib.url.as_deref().is_none_or(|u| u.trim().is_empty())
            && let Some(coord) = MavenCoordinate::parse(&lib.name)
        {
            if coord.group_id.starts_with("org.quiltmc") {
                lib.url = Some("https://maven.quiltmc.org/repository/release/".to_string());
            } else if coord.group_id.starts_with("net.fabricmc") {
                lib.url = Some("https://maven.fabricmc.net/".to_string());
            } else {
                lib.url = Some("https://repo1.maven.org/maven2/".to_string());
            }
        }
    }

    let patch = ComponentPatch {
        uid: uid.to_string(),
        name: name.to_string(),
        version: loader_version.to_string(),
        priority_order: PRIORITY_LOADER,
        main_class: Some(profile.main_class),
        minecraft_arguments: None,
        arguments: profile.arguments,
        libraries: profile.libraries,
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

    save_component_patch(paths, &patch)?;
    Ok(patch)
}
