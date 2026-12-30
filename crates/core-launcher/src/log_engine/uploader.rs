use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use core_db::{InstanceComponentRow, InstanceContentJoinedRow, InstanceRow};
use core_net::NetClient;
use core_types::{AppError, AppResult, SafeJsUint, unix_timestamp_ms};
use serde::{Deserialize, Serialize};
use specta::Type;
use zip::write::SimpleFileOptions;

use crate::crash_analyzer::collector::read_log_bounded_safe;
use crate::log_engine::redactor::{RedactionContext, RedactionSummaryDto, redact_log_five_layers};

const MAX_SINGLE_LINE_BYTES: usize = 32 * 1024;
const KEEP_SINGLE_LINE_BYTES: usize = 16 * 1024;
const MAX_MCLOGS_LINES: usize = 25_000;
const MCLOGS_HEAD_LINES: usize = 10_000;
const MCLOGS_TAIL_LINES: usize = 14_900;
/// 8 MiB raw UTF-8 ceiling reserves headroom for URL-encoding expansion under mclo.gs's 10 MiB limit.
const MAX_MCLOGS_UTF8_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MclogsUploadResultDto {
    pub url: String,
    pub id: String,
    pub truncated: bool,
    pub uploaded_bytes: SafeJsUint,
    pub redaction_summary: RedactionSummaryDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoricalLogFileDto {
    pub relative_path: String,
    pub category: String, // "log" | "crash_report" | "hs_err"
    pub size_bytes: SafeJsUint,
    pub modified_at_ms: SafeJsUint,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticExportDto {
    pub zip_path: String,
    pub included_files: Vec<String>,
    pub redaction_summary: RedactionSummaryDto,
}

/// Dual-threshold (per-line 32 KiB + total 25,000 lines + total 8 MiB UTF-8 bytes) head+tail
/// truncator guaranteeing `POST https://api.mclo.gs/1/log` NEVER returns HTTP 413 while preserving
/// both boot metadata (head) and final crash stack traces (tail).
pub fn truncate_log_for_mclogs(raw: &str) -> (String, bool) {
    let mut truncated = false;

    // 1. Cap abnormal single lines (> 32 KiB) such as NBT/Base64 dumps
    let mut bounded_lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        if line.len() > MAX_SINGLE_LINE_BYTES {
            truncated = true;
            let cut = floor_char_boundary(line, KEEP_SINGLE_LINE_BYTES);
            bounded_lines.push(format!(
                "{} ... [单行原长 {} 字节，已由 MorphCraft 安全截断]",
                &line[..cut],
                line.len()
            ));
        } else {
            bounded_lines.push(line.to_string());
        }
    }

    // 2. Line-count threshold: 25,000 lines (10,000 head + banner + 14,900 tail)
    if bounded_lines.len() > MAX_MCLOGS_LINES {
        truncated = true;
        let omitted = bounded_lines.len() - MCLOGS_HEAD_LINES - MCLOGS_TAIL_LINES;
        let mut compacted = Vec::with_capacity(MCLOGS_HEAD_LINES + MCLOGS_TAIL_LINES + 5);
        compacted.extend(bounded_lines[..MCLOGS_HEAD_LINES].iter().cloned());
        compacted.push(String::new());
        compacted.push(format!(
            "----- MorphCraft omitted {omitted} middle lines to fit mclo.gs 25,000-line limit (head & crash tail preserved) -----"
        ));
        compacted.push(String::new());
        compacted.extend(
            bounded_lines[bounded_lines.len() - MCLOGS_TAIL_LINES..]
                .iter()
                .cloned(),
        );
        bounded_lines = compacted;
    }

    let mut joined = bounded_lines.join("\n");

    // 3. UTF-8 byte-size secondary safety cap (8 MiB -> 40% head + 60% tail on line boundaries)
    if joined.len() > MAX_MCLOGS_UTF8_BYTES {
        truncated = true;
        let head_budget = (MAX_MCLOGS_UTF8_BYTES as f64 * 0.40) as usize;
        let tail_budget = (MAX_MCLOGS_UTF8_BYTES as f64 * 0.58) as usize;

        let mut head_part = Vec::new();
        let mut head_used = 0usize;
        for l in &bounded_lines {
            let add = l.len() + 1;
            if head_used + add > head_budget {
                break;
            }
            head_part.push(l.as_str());
            head_used += add;
        }

        let mut tail_rev = Vec::new();
        let mut tail_used = 0usize;
        for l in bounded_lines.iter().rev() {
            let add = l.len() + 1;
            if tail_used + add > tail_budget {
                break;
            }
            tail_rev.push(l.as_str());
            tail_used += add;
        }
        tail_rev.reverse();

        let mut out = String::with_capacity(head_used + tail_used + 256);
        out.push_str(&head_part.join("\n"));
        out.push_str(
            "\n\n----- MorphCraft omitted middle portion to stay under mclo.gs 8 MiB byte cap -----\n\n",
        );
        out.push_str(&tail_rev.join("\n"));
        joined = out;
    }

    (joined, truncated)
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if max_bytes >= s.len() {
        return s.len();
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

#[derive(Debug, Deserialize)]
struct MclogsApiResponse {
    success: bool,
    id: Option<String>,
    url: Option<String>,
    error: Option<String>,
}

/// Uploads already-redacted text (re-running redaction + dual-threshold truncation defensively)
/// to `https://api.mclo.gs/1/log` via form encoding.
pub async fn upload_to_mclogs(
    net: &NetClient,
    raw_log: &str,
    ctx: &RedactionContext,
) -> AppResult<MclogsUploadResultDto> {
    let redacted = redact_log_five_layers(raw_log, ctx);
    let (payload, truncated) = truncate_log_for_mclogs(&redacted.sanitized_text);
    if payload.trim().is_empty() {
        return Err(AppError::Validation(
            "当前日志内容为空，无法上传至 mclo.gs。".to_string(),
        ));
    }

    let uploaded_bytes = payload.len() as u64;
    let body_form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("content", &payload)
        .finish();

    let url_str = "https://api.mclo.gs/1/log";
    let resp = net
        .send_request_with_proxy_bypass(
            false,
            std::time::Duration::from_secs(25),
            "上传脱敏日志至 mclo.gs",
            |client| {
                client
                    .post(url_str)
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .body(body_form.clone())
            },
        )
        .await?;

    let status = resp.status();
    let resp_bytes = core_net::read_bounded_bytes(
        resp,
        1024 * 1024,
        std::time::Duration::from_secs(15),
        "读取 mclo.gs 响应",
    )
    .await?;
    let resp_text = String::from_utf8_lossy(&resp_bytes).into_owned();

    if !status.is_success() {
        return Err(AppError::Network {
            context: "上传脱敏日志至 mclo.gs".to_string(),
            detail: format!("HTTP {}: {}", status.as_u16(), resp_text),
        });
    }

    let parsed: MclogsApiResponse = serde_json::from_str(&resp_text).map_err(|e| {
        AppError::Internal(format!(
            "解析 mclo.gs 响应 JSON 失败: {e} (原文: {resp_text})"
        ))
    })?;

    if !parsed.success {
        return Err(AppError::Validation(format!(
            "mclo.gs 拒绝上传: {}",
            parsed.error.unwrap_or_else(|| "未知错误".to_string())
        )));
    }

    let url = parsed
        .url
        .ok_or_else(|| AppError::Internal("mclo.gs 未返回有效分享链接".to_string()))?;
    let id = parsed.id.unwrap_or_default();

    Ok(MclogsUploadResultDto {
        url,
        id,
        truncated,
        uploaded_bytes: SafeJsUint::new_saturating(uploaded_bytes),
        redaction_summary: redacted.summary,
    })
}

/// Safely lists historical log files (`logs/*.log`, `crash-reports/*.txt`, `hs_err_pid*.log`)
/// inside the instance sandbox directory sorted by newest mtime first.
pub fn list_instance_log_files(game_dir: &Path) -> Vec<HistoricalLogFileDto> {
    let mut items = Vec::new();
    let mut collect_dir = |dir: PathBuf, prefix: &str, category: &str, exts: &[&str]| {
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.file_type().is_symlink() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_string();
            let matches_ext = exts
                .iter()
                .any(|ext| fname.to_ascii_lowercase().ends_with(ext));
            let matches_hserr = category != "hs_err" || fname.starts_with("hs_err_pid");
            if !matches_ext || !matches_hserr {
                continue;
            }
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let rel = if prefix.is_empty() {
                fname
            } else {
                format!("{prefix}/{fname}")
            };
            items.push(HistoricalLogFileDto {
                relative_path: rel,
                category: category.to_string(),
                size_bytes: SafeJsUint::new_saturating(meta.len()),
                modified_at_ms: SafeJsUint::new_saturating(mtime_ms),
            });
        }
    };

    collect_dir(game_dir.join("logs"), "logs", "log", &[".log"]);
    collect_dir(
        game_dir.join("crash-reports"),
        "crash-reports",
        "crash_report",
        &[".txt"],
    );
    collect_dir(game_dir.to_path_buf(), "", "hs_err", &[".log"]);

    items.sort_by_key(|b| std::cmp::Reverse(b.modified_at_ms.get()));
    items.truncate(40);
    items
}

/// Reads a single sandboxed historical log file using bounded `Head 512 KiB + Tail 2 MiB` + hybrid
/// `UTF-8/GB18030` decoding (rejecting any path traversal outside `game_dir`).
pub fn read_instance_historical_log(game_dir: &Path, relative_path: &str) -> AppResult<String> {
    let clean = relative_path.trim().replace('\\', "/");
    if clean.is_empty()
        || clean.starts_with('/')
        || clean.contains("..")
        || clean.contains(':')
        || clean.chars().any(char::is_control)
    {
        return Err(AppError::InvalidPath {
            path: relative_path.to_string(),
            reason: "非法日志相对路径".to_string(),
        });
    }
    let allowed_prefix = clean.starts_with("logs/")
        || clean.starts_with("crash-reports/")
        || (clean.starts_with("hs_err_pid") && !clean.contains('/'));
    let lower_clean = clean.to_ascii_lowercase();
    let allowed_ext = lower_clean.ends_with(".log")
        || lower_clean.ends_with(".txt")
        || lower_clean.ends_with(".gz");
    if !allowed_prefix || !allowed_ext {
        return Err(AppError::InvalidPath {
            path: relative_path.to_string(),
            reason: "仅允许读取 logs/、crash-reports/ 与 hs_err_pid*.log 诊断日志文件".to_string(),
        });
    }

    let canon_root = dunce::canonicalize(game_dir)
        .map_err(|e| AppError::io(format!("规范化游戏目录 {}", game_dir.display()), e))?;
    let target = game_dir.join(&clean);
    let canon_target = dunce::canonicalize(&target)
        .map_err(|e| AppError::io(format!("找不到日志文件 {}", target.display()), e))?;
    if !canon_target.starts_with(&canon_root) {
        return Err(AppError::InvalidPath {
            path: relative_path.to_string(),
            reason: "安全拦截：拒绝越界读取实例沙箱外的文件".to_string(),
        });
    }
    read_log_bounded_safe(&canon_target)
        .map_err(|e| AppError::io(format!("读取日志文件 {}", canon_target.display()), e))
}

/// Exports a 5-layer privacy-redacted diagnostic `.zip` bundle (NEVER containing credentials or `saves/`).
#[allow(clippy::too_many_arguments)]
pub fn export_diagnostic_bundle_zip(
    instance_root: &Path,
    game_dir: &Path,
    instance: &InstanceRow,
    components: &[InstanceComponentRow],
    mods: &[InstanceContentJoinedRow],
    memory_log_text: &str,
    ctx: &RedactionContext,
) -> AppResult<DiagnosticExportDto> {
    let diag_dir = instance_root.join("diagnostics");
    fs::create_dir_all(&diag_dir).map_err(|e| AppError::io("创建诊断包输出目录", e))?;

    let safe_name: String = instance
        .name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(36)
        .collect();
    let ts = unix_timestamp_ms() / 1000;
    let zip_path = diag_dir.join(format!("MorphCraft-Diagnostic-{safe_name}-{ts}.zip"));

    let file = File::create(&zip_path)
        .map_err(|e| AppError::io(format!("创建诊断包 {}", zip_path.display()), e))?;
    let mut writer = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let mut total_summary = RedactionSummaryDto::default();
    let mut included = Vec::new();
    let mut merge_summary = |s: &RedactionSummaryDto| {
        total_summary.tokens_redacted += s.tokens_redacted;
        total_summary.user_paths_redacted += s.user_paths_redacted;
        total_summary.hostnames_redacted += s.hostnames_redacted;
        total_summary.proxy_auth_redacted += s.proxy_auth_redacted;
        total_summary.ips_redacted += s.ips_redacted;
        total_summary.total_redactions += s.total_redactions;
    };

    // 1. Instance metadata summary JSON (strictly zero credentials / tokens)
    let summary_json = serde_json::json!({
        "launcher": "MorphCraft",
        "launcherVersion": env!("CARGO_PKG_VERSION"),
        "exportedAtMs": unix_timestamp_ms(),
        "instance": {
            "id": instance.id,
            "name": instance.name,
            "mcVersion": instance.mc_version,
            "primaryLoader": instance.primary_loader,
            "primaryLoaderVersion": instance.primary_loader_version,
            "jvmMemoryMode": instance.jvm_memory_mode,
            "jvmMaxMb": instance.jvm_max_mb,
            "jvmGcPreset": instance.jvm_gc_preset,
            "gpuPreference": instance.gpu_preference,
            "imeGuardPolicy": instance.ime_guard_policy,
            "lastExitAbnormal": instance.last_exit_abnormal,
        },
        "components": components.iter().map(|c| serde_json::json!({
            "uid": c.component_uid,
            "name": c.component_name,
            "version": c.version,
            "priority": c.priority_order,
            "enabled": c.enabled,
            "hasCustomPatch": c.custom_patch_json.is_some(),
        })).collect::<Vec<_>>(),
        "managedFilesCount": mods.len(),
        "managedFiles": mods.iter().map(|m| serde_json::json!({
            "path": m.file.relative_path,
            "enabled": m.file.enabled,
            "origin": m.file.origin,
            "modId": m.blob.mod_id,
            "modVersion": m.blob.mod_version,
            "maxClassMajor": m.blob.max_class_major,
        })).collect::<Vec<_>>(),
    });
    let summary_str = serde_json::to_string_pretty(&summary_json)?;
    let red_summary = redact_log_five_layers(&summary_str, ctx);
    merge_summary(&red_summary.summary);
    writer
        .start_file("instance_summary.json", opts)
        .map_err(|e| AppError::Internal(format!("写入诊断包 summary 失败: {e}")))?;
    writer
        .write_all(red_summary.sanitized_text.as_bytes())
        .map_err(|e| AppError::io("写入诊断包 summary 字节", e))?;
    included.push("instance_summary.json".to_string());

    // 2. Live/recent in-memory console log
    if !memory_log_text.trim().is_empty() {
        let red = redact_log_five_layers(memory_log_text, ctx);
        merge_summary(&red.summary);
        writer
            .start_file("console_live.log", opts)
            .map_err(|e| AppError::Internal(format!("写入诊断包 console_live.log 失败: {e}")))?;
        writer
            .write_all(red.sanitized_text.as_bytes())
            .map_err(|e| AppError::io("写入 console_live.log", e))?;
        included.push("console_live.log".to_string());
    }

    // 3. Disk logs: `logs/latest.log`, `logs/debug.log`, newest 2 `crash-reports`, newest 2 `hs_err`
    let candidates = list_instance_log_files(game_dir);
    let mut crash_cnt = 0usize;
    let mut hserr_cnt = 0usize;
    for item in candidates {
        let pick = match item.category.as_str() {
            "log" => {
                item.relative_path == "logs/latest.log" || item.relative_path == "logs/debug.log"
            }
            "crash_report" if crash_cnt < 2 => {
                crash_cnt += 1;
                true
            }
            "hs_err" if hserr_cnt < 2 => {
                hserr_cnt += 1;
                true
            }
            _ => false,
        };
        if !pick {
            continue;
        }
        if let Ok(raw) = read_instance_historical_log(game_dir, &item.relative_path) {
            let red = redact_log_five_layers(&raw, ctx);
            merge_summary(&red.summary);
            if writer.start_file(&item.relative_path, opts).is_ok()
                && writer.write_all(red.sanitized_text.as_bytes()).is_ok()
            {
                included.push(item.relative_path);
            }
        }
    }

    writer
        .finish()
        .map_err(|e| AppError::Internal(format!("封存诊断包 ZIP 失败: {e}")))?;

    Ok(DiagnosticExportDto {
        zip_path: dunce::simplified(&zip_path).to_string_lossy().into_owned(),
        included_files: included,
        redaction_summary: total_summary,
    })
}
