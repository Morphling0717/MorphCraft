use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_java::{JavaRuntimeInfo, safe_join_under};
use core_net::{DownloadRequest, NetClient};
use core_types::{AppError, AppResult, TaskNode};
use futures_util::stream::{self, StreamExt};
use serde::Deserialize;
use tracing::{debug, info};
use uuid::Uuid;
use zip::ZipArchive;

use crate::component::MavenCoordinate;
use crate::processors::batch_launcher::{
    ResolvedProcessorCommand, compute_file_sha1, execute_processors_with_fallback,
    is_empty_or_corrupt_zip,
};
use crate::processors::mojmaps::{parse_processor_options, try_handle_download_mojmaps};
use crate::version_json::{LibrarySpec, VersionJson};

/// Modern `install_profile.json` schema (`"spec": 0` or `1`) shared by Forge `1.12.2-2851+`,
/// Forge `1.13 ~ 1.21+`, NeoForge `1.20.1 ~ 26.x+`, and Cleanroom.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModernInstallProfile {
    #[serde(default)]
    pub spec: i32,
    #[serde(default)]
    pub profile: Option<String>,
    pub version: String,
    pub minecraft: String,
    #[serde(default)]
    pub json: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub data: HashMap<String, DataEntry>,
    #[serde(default)]
    pub processors: Vec<ProcessorSpec>,
    #[serde(default)]
    pub libraries: Vec<LibrarySpec>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DataEntry {
    pub client: String,
    #[serde(default)]
    pub server: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProcessorSpec {
    #[serde(default)]
    pub sides: Option<Vec<String>>,
    pub jar: String,
    #[serde(default)]
    pub classpath: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub outputs: HashMap<String, String>,
}

/// Guards against `BUNDLER_EXTRACT --libraries` / `--all` whose `--output` is the shared
/// `libraries/` root directory rather than a single output file (Stage 2-B XMCL critical guard!).
pub fn is_processor_output_directory(
    raw_output: &str,
    opts: &HashMap<String, String>,
    root_dir: &Path,
    libraries_dir: &Path,
) -> bool {
    if raw_output.ends_with('/') || raw_output.ends_with('\\') {
        return true;
    }
    let is_bundler = opts
        .get("task")
        .is_some_and(|t| t.eq_ignore_ascii_case("BUNDLER_EXTRACT"));
    if is_bundler && (opts.contains_key("libraries") || opts.contains_key("all")) {
        return true;
    }
    let candidate = Path::new(raw_output);
    candidate == libraries_dir || candidate == root_dir || candidate.is_dir()
}

/// Runs the complete unified modern Forge / NeoForge processor pipeline:
/// 1. Extracts embedded `maven/**` jars from installer archive into `store/libraries/`;
/// 2. Downloads all `profile.libraries` via `core-net` domestic mirrors;
/// 3. Copies clean vanilla `minecraft.jar` into an isolated temp workspace (never exposing shared cache!);
/// 4. Interpolates `data` & `args` (`{VAR}`, `'literal'`, `[maven:coord]`, `/data/...` extraction);
/// 5. Skips outputs that are already valid on disk (0ms idempotency);
/// 6. Accelerates `DOWNLOAD_MOJMAPS` via BMCLAPI + runs remaining processors in single-JVM `MultiJarLauncher`
///    with `zlib-ng` probe, 22B empty-ZIP poison detection, and automatic per-process fallback!
#[allow(clippy::too_many_arguments)]
pub async fn run_modern_install_processors(
    net: &NetClient,
    installer_jar: &Path,
    profile: &ModernInstallProfile,
    vanilla_version: &VersionJson,
    vanilla_client_jar: &Path,
    java_runtime: &JavaRuntimeInfo,
    store_dir: &Path,
    libraries_dir: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<Vec<String>> {
    // Step 1: Extract embedded `maven/**` entries & profile.path artifact from installer JAR
    if let Some(node) = task_node {
        node.set_message(format!("正在解包 {} 内置构件...", profile.version));
    }
    extract_embedded_maven_jars(installer_jar, libraries_dir).await?;

    // Step 2: Download all processor dependency libraries concurrently via core-net
    download_profile_libraries(net, &profile.libraries, libraries_dir, task_node).await?;

    // Collect client-side processors
    let client_processors: Vec<&ProcessorSpec> = profile
        .processors
        .iter()
        .filter(|p| match &p.sides {
            None => true,
            Some(sides) if sides.is_empty() => true,
            Some(sides) => sides.iter().any(|s| s.eq_ignore_ascii_case("client")),
        })
        .collect();

    if client_processors.is_empty() {
        return Ok(Vec::new());
    }

    // Step 3: Isolated temporary sandbox + physical copy of clean vanilla `minecraft.jar`
    let temp_root = store_dir
        .join(".tmp")
        .join(format!("proc_{}", Uuid::now_v7().simple()));
    fs::create_dir_all(&temp_root).map_err(|e| AppError::io("创建加载器修补临时沙箱", e))?;
    let _cleanup = TempDirGuard(temp_root.clone());

    let isolated_mc_jar = temp_root.join("minecraft.jar");
    fs::copy(vanilla_client_jar, &isolated_mc_jar)
        .map_err(|e| AppError::io("隔离复制原版 minecraft.jar", e))?;
    if let Ok(meta) = fs::metadata(&isolated_mc_jar) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(&isolated_mc_jar, perms);
        }
    }

    // Step 4: Build macro variable table (`data` + 6 built-in macros)
    let mut vars: HashMap<String, String> = HashMap::new();
    vars.insert("SIDE".to_string(), "client".to_string());
    vars.insert(
        "MINECRAFT_JAR".to_string(),
        dunce::simplified(&isolated_mc_jar)
            .to_string_lossy()
            .to_string(),
    );
    vars.insert("MINECRAFT_VERSION".to_string(), profile.minecraft.clone());
    vars.insert(
        "ROOT".to_string(),
        dunce::simplified(store_dir).to_string_lossy().to_string(),
    );
    vars.insert(
        "INSTALLER".to_string(),
        dunce::simplified(installer_jar)
            .to_string_lossy()
            .to_string(),
    );
    vars.insert(
        "LIBRARY_DIR".to_string(),
        dunce::simplified(libraries_dir)
            .to_string_lossy()
            .to_string(),
    );

    let extracted_data =
        extract_profile_data_entries(installer_jar, &profile.data, &temp_root, libraries_dir)
            .await?;
    vars.extend(extracted_data);

    // Step 5: Resolve processor commands, check idempotency, and handle DOWNLOAD_MOJMAPS via BMCLAPI
    let mut pending_jvm_cmds: Vec<ResolvedProcessorCommand> = Vec::new();
    let mut recorded_outputs: Vec<String> = Vec::new();
    for proc_spec in client_processors {
        if let Some(node) = task_node
            && node.is_canceled()
        {
            return Err(AppError::Canceled);
        }

        let resolved_args: Vec<String> = proc_spec
            .args
            .iter()
            .map(|a| resolve_literal_or_tokens(a, &vars, libraries_dir))
            .collect();

        // Build expected outputs map (explicit outputs + sniffed `--output` / `--out-jar` excluding directories!)
        let opts = parse_processor_options(&resolved_args);
        let mut expected_outputs: HashMap<PathBuf, Option<String>> = HashMap::new();
        for (k, v) in &proc_spec.outputs {
            let out_path_str = resolve_literal_or_tokens(k, &vars, libraries_dir);
            let sha_str = resolve_literal_or_tokens(v, &vars, libraries_dir)
                .trim_matches('\'')
                .trim()
                .to_string();
            let out_path = PathBuf::from(&out_path_str);
            if !is_processor_output_directory(&out_path_str, &opts, store_dir, libraries_dir) {
                expected_outputs.insert(out_path, (!sha_str.is_empty()).then_some(sha_str));
            }
        }
        for flag in ["output", "out-jar"] {
            if let Some(out_str) = opts.get(flag)
                && !is_processor_output_directory(out_str, &opts, store_dir, libraries_dir)
            {
                expected_outputs
                    .entry(PathBuf::from(out_str))
                    .or_insert(None);
            }
        }
        for out_path in expected_outputs.keys() {
            if let Ok(rel) = out_path.strip_prefix(libraries_dir) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if !rel_str.is_empty() && !recorded_outputs.contains(&rel_str) {
                    recorded_outputs.push(rel_str);
                }
            }
        }

        // Idempotency shortcut: skip processor when all declared file outputs already exist and verify cleanly
        if !expected_outputs.is_empty() && all_outputs_currently_valid(&expected_outputs) {
            debug!(jar = %proc_spec.jar, "Skipping already-valid processor outputs");
            continue;
        }

        // Accelerate DOWNLOAD_MOJMAPS through domestic BMCLAPI mirror (zero overseas InstallerTools stall!)
        if try_handle_download_mojmaps(net, vanilla_version, &resolved_args, task_node).await? {
            continue;
        }

        // Ensure parent dirs exist for outputs
        for out_path in expected_outputs.keys() {
            if let Some(parent) = out_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
        }

        // Resolve processor main JAR, its MANIFEST.MF `Main-Class`, and full classpath
        let main_jar = resolve_maven_artifact_path(&proc_spec.jar, libraries_dir)?;
        let main_class = read_jar_main_class(&main_jar)?;
        let mut classpath = Vec::with_capacity(proc_spec.classpath.len() + 1);
        classpath.push(main_jar);
        for cp_coord in &proc_spec.classpath {
            classpath.push(resolve_maven_artifact_path(cp_coord, libraries_dir)?);
        }

        let display_label = humanize_processor_label(&proc_spec.jar, &opts);
        pending_jvm_cmds.push(ResolvedProcessorCommand {
            display_label,
            main_class,
            classpath,
            args: resolved_args,
            expected_outputs,
        });
    }

    if pending_jvm_cmds.is_empty() {
        info!(version = %profile.version, "All Forge/NeoForge processor outputs already cached and valid");
        return Ok(recorded_outputs);
    }

    // Step 6: Execute remaining processors via single-JVM MultiJarLauncher (+ per-process fallback)
    let java_exe = PathBuf::from(&java_runtime.executable_path);
    execute_processors_with_fallback(&java_exe, &temp_root, &pending_jvm_cmds, task_node).await?;
    Ok(recorded_outputs)
}

