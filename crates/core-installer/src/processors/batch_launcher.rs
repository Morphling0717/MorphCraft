use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use core_types::{AppError, AppResult, TaskNode};
use sha1::{Digest, Sha1};
use tokio::io::{AsyncBufReadExt, BufReader as TokioBufReader};
use tokio::process::Command;
use tracing::{info, warn};
use zip::ZipArchive;

use crate::normalizer::{BRIDGE_ARTIFACT, BRIDGE_GROUP, BRIDGE_VERSION};

/// Hard ceiling for a single Forge/NeoForge processor batch or subprocess to prevent hung JVMs.
const PROCESSOR_HARD_TIMEOUT: Duration = Duration::from_secs(180);

/// Audited Java 8 (`--release 8`, major version 52) single-JVM isolated batch processor launcher.
pub const MULTI_JAR_LAUNCHER_CLASS: &[u8] = include_bytes!("../../assets/MultiJarLauncher.class");

/// Audited Java 8 (`--release 8`, major version 52) ModLauncher SPI bridge for Forge 1.13 ~ 1.16.5 + OptiFine.
pub const TRANSFORMER_DISCOVERY_JAR: &[u8] =
    include_bytes!("../../assets/MorphTransformerDiscoveryService-1.0.jar");

#[derive(Debug, Clone)]
pub struct ResolvedProcessorCommand {
    pub display_label: String,
    pub main_class: String,
    pub classpath: Vec<PathBuf>,
    pub args: Vec<String>,
    pub expected_outputs: HashMap<PathBuf, Option<String>>,
}

/// Ensures `MorphTransformerDiscoveryService-1.0.jar` exists under
/// `<libraries_dir>/org/morphcraft/bridge/transformer-discovery-service/1.0/`.
pub fn ensure_transformer_discovery_bridge(libraries_dir: &Path) -> AppResult<PathBuf> {
    let group_dir = BRIDGE_GROUP.replace('.', "/");
    let target = libraries_dir
        .join(group_dir)
        .join(BRIDGE_ARTIFACT)
        .join(BRIDGE_VERSION)
        .join(format!("{BRIDGE_ARTIFACT}-{BRIDGE_VERSION}.jar"));

    if target.is_file()
        && fs::metadata(&target).is_ok_and(|m| m.len() == TRANSFORMER_DISCOVERY_JAR.len() as u64)
    {
        return Ok(target);
    }

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::io("创建 ModLauncher 桥接目录", e))?;
    }
    let tmp = target.with_file_name(format!(
        ".{}.{}.tmp",
        BRIDGE_ARTIFACT,
        uuid::Uuid::now_v7().simple()
    ));
    if let Err(e) = fs::write(&tmp, TRANSFORMER_DISCOVERY_JAR) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::io("写入 MorphTransformerDiscoveryService", e));
    }
    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        if !target.is_file() {
            return Err(AppError::io("提交 MorphTransformerDiscoveryService", e));
        }
    }
    Ok(target)
}

