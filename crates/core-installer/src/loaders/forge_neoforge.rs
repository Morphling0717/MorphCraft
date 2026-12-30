use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Arc;

use core_java::{JavaRuntimeInfo, safe_join_under};
use core_net::{
    DownloadRequest, ExpectedHash, NetClient, build_forge_installer_candidates,
    build_neoforge_installer_candidates,
};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use serde::Deserialize;
use sha1::{Digest, Sha1};
use tracing::{info, warn};
use uuid::Uuid;
use zip::ZipArchive;

use crate::component::{
    ComponentPatch, LoaderKind, MavenCoordinate, PRIORITY_LOADER, UID_FORGE, UID_NEOFORGE,
};
use crate::processors::batch_launcher::compute_file_sha1;
use crate::processors::{ModernInstallProfile, run_modern_install_processors};
use crate::synthesizer::{component_install_lock, sanitize_version_filename, save_component_patch};
use crate::version_json::{LibrarySpec, VersionJson};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyForgeInstallProfile {
    install: LegacyForgeInstallMeta,
    version_info: VersionJson,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyForgeInstallMeta {
    minecraft: String,
    #[serde(default)]
    _version: String,
    path: String,
    file_path: String,
}

/// Downloads (or uses local) Forge / NeoForge installer JAR, sniffs `install_profile.json`
/// strictly by top-level schema key (`"spec"` vs `"install" + "versionInfo"`), executes either
/// the modern single-JVM `ProcessorPipeline` or legacy `universal.jar` extraction, and persists
/// an immutable `ComponentPatch` into `store/components/`.
#[allow(clippy::too_many_arguments)]
pub async fn install_forge_or_neoforge(
    net: &NetClient,
    paths: &ResolvedAppPaths,
    mc_version: &str,
    loader: LoaderKind,
    loader_version: &str,
    branch: Option<&str>,
    vanilla_version: &VersionJson,
    vanilla_client_jar: &Path,
    java_runtime: &JavaRuntimeInfo,
    local_installer_jar: Option<&Path>,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<ComponentPatch> {
    let installers_dir = paths.store_dir.join(".tmp").join("installers");
    fs::create_dir_all(&installers_dir).map_err(|e| AppError::io("创建安装包临时目录", e))?;

    struct TempInstallerGuard(Option<std::path::PathBuf>);
    impl Drop for TempInstallerGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }

    let (installer_path, _temp_guard) = match local_installer_jar {
        Some(p) => (p.to_path_buf(), TempInstallerGuard(None)),
        None => {
            let safe_v = sanitize_version_filename(loader_version);
            let dst = installers_dir.join(format!(
                "{:?}-{mc_version}-{safe_v}-{}.jar",
                loader,
                Uuid::now_v7().simple()
            ));
            let guard = TempInstallerGuard(Some(dst.clone()));
            download_forge_or_neoforge_installer(
                net,
                mc_version,
                loader,
                loader_version,
                branch,
                &dst,
                task_node,
            )
            .await?;
            (dst, guard)
        }
    };

    install_from_installer_jar(
        net,
        paths,
        mc_version,
        loader,
        loader_version,
        &installer_path,
        vanilla_version,
        vanilla_client_jar,
        java_runtime,
        task_node,
    )
    .await
}

async fn download_forge_or_neoforge_installer(
    net: &NetClient,
    mc_version: &str,
    loader: LoaderKind,
    loader_version: &str,
    branch: Option<&str>,
    dest: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    if let Some(node) = task_node {
        node.set_message(format!(
            "正在从国内镜像下载 {} {} 安装包...",
            loader.display_name(),
            loader_version
        ));
    }

    let (candidates, expected_sha1) = match loader {
        LoaderKind::Forge => (
            build_forge_installer_candidates(
                mc_version,
                loader_version,
                branch,
                net.mirror_preference(),
            ),
            None,
        ),
        LoaderKind::NeoForge => {
            let is_legacy_1201 = mc_version == "1.20.1"
                || loader_version.starts_with("1.20.1-")
                || loader_version.starts_with("47.");
            let cands = build_neoforge_installer_candidates(
                is_legacy_1201,
                loader_version,
                net.mirror_preference(),
            );
            // Sidecar `.jar.sha1` pre-verification (Stage 2-B XMCL critical defense against corrupt LZMA!)
            let sha1 =
                fetch_neoforge_installer_sidecar_sha1(net, is_legacy_1201, loader_version).await;
            (cands, sha1)
        }
        _ => {
            return Err(AppError::Internal(format!(
                "不支持的 Forge/NeoForge 安装类型: {loader:?}"
            )));
        }
    };

    let req = DownloadRequest {
        candidates,
        destination: dest.to_path_buf(),
        expected_hash: expected_sha1.map(ExpectedHash::Sha1),
        expected_size: None,
        is_long_tail: true,
    };
    net.download_file(&req, task_node.map(|n| (n.as_ref(), None)))
        .await?;
    Ok(())
}

async fn fetch_neoforge_installer_sidecar_sha1(
    net: &NetClient,
    is_legacy_1201: bool,
    neoforge_version: &str,
) -> Option<String> {
    let artifact = if is_legacy_1201 { "forge" } else { "neoforge" };
    let sha_url = format!(
        "https://maven.neoforged.net/releases/net/neoforged/{artifact}/{neoforge_version}/{artifact}-{neoforge_version}-installer.jar.sha1"
    );
    let raw = net.fetch_text(&sha_url).await.ok()?;
    let token = raw.split_whitespace().next()?.trim();
    if token.len() == 40 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
async fn install_from_installer_jar(
    net: &NetClient,
    paths: &ResolvedAppPaths,
    mc_version: &str,
    requested_loader: LoaderKind,
    requested_version: &str,
    installer_path: &Path,
    vanilla_version: &VersionJson,
    vanilla_client_jar: &Path,
    java_runtime: &JavaRuntimeInfo,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<ComponentPatch> {
    let install_lock = component_install_lock(
        requested_loader.component_uid(),
        &format!("{mc_version}-{requested_version}"),
    );
    let _install_guard = install_lock.lock().await;

    let libraries_dir = paths.store_dir.join("libraries");
    fs::create_dir_all(&libraries_dir).map_err(|e| AppError::io("创建 libraries 目录", e))?;

    // Read install_profile.json & check NEOFORGE.RSA inside installer ZIP
    let jar_clone = installer_path.to_path_buf();
    let (profile_raw, has_neoforge_rsa) =
        tokio::task::spawn_blocking(move || -> AppResult<(String, bool)> {
            let f = File::open(&jar_clone).map_err(|e| AppError::io("打开加载器安装包", e))?;
            let mut archive = ZipArchive::new(BufReader::new(f))
                .map_err(|e| AppError::Validation(format!("安装包不是有效的 ZIP/JAR 归档: {e}")))?;
            let has_rsa = archive.by_name("META-INF/NEOFORGE.RSA").is_ok();
            let mut entry = archive.by_name("install_profile.json").map_err(|_| {
                AppError::Validation(
                    "安装包内缺少 install_profile.json，请确认下载的是官方 Installer 包"
                        .to_string(),
                )
            })?;
            let mut raw = String::new();
            entry
                .read_to_string(&mut raw)
                .map_err(|e| AppError::io("读取 install_profile.json", e))?;
            Ok((raw, has_rsa))
        })
        .await
        .map_err(|e| AppError::Internal(format!("读取安装包线程异常: {e}")))??;

    let raw_val: serde_json::Value = serde_json::from_str(&profile_raw)?;
    let obj = raw_val
        .as_object()
        .ok_or_else(|| AppError::Validation("install_profile.json 格式异常".to_string()))?;

    // Route strictly by top-level schema key (NEVER by MC version string — handles 1.12.2-2851..2860!)
    if obj.contains_key("spec") {
        let modern: ModernInstallProfile = serde_json::from_value(raw_val)?;
        if !modern.minecraft.is_empty() && modern.minecraft != mc_version {
            return Err(AppError::IncompatibleComponents {
                reason: format!(
                    "安装包目标版本为 Minecraft {}，与当前实例 ({mc_version}) 不匹配。",
                    modern.minecraft
                ),
                suggestion: Some(format!(
                    "请选择适配 Minecraft {mc_version} 的加载器安装包。"
                )),
            });
        }

        let is_neoforge = requested_loader == LoaderKind::NeoForge
            || modern
                .profile
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case("neoforge"))
            || has_neoforge_rsa
            || profile_raw.to_ascii_lowercase().contains("neoforge");

        // Run unified modern Forge / NeoForge processor pipeline!
        let processor_outputs = run_modern_install_processors(
            net,
            installer_path,
            &modern,
            vanilla_version,
            vanilla_client_jar,
            java_runtime,
            &paths.store_dir,
            &libraries_dir,
            task_node,
        )
        .await?;

        // Extract embedded version.json (usually `/version.json` per `modern.json`)
        let version_json_entry = modern
            .json
            .as_deref()
            .unwrap_or("/version.json")
            .trim_start_matches('/')
            .to_string();
        let jar_for_ver = installer_path.to_path_buf();
        let loader_ver_json: VersionJson =
            tokio::task::spawn_blocking(move || -> AppResult<VersionJson> {
                let f = File::open(&jar_for_ver)
                    .map_err(|e| AppError::io("打开安装包读 version.json", e))?;
                let mut archive = ZipArchive::new(BufReader::new(f))
                    .map_err(|e| AppError::Internal(format!("打开安装包失败: {e}")))?;
                let mut entry = archive.by_name(&version_json_entry).map_err(|_| {
                    AppError::Internal(format!("安装包中缺少 {version_json_entry}"))
                })?;
                let mut raw = String::new();
                entry
                    .read_to_string(&mut raw)
                    .map_err(|e| AppError::io("读取内置 version.json", e))?;
                Ok(serde_json::from_str(&raw)?)
            })
            .await
            .map_err(|e| AppError::Internal(format!("解析内置 version.json 线程异常: {e}")))??;

        let (uid, name) = if is_neoforge {
            (UID_NEOFORGE, "NeoForge")
        } else {
            (UID_FORGE, "Forge")
        };

        let mut libs = loader_ver_json.libraries;
        normalize_forge_library_urls(&mut libs, is_neoforge);

        let patch = ComponentPatch {
            uid: uid.to_string(),
            name: name.to_string(),
            version: requested_version.to_string(),
            priority_order: PRIORITY_LOADER,
            main_class: (!loader_ver_json.main_class.is_empty())
                .then_some(loader_ver_json.main_class),
            minecraft_arguments: loader_ver_json.minecraft_arguments,
            arguments: loader_ver_json.arguments,
            libraries: libs,
            remove_libraries: Vec::new(),
            force_override_libraries: false,
            jvm_args: Vec::new(),
            tweakers: Vec::new(),
            traits: Vec::new(),
            clear_logging: false,
            java_major: loader_ver_json.java_version.map(|j| j.major_version),
            asset_index: None,
            assets: None,
            downloads: None,
            version_type: loader_ver_json.version_type,
            optifine_buildof: None,
            processor_outputs,
        };

        save_component_patch(paths, &patch)?;
        info!(loader = name, version = %requested_version, mc = %mc_version, "Installed modern spec loader patch");
        Ok(patch)
    } else if obj.contains_key("install") && obj.contains_key("versionInfo") {
        // Legacy Forge (`1.5.2 ~ 1.12.2-2847`): extract universal JAR renamed to classifier-less Maven path
        let legacy: LegacyForgeInstallProfile = serde_json::from_value(raw_val)?;
        if !legacy.install.minecraft.is_empty() && legacy.install.minecraft != mc_version {
            return Err(AppError::IncompatibleComponents {
                reason: format!(
                    "远古 Forge 安装包目标为 Minecraft {}，与当前实例 ({mc_version}) 不匹配。",
                    legacy.install.minecraft
                ),
                suggestion: Some(format!(
                    "请选择适配 Minecraft {mc_version} 的 Forge 安装包。"
                )),
            });
        }

        let target_coord = MavenCoordinate::parse(&legacy.install.path).ok_or_else(|| {
            AppError::Internal(format!(
                "无法解析远古 Forge 主库坐标：{}",
                legacy.install.path
            ))
        })?;
        let target_jar = safe_join_under(&libraries_dir, &target_coord.to_relative_path())?;
        let entry_name = legacy.install.file_path.trim_start_matches('/').to_string();
        let jar_for_extract = installer_path.to_path_buf();
        let dst_for_extract = target_jar.clone();

        tokio::task::spawn_blocking(move || -> AppResult<()> {
            if let Some(parent) = dst_for_extract.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建远古 Forge 库目录", e))?;
            }
            let f = File::open(&jar_for_extract).map_err(|e| AppError::io("打开远古安装包", e))?;
            let mut archive = ZipArchive::new(BufReader::new(f))
                .map_err(|e| AppError::Internal(format!("解析远古安装包失败: {e}")))?;
            let mut entry = archive
                .by_name(&entry_name)
                .map_err(|_| AppError::Internal(format!("远古 Forge 安装包缺少 {entry_name}")))?;
            let tmp = dst_for_extract.with_file_name(format!(
                ".{}.{}.tmp",
                dst_for_extract
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("forge"),
                Uuid::now_v7().simple()
            ));
            {
                let mut out =
                    File::create(&tmp).map_err(|e| AppError::io("写出远古 Forge universal", e))?;
                if let Err(e) = std::io::copy(&mut entry, &mut out) {
                    drop(out);
                    let _ = fs::remove_file(&tmp);
                    return Err(AppError::io("解压远古 Forge universal", e));
                }
            }
            if let Err(e) = fs::rename(&tmp, &dst_for_extract) {
                let _ = fs::remove_file(&tmp);
                return Err(AppError::io("提交远古 Forge 主库", e));
            }
            Ok(())
        })
        .await
        .map_err(|e| AppError::Internal(format!("解压远古 Forge 线程异常: {e}")))??;

        let mut libs = legacy.version_info.libraries;
        normalize_forge_library_urls(&mut libs, false);

        let patch = ComponentPatch {
            uid: UID_FORGE.to_string(),
            name: "Forge".to_string(),
            version: requested_version.to_string(),
            priority_order: PRIORITY_LOADER,
            main_class: (!legacy.version_info.main_class.is_empty())
                .then_some(legacy.version_info.main_class),
            minecraft_arguments: legacy.version_info.minecraft_arguments,
            arguments: legacy.version_info.arguments,
            libraries: libs,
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
            version_type: legacy.version_info.version_type,
            optifine_buildof: None,
            processor_outputs: Vec::new(),
        };

        save_component_patch(paths, &patch)?;
        info!(version = %requested_version, mc = %mc_version, "Installed legacy Forge patch");
        Ok(patch)
    } else {
        Err(AppError::Internal(
            "无法识别的 install_profile.json 结构（既不含 spec 也不含 install/versionInfo）"
                .to_string(),
        ))
    }
}

fn normalize_forge_library_urls(libs: &mut [LibrarySpec], is_neoforge: bool) {
    for lib in libs.iter_mut() {
        // Legacy Forge `versionInfo` uses `http://files.minecraftforge.net/maven/` -> upgrade to HTTPS
        if let Some(url) = lib.url.as_mut()
            && url.starts_with("http://files.minecraftforge.net/maven")
        {
            *url = url.replacen(
                "http://files.minecraftforge.net/maven",
                "https://maven.minecraftforge.net",
                1,
            );
        }
        // Populate default Maven base when neither downloads.artifact.url nor url is set
        let has_dl_url = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .is_some_and(|a| !a.url.trim().is_empty());
        if !has_dl_url
            && lib.url.as_deref().is_none_or(|u| u.trim().is_empty())
            && let Some(coord) = MavenCoordinate::parse(&lib.name)
        {
            if coord.group_id.starts_with("net.neoforged") && is_neoforge {
                lib.url = Some("https://maven.neoforged.net/releases/".to_string());
            } else if coord.group_id == "net.minecraftforge"
                || coord.group_id.starts_with("org.scala-lang")
                || coord.group_id.starts_with("com.typesafe")
            {
                lib.url = Some("https://maven.minecraftforge.net/".to_string());
            } else {
                lib.url = Some("https://libraries.minecraft.net/".to_string());
            }
        }
    }
}

/// Validates legacy Forge `scala-*` JARs using their internal `checksums.sha1` manifest (Stage 4-A HMCL):
/// 1. First checks whole-file SHA-1 against `expected_checksums`;
/// 2. If whole-file differs (repacked from Pack200), checks `SHA1(entry["checksums.sha1"])` is in
///    `expected_checksums`, then verifies every listed entry inside the JAR by first-space split!
pub fn validate_jar_internal_checksums(
    jar_path: &Path,
    expected_checksums: &[String],
) -> AppResult<bool> {
    if expected_checksums.is_empty() {
        return Ok(true);
    }
    let whole_sha1 = compute_file_sha1(jar_path)?;
    if expected_checksums
        .iter()
        .any(|c| c.eq_ignore_ascii_case(&whole_sha1))
    {
        return Ok(true);
    }

    let f = File::open(jar_path).map_err(|e| AppError::io("打开远古库校验内部 checksums", e))?;
    let mut archive = match ZipArchive::new(BufReader::new(f)) {
        Ok(a) => a,
        Err(_) => return Ok(false),
    };

    let manifest_bytes = {
        let Ok(mut entry) = archive.by_name("checksums.sha1") else {
            return Ok(false);
        };
        let mut bytes = Vec::new();
        if entry.read_to_end(&mut bytes).is_err() {
            return Ok(false);
        }
        bytes
    };

    let manifest_sha1 = hex::encode(Sha1::digest(&manifest_bytes));
    if !expected_checksums
        .iter()
        .any(|c| c.eq_ignore_ascii_case(&manifest_sha1))
    {
        warn!(path = %jar_path.display(), "checksums.sha1 manifest digest mismatch");
        return Ok(false);
    }

    let manifest_text = String::from_utf8_lossy(&manifest_bytes);
    let mut expected_entries: HashMap<String, String> = HashMap::new();
    for line in manifest_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Split strictly on FIRST space so entry names containing spaces remain intact!
        if let Some((sha, entry_name)) = trimmed.split_once(' ') {
            expected_entries.insert(
                entry_name.trim().to_string(),
                sha.trim().to_ascii_lowercase(),
            );
        }
    }

    let mut buf = [0u8; 32 * 1024];
    for (entry_name, exp_sha) in expected_entries {
        let Ok(mut entry) = archive.by_name(&entry_name) else {
            return Ok(false);
        };
        let mut hasher = Sha1::new();
        loop {
            let Ok(n) = entry.read(&mut buf) else {
                return Ok(false);
            };
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        if hex::encode(hasher.finalize()) != exp_sha {
            return Ok(false);
        }
    }

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn validates_legacy_jar_internal_checksums_manifest_with_spaces_in_entry_names() {
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("scala-test.jar");
        let entry_content = b"hello legacy forge scala";
        let entry_sha1 = hex::encode(Sha1::digest(entry_content));
        let manifest_content = format!("{entry_sha1} path/with space/Test.class\n");
        let manifest_sha1 = hex::encode(Sha1::digest(manifest_content.as_bytes()));

        {
            let f = File::create(&jar).unwrap();
            let mut w = zip::ZipWriter::new(f);
            w.start_file("path/with space/Test.class", SimpleFileOptions::default())
                .unwrap();
            w.write_all(entry_content).unwrap();
            w.start_file("checksums.sha1", SimpleFileOptions::default())
                .unwrap();
            w.write_all(manifest_content.as_bytes()).unwrap();
            w.finish().unwrap();
        }

        assert!(validate_jar_internal_checksums(&jar, &[manifest_sha1]).unwrap());
        assert!(
            !validate_jar_internal_checksums(
                &jar,
                &["0000000000000000000000000000000000000000".to_string()]
            )
            .unwrap()
        );
    }
}
