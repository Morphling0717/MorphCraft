use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_java::JavaRuntimeInfo;
use core_net::NetClient;
use core_types::{AppError, AppResult, TaskNode};
use serde::Deserialize;
use tracing::{debug, info};
use uuid::Uuid;

use crate::processors::batch_launcher::{
    ResolvedProcessorCommand, compute_file_sha1, execute_processors_with_fallback,
    is_empty_or_corrupt_zip,
};
use crate::processors::mojmaps::{parse_processor_options, try_handle_download_mojmaps};
use crate::processors::profile_io::{
    download_profile_libraries, extract_embedded_maven_jars, extract_profile_data_entries,
};
pub use crate::processors::profile_io::{
    read_jar_main_class, resolve_literal_or_tokens, resolve_maven_artifact_path,
    validate_processor_output_path,
};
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
/// 5. Enforces lexical path normalization & `store_dir` / `temp_root` containment on all outputs;
/// 6. Skips outputs that are already valid on disk (0ms idempotency);
/// 7. Accelerates `DOWNLOAD_MOJMAPS` via BMCLAPI + runs remaining processors in single-JVM `MultiJarLauncher`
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
    if let Some(node) = task_node {
        node.set_message(format!("正在解包 {} 内置构件...", profile.version));
    }
    extract_embedded_maven_jars(installer_jar, libraries_dir).await?;

    download_profile_libraries(net, &profile.libraries, libraries_dir, task_node).await?;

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

    let norm_libs = dunce::simplified(libraries_dir);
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

        let opts = parse_processor_options(&resolved_args);
        let mut expected_outputs: HashMap<PathBuf, Option<String>> = HashMap::new();
        for (k, v) in &proc_spec.outputs {
            let out_path_str = resolve_literal_or_tokens(k, &vars, libraries_dir);
            let sha_str = resolve_literal_or_tokens(v, &vars, libraries_dir)
                .trim_matches('\'')
                .trim()
                .to_string();
            let is_dir =
                is_processor_output_directory(&out_path_str, &opts, store_dir, libraries_dir);
            let validated = validate_processor_output_path(
                Path::new(&out_path_str),
                store_dir,
                Some(&temp_root),
                is_dir,
            )?;
            if !is_dir {
                expected_outputs.insert(validated, (!sha_str.is_empty()).then_some(sha_str));
            }
        }
        for flag in ["output", "out-jar"] {
            if let Some(out_str) = opts.get(flag) {
                let is_dir =
                    is_processor_output_directory(out_str, &opts, store_dir, libraries_dir);
                let validated = validate_processor_output_path(
                    Path::new(out_str),
                    store_dir,
                    Some(&temp_root),
                    is_dir,
                )?;
                if !is_dir {
                    expected_outputs.entry(validated).or_insert(None);
                }
            }
        }
        for out_path in expected_outputs.keys() {
            if let Ok(rel) = out_path.strip_prefix(norm_libs) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if !rel_str.is_empty() && !recorded_outputs.contains(&rel_str) {
                    recorded_outputs.push(rel_str);
                }
            }
        }

        if !expected_outputs.is_empty() && all_outputs_currently_valid(&expected_outputs) {
            debug!(jar = %proc_spec.jar, "Skipping already-valid processor outputs");
            continue;
        }

        if try_handle_download_mojmaps(net, vanilla_version, &resolved_args, store_dir, task_node)
            .await?
        {
            continue;
        }

        for out_path in expected_outputs.keys() {
            if let Some(parent) = out_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
        }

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

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
