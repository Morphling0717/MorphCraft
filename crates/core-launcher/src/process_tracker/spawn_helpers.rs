use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::UNIX_EPOCH;

use core_auth::{
    AccountClaimGuard, AccountClaimRegistry, CredentialVault, build_authlib_injector_jvm_args,
    ensure_authlib_injector_jar, prepare_microsoft_launch_token, prepare_yggdrasil_launch_token,
};
use core_db::{AccountRow, Database, InstanceRow, RunningProcessRow};
use core_installer::{
    PreparedVanillaEnvironment, VersionJson, ensure_vanilla_files_ready,
    invalidate_instance_install_lock, strip_zip_entries_raw_copy,
};
use core_java::ensure_java_runtime;
use core_net::NetClient;
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use parking_lot::Mutex;
use tokio::io::AsyncRead;
use tokio::task::JoinHandle;

use super::GameProcessManager;
use crate::argfile::SecretArgFileGuard;
use crate::crash_analyzer::collector::DualZoneProcessBuffer;
use crate::hooks::{HookEnvContext, run_lifecycle_hook_checked};
use crate::log_stream::{LogLevel, LogStreamKind, pump_resilient_log_stream_direct};
use crate::natives::prepare_natives_cached;

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_optional_pre_stage_hook<F>(
    stage_name: &'static str,
    status_msg: &str,
    raw_hook: Option<&str>,
    instance: &InstanceRow,
    instance_root: &Path,
    game_dir: &Path,
    java_executable: Option<&str>,
    task_node: &Arc<TaskNode>,
    log_cb: F,
) -> AppResult<bool>
where
    F: Fn(LogLevel, String) + Send + Sync + Clone + 'static,
{
    let Some(hook) = raw_hook.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    task_node.checkpoint().await?;
    task_node.set_message(status_msg.to_string());
    let hctx = HookEnvContext {
        instance_id: &instance.id,
        instance_name: &instance.name,
        instance_root,
        game_dir,
        java_executable,
        java_args_joined: instance.extra_jvm_args.as_deref(),
        exit_code: None,
        exit_reason: None,
    };
    run_lifecycle_hook_checked(stage_name, hook, &hctx, Some(task_node), Some(120), log_cb).await?;
    Ok(true)
}