/// Executes a batch of Forge / NeoForge processors using two-strategy fallback:
/// - Strategy 1: Single-JVM `MultiJarLauncher` isolated `URLClassLoader` batch (cuts ~75% JVM startup time)
///   with live target-JVM `zlib-ng` 11-byte deflate compatibility probe and `@steps` manifest file!
/// - Strategy 2 (Fallback): Cleans partial outputs and executes each processor in its own isolated `java` process.
pub async fn execute_processors_with_fallback(
    java_exe: &Path,
    temp_work_dir: &Path,
    commands: &[ResolvedProcessorCommand],
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    if commands.is_empty() {
        return Ok(());
    }

    // Strategy 1: Single-JVM MultiJarLauncher batch
    match run_single_jvm_batch(java_exe, temp_work_dir, commands, task_node).await {
        Ok(zlib_compat) => {
            if let Err(verify_err) = verify_all_processor_outputs(commands, zlib_compat).await {
                warn!(
                    error = %verify_err,
                    "Single-JVM batch output verification failed; cleaning outputs and falling back to per-process execution"
                );
                remove_all_processor_outputs(commands);
            } else {
                info!(
                    steps = commands.len(),
                    zlib_compat, "Completed Forge/NeoForge processors in single-JVM batch mode"
                );
                return Ok(());
            }
        }
        Err(AppError::Canceled) => {
            remove_all_processor_outputs(commands);
            return Err(AppError::Canceled);
        }
        Err(batch_err) => {
            warn!(
                error = %batch_err,
                "Single-JVM MultiJarLauncher failed (e.g. System.exit in processor); falling back to per-process mode"
            );
            remove_all_processor_outputs(commands);
        }
    }

    // Strategy 2: Per-process fallback (guarantees 100% compatibility with processors that call System.exit)
    let total = commands.len();
    for (idx, cmd) in commands.iter().enumerate() {
        if let Some(node) = task_node {
            if node.is_canceled() {
                remove_all_processor_outputs(commands);
                return Err(AppError::Canceled);
            }
            node.set_message(format!(
                "正在兼容模式修补游戏核心 ({}/{total})：{}...",
                idx + 1,
                cmd.display_label
            ));
        }
        if let Err(err) = run_single_process(java_exe, cmd, task_node).await {
            // Always clean partial/truncated outputs from failed/canceled processors so unhashed
            // files like `mappings.tsrg` cannot poison subsequent retries!
            remove_all_processor_outputs(&commands[idx..]);
            return Err(err);
        }
    }

    // Re-probe target JVM zlib compatibility only if verification hits a SHA-1 mismatch
    let zlib_compat = probe_target_jvm_zlib(java_exe, temp_work_dir, task_node)
        .await
        .unwrap_or(true);
    if let Err(err) = verify_all_processor_outputs(commands, zlib_compat).await {
        remove_all_processor_outputs(commands);
        return Err(err);
    }
    Ok(())
}

async fn run_single_jvm_batch(
    java_exe: &Path,
    temp_work_dir: &Path,
    commands: &[ResolvedProcessorCommand],
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<bool> {
    let class_dir = temp_work_dir.join("mjl_classes");
    fs::create_dir_all(&class_dir).map_err(|e| AppError::io("创建 MultiJarLauncher 目录", e))?;
    fs::write(
        class_dir.join("MultiJarLauncher.class"),
        MULTI_JAR_LAUNCHER_CLASS,
    )
    .map_err(|e| AppError::io("释放 MultiJarLauncher.class", e))?;

    let mut encoded_steps = Vec::with_capacity(commands.len());
    for cmd in commands {
        let mut payload = String::new();
        payload.push_str(&cmd.main_class);
        payload.push('\0');
        payload.push_str(&cmd.classpath.len().to_string());
        for cp in &cmd.classpath {
            payload.push('\0');
            payload.push_str(&dunce::simplified(cp).to_string_lossy());
        }
        for arg in &cmd.args {
            payload.push('\0');
            payload.push_str(arg);
        }
        encoded_steps.push(BASE64_STD.encode(payload.as_bytes()));
    }

    let steps_file = class_dir.join("morphcraft_processors.steps");
    fs::write(&steps_file, encoded_steps.join("\n"))
        .map_err(|e| AppError::io("写入 MultiJarLauncher 步骤清单", e))?;
    let manifest_arg = format!("@{}", dunce::simplified(&steps_file).display());

    let mut proc_cmd = Command::new(java_exe);
    proc_cmd
        .kill_on_drop(true)
        .arg("-cp")
        .arg(dunce::simplified(&class_dir))
        .arg("MultiJarLauncher")
        .arg(&manifest_arg)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        proc_cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = proc_cmd.spawn().map_err(|e| {
        AppError::io(
            format!("启动单进程修补器 MultiJarLauncher ({})", java_exe.display()),
            e,
        )
    })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let labels: Vec<String> = commands.iter().map(|c| c.display_label.clone()).collect();
    let total = labels.len();
    let node_clone = task_node.cloned();

    let stdout_task = tokio::spawn(async move {
        let mut zlib_compat = true;
        if let Some(out) = stdout {
            let mut lines = TokioBufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(val) = line.strip_prefix("MORPHCRAFT_ZLIB_COMPAT=") {
                    zlib_compat = val.trim() == "true";
                } else if let Some(idx_str) = line.strip_prefix("MORPHCRAFT_STEP_START=")
                    && let Ok(idx) = idx_str.trim().parse::<usize>()
                    && let Some(node) = &node_clone
                {
                    let label = labels.get(idx).map(String::as_str).unwrap_or("字节码修补");
                    node.set_message(format!(
                        "正在单进程批处理修补核心字节码 ({}/{total})：{label}...",
                        idx + 1
                    ));
                }
            }
        }
        zlib_compat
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
        "MultiJarLauncher",
        PROCESSOR_HARD_TIMEOUT,
    )
    .await?;
    let zlib_compat = stdout_task.await.unwrap_or(true);
    let err_tail = stderr_task.await.unwrap_or_default();

    if !status.success() {
        return Err(AppError::Internal(format!(
            "MultiJarLauncher 退出码 {:?}: {}",
            status.code(),
            err_tail.trim()
        )));
    }
    Ok(zlib_compat)
}

async fn run_single_process(
    java_exe: &Path,
    cmd: &ResolvedProcessorCommand,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    let cp_sep = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };
    let cp_joined = cmd
        .classpath
        .iter()
        .map(|p| dunce::simplified(p).to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(cp_sep);

    let mut proc_cmd = Command::new(java_exe);
    proc_cmd
        .kill_on_drop(true)
        .arg("-cp")
        .arg(&cp_joined)
        .arg(&cmd.main_class)
        .args(&cmd.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        proc_cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = proc_cmd
        .spawn()
        .map_err(|e| AppError::io(format!("执行处理器 {}", cmd.main_class), e))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(out) = stdout {
            let mut lines = TokioBufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if buf.len() < 4096 {
                    buf.push_str(&line);
                    buf.push('\n');
                }
            }
        }
        buf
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
        &cmd.display_label,
        PROCESSOR_HARD_TIMEOUT,
    )
    .await?;
    let stdout_tail = stdout_task.await.unwrap_or_default();
    let stderr_tail = stderr_task.await.unwrap_or_default();

    if !status.success() {
        return Err(AppError::Internal(format!(
            "加载器处理器 {} 执行失败 (Exit {:?}): {} {}",
            cmd.display_label,
            status.code(),
            stderr_tail.trim(),
            stdout_tail.trim()
        )));
    }
    Ok(())
}