fn humanize_processor_label(jar_coord: &str, opts: &HashMap<String, String>) -> String {
    if let Some(task) = opts.get("task") {
        return match task.to_ascii_uppercase().as_str() {
            "DOWNLOAD_MOJMAPS" => "下载官方混淆映射表".to_string(),
            "MERGE_MAPPING" => "合并官方与加载器映射表".to_string(),
            "BUNDLER_EXTRACT" => "解包原版服务端/客户端核心".to_string(),
            "EXTRACT_INHERITANCE" => "分析类继承关系图".to_string(),
            other => format!("执行修补任务 {other}"),
        };
    }
    let lower = jar_coord.to_ascii_lowercase();
    if lower.contains("jarsplitter") {
        "拆分客户端纯净代码与资源 (JarSplitter)".to_string()
    } else if lower.contains("binarypatcher") {
        "应用二进制差分补丁 (BinaryPatcher)".to_string()
    } else if lower.contains("autorenaming")
        || lower.contains("specialsource")
        || lower.contains("srg")
    {
        "重映射游戏核心字节码 (AutoRenamingTool)".to_string()
    } else if lower.contains("installertools") {
        "运行安装器修补工具 (InstallerTools)".to_string()
    } else {
        jar_coord.split(':').nth(1).unwrap_or(jar_coord).to_string()
    }
}

