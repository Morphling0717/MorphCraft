// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::fs;
use std::path::{Path, PathBuf};

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreatedShortcutDto {
    pub shortcut_path: String,
    pub launch_command: String,
}

/// POSIX single-quote escaping safe for `#!/bin/bash` (`'` -> `'\''`, strips `\0`).
pub fn quote_posix_shell_arg(arg: &str) -> String {
    let clean = arg.replace('\0', "");
    format!("'{}'", clean.replace('\'', "'\\''"))
}

/// FreeDesktop Desktop Entry Specification `Exec` value escaping:
/// strips control characters/newlines, escapes `%` -> `%%` (field code expansion),
/// and quotes arguments with `\`, `"`, `` ` ``, `$` properly escaped.
pub fn escape_freedesktop_exec_arg(arg: &str) -> String {
    let clean: String = arg.chars().filter(|c| !c.is_control()).collect();
    let pct_escaped = clean.replace('%', "%%");
    let mut out = String::with_capacity(pct_escaped.len() + 2);
    out.push('"');
    for ch in pct_escaped.chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn sanitize_desktop_field(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_control()).collect()
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml_escape(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .flat_map(|c| match c {
            '&' => "&amp;".chars().collect::<Vec<_>>(),
            '<' => "&lt;".chars().collect::<Vec<_>>(),
            '>' => "&gt;".chars().collect::<Vec<_>>(),
            '"' => "&quot;".chars().collect::<Vec<_>>(),
            '\'' => "&apos;".chars().collect::<Vec<_>>(),
            other => vec![other],
        })
        .collect()
}

/// Formats a Windows `CommandLineToArgvW`-safe quoted argument string, properly doubling
/// trailing backslashes immediately preceding the closing quote!
pub fn quote_windows_argv(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if !arg.is_empty() && !arg.chars().any(|c| c.is_whitespace() || c == '"') {
                return arg.clone();
            }
            let mut out = String::with_capacity(arg.len() + 2);
            out.push('"');
            let mut backslashes = 0usize;
            for ch in arg.chars() {
                if ch == '\\' {
                    backslashes += 1;
                } else if ch == '"' {
                    for _ in 0..(backslashes * 2 + 1) {
                        out.push('\\');
                    }
                    out.push('"');
                    backslashes = 0;
                } else {
                    for _ in 0..backslashes {
                        out.push('\\');
                    }
                    out.push(ch);
                    backslashes = 0;
                }
            }
            for _ in 0..(backslashes * 2) {
                out.push('\\');
            }
            out.push('"');
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sanitize_shortcut_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "MorphCraft-Instance".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

/// Creates a native desktop shortcut (`.lnk` on Windows, `.desktop` on Linux, `.app` on macOS)
/// bound to immutable `--launch <instance_uuid>` plus optional `--server <addr>` / `--world <name>`.
pub fn create_desktop_shortcut(
    launcher_exe: &Path,
    instance_id: &str,
    instance_name: &str,
    server_addr: Option<&str>,
    world_name: Option<&str>,
) -> AppResult<CreatedShortcutDto> {
    let desktop_dir = directories::UserDirs::new()
        .and_then(|u| u.desktop_dir().map(Path::to_path_buf))
        .ok_or_else(|| AppError::Internal("未能定位当前用户的系统桌面目录".to_string()))?;
    fs::create_dir_all(&desktop_dir).map_err(|e| AppError::io("定位桌面目录", e))?;

    let mut cli_args = vec!["--launch".to_string(), instance_id.to_string()];
    if let Some(srv) = server_addr.map(str::trim).filter(|s| !s.is_empty()) {
        cli_args.push("--server".to_string());
        cli_args.push(srv.to_string());
    }
    if let Some(world) = world_name.map(str::trim).filter(|s| !s.is_empty()) {
        cli_args.push("--world".to_string());
        cli_args.push(world.to_string());
    }

    let safe_name = sanitize_shortcut_filename(instance_name);
    let exe_str = dunce::simplified(launcher_exe)
        .to_string_lossy()
        .into_owned();

    #[cfg(target_os = "windows")]
    {
        let args_joined = quote_windows_argv(&cli_args);
        let launch_command = format!("\"{exe_str}\" {args_joined}");
        let lnk_path = desktop_dir.join(format!("{safe_name}.lnk"));
        create_windows_lnk_shortcut(
            launcher_exe,
            &args_joined,
            &lnk_path,
            &format!("启动 {instance_name}"),
        )?;
        Ok(CreatedShortcutDto {
            shortcut_path: dunce::simplified(&lnk_path).to_string_lossy().into_owned(),
            launch_command,
        })
    }

    #[cfg(target_os = "linux")]
    {
        let desktop_file = desktop_dir.join(format!("{safe_name}.desktop"));
        let effective_exe = if exe_str.starts_with("/tmp/.mount_") {
            std::env::var("APPIMAGE").unwrap_or_else(|_| exe_str.clone())
        } else {
            exe_str.clone()
        };
        let escaped_args = cli_args
            .iter()
            .map(|a| escape_freedesktop_exec_arg(a))
            .collect::<Vec<_>>()
            .join(" ");
        let exec_line = if Path::new("/.flatpak-info").exists() {
            format!("flatpak run org.morphcraft.launcher {escaped_args}")
        } else {
            format!(
                "{} {escaped_args}",
                escape_freedesktop_exec_arg(&effective_exe)
            )
        };
        let safe_display_name = sanitize_desktop_field(instance_name);
        let content = format!(
            "[Desktop Entry]\nType=Application\nName={safe_display_name}\nComment=MorphCraft Instance\nExec={exec_line}\nTerminal=false\nCategories=Game;\n"
        );
        fs::write(&desktop_file, content)
            .map_err(|e| AppError::io("写入 Linux .desktop 快捷方式", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&desktop_file, fs::Permissions::from_mode(0o755));
        }
        Ok(CreatedShortcutDto {
            shortcut_path: desktop_file.to_string_lossy().into_owned(),
            launch_command: exec_line,
        })
    }

    #[cfg(target_os = "macos")]
    {
        let app_dir = desktop_dir.join(format!("{safe_name}.app"));
        let contents_dir = app_dir.join("Contents");
        let macos_dir = contents_dir.join("MacOS");
        fs::create_dir_all(&macos_dir).map_err(|e| AppError::io("创建 macOS .app 目录", e))?;

        let plist_path = contents_dir.join("Info.plist");
        let safe_bundle_name = xml_escape(instance_name);
        let safe_bundle_id = format!(
            "org.morphcraft.shortcut.{}",
            instance_id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>()
        );
        let plist = format!(
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
                "<plist version=\"1.0\">\n<dict>\n",
                "  <key>CFBundleExecutable</key><string>Run</string>\n",
                "  <key>CFBundleName</key><string>{name}</string>\n",
                "  <key>CFBundleIdentifier</key><string>{bid}</string>\n",
                "  <key>CFBundlePackageType</key><string>APPL</string>\n",
                "  <key>CFBundleVersion</key><string>1.0</string>\n",
                "</dict>\n</plist>\n"
            ),
            name = safe_bundle_name,
            bid = xml_escape(&safe_bundle_id),
        );
        fs::write(&plist_path, plist).map_err(|e| AppError::io("写入 macOS Info.plist", e))?;

        let runner = macos_dir.join("Run");
        let posix_args = cli_args
            .iter()
            .map(|a| quote_posix_shell_arg(a))
            .collect::<Vec<_>>()
            .join(" ");
        let exec_cmd = format!("{} {posix_args}", quote_posix_shell_arg(&exe_str));
        let script = format!("#!/bin/bash\nexec {exec_cmd}\n");
        fs::write(&runner, script).map_err(|e| AppError::io("写入 macOS 启动脚本", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&runner, fs::Permissions::from_mode(0o755));
        }
        Ok(CreatedShortcutDto {
            shortcut_path: app_dir.to_string_lossy().into_owned(),
            launch_command: exec_cmd,
        })
    }
}

#[cfg(windows)]
fn is_reparse_point(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &fs::Metadata) -> bool {
    false
}

/// Removes any registered shortcuts previously created for an instance when deleting it,
/// strictly confined to the user's canonical Desktop directory and refusing to traverse symlinks.
pub fn cleanup_registered_shortcuts(registered_shortcuts_json: Option<&str>) -> u32 {
    let Some(desktop_dir) =
        directories::UserDirs::new().and_then(|u| u.desktop_dir().map(Path::to_path_buf))
    else {
        return 0;
    };
    cleanup_registered_shortcuts_in_dir(registered_shortcuts_json, &desktop_dir)
}

/// Directory-confined shortcut cleanup implementation (also directly unit-testable).
pub fn cleanup_registered_shortcuts_in_dir(
    registered_shortcuts_json: Option<&str>,
    desktop_dir: &Path,
) -> u32 {
    let Some(raw) = registered_shortcuts_json else {
        return 0;
    };
    let Ok(paths) = serde_json::from_str::<Vec<String>>(raw) else {
        return 0;
    };
    let Ok(canon_desktop) = dunce::canonicalize(desktop_dir) else {
        return 0;
    };

    let mut removed = 0u32;
    for raw_p in paths {
        let p = PathBuf::from(&raw_p);
        let lower = raw_p.to_ascii_lowercase();
        // Guardrail 1: only ever delete `.lnk`, `.desktop`, or `.app` shortcut artifacts
        if !(lower.ends_with(".lnk") || lower.ends_with(".desktop") || lower.ends_with(".app")) {
            continue;
        }
        // Guardrail 2: parent directory MUST canonicalize strictly to the user's Desktop directory
        let Some(parent) = p.parent() else {
            continue;
        };
        let Ok(canon_parent) = dunce::canonicalize(parent) else {
            continue;
        };
        if canon_parent != canon_desktop {
            continue;
        }
        let Some(file_name) = p.file_name() else {
            continue;
        };
        let confined_target = canon_desktop.join(file_name);

        // Guardrail 3: inspect `symlink_metadata` (never follow symlinks or NTFS junctions!)
        let Ok(meta) = fs::symlink_metadata(&confined_target) else {
            continue;
        };
        if meta.file_type().is_symlink() || is_reparse_point(&meta) {
            continue;
        }

        let ok = if meta.is_file() && (lower.ends_with(".lnk") || lower.ends_with(".desktop")) {
            fs::remove_file(&confined_target).is_ok()
        } else if meta.is_dir() && lower.ends_with(".app") {
            fs::remove_dir_all(&confined_target).is_ok()
        } else {
            false
        };
        if ok {
            removed += 1;
        }
    }
    removed
}

#[cfg(target_os = "windows")]
fn create_windows_lnk_shortcut(
    target_exe: &Path,
    arguments: &str,
    lnk_path: &Path,
    description: &str,
) -> AppResult<()> {
    // Use PowerShell WScript.Shell COM with UTF-16 base64-encoded arguments or strict env passing
    // to eliminate raw COM vtable pointer boilerplate & zero shell injection!
    let exe_str = dunce::simplified(target_exe).to_string_lossy().into_owned();
    let work_dir = target_exe
        .parent()
        .map(|p| dunce::simplified(p).to_string_lossy().into_owned())
        .unwrap_or_default();
    let lnk_str = dunce::simplified(lnk_path).to_string_lossy().into_owned();

    let ps_script = r#"
$ws = New-Object -ComObject WScript.Shell
$sc = $ws.CreateShortcut($env:MC_LNK_PATH)
$sc.TargetPath = $env:MC_LNK_TARGET
$sc.Arguments = $env:MC_LNK_ARGS
$sc.WorkingDirectory = $env:MC_LNK_WORKDIR
$sc.IconLocation = "$env:MC_LNK_TARGET,0"
$sc.Description = $env:MC_LNK_DESC
$sc.Save()
"#;
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        ps_script,
    ])
    .env("MC_LNK_PATH", &lnk_str)
    .env("MC_LNK_TARGET", &exe_str)
    .env("MC_LNK_ARGS", arguments)
    .env("MC_LNK_WORKDIR", &work_dir)
    .env("MC_LNK_DESC", description);
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .map_err(|e| AppError::io("调用 Windows COM 生成桌面快捷方式", e))?;
    if !output.status.success() || !lnk_path.is_file() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::Internal(format!(
            "生成桌面快捷方式失败: {}",
            stderr.trim()
        )));
    }
    Ok(())
}
