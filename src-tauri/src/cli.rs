// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use core_auth::create_offline_account;
use core_launcher::{LaunchTargetOverride, normalize_server_address};
use core_types::{AppError, AppResult};
use tauri::{Emitter, Manager};
use tracing::{info, warn};

use crate::commands::launch::launch_instance_inner;
use crate::state::{AppState, PendingCliActionDto};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliInvocation {
    pub launch: Option<String>,
    pub server: Option<String>,
    pub world: Option<String>,
    pub profile: Option<String>,
    pub offline: Option<String>,
    pub show: Option<String>,
    pub show_window: bool,
    pub import_path: Option<String>,
}

impl CliInvocation {
    /// Parses Prism-inspired MorphCraft CLI flags:
    /// `--launch/-l <id_or_name>`, `--server/-s <addr>`, `--world/-w <folder>`,
    /// `--profile/-a <name_or_id>`, `--offline/-o <username>`, `--show <id_or_name>`,
    /// `--show-window`, `--import/-I <path>`.
    pub fn parse<S: AsRef<str>>(args: &[S]) -> Self {
        let mut out = Self::default();
        let mut i = 0usize;
        while i < args.len() {
            let raw = args[i].as_ref();
            let (flag, inline_val) = match raw.split_once('=') {
                Some((k, v)) if k.starts_with('-') => (k, Some(v)),
                _ => (raw, None),
            };
            let take_next = |idx: &mut usize| -> Option<String> {
                if let Some(v) = inline_val {
                    return Some(v.to_string());
                }
                if *idx + 1 < args.len() {
                    *idx += 1;
                    Some(args[*idx].as_ref().to_string())
                } else {
                    None
                }
            };

            match flag {
                "--launch" | "-l" => out.launch = take_next(&mut i),
                "--server" | "-s" => out.server = take_next(&mut i),
                "--world" | "-w" => out.world = take_next(&mut i),
                "--profile" | "-a" => out.profile = take_next(&mut i),
                "--offline" | "-o" => out.offline = take_next(&mut i),
                "--show" => out.show = take_next(&mut i),
                "--show-window" => out.show_window = true,
                "--import" | "-I" => out.import_path = take_next(&mut i),
                _ => {}
            }
            i += 1;
        }
        out
    }

    pub fn is_headless_launch(&self) -> bool {
        self.launch.is_some()
            && !self.show_window
            && self.show.is_none()
            && self.import_path.is_none()
    }
}

/// Resolves optional `_minecraft._tcp.<host>` DNS SRV records for bare server domains (with a
/// tight 1.5s timeout so offline or firewalled setups fall back instantaneously to `<host>:25565`).
pub async fn resolve_server_with_srv(raw_server: &str) -> Option<(String, Option<u16>)> {
    let (host, port) = normalize_server_address(raw_server)?;
    // If user explicitly provided `:port` or an IP literal / localhost, skip SRV lookup
    if port.is_some()
        || host.starts_with('[')
        || host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok()
    {
        return Some((host, port));
    }

    let domain = host.clone();
    let srv_res = tokio::time::timeout(
        Duration::from_millis(1500),
        tokio::task::spawn_blocking(move || lookup_minecraft_srv_blocking(&domain)),
    )
    .await;

    if let Ok(Ok(Some((target, srv_port)))) = srv_res {
        info!(
            origin = %host,
            srv_target = %target,
            srv_port,
            "Resolved Minecraft DNS SRV record"
        );
        return Some((target, Some(srv_port)));
    }

    Some((host, None))
}

fn lookup_minecraft_srv_blocking(domain: &str) -> Option<(String, u16)> {
    // Reject anything outside safe DNS label characters before spawning system resolver
    if domain.is_empty()
        || domain.len() > 253
        || !domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    let query = format!("_minecraft._tcp.{domain}");

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = std::process::Command::new("nslookup")
            .args(["-type=srv", &query])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_nslookup_srv_output(&stdout)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let output = std::process::Command::new("dig")
            .args(["+short", "SRV", &query])
            .output()
            .ok()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_dig_srv_output(&stdout)
    }
}