fn all_outputs_currently_valid(outputs: &HashMap<PathBuf, Option<String>>) -> bool {
    for (path, sha_opt) in outputs {
        let Ok(meta) = fs::metadata(path) else {
            return false;
        };
        if !meta.is_file() || meta.len() == 0 {
            return false;
        }
        let is_mappings_tsrg = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().ends_with("mappings.tsrg"));
        if !is_mappings_tsrg
            && let Some(exp) = sha_opt.as_deref()
            && !compute_file_sha1(path).is_ok_and(|actual| actual.eq_ignore_ascii_case(exp))
        {
            return false;
        }
        let is_zip = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("jar") || e.eq_ignore_ascii_case("zip"));
        if is_zip && is_empty_or_corrupt_zip(path) {
            return false;
        }
    }
    true
}

async fn extract_embedded_maven_jars(installer_jar: &Path, libraries_dir: &Path) -> AppResult<()> {
    let jar_path = installer_jar.to_path_buf();
    let lib_root = libraries_dir.to_path_buf();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        let f = File::open(&jar_path).map_err(|e| AppError::io("打开加载器安装包", e))?;
        let mut archive = ZipArchive::new(BufReader::new(f))
            .map_err(|e| AppError::Internal(format!("解析安装包 ZIP 失败: {e}")))?;

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| AppError::Internal(format!("读取安装包条目失败: {e}")))?;
            if entry.is_dir() {
                continue;
            }
            let Some(rel) = entry.name().strip_prefix("maven/") else {
                continue;
            };
            if rel.is_empty() {
                continue;
            }
            let dst = safe_join_under(&lib_root, rel)?;
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建内置库目录", e))?;
            }
            // Idempotent & running-instance-safe write: skip if an existing shared library already
            // matches the ZIP entry's size (avoiding Windows `os error 32` / Unix `SIGBUS` when
            // another instance is actively running with the same library open!).
            let expected_size = entry.size();
            if expected_size > 0
                && fs::metadata(&dst).is_ok_and(|m| m.is_file() && m.len() == expected_size)
            {
                continue;
            }
            let tmp = dst.with_extension(format!("jar.{}.tmp", uuid::Uuid::now_v7().simple()));
            let copy_res = (|| -> AppResult<()> {
                let mut out =
                    File::create(&tmp).map_err(|e| AppError::io("写入内置库暂存文件", e))?;
                std::io::copy(&mut entry, &mut out)
                    .map_err(|e| AppError::io("解压内置库文件", e))?;
                Ok(())
            })();
            if let Err(err) = copy_res {
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
            if let Err(err) = fs::rename(&tmp, &dst) {
                let _ = fs::remove_file(&tmp);
                // If another running JVM holds `dst` open and it already has matching size, treat as cache hit.
                if !(expected_size > 0
                    && fs::metadata(&dst).is_ok_and(|m| m.is_file() && m.len() == expected_size))
                {
                    return Err(AppError::io("原子落盘内置库文件", err));
                }
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("解压内置构件线程异常: {e}")))?
}

