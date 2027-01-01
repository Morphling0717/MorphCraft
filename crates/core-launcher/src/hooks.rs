// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use core_types::{AppError, AppResult, TaskNode};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::log_stream::{LogLevel, decode_resilient_line};

/// Global Java environment variables stripped before running hooks & Minecraft (Stage 3-C).
const POISON_JAVA_ENV_VARS: &[&str] = &[
    "JAVA_ARGS",
    "CLASSPATH",
    "CONFIGPATH",
    "JAVA_HOME",
    "JRE_HOME",
    "_JAVA_OPTIONS",
    "JAVA_OPTIONS",
    "JAVA_TOOL_OPTIONS",
];

#[derive(Debug, Clone)]
pub struct HookEnvContext<'a> {
    pub instance_id: &'a str,
    pub instance_name: &'a str,
    pub instance_root: &'a Path,
    pub game_dir: &'a Path,
    pub java_executable: Option<&'a str>,
    pub java_args_joined: Option<&'a str>,
    pub exit_code: Option<i32>,
    pub exit_reason: Option<&'a str>, // "normal" | "crashed" | "killed"
}

/// Builds a sanitized child environment dictionary (stripping 8 global Java poison vars & Linux IBus)
/// and returns both the full process environment map and the MorphCraft variable expansion map.
pub fn build_clean_launch_env(
    ctx: &HookEnvContext<'_>,
) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut env: HashMap<String, String> = std::env::vars()
        .filter(|(k, _)| {
            !POISON_JAVA_ENV_VARS
                .iter()
                .any(|bad| k.eq_ignore_ascii_case(bad))
        })
        .collect();

    // Strip Linux `@im=ibus` to prevent legacy LWJGL keyboard lockups
    #[cfg(target_os = "linux")]
    if let Some(xmod) = env.get("XMODIFIERS").cloned() {
        let cleaned = xmod.replace("@im=ibus", "").trim().to_string();
        if cleaned.is_empty() {
            env.remove("XMODIFIERS");
        } else {
            env.insert("XMODIFIERS".to_string(), cleaned);
        }
    }

    let inst_dir = dunce::simplified(ctx.instance_root)
        .to_string_lossy()
        .into_owned();
    let mc_dir = dunce::simplified(ctx.game_dir)
        .to_string_lossy()
        .into_owned();

    let mut vars: HashMap<String, String> = HashMap::new();
    vars.insert("INST_ID".to_string(), ctx.instance_id.to_string());
    vars.insert("INST_NAME".to_string(), ctx.instance_name.to_string());
    vars.insert("INST_DIR".to_string(), inst_dir);
    vars.insert("INST_MC_DIR".to_string(), mc_dir);
    vars.insert("NO_COLOR".to_string(), "1".to_string());

    if let Some(java) = ctx.java_executable.filter(|s| !s.trim().is_empty()) {
        vars.insert("INST_JAVA".to_string(), java.to_string());
    }
    if let Some(jargs) = ctx.java_args_joined.filter(|s| !s.trim().is_empty()) {
        vars.insert("INST_JAVA_ARGS".to_string(), jargs.to_string());
    }
    if let Some(code) = ctx.exit_code {
        vars.insert("INST_EXIT_CODE".to_string(), code.to_string());
        vars.insert("MORPHCRAFT_EXIT_CODE".to_string(), code.to_string());
    }
    if let Some(reason) = ctx.exit_reason {
        vars.insert("INST_EXIT_REASON".to_string(), reason.to_string());
    }

    for (k, v) in &vars {
        env.insert(k.clone(), v.clone());
    }
    (env, vars)
}