/// Awaits a spawned child process while racing user `TaskNode` cancellation and a hard timeout.
/// Immediately kills & reaps the child on cancel or timeout so no orphan `java` process survives.
pub(crate) async fn wait_child_with_cancel(
    child: &mut tokio::process::Child,
    task_node: Option<&Arc<TaskNode>>,
    label: &str,
    timeout: Duration,
) -> AppResult<std::process::ExitStatus> {
    let cancel_token = task_node.map(|n| n.cancel_token());
    if cancel_token.as_ref().is_some_and(|t| t.is_cancelled()) {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err(AppError::Canceled);
    }

    let wait_cancel = async {
        match cancel_token {
            Some(tok) => tok.cancelled().await,
            None => std::future::pending().await,
        }
    };

    tokio::select! {
        res = child.wait() => {
            res.map_err(|e| AppError::io(format!("等待 {label} 结束"), e))
        }
        _ = wait_cancel => {
            warn!(label, "Task canceled while Java processor running; killing subprocess immediately");
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(AppError::Canceled)
        }
        _ = tokio::time::sleep(timeout) => {
            warn!(label, timeout_secs = timeout.as_secs(), "Java processor exceeded hard timeout; killing subprocess");
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(AppError::Internal(format!(
                "Java 修补进程 {label} 执行超过 {} 秒仍未响应，已强制终止",
                timeout.as_secs()
            )))
        }
    }
}

async fn probe_target_jvm_zlib(
    java_exe: &Path,
    temp_work_dir: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<bool> {
    let class_dir = temp_work_dir.join("mjl_classes");
    fs::create_dir_all(&class_dir).map_err(|e| AppError::io("创建探针目录", e))?;
    fs::write(
        class_dir.join("MultiJarLauncher.class"),
        MULTI_JAR_LAUNCHER_CLASS,
    )
    .map_err(|e| AppError::io("释放探针类", e))?;

    let mut proc_cmd = Command::new(java_exe);
    proc_cmd
        .kill_on_drop(true)
        .arg("-cp")
        .arg(dunce::simplified(&class_dir))
        .arg("MultiJarLauncher")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        proc_cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = proc_cmd
        .spawn()
        .map_err(|e| AppError::io("启动 zlib-ng 探针", e))?;
    let stdout = child.stdout.take();
    let read_task = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(out) = stdout {
            let mut lines = TokioBufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if buf.len() < 1024 {
                    buf.push_str(&line);
                    buf.push('\n');
                }
            }
        }
        buf
    });
    let _status =
        wait_child_with_cancel(&mut child, task_node, "zlib-probe", Duration::from_secs(15))
            .await?;
    let stdout = read_task.await.unwrap_or_default();
    Ok(stdout.contains("MORPHCRAFT_ZLIB_COMPAT=true"))
}