async fn extract_profile_data_entries(
    installer_jar: &Path,
    data: &HashMap<String, DataEntry>,
    temp_root: &Path,
    libraries_dir: &Path,
) -> AppResult<HashMap<String, String>> {
    let jar_path = installer_jar.to_path_buf();
    let data_owned = data.clone();
    let temp_owned = temp_root.to_path_buf();
    let libs_owned = libraries_dir.to_path_buf();

    tokio::task::spawn_blocking(move || -> AppResult<HashMap<String, String>> {
        let f = File::open(&jar_path).map_err(|e| AppError::io("打开安装包提取 data", e))?;
        let mut archive = ZipArchive::new(BufReader::new(f))
            .map_err(|e| AppError::Internal(format!("解析安装包失败: {e}")))?;

        let mut resolved = HashMap::new();
        for (key, entry) in data_owned {
            let val = entry.client.trim();
            if val.starts_with('[') && val.ends_with(']') {
                let inner = &val[1..val.len() - 1];
                let p = resolve_maven_artifact_path(inner, &libs_owned)?;
                resolved.insert(key, dunce::simplified(&p).to_string_lossy().to_string());
            } else if val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2 {
                resolved.insert(key, val[1..val.len() - 1].to_string());
            } else if let Some(entry_name) = val.strip_prefix('/') {
                let dst = safe_join_under(&temp_owned.join("data"), entry_name)?;
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| AppError::io("创建 data 临时目录", e))?;
                }
                if let Ok(mut zip_entry) = archive.by_name(entry_name) {
                    let mut out =
                        File::create(&dst).map_err(|e| AppError::io("写出安装包 data 文件", e))?;
                    std::io::copy(&mut zip_entry, &mut out)
                        .map_err(|e| AppError::io("解压 data 条目", e))?;
                    resolved.insert(key, dunce::simplified(&dst).to_string_lossy().to_string());
                } else {
                    resolved.insert(key, val.to_string());
                }
            } else {
                resolved.insert(key, val.to_string());
            }
        }
        Ok(resolved)
    })
    .await
    .map_err(|e| AppError::Internal(format!("提取 data 字典线程异常: {e}")))?
}

async fn download_profile_libraries(
    net: &NetClient,
    libraries: &[LibrarySpec],
    libraries_dir: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    let mut requests = Vec::new();
    for lib in libraries {
        let Some(coord) = MavenCoordinate::parse(&lib.name) else {
            continue;
        };
        let rel = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.path.clone())
            .unwrap_or_else(|| coord.to_relative_path());
        let dest = safe_join_under(libraries_dir, &rel)?;

        let (url_opt, sha1_opt, size_opt) =
            if let Some(art) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
                (
                    (!art.url.trim().is_empty()).then(|| art.url.clone()),
                    art.sha1.clone(),
                    art.size,
                )
            } else if let Some(base) = lib.url.as_deref().filter(|u| !u.trim().is_empty()) {
                (
                    Some(format!("{}/{}", base.trim_end_matches('/'), rel)),
                    None,
                    None,
                )
            } else {
                (None, None, None)
            };

        // Embedded installer libraries have empty URL and were already extracted from `maven/`;
        // if still absent from disk, fall back to Mojang's official libraries repository!
        let url = match url_opt {
            Some(u) => u,
            None => {
                if dest.is_file() {
                    continue;
                }
                format!("https://libraries.minecraft.net/{rel}")
            }
        };
        let valid_sha1 = crate::vanilla::non_empty_sha1(sha1_opt.as_deref());
        if dest.is_file() && valid_sha1.is_none() && fs::metadata(&dest).is_ok_and(|m| m.len() > 0)
        {
            continue;
        }
        requests.push(DownloadRequest::from_official(
            &url,
            net.mirror_preference(),
            dest,
            valid_sha1,
            size_opt,
        ));
    }

    if requests.is_empty() {
        return Ok(());
    }

    if let Some(node) = task_node {
        node.set_message(format!(
            "正在下载加载器处理器依赖库（共 {} 个）...",
            requests.len()
        ));
    }

    let results: Vec<AppResult<_>> = stream::iter(requests)
        .map(|req| {
            let net_ref = net.clone();
            let node_ref = task_node.cloned();
            async move {
                if let Some(n) = &node_ref
                    && n.is_canceled()
                {
                    return Err(AppError::Canceled);
                }
                net_ref
                    .download_file(&req, node_ref.as_deref().map(|n| (n, None)))
                    .await
            }
        })
        .buffer_unordered(16)
        .collect()
        .await;

    for r in results {
        r?;
    }
    Ok(())
}