#[allow(dead_code)]
fn parse_nslookup_srv_output(stdout: &str) -> Option<(String, u16)> {
    // Windows `nslookup -type=srv` lines look like:
    //   port           = 25566
    //   svr hostname   = play.example.net
    let mut port: Option<u16> = None;
    let mut host: Option<String> = None;
    for line in stdout.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some((_, val)) = trimmed.split_once('=') {
            let v = val.trim().trim_end_matches('.');
            if lower.starts_with("port") && port.is_none() {
                port = v.parse::<u16>().ok();
            } else if (lower.starts_with("svr hostname") || lower.starts_with("target"))
                && host.is_none()
                && !v.is_empty()
            {
                host = Some(v.to_string());
            }
        }
        if let (Some(h), Some(p)) = (&host, port) {
            return Some((h.clone(), p));
        }
    }
    None
}

#[allow(dead_code)]
fn parse_dig_srv_output(stdout: &str) -> Option<(String, u16)> {
    // `dig +short SRV`: `0 5 25566 play.example.net.`
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 4
            && let Ok(port) = parts[2].parse::<u16>()
        {
            let target = parts[3].trim_end_matches('.');
            if !target.is_empty() {
                return Some((target.to_string(), port));
            }
        }
    }
    None
}

pub fn is_main_window_visible(app: &tauri::AppHandle) -> bool {
    app.get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

pub fn reveal_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Dispatches a parsed `CliInvocation` (from initial startup or single-instance wake-up).
/// When `headless_primary` is true, stays hidden while the game runs:
/// - Normal exit (no crash, window still hidden) -> exits guardian process cleanly (`app.exit(0)`).
/// - Launch failure or game crash -> automatically reveals `"main"` window so the user immediately
///   sees `CrashReportModal` with 1-click self-healing!
pub fn dispatch_cli_invocation(
    app: tauri::AppHandle,
    state: Arc<AppState>,
    cli: CliInvocation,
    headless_primary: bool,
) {
    if let Some(import_p) = cli.import_path.clone() {
        *state.pending_cli_action.lock() = Some(PendingCliActionDto {
            kind: "import_modpack".to_string(),
            value: import_p.clone(),
        });
        reveal_main_window(&app);
        let _ = app.emit(
            "morphcraft://cli-action",
            PendingCliActionDto {
                kind: "import_modpack".to_string(),
                value: import_p,
            },
        );
        return;
    }

    if let Some(show_target) = cli.show.clone() {
        let state_c = state.clone();
        let app_c = app.clone();
        tauri::async_runtime::spawn(async move {
            let resolved_id = match state_c.db.get_instance_by_id_or_name(&show_target).await {
                Ok(Some(inst)) => inst.id,
                _ => show_target,
            };
            let action = PendingCliActionDto {
                kind: "show_instance".to_string(),
                value: resolved_id,
            };
            *state_c.pending_cli_action.lock() = Some(action.clone());
            reveal_main_window(&app_c);
            let _ = app_c.emit("morphcraft://cli-action", action);
        });
        return;
    }

    let Some(launch_target) = cli.launch.clone() else {
        if !headless_primary {
            reveal_main_window(&app);
        }
        return;
    };

    if cli.show_window {
        reveal_main_window(&app);
    }

    tauri::async_runtime::spawn(async move {
        let result = run_cli_direct_launch(&state, &launch_target, &cli).await;
        match result {
            Ok(instance_id) => {
                let watch_headless =
                    (headless_primary || !is_main_window_visible(&app)) && !cli.show_window;
                if watch_headless {
                    // Subscribe to crash stream BEFORE checking exit so we never miss a fast crash
                    let mut crash_rx = state.processes.subscribe_crash_reports();
                    let mut saw_crash = state.processes.latest_crash_report(&instance_id).is_some();

                    loop {
                        if !state.processes.is_running(&instance_id) {
                            break;
                        }
                        tokio::select! {
                            recv = crash_rx.recv() => {
                                if let Ok(report) = recv && report.instance_id == instance_id {
                                    saw_crash = true;
                                    break;
                                }
                            }
                            () = tokio::time::sleep(Duration::from_millis(400)) => {}
                        }
                    }

                    // Give post-exit crash analyzer a brief beat to finish writing latest report
                    if !saw_crash {
                        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                        while tokio::time::Instant::now() < deadline {
                            if state.processes.latest_crash_report(&instance_id).is_some() {
                                saw_crash = true;
                                break;
                            }
                            if let Ok(Some(row)) = state.db.get_instance(&instance_id).await
                                && row.last_exit_abnormal
                            {
                                saw_crash = true;
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(150)).await;
                        }
                    }

                    if saw_crash {
                        warn!(
                            instance_id = %instance_id,
                            "Headless CLI game session crashed; waking main window to show CrashReportModal"
                        );
                        reveal_main_window(&app);
                    } else if !is_main_window_visible(&app) && state.processes.running_count() == 0
                    {
                        info!(
                            instance_id = %instance_id,
                            "Headless CLI game session exited cleanly; shutting down silent guardian"
                        );
                        app.exit(0);
                    }
                }
            }
            Err(err) => {
                warn!(error = %err, target = %launch_target, "CLI direct launch failed; showing main window");
                let err_msg = err.to_string();
                *state.pending_cli_action.lock() = Some(PendingCliActionDto {
                    kind: "launch_error".to_string(),
                    value: err_msg,
                });
                reveal_main_window(&app);
                let _ = app.emit("morphcraft://cli-launch-error", err.to_ui_payload());
            }
        }
    });
}

async fn run_cli_direct_launch(
    state: &Arc<AppState>,
    launch_target: &str,
    cli: &CliInvocation,
) -> AppResult<String> {
    let instance = state
        .db
        .get_instance_by_id_or_name(launch_target)
        .await?
        .ok_or_else(|| {
            AppError::Validation(format!("CLI 启动失败：找不到实例 `{launch_target}`"))
        })?;

    let account_id = resolve_cli_account_id(state, cli).await?;

    let resolved_server = match cli.server.as_deref() {
        Some(raw) => resolve_server_with_srv(raw).await,
        None => None,
    };
    let resolved_world = cli
        .world
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let target_override = if resolved_server.is_some() || resolved_world.is_some() {
        let (server_host, server_port) = match resolved_server {
            Some((h, p)) => (Some(h), p),
            None => (None, None),
        };
        Some(LaunchTargetOverride {
            server_host,
            server_port,
            singleplayer_world: resolved_world,
        })
    } else {
        None
    };

    let _info = launch_instance_inner(state, &instance.id, account_id, target_override).await?;
    Ok(instance.id)
}

async fn resolve_cli_account_id(
    state: &Arc<AppState>,
    cli: &CliInvocation,
) -> AppResult<Option<String>> {
    if let Some(offline_name) = cli
        .offline
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let accounts = state.db.list_accounts().await?;
        if let Some(existing) = accounts
            .into_iter()
            .find(|a| a.account_type == "offline" && a.username.eq_ignore_ascii_case(offline_name))
        {
            return Ok(Some(existing.id));
        }
        let created = create_offline_account(&state.db, offline_name, None).await?;
        return Ok(Some(created.id));
    }

    if let Some(profile) = cli
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let accounts = state.db.list_accounts().await?;
        if let Some(found) = accounts
            .into_iter()
            .find(|a| a.id == profile || a.username.eq_ignore_ascii_case(profile))
        {
            return Ok(Some(found.id));
        }
        return Err(AppError::Auth(format!(
            "CLI 参数 `--profile {profile}` 未匹配到已登录的本地账号"
        )));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parser_supports_short_long_and_equals_forms() {
        let args = vec![
            "-l",
            "inst-uuid-123",
            "--server=mc.hypixel.net：25565",
            "-w",
            "MySurvival",
            "--profile",
            "Steve",
            "--show-window",
        ];
        let parsed = CliInvocation::parse(&args);
        assert_eq!(parsed.launch.as_deref(), Some("inst-uuid-123"));
        assert_eq!(parsed.server.as_deref(), Some("mc.hypixel.net：25565"));
        assert_eq!(parsed.world.as_deref(), Some("MySurvival"));
        assert_eq!(parsed.profile.as_deref(), Some("Steve"));
        assert!(parsed.show_window);
        assert!(!parsed.is_headless_launch());

        let headless = CliInvocation::parse(&["--launch", "inst-1"]);
        assert!(headless.is_headless_launch());
    }

    #[test]
    fn srv_parsers_handle_windows_nslookup_and_unix_dig() {
        let nslookup_sample = r#"
Server:  UnKnown
Address:  192.168.1.1

_minecraft._tcp.play.example.com        SRV service location:
          priority       = 0
          weight         = 5
          port           = 25577
          svr hostname   = node1.example.com
"#;
        assert_eq!(
            parse_nslookup_srv_output(nslookup_sample),
            Some(("node1.example.com".to_string(), 25577))
        );

        let dig_sample = "0 5 25588 s2.mcserver.cn.\n";
        assert_eq!(
            parse_dig_srv_output(dig_sample),
            Some(("s2.mcserver.cn".to_string(), 25588))
        );
    }
}