fn remove_all_processor_outputs(commands: &[ResolvedProcessorCommand]) {
    for cmd in commands {
        for path in cmd.expected_outputs.keys() {
            if path.is_file() {
                let _ = fs::remove_file(path);
            }
        }
    }
}

async fn verify_all_processor_outputs(
    commands: &[ResolvedProcessorCommand],
    zlib_compat: bool,
) -> AppResult<()> {
    let mut final_outputs: HashMap<PathBuf, Option<String>> = HashMap::new();
    for cmd in commands {
        for (path, sha1_opt) in &cmd.expected_outputs {
            // mappings.tsrg drift exemption: later processors legitimately rewrite earlier mappings.tsrg!
            let is_mappings_tsrg = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with("mappings.tsrg"));
            let effective_sha = if is_mappings_tsrg {
                None
            } else {
                sha1_opt.clone()
            };
            final_outputs.insert(path.clone(), effective_sha);
        }
    }

    tokio::task::spawn_blocking(move || -> AppResult<()> {
        for (path, expected_sha1) in final_outputs {
            verify_single_output(&path, expected_sha1.as_deref(), zlib_compat)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("校验处理器产物线程异常: {e}")))?
}

fn verify_single_output(
    path: &Path,
    expected_sha1: Option<&str>,
    zlib_compat: bool,
) -> AppResult<()> {
    let meta = fs::metadata(path)
        .map_err(|_| AppError::Internal(format!("加载器字节码修补产物缺失：{}", path.display())))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(AppError::Internal(format!(
            "加载器修补产物为空文件：{}",
            path.display()
        )));
    }

    let is_zip_or_jar = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jar") || e.eq_ignore_ascii_case("zip"));

    if let Some(exp) = expected_sha1.map(str::trim).filter(|s| !s.is_empty()) {
        let actual = compute_file_sha1(path)?;
        if !actual.eq_ignore_ascii_case(exp) {
            if !zlib_compat && is_zip_or_jar {
                // Linux / custom JDK zlib-ng fallback: require non-empty ZIP + full entry CRC32 check!
                verify_zip_entries_crc32(path)?;
                return Ok(());
            }
            return Err(AppError::Internal(format!(
                "加载器产物 {} SHA-1 校验不匹配（期望 {exp}，实际 {actual}）",
                path.display()
            )));
        }
    } else if is_zip_or_jar && is_empty_or_corrupt_zip(path) {
        return Err(AppError::Internal(format!(
            "检测到损坏或 22 字节空 ZIP 毒包产物：{}",
            path.display()
        )));
    }

    Ok(())
}

/// Detects silent 22-byte empty ZIP poison archives emitted by `binarypatcher` on corrupt LZMA input.
pub fn is_empty_or_corrupt_zip(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return true;
    };
    let Ok(mut archive) = ZipArchive::new(BufReader::new(file)) else {
        return true;
    };
    let mut non_dir_entries = 0usize;
    let mut sample_buf = [0u8; 512];
    for i in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(i) else {
            return true;
        };
        if !entry.is_dir() {
            non_dir_entries += 1;
            if non_dir_entries == 1 && entry.read(&mut sample_buf).is_err() {
                return true;
            }
        }
    }
    non_dir_entries == 0
}

/// Full structural & CRC32 verification for every entry in a ZIP/JAR (used on `zlib-ng` systems).
pub fn verify_zip_entries_crc32(path: &Path) -> AppResult<()> {
    let file = File::open(path).map_err(|e| AppError::io("打开产物归档", e))?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|e| AppError::Internal(format!("归档结构损坏 {}: {e}", path.display())))?;
    let mut non_dir = 0usize;
    let mut buf = [0u8; 16 * 1024];
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| AppError::Internal(format!("读取归档条目失败: {e}")))?;
        if !entry.is_dir() {
            non_dir += 1;
            // Reading to EOF exercises zip crate's built-in CRC32 check on every entry
            while entry
                .read(&mut buf)
                .map_err(|e| AppError::Internal(format!("归档条目 CRC32 校验失败: {e}")))?
                > 0
            {}
        }
    }
    if non_dir == 0 {
        return Err(AppError::Internal(format!(
            "归档为空（0 个文件条目）：{}",
            path.display()
        )));
    }
    Ok(())
}