pub(super) struct NativesDirCleanupGuard(pub(super) Option<PathBuf>);
impl Drop for NativesDirCleanupGuard {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn maybe_upgrade_java_for_mod_bytecode(
    mgr: &GameProcessManager,
    net: &NetClient,
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    task_node: &Arc<TaskNode>,
    prepared: &mut PreparedVanillaEnvironment,
) -> AppResult<()> {
    if instance
        .java_override_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some()
    {
        return Ok(());
    }
    let Ok(mod_rows) = db
        .list_instance_files_with_blobs(&instance.id, Some("mods"))
        .await
    else {
        return Ok(());
    };
    let highest_required = mod_rows
        .iter()
        .filter(|r| r.file.enabled)
        .filter_map(|r| r.blob.max_class_major)
        .filter(|&maj| (52..=72).contains(&maj))
        .map(|maj| (maj - 44) as u32)
        .max()
        .unwrap_or(0);
    if highest_required <= prepared.java_runtime.major_version
        || prepared.java_runtime.major_version < 16
    {
        return Ok(());
    }
    let target_major = if highest_required <= 17 {
        17
    } else if highest_required <= 21 {
        21
    } else {
        25
    };
    mgr.emit_system_line(
        &instance.id,
        LogLevel::Info,
        format!(
            "启动前字节码预检：检测到已启用模组需要 Java {highest_required}，自动切换至托管 Java {target_major} 防崩溃"
        ),
    );
    let prior_arch = prepared.java_runtime.arch;
    if let Ok(upgraded_rt) = ensure_java_runtime(
        net,
        db,
        &paths.store_dir.join("runtimes"),
        target_major,
        None,
        Some(task_node),
    )
    .await
    {
        if upgraded_rt.arch != prior_arch {
            invalidate_instance_install_lock(paths, &instance.id);
            let mut arch_inst = instance.clone();
            arch_inst.java_override_path = Some(upgraded_rt.executable_path.clone());
            *prepared = Box::pin(ensure_vanilla_files_ready(
                net,
                db,
                paths,
                &arch_inst,
                game_dir,
                Some(task_node),
            ))
            .await?;
        }
        prepared.java_runtime = upgraded_rt;
    }
    Ok(())
}

pub(super) async fn prepare_account_credentials_for_launch(
    net: &NetClient,
    db: &Database,
    paths: &ResolvedAppPaths,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    ms_client_id: Option<&str>,
    account: &AccountRow,
) -> AppResult<(String, Vec<String>, &'static str, AccountClaimGuard)> {
    match account.account_type.as_str() {
        "microsoft" => {
            let (tok, claim) =
                prepare_microsoft_launch_token(net, db, vault, claims, ms_client_id, account)
                    .await?;
            Ok((tok, Vec::new(), "msa", claim))
        }
        "yggdrasil" => {
            let (tok, api_root, raw_meta, claim) =
                prepare_yggdrasil_launch_token(net, db, vault, claims, account).await?;
            let jar = ensure_authlib_injector_jar(net, &paths.store_dir.join("libraries")).await?;
            let jvm_args = build_authlib_injector_jvm_args(&jar, &api_root, &raw_meta)?;
            Ok((tok, jvm_args, "mojang", claim))
        }
        _ => Ok((
            "0".to_string(),
            Vec::new(),
            "legacy",
            claims.claim(&account.id),
        )),
    }
}

pub(super) async fn extract_natives_and_strip_signatures(
    instance_root: PathBuf,
    launch_id: String,
    native_jars: Vec<(PathBuf, Vec<String>)>,
    strip_sigs: bool,
    client_jar: PathBuf,
    client_jar_filename: String,
    base_classpath: Vec<PathBuf>,
) -> AppResult<(PathBuf, Vec<PathBuf>)> {
    tokio::task::spawn_blocking(move || -> AppResult<(PathBuf, Vec<PathBuf>)> {
        let natives_dir = prepare_natives_cached(&instance_root, &launch_id, &native_jars)?;
        let is_cached = natives_dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("natives-cache-"));
        let mut inner_guard = if is_cached {
            NativesDirCleanupGuard(None)
        } else {
            NativesDirCleanupGuard(Some(natives_dir.clone()))
        };

        let mut effective_cp = base_classpath;
        if strip_sigs && client_jar.is_file() {
            let bin_dir = instance_root.join("bin");
            fs::create_dir_all(&bin_dir).map_err(|e| AppError::io("创建实例隔离 bin 目录", e))?;
            let stripped_jar = bin_dir.join(format!("stripped-{client_jar_filename}"));
            let stamp_path = bin_dir.join(format!("stripped-{client_jar_filename}.stamp"));
            let src_stamp = fs::metadata(&client_jar)
                .ok()
                .map(|m| {
                    let mt = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    format!("{}:{mt}", m.len())
                })
                .unwrap_or_default();
            let already_valid = !src_stamp.is_empty()
                && stripped_jar.is_file()
                && fs::read_to_string(&stamp_path)
                    .ok()
                    .is_some_and(|s| s.trim() == src_stamp);

            if !already_valid {
                if stripped_jar.is_file() {
                    let _ = core_storage::unseal_file_writable(&stripped_jar);
                }
                fs::copy(&client_jar, &stripped_jar)
                    .map_err(|e| AppError::io("复制客户端核心用于剥离签名", e))?;
                let _ = core_storage::unseal_file_writable(&stripped_jar);
                let _ = strip_zip_entries_raw_copy(
                    &stripped_jar,
                    &["META-INF/MOJANG_C.DSA", "META-INF/MOJANG_C.SF"],
                )?;
                if !src_stamp.is_empty() {
                    let _ = fs::write(&stamp_path, src_stamp.as_bytes());
                }
            }
            for entry in &mut effective_cp {
                if *entry == client_jar {
                    *entry = stripped_jar.clone();
                }
            }
        }
        inner_guard.0 = None;
        Ok((natives_dir, effective_cp))
    })
    .await
    .map_err(|e| AppError::Internal(format!("准备原生库线程异常: {e}")))?
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_pipe_pump_task<R>(
    pipe: R,
    mgr: GameProcessManager,
    instance_id: String,
    stream_kind: LogStreamKind,
    secrets: Arc<Vec<String>>,
    argfile_guard: Option<SecretArgFileGuard>,
    uses_wrapper: bool,
    seq_counter: Arc<AtomicU64>,
    forensic_buf: Arc<Mutex<DualZoneProcessBuffer>>,
) -> JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        pump_resilient_log_stream_direct(
            pipe,
            instance_id,
            stream_kind,
            secrets,
            argfile_guard,
            uses_wrapper,
            seq_counter,
            Some(forensic_buf),
            move |batch| mgr.record_and_broadcast_batch(batch),
        )
        .await;
    })
}

pub(super) fn version_uses_access_token(vj: &VersionJson) -> bool {
    if vj
        .minecraft_arguments
        .as_deref()
        .is_some_and(|s| s.contains("--accessToken"))
    {
        return true;
    }
    if let Some(args) = &vj.arguments {
        return args.game.iter().any(|entry| match entry {
            core_installer::ArgumentEntry::Simple(s) => s == "--accessToken",
            core_installer::ArgumentEntry::Conditional { value, .. } => {
                value.as_slice_owned().iter().any(|s| s == "--accessToken")
            }
        });
    }
    false
}

pub(super) async fn persist_running_process_record(
    db: &Database,
    instance: &InstanceRow,
    game_dir: &Path,
    pid: u32,
    os_start_time_sec: i64,
    started_at_sec: i64,
) {
    let running_row = RunningProcessRow {
        pid: i64::from(pid),
        os_start_time_sec,
        instance_id: instance.id.clone(),
        started_at: started_at_sec,
        last_accounted_at: started_at_sec,
        latest_log_path: Some(
            game_dir
                .join("logs")
                .join("latest.log")
                .display()
                .to_string(),
        ),
        post_exit_hook: instance.post_exit_hook.clone(),
    };
    let _ = db.record_running_process(&running_row).await;
}
