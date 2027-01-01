use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use core_java::{JavaRuntimeInfo, safe_join_under};
use core_net::bmclapi_optifine_mc_version;
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use tokio::io::{AsyncBufReadExt, BufReader as TokioBufReader};
use tokio::process::Command;
use tracing::info;
use uuid::Uuid;
use zip::ZipArchive;

use crate::component::{ComponentPatch, PRIORITY_OPTIFINE, UID_OPTIFINE};
use crate::normalizer::{MAIN_LAUNCHWRAPPER, TWEAKER_OPTIFINE};
use crate::processors::batch_launcher::{is_empty_or_corrupt_zip, wait_child_with_cancel};
use crate::synthesizer::{component_install_lock, save_component_patch};
use crate::vanilla::validate_safe_single_segment;
use crate::version_json::LibrarySpec;

use super::OptiFineInstallerMeta;
use super::class_parser::parse_optifine_installer_jar;
use super::zip_strip::{
    clear_readonly_attribute, extract_zip_entry_atomic_idempotent, strip_zip_entries_raw_copy,
};

struct ScopedTempPath(Option<PathBuf>);
impl Drop for ScopedTempPath {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

pub(super) async fn materialize_optifine_dual_artifacts(
    paths: &ResolvedAppPaths,
    expected_mc_version: &str,
    installer_src: &Path,
    vanilla_client_jar: &Path,
    java_runtime: &JavaRuntimeInfo,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<ComponentPatch> {
    let src_clone = installer_src.to_path_buf();
    let (meta, has_patcher_class) =
        tokio::task::spawn_blocking(move || -> AppResult<(OptiFineInstallerMeta, bool)> {
            let meta = parse_optifine_installer_jar(&src_clone)?;
            let f = File::open(&src_clone).map_err(|e| AppError::io("检查 OptiFine Patcher", e))?;
            let mut archive = ZipArchive::new(BufReader::new(f))
                .map_err(|e| AppError::Internal(format!("解析 OptiFine JAR 失败: {e}")))?;
            let has_patcher = archive.by_name("optifine/Patcher.class").is_ok();
            Ok((meta, has_patcher))
        })
        .await
        .map_err(|e| AppError::Internal(format!("解析 OptiFine 元数据线程异常: {e}")))??;

    if bmclapi_optifine_mc_version(&meta.mc_version)
        != bmclapi_optifine_mc_version(expected_mc_version)
    {
        return Err(AppError::IncompatibleComponents {
            reason: format!(
                "OptiFine 安装包目标版本为 Minecraft {}，与当前实例 ({expected_mc_version}) 不匹配。",
                meta.mc_version
            ),
            suggestion: Some(format!(
                "请选择适配 Minecraft {expected_mc_version} 的 OptiFine 版本安装包。"
            )),
        });
    }

    let raw_full_ver = meta.full_version_id();
    let full_ver = validate_safe_single_segment(&raw_full_ver, "OptiFine 完整版本号")?.to_string();
    let install_lock = component_install_lock(UID_OPTIFINE, &full_ver);
    let _install_guard = install_lock.lock().await;

    let libraries_dir = paths.store_dir.join("libraries");
    let of_root = libraries_dir.join("optifine").join("OptiFine");
    let of_dir = safe_join_under(&of_root, &full_ver)?;
    fs::create_dir_all(&of_dir).map_err(|e| AppError::io("创建 OptiFine 库目录", e))?;

    let installer_dest = of_dir.join(format!("OptiFine-{full_ver}-installer.jar"));
    let patched_dest = of_dir.join(format!("OptiFine-{full_ver}.jar"));

    // Artifact 1: Save raw installer copy atomically
    if installer_src != installer_dest {
        let src_len = fs::metadata(installer_src).map(|m| m.len()).unwrap_or(0);
        let already_same = src_len > 0
            && fs::metadata(&installer_dest).is_ok_and(|m| m.is_file() && m.len() == src_len);
        if !already_same {
            let tmp_inst = of_dir.join(format!(".of-inst-{}.tmp", Uuid::now_v7().simple()));
            let mut tmp_guard = ScopedTempPath(Some(tmp_inst.clone()));
            fs::copy(installer_src, &tmp_inst)
                .map_err(|e| AppError::io("复制 OptiFine-installer 暂存文件", e))?;
            clear_readonly_attribute(&tmp_inst);
            clear_readonly_attribute(&installer_dest);
            if let Err(err) = fs::rename(&tmp_inst, &installer_dest) {
                if !(src_len > 0
                    && fs::metadata(&installer_dest)
                        .is_ok_and(|m| m.is_file() && m.len() == src_len))
                {
                    return Err(AppError::io("原子落盘 OptiFine-installer.jar", err));
                }
            } else {
                tmp_guard.0 = None;
            }
        }
    }

    // Artifact 2: Run headless `optifine.Patcher` into a temp file, validate ZIP, then atomically rename
    let tmp_patched = of_dir.join(format!(".of-patched-{}.jar.tmp", Uuid::now_v7().simple()));
    let mut patched_tmp_guard = ScopedTempPath(Some(tmp_patched.clone()));

    if has_patcher_class {
        if let Some(node) = task_node {
            node.set_message(format!(
                "正在后台无界面静默提取 OptiFine {full_ver} 补丁库 (optifine.Patcher)..."
            ));
        }
        let mut cmd = Command::new(&java_runtime.executable_path);
        cmd.kill_on_drop(true)
            .arg("-cp")
            .arg(dunce::simplified(&installer_dest))
            .arg("optifine.Patcher")
            .arg(dunce::simplified(vanilla_client_jar))
            .arg(dunce::simplified(&installer_dest))
            .arg(dunce::simplified(&tmp_patched))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::io("启动 optifine.Patcher", e))?;

        let stderr = child.stderr.take();
        let stdout = child.stdout.take();
        let drain_out = tokio::spawn(async move {
            if let Some(out) = stdout {
                let mut lines = TokioBufReader::new(out).lines();
                while let Ok(Some(_)) = lines.next_line().await {}
            }
        });
        let stderr_task = tokio::spawn(async move {
            let mut buf = String::new();
            if let Some(err) = stderr {
                let mut lines = TokioBufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if buf.len() < 4096 {
                        buf.push_str(&line);
                        buf.push('\n');
                    }
                }
            }
            buf
        });

        let status = wait_child_with_cancel(
            &mut child,
            task_node,
            "optifine.Patcher",
            Duration::from_secs(180),
        )
        .await?;
        let _ = drain_out.await;
        let err_tail = stderr_task.await.unwrap_or_default();

        if !status.success() || !tmp_patched.is_file() || is_empty_or_corrupt_zip(&tmp_patched) {
            return Err(AppError::Internal(format!(
                "optifine.Patcher 静默修补失败 (Exit {:?}): {}",
                status.code(),
                err_tail.trim()
            )));
        }
    } else {
        fs::copy(&installer_dest, &tmp_patched)
            .map_err(|e| AppError::io("复制旧版 OptiFine 主库暂存文件", e))?;
        clear_readonly_attribute(&tmp_patched);
    }