/// Cross-platform backslash-preserving command splitter (Stage 3-C):
/// - Outside quotes: `\` is NEVER treated as an escape (so `C:\Users\new\run.exe` survives 100% intact).
/// - Inside quotes: `\` only escapes `\\` or the matching quote character.
/// - Explicitly returns an error on unclosed quotes (catching trailing `\"` mistakes like `"D:\MC\"`).
pub fn split_hook_command(raw: &str) -> AppResult<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quote: Option<(char, usize)> = None;
    let mut chars = raw.char_indices().peekable();

    while let Some((idx, c)) = chars.next() {
        match in_quote {
            Some((q, _)) => {
                if c == '\\'
                    && let Some(&(_, next)) = chars.peek()
                    && (next == q || next == '\\')
                {
                    let (_, escaped) = chars.next().unwrap();
                    current.push(escaped);
                } else if c == q {
                    in_quote = None;
                } else {
                    current.push(c);
                }
            }
            None => {
                if c.is_whitespace() {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else if c == '"' || c == '\'' {
                    in_quote = Some((c, idx));
                } else {
                    current.push(c);
                }
            }
        }
    }

    if let Some((q, start_idx)) = in_quote {
        return Err(AppError::Validation(format!(
            "钩子命令语法错误：第 {} 列开始的引号 `{q}` 未闭合（若路径末尾含反斜杠 `\\`，请去掉末尾反斜杠或改用 `\\\\`）。",
            start_idx + 1
        )));
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Expands `$VAR`, `${VAR}`, and Windows-style `%VAR%` strictly INSIDE an already-delimited token.
/// Because splitting already happened BEFORE expansion, spaces, quotes, `&`, `|`, and `;` inside
/// expanded values can NEVER split arguments or inject shell commands!
pub fn expand_vars_in_token(token: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(token.len());
    let bytes = token.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                if let Some(rel_end) = token[i + 2..].find('}') {
                    let var_name = &token[i + 2..i + 2 + rel_end];
                    if let Some(val) = vars.get(var_name) {
                        out.push_str(val);
                    } else {
                        out.push_str(&token[i..i + 3 + rel_end]);
                    }
                    i += 3 + rel_end;
                    continue;
                }
            } else {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                if end > start {
                    let var_name = &token[start..end];
                    if let Some(val) = vars.get(var_name) {
                        out.push_str(val);
                    } else {
                        out.push_str(&token[i..end]);
                    }
                    i = end;
                    continue;
                }
            }
        } else if b == b'%'
            && let Some(rel_end) = token[i + 1..].find('%')
        {
            let var_name = &token[i + 1..i + 1 + rel_end];
            if !var_name.is_empty()
                && var_name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                if let Some(val) = vars.get(var_name) {
                    out.push_str(val);
                } else {
                    out.push_str(&token[i..i + 2 + rel_end]);
                }
                i += 2 + rel_end;
                continue;
            }
        }

        let ch = token[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Splits raw command template FIRST, then expands variables per token SECOND (zero shell injection!).
pub fn prepare_hook_argv(raw_cmd: &str, vars: &HashMap<String, String>) -> AppResult<Vec<String>> {
    let raw_tokens = split_hook_command(raw_cmd)?;
    Ok(raw_tokens
        .into_iter()
        .map(|tok| expand_vars_in_token(&tok, vars))
        .collect())
}

/// Executes a `Pre-Load`, `Pre-Launch`, or `Post-Exit` lifecycle hook directly via OS exec API
/// (ZERO `/bin/sh -c` or `cmd.exe /c` shell interpolation!), streaming `stdout`/`stderr` into the
/// provided log callback and honoring `TaskNode` cancellation.
pub async fn run_lifecycle_hook_checked<F>(
    stage_label: &str,
    hook_cmd: &str,
    ctx: &HookEnvContext<'_>,
    task_node: Option<&TaskNode>,
    timeout_secs: Option<u64>,
    on_log: F,
) -> AppResult<()>
where
    F: Fn(LogLevel, String) + Send + Sync + Clone + 'static,
{
    let (clean_env, vars) = build_clean_launch_env(ctx);
    let argv = prepare_hook_argv(hook_cmd, &vars)?;
    let Some((prog, args)) = argv.split_first() else {
        return Ok(());
    };

    on_log(
        LogLevel::Info,
        format!("[Hook/{stage_label}] 正在执行: {prog} {}", args.join(" ")),
    );

    let mut cmd = Command::new(prog);
    cmd.args(args)
        .current_dir(ctx.game_dir)
        .env_clear()
        .envs(&clean_env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| {
        let msg = format!("启动钩子命令 `{prog}` 失败: {e}");
        on_log(LogLevel::Error, format!("[Hook/{stage_label}] {msg}"));
        AppError::io(format!("执行 {stage_label} 钩子命令 `{prog}`"), e)
    })?;

    const MAX_HOOK_OUTPUT_BYTES: usize = 256 * 1024;

    async fn pump_hook_pipe<R, F>(
        mut pipe: R,
        level: LogLevel,
        prefix: String,
        max_bytes: usize,
        cb: F,
    ) where
        R: tokio::io::AsyncRead + Unpin,
        F: Fn(LogLevel, String),
    {
        let mut chunk = [0u8; 4096];
        let mut line_buf: Vec<u8> = Vec::with_capacity(256);
        let mut captured_total = 0usize;
        let mut announced_truncation = false;

        loop {
            let n = match pipe.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if captured_total >= max_bytes {
                // Keep draining child stdout/stderr to EOF so long hook scripts never die of SIGPIPE/BrokenPipe!
                continue;
            }
            let allowed = (max_bytes - captured_total).min(n);
            captured_total += allowed;
            for &b in &chunk[..allowed] {
                if b == b'\n' {
                    let s = decode_resilient_line(&line_buf);
                    line_buf.clear();
                    if !s.is_empty() {
                        cb(level, format!("{prefix} {s}"));
                    }
                } else if line_buf.len() < 16 * 1024 {
                    line_buf.push(b);
                }
            }
            if captured_total >= max_bytes && !announced_truncation {
                announced_truncation = true;
                if !line_buf.is_empty() {
                    let s = decode_resilient_line(&line_buf);
                    line_buf.clear();
                    if !s.is_empty() {
                        cb(level, format!("{prefix} {s}"));
                    }
                }
                cb(
                    LogLevel::Warn,
                    format!("{prefix} ...[钩子日志超过 256 KiB，后续输出已静默排空以保护管道]"),
                );
            }
        }
        if !line_buf.is_empty() && !announced_truncation {
            let s = decode_resilient_line(&line_buf);
            if !s.is_empty() {
                cb(level, format!("{prefix} {s}"));
            }
        }
    }

    let stdout_task = child.stdout.take().map(|pipe| {
        let cb = on_log.clone();
        let prefix = format!("[Hook/{stage_label}]");
        tokio::spawn(async move {
            pump_hook_pipe(pipe, LogLevel::Info, prefix, MAX_HOOK_OUTPUT_BYTES, cb).await;
        })
    });
    let stderr_task = child.stderr.take().map(|pipe| {
        let cb = on_log.clone();
        let prefix = format!("[Hook/{stage_label}/stderr]");
        tokio::spawn(async move {
            pump_hook_pipe(pipe, LogLevel::Warn, prefix, MAX_HOOK_OUTPUT_BYTES, cb).await;
        })
    });

    let cancel_tok = task_node.map(|n| n.cancel_token());
    let wait_res = async {
        match (cancel_tok, timeout_secs.filter(|&s| s > 0)) {
            (Some(tok), Some(sec)) => {
                tokio::select! {
                    biased;
                    () = tok.cancelled() => {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        Err(AppError::Canceled)
                    }
                    res = tokio::time::timeout(Duration::from_secs(sec), child.wait()) => match res {
                        Ok(inner) => inner.map_err(|e| AppError::io("等待钩子进程结束", e)),
                        Err(_) => {
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                            Err(AppError::Validation(format!("{stage_label} 钩子 `{prog}` 超时 ({sec}s) 已强杀")))
                        }
                    }
                }
            }
            (Some(tok), None) => {
                tokio::select! {
                    biased;
                    () = tok.cancelled() => {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        Err(AppError::Canceled)
                    }
                    res = child.wait() => res.map_err(|e| AppError::io("等待钩子进程结束", e)),
                }
            }
            (None, Some(sec)) => match tokio::time::timeout(Duration::from_secs(sec), child.wait()).await {
                Ok(inner) => inner.map_err(|e| AppError::io("等待钩子进程结束", e)),
                Err(_) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    Err(AppError::Validation(format!(
                        "{stage_label} 钩子 `{prog}` 超时 ({sec}s) 已强杀"
                    )))
                }
            },
            (None, None) => child
                .wait()
                .await
                .map_err(|e| AppError::io("等待钩子进程结束", e)),
        }
    }
    .await;

    if let Some(mut h) = stdout_task
        && tokio::time::timeout(Duration::from_secs(1), &mut h)
            .await
            .is_err()
    {
        h.abort();
    }
    if let Some(mut h) = stderr_task
        && tokio::time::timeout(Duration::from_secs(1), &mut h)
            .await
            .is_err()
    {
        h.abort();
    }

    let status = wait_res?;
    if !status.success() {
        let code = status.code().unwrap_or(-1);
        on_log(
            LogLevel::Fatal,
            format!("[Hook/{stage_label}] 命令 `{prog}` 返回非零退出码 ({code})，已中止后续启动"),
        );
        return Err(AppError::Validation(format!(
            "{stage_label} 钩子命令 `{prog}` 执行失败（退出码 {code}）"
        )));
    }
    Ok(())
}