/// Evaluates a processor argument or `outputs` token with full support for:
/// `{VAR}`, `'literal'`, `[group:artifact:version[:classifier][@ext]]`, and inline `{VAR}` interpolation.
pub fn resolve_literal_or_tokens(
    raw: &str,
    vars: &HashMap<String, String>,
    libraries_dir: &Path,
) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        if let Ok(p) = resolve_maven_artifact_path(inner, libraries_dir) {
            return dunce::simplified(&p).to_string_lossy().to_string();
        }
    }
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        return trimmed[1..trimmed.len() - 1].to_string();
    }

    // Inline `{KEY}` substitution + inline `[coord]` replacement
    let mut out = String::with_capacity(trimmed.len() + 16);
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{'
            && let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == '}')
        {
            let key: String = chars[i + 1..i + 1 + end_rel].iter().collect();
            if let Some(val) = vars.get(&key) {
                out.push_str(val);
            } else {
                out.push('{');
                out.push_str(&key);
                out.push('}');
            }
            i += end_rel + 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }

    // If result after macro expansion is a `[coord]` reference, resolve it too
    if out.starts_with('[') && out.ends_with(']') && out.len() >= 2 {
        let inner = &out[1..out.len() - 1];
        if let Ok(p) = resolve_maven_artifact_path(inner, libraries_dir) {
            return dunce::simplified(&p).to_string_lossy().to_string();
        }
    }
    out
}

pub fn resolve_maven_artifact_path(coord_str: &str, libraries_dir: &Path) -> AppResult<PathBuf> {
    let coord = MavenCoordinate::parse(coord_str)
        .ok_or_else(|| AppError::Internal(format!("无法解析处理器 Maven 坐标：{coord_str}")))?;
    safe_join_under(libraries_dir, &coord.to_relative_path())
}

/// Reads `Main-Class` from a JAR's `META-INF/MANIFEST.MF`, honoring Oracle's 72-byte continuation lines.
pub fn read_jar_main_class(jar_path: &Path) -> AppResult<String> {
    let f = File::open(jar_path)
        .map_err(|e| AppError::io(format!("打开处理器 JAR {}", jar_path.display()), e))?;
    let mut archive = ZipArchive::new(BufReader::new(f))
        .map_err(|e| AppError::Internal(format!("读取处理器 JAR 失败: {e}")))?;
    let mut manifest = archive.by_name("META-INF/MANIFEST.MF").map_err(|_| {
        AppError::Internal(format!(
            "处理器 JAR 缺少 META-INF/MANIFEST.MF：{}",
            jar_path.display()
        ))
    })?;
    let mut raw = String::new();
    manifest
        .read_to_string(&mut raw)
        .map_err(|e| AppError::io("读取 MANIFEST.MF", e))?;

    let mut unfolded_lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(cont) = line.strip_prefix(' ') {
            if let Some(last) = unfolded_lines.last_mut() {
                last.push_str(cont);
            }
        } else {
            unfolded_lines.push(line.to_string());
        }
    }

    for line in unfolded_lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("Main-Class")
        {
            let mc = v.trim();
            if !mc.is_empty() {
                return Ok(mc.to_string());
            }
        }
    }

    Err(AppError::Internal(format!(
        "处理器 {} 的 MANIFEST.MF 中未声明 Main-Class",
        jar_path.display()
    )))
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