pub fn compute_file_sha1(path: &Path) -> AppResult<String> {
    let mut file = File::open(path).map_err(|e| AppError::io("计算产物 SHA-1", e))?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| AppError::io("读取文件", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn embedded_java8_bridges_have_valid_cafe_babe_and_major_52() {
        // MultiJarLauncher.class must be Java 8 bytecode (major == 52)
        assert!(MULTI_JAR_LAUNCHER_CLASS.len() > 256);
        assert_eq!(&MULTI_JAR_LAUNCHER_CLASS[0..4], &[0xCA, 0xFE, 0xBA, 0xBE]);
        let major = u16::from_be_bytes([MULTI_JAR_LAUNCHER_CLASS[6], MULTI_JAR_LAUNCHER_CLASS[7]]);
        assert_eq!(
            major, 52,
            "MultiJarLauncher must be compiled with --release 8"
        );

        // MorphTransformerDiscoveryService-1.0.jar must contain SPI + Java 8 class (no stub!)
        let cursor = std::io::Cursor::new(TRANSFORMER_DISCOVERY_JAR);
        let mut zip = ZipArchive::new(cursor).expect("valid bridge jar");
        assert!(
            zip.by_name(
                "META-INF/services/cpw.mods.modlauncher.serviceapi.ITransformerDiscoveryService"
            )
            .is_ok()
        );
        assert!(
            zip.by_name("cpw/mods/modlauncher/serviceapi/ITransformerDiscoveryService.class")
                .is_err(),
            "Compile-time stub must never be packaged into bridge JAR"
        );
        let mut cls = zip
            .by_name("org/morphcraft/bridge/MorphTransformerDiscoveryService.class")
            .expect("bridge class present");
        let mut cls_bytes = Vec::new();
        cls.read_to_end(&mut cls_bytes).unwrap();
        assert_eq!(&cls_bytes[0..4], &[0xCA, 0xFE, 0xBA, 0xBE]);
        let bridge_major = u16::from_be_bytes([cls_bytes[6], cls_bytes[7]]);
        assert_eq!(bridge_major, 52);
    }

    #[test]
    fn detects_22_byte_empty_zip_poison_archive() {
        let dir = tempfile::tempdir().unwrap();
        let empty_zip = dir.path().join("empty.jar");
        {
            let f = File::create(&empty_zip).unwrap();
            let w = zip::ZipWriter::new(f);
            w.finish().unwrap();
        }
        assert_eq!(fs::metadata(&empty_zip).unwrap().len(), 22);
        assert!(is_empty_or_corrupt_zip(&empty_zip));

        let good_zip = dir.path().join("good.jar");
        {
            let f = File::create(&good_zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            w.start_file("hello.txt", SimpleFileOptions::default())
                .unwrap();
            w.write_all(b"ok").unwrap();
            w.finish().unwrap();
        }
        assert!(!is_empty_or_corrupt_zip(&good_zip));
        assert!(verify_zip_entries_crc32(&good_zip).is_ok());
    }

    #[tokio::test]
    async fn canceling_task_kills_running_java_processor_immediately() {
        let registry = core_types::TaskRegistry::new();
        let node = registry.create_task("Cancel child test", core_types::TaskKind::Generic, 1, 0);

        let mut cmd = if cfg!(target_os = "windows") {
            let mut c = Command::new("cmd");
            c.args(["/C", "ping", "-n", "30", "127.0.0.1"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().expect("spawn sleeper");
        let node_for_cancel = node.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            node_for_cancel.request_cancel();
        });

        let started = std::time::Instant::now();
        let res = wait_child_with_cancel(
            &mut child,
            Some(&node),
            "test-sleeper",
            Duration::from_secs(30),
        )
        .await;
        assert!(matches!(res, Err(AppError::Canceled)));
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "cancel took {:?}, expected immediate kill",
            started.elapsed()
        );
    }
}