    clear_readonly_attribute(&patched_dest);
    fs::rename(&tmp_patched, &patched_dest)
        .map_err(|e| AppError::io("原子落盘 OptiFine 补丁主库", e))?;
    patched_tmp_guard.0 = None;

    let inst_c = installer_dest.clone();
    let pat_c = patched_dest.clone();
    let libs_c = libraries_dir.clone();
    let extra_lw_lib = tokio::task::spawn_blocking(move || -> AppResult<LibrarySpec> {
        let lw = extract_optifine_launchwrapper(&inst_c, &libs_c)?;
        strip_zip_entries_raw_copy(&inst_c, &["META-INF/mods.toml"])?;
        strip_zip_entries_raw_copy(&pat_c, &["META-INF/mods.toml"])?;
        Ok(lw)
    })
    .await
    .map_err(|e| AppError::Internal(format!("处理 OptiFine 附属库线程异常: {e}")))??;

    let libraries = vec![
        LibrarySpec {
            name: format!("optifine:OptiFine:{full_ver}"),
            downloads: None,
            url: None,
            natives: None,
            extract: None,
            rules: None,
            checksums: None,
            clientreq: None,
        },
        extra_lw_lib,
    ];

    let patch = ComponentPatch {
        uid: UID_OPTIFINE.to_string(),
        name: "OptiFine".to_string(),
        version: full_ver.clone(),
        priority_order: PRIORITY_OPTIFINE,
        main_class: Some(MAIN_LAUNCHWRAPPER.to_string()),
        minecraft_arguments: None,
        arguments: None,
        libraries,
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: vec![TWEAKER_OPTIFINE.to_string()],
        traits: Vec::new(),
        clear_logging: false,
        java_major: None,
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: meta.buildof,
        processor_outputs: Vec::new(),
    };

    save_component_patch(paths, &patch)?;
    info!(version = %full_ver, "Installed OptiFine dual artifacts with mods.toml stripped");
    Ok(patch)
}

fn extract_optifine_launchwrapper(
    installer_jar: &Path,
    libraries_dir: &Path,
) -> AppResult<LibrarySpec> {
    let f =
        File::open(installer_jar).map_err(|e| AppError::io("读取 OptiFine launchwrapper", e))?;
    let mut archive = ZipArchive::new(BufReader::new(f))
        .map_err(|e| AppError::Internal(format!("解析 OptiFine 安装包失败: {e}")))?;

    if let Ok(mut entry) = archive.by_name("launchwrapper-2.0.jar") {
        let dst = libraries_dir
            .join("optifine")
            .join("launchwrapper")
            .join("2.0")
            .join("launchwrapper-2.0.jar");
        extract_zip_entry_atomic_idempotent(&mut entry, &dst, "launchwrapper-2.0")?;
        return Ok(bare_lib("optifine:launchwrapper:2.0", None));
    }

    let of_lw_ver = if let Ok(mut txt) = archive.by_name("launchwrapper-of.txt") {
        let mut s = String::new();
        txt.read_to_string(&mut s).ok();
        let v = s.trim().to_string();
        (!v.is_empty()).then_some(v)
    } else {
        None
    };

    if let Some(raw_lw_ver) = of_lw_ver {
        let lw_ver = validate_safe_single_segment(&raw_lw_ver, "launchwrapper-of 版本号")?;
        let entry_name = format!("launchwrapper-of-{lw_ver}.jar");
        if let Ok(mut entry) = archive.by_name(&entry_name) {
            let lw_root = libraries_dir.join("optifine").join("launchwrapper-of");
            let lw_dir = safe_join_under(&lw_root, lw_ver)?;
            let dst = lw_dir.join(&entry_name);
            extract_zip_entry_atomic_idempotent(&mut entry, &dst, "launchwrapper-of")?;
            return Ok(bare_lib(
                &format!("optifine:launchwrapper-of:{lw_ver}"),
                None,
            ));
        }
    }

    Ok(bare_lib(
        "net.minecraft:launchwrapper:1.12",
        Some("https://libraries.minecraft.net/"),
    ))
}

fn bare_lib(name: &str, url: Option<&str>) -> LibrarySpec {
    LibrarySpec {
        name: name.to_string(),
        downloads: None,
        url: url.map(ToString::to_string),
        natives: None,
        extract: None,
        rules: None,
        checksums: None,
        clientreq: None,
    }
}
