use std::collections::HashMap;
use std::path::{Path, PathBuf};

use core_installer::{ArgumentEntry, RuntimeContext, VersionJson, evaluate_rules};
use core_java::{JavaRuntimeInfo, generate_tuned_jvm_args_with_vendor};
use core_types::APP_NAME;

/// Optional direct-join server or singleplayer world target (CLI `--server` / `--world`).
#[derive(Debug, Clone, Default)]
pub struct LaunchTargetOverride {
    pub server_host: Option<String>,
    pub server_port: Option<u16>,
    pub singleplayer_world: Option<String>,
}

fn strip_ascii_ci_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Normalizes a server address entered by Chinese players:
/// - Converts full-width Chinese colon `：` to ASCII `:`
/// - Strips accidental case-insensitive `http://` or `https://` prefixes
/// - Supports bare IPv6 `::1` and bracketed `[::1]:25565` notation
/// - Rejects invalid port numbers (`0` or `> 65535`)
pub fn normalize_server_address(raw: &str) -> Option<(String, Option<u16>)> {
    let mut s = raw.trim();
    if let Some(rest) =
        strip_ascii_ci_prefix(s, "https://").or_else(|| strip_ascii_ci_prefix(s, "http://"))
    {
        s = rest;
    }
    let trimmed = s.trim_end_matches('/').trim().replace('：', ":");
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let host = host.trim();
        if host.is_empty() || host.parse::<std::net::Ipv6Addr>().is_err() {
            return None;
        }
        let after = after.trim();
        if after.is_empty() {
            return Some((format!("[{host}]"), None));
        }
        let port_str = after.strip_prefix(':')?;
        let port = port_str.parse::<u16>().ok().filter(|&p| p > 0)?;
        return Some((format!("[{host}]"), Some(port)));
    }
    if trimmed.parse::<std::net::Ipv6Addr>().is_ok() {
        return Some((format!("[{trimmed}]"), None));
    }
    if let Some((host, port_str)) = trimmed.rsplit_once(':')
        && !host.contains(':')
    {
        let host = host.trim();
        if host.is_empty() {
            return None;
        }
        let port = port_str.trim().parse::<u16>().ok().filter(|&p| p > 0)?;
        return Some((host.to_string(), Some(port)));
    }
    if trimmed.contains(':') {
        return None;
    }
    Some((trimmed, None))
}

pub struct LaunchArgContext<'a> {
    pub version_json: &'a VersionJson,
    pub java: &'a JavaRuntimeInfo,
    pub game_dir: &'a Path,
    pub natives_dir: &'a Path,
    pub assets_root: &'a Path,
    pub virtual_assets_dir: Option<&'a Path>,
    pub libraries_dir: &'a Path,
    pub client_jar_filename: &'a str,
    pub classpath_jars: &'a [PathBuf],
    pub player_name: &'a str,
    pub player_uuid: &'a str,
    pub access_token: &'a str,
    pub user_type: &'a str,
    pub max_memory_mb: u32,
    pub total_ram_mb: u32,
    pub gc_preset: &'a str,
    pub extra_jvm_args: Option<&'a str>,
    pub extra_component_jvm_args: &'a [String],
    pub authlib_jvm_args: &'a [String],
    /// When `Some("@path/to/.mc_tok.arg")` (Java 9+), `--accessToken` is moved out of the command line into `@argfile`.
    pub token_argfile_cli: Option<&'a str>,
    /// Optional direct-connect server or singleplayer world target.
    pub target_override: Option<&'a LaunchTargetOverride>,
}

pub struct BuiltLaunchCommand {
    pub jvm_args: Vec<String>,
    pub main_class: String,
    pub game_args: Vec<String>,
}

/// Assembles complete JVM + MainClass + Game arguments supporting `1.7.10 ~ 1.12.2` (`minecraftArguments`)
/// and `1.13+` (`arguments.jvm` & `arguments.game`), preserving internal spaces (`"-Dos.name=Windows 10"`).
pub fn build_launch_command(ctx: &LaunchArgContext<'_>) -> BuiltLaunchCommand {
    let runtime_ctx = RuntimeContext::for_target_java(ctx.java.arch);
    let active_features = HashMap::new();

    let cp_sep = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };
    let classpath_joined = ctx
        .classpath_jars
        .iter()
        .map(|p| dunce::simplified(p).to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(cp_sep);

    let assets_index_name = ctx
        .version_json
        .assets
        .as_deref()
        .or_else(|| ctx.version_json.asset_index.as_ref().map(|a| a.id.as_str()))
        .unwrap_or("legacy");

    let game_assets_str = dunce::simplified(ctx.virtual_assets_dir.unwrap_or(ctx.assets_root))
        .to_string_lossy()
        .to_string();

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", ctx.player_name.to_string());
    vars.insert("version_name", ctx.version_json.id.clone());
    vars.insert(
        "game_directory",
        dunce::simplified(ctx.game_dir)
            .to_string_lossy()
            .to_string(),
    );
    vars.insert(
        "assets_root",
        dunce::simplified(ctx.assets_root)
            .to_string_lossy()
            .to_string(),
    );
    vars.insert("assets_index_name", assets_index_name.to_string());
    vars.insert("auth_uuid", ctx.player_uuid.to_string());
    vars.insert("auth_access_token", ctx.access_token.to_string());
    vars.insert(
        "auth_session",
        format!("token:{}:{}", ctx.access_token, ctx.player_uuid),
    );
    vars.insert("user_type", ctx.user_type.to_string());
    vars.insert(
        "version_type",
        ctx.version_json
            .version_type
            .clone()
            .unwrap_or_else(|| "release".to_string()),
    );
    vars.insert("game_assets", game_assets_str);
    vars.insert("user_properties", "{}".to_string());
    vars.insert("clientid", String::new());
    vars.insert("auth_xuid", String::new());
    vars.insert(
        "natives_directory",
        dunce::simplified(ctx.natives_dir)
            .to_string_lossy()
            .to_string(),
    );
    vars.insert("launcher_name", APP_NAME.to_string());
    vars.insert("launcher_version", env!("CARGO_PKG_VERSION").to_string());
    let file_sep = if cfg!(target_os = "windows") {
        "\\"
    } else {
        "/"
    };
    let lib_dir_str = dunce::simplified(ctx.libraries_dir)
        .to_string_lossy()
        .to_string();
    vars.insert("classpath", classpath_joined.clone());
    vars.insert("classpath_separator", cp_sep.to_string());
    vars.insert("file_separator", file_sep.to_string());
    vars.insert("library_directory", lib_dir_str.clone());
    vars.insert("libraries_directory", lib_dir_str);
    vars.insert("primary_jar_name", ctx.client_jar_filename.to_string());

    let extra_tokens = ctx
        .extra_jvm_args
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(split_args_quote_aware)
        .unwrap_or_default();
    let user_explicitly_selected_gc = extra_tokens.iter().any(|tok| {
        let lower = tok.to_ascii_lowercase();
        lower.starts_with("-xx:+use") && lower.ends_with("gc")
    });

    let tuned = generate_tuned_jvm_args_with_vendor(
        ctx.java.major_version,
        ctx.java.arch,
        ctx.max_memory_mb,
        ctx.total_ram_mb,
        ctx.gc_preset,
        ctx.java.vendor.as_deref(),
    );
    let suppress_auto_g1 = user_explicitly_selected_gc
        && (ctx.gc_preset.trim().is_empty() || ctx.gc_preset.eq_ignore_ascii_case("auto"));

    let mut jvm_args = Vec::with_capacity(tuned.len() + 16);
    let mut deferred_security_flags = Vec::new();
    for flag in tuned {
        let lower = flag.to_ascii_lowercase();
        if suppress_auto_g1
            && (lower == "-xx:+useg1gc"
                || lower.starts_with("-xx:g1")
                || lower.starts_with("-xx:maxgcpausemillis=")
                || lower.starts_with("-xx:initiatingheapoccupancypercent="))
        {
            continue;
        }
        if lower.starts_with("-dlog4j") || lower.starts_with("-dcom.sun.jndi.") {
            deferred_security_flags.push(flag);
        } else {
            jvm_args.push(flag);
        }
    }
    if !extra_tokens.is_empty() {
        jvm_args.extend(extra_tokens);
    }
    for flag in deferred_security_flags {
        if !jvm_args.contains(&flag) {
            jvm_args.push(flag);
        }
    }
    for arg in ctx.extra_component_jvm_args {
        let expanded = expand_placeholders(arg, &vars);
        if let Some(existing_idx) = jvm_args.iter().position(|x| x == &expanded) {
            jvm_args.remove(existing_idx);
        }
        jvm_args.push(expanded);
    }
    jvm_args.extend(ctx.authlib_jvm_args.iter().cloned());

    let has_modern_jvm_args = ctx
        .version_json
        .arguments
        .as_ref()
        .is_some_and(|a| !a.jvm.is_empty());

    if has_modern_jvm_args {
        if let Some(args) = &ctx.version_json.arguments {
            for entry in &args.jvm {
                for raw_tok in eval_argument_entry(entry, runtime_ctx, &active_features) {
                    jvm_args.push(expand_placeholders(&raw_tok, &vars));
                }
            }
        }
        let has_lib_path = jvm_args
            .iter()
            .any(|a| a.starts_with("-Djava.library.path="));
        if !has_lib_path {
            jvm_args.push(format!(
                "-Djava.library.path={}",
                dunce::simplified(ctx.natives_dir).display()
            ));
        }
        let has_cp = jvm_args.iter().any(|a| a == "-cp" || a == "-classpath");
        if !has_cp {
            jvm_args.push("-cp".to_string());
            jvm_args.push(classpath_joined);
        }
    } else {
        jvm_args.push(format!(
            "-Djava.library.path={}",
            dunce::simplified(ctx.natives_dir).display()
        ));
        jvm_args.push(format!("-Dminecraft.launcher.brand={APP_NAME}"));
        jvm_args.push(format!(
            "-Dminecraft.launcher.version={}",
            env!("CARGO_PKG_VERSION")
        ));
        jvm_args.push("-cp".to_string());
        jvm_args.push(classpath_joined);
    }

    #[cfg(target_os = "macos")]
    if !jvm_args.iter().any(|a| a == "-XstartOnFirstThread") {
        jvm_args.insert(0, "-XstartOnFirstThread".to_string());
    }

    let mut raw_game_tokens = Vec::new();
    if let Some(legacy) = &ctx.version_json.minecraft_arguments
        && !legacy.trim().is_empty()
    {
        raw_game_tokens.extend(split_args_quote_aware(legacy));
    }
    if let Some(args) = &ctx.version_json.arguments
        && !args.game.is_empty()
    {
        for entry in &args.game {
            raw_game_tokens.extend(eval_argument_entry(entry, runtime_ctx, &active_features));
        }
    }

    let mut game_args = Vec::with_capacity(raw_game_tokens.len());
    let mut idx = 0;
    while idx < raw_game_tokens.len() {
        let expanded = expand_placeholders(&raw_game_tokens[idx], &vars);
        if expanded == "--accessToken"
            && idx + 1 < raw_game_tokens.len()
            && let Some(argfile_flag) = ctx.token_argfile_cli
        {
            game_args.push(argfile_flag.to_string());
            idx += 2;
            continue;
        }
        game_args.push(expanded);
        idx += 1;
    }

    // Optional direct-connect server / singleplayer world routing:
    // MC 1.20+ / 23w14a+ (supports QuickPlay) -> `--quickPlayMultiplayer host:port` / `--quickPlaySingleplayer world`
    // MC <= 1.19.4 -> `--server host --port port`
    if let Some(target) = ctx.target_override {
        let supports_quick_play = version_supports_quick_play(ctx.version_json);
        if let Some((norm_host, embedded_port)) = target
            .server_host
            .as_deref()
            .and_then(normalize_server_address)
        {
            let port = target
                .server_port
                .filter(|&p| p > 0)
                .or(embedded_port)
                .unwrap_or(25565);
            if supports_quick_play {
                game_args.push("--quickPlayMultiplayer".to_string());
                game_args.push(format!("{norm_host}:{port}"));
            } else {
                let legacy_host = norm_host
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(&norm_host);
                game_args.push("--server".to_string());
                game_args.push(legacy_host.to_string());
                game_args.push("--port".to_string());
                game_args.push(port.to_string());
            }
        } else if let Some(world) =
            target
                .singleplayer_world
                .as_deref()
                .map(str::trim)
                .filter(|s| {
                    !s.is_empty()
                        && *s != "."
                        && *s != ".."
                        && !s.contains(['/', '\\', ':', '\0'])
                        && !s.chars().any(char::is_control)
                })
            && supports_quick_play
        {
            game_args.push("--quickPlaySingleplayer".to_string());
            game_args.push(world.to_string());
        }
    }

    BuiltLaunchCommand {
        jvm_args,
        main_class: ctx.version_json.main_class.clone(),
        game_args,
    }
}

fn version_supports_quick_play(vj: &VersionJson) -> bool {
    if let Some(args) = &vj.arguments {
        let has_qp = args.game.iter().any(|entry| match entry {
            ArgumentEntry::Simple(s) => s.starts_with("--quickPlay"),
            ArgumentEntry::Conditional { value, .. } => value
                .as_slice_owned()
                .iter()
                .any(|s| s.starts_with("--quickPlay")),
        });
        if has_qp {
            return true;
        }
    }
    let id = vj.id.trim();
    // Snapshot format `<YY>w<WW><a..z>` (QuickPlay introduced in `23w14a`)
    let lower = id.to_ascii_lowercase();
    if let Some((yy_str, rest)) = lower.split_once('w')
        && yy_str.len() == 2
        && let Ok(yy) = yy_str.parse::<u32>()
    {
        let ww_digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(ww) = ww_digits.parse::<u32>() {
            return yy > 23 || (yy == 23 && ww >= 14);
        }
    }
    let parts: Vec<u32> = id
        .split(['.', '-', '+'])
        .take(2)
        .filter_map(|p| p.parse::<u32>().ok())
        .collect();
    match parts.as_slice() {
        [major, minor] => *major >= 26 || (*major == 1 && *minor >= 20),
        [major] => *major >= 26,
        _ => false,
    }
}

fn eval_argument_entry(
    entry: &ArgumentEntry,
    ctx: RuntimeContext,
    features: &HashMap<String, bool>,
) -> Vec<String> {
    match entry {
        ArgumentEntry::Simple(s) => vec![s.clone()],
        ArgumentEntry::Conditional { rules, value } => {
            if evaluate_rules(Some(rules), ctx, features) {
                value.as_slice_owned()
            } else {
                Vec::new()
            }
        }
    }
}

fn expand_placeholders(input: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = input.to_string();
    for (k, v) in vars {
        let needle = format!("${{{k}}}");
        if out.contains(&needle) {
            out = out.replace(&needle, v);
        }
    }
    out
}

/// Prism-style quote-aware tokenizer that preserves Windows backslashes outside quotes
/// (never eating `C:\Users\...` like POSIX `shlex`).
pub fn split_args_quote_aware(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match in_quote {
            Some(q) => {
                if c == '\\'
                    && let Some(&next) = chars.peek()
                    && (next == q || next == '\\')
                {
                    current.push(chars.next().unwrap());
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
                    in_quote = Some(c);
                } else {
                    current.push(c);
                }
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_windows_backslashes_and_internal_spaces_in_arguments() {
        let tokens = split_args_quote_aware(r#"-Dos.name="Windows 10" -Dpath=C:\Users\张三\mc"#);
        assert_eq!(
            tokens,
            vec!["-Dos.name=Windows 10", r"-Dpath=C:\Users\张三\mc"]
        );
    }

    #[test]
    fn legacy_minecraft_arguments_preserved_when_custom_game_args_appended() {
        use core_installer::VersionArguments;
        use core_java::JavaArch;

        let vj = VersionJson {
            id: "1.12.2".to_string(),
            inherits_from: None,
            main_class: "net.minecraft.client.main.Main".to_string(),
            assets: Some("1.12".to_string()),
            asset_index: None,
            downloads: None,
            java_version: None,
            libraries: Vec::new(),
            minecraft_arguments: Some(
                "--username ${auth_player_name} --version ${version_name} --gameDir ${game_directory} --accessToken ${auth_access_token}"
                    .to_string(),
            ),
            arguments: Some(VersionArguments {
                game: vec![
                    ArgumentEntry::Simple("--width".to_string()),
                    ArgumentEntry::Simple("1280".to_string()),
                ],
                jvm: Vec::new(),
            }),
            logging: None,
            version_type: Some("release".to_string()),
        };

        let java = JavaRuntimeInfo {
            executable_path: "java".to_string(),
            javaw_path: "javaw".to_string(),
            java_version: "1.8.0_412".to_string(),
            major_version: 8,
            arch: JavaArch::X86_64,
            vendor: None,
            is_managed: true,
        };

        let built = build_launch_command(&LaunchArgContext {
            version_json: &vj,
            java: &java,
            game_dir: Path::new("D:/mc"),
            natives_dir: Path::new("D:/natives"),
            assets_root: Path::new("D:/assets"),
            virtual_assets_dir: None,
            libraries_dir: Path::new("D:/libs"),
            client_jar_filename: "1.12.2.jar",
            classpath_jars: &[],
            player_name: "Steve",
            player_uuid: "00000000000000000000000000000000",
            access_token: "tok123",
            user_type: "legacy",
            max_memory_mb: 2048,
            total_ram_mb: 16384,
            gc_preset: "g1gc",
            extra_jvm_args: None,
            extra_component_jvm_args: &[],
            authlib_jvm_args: &[],
            token_argfile_cli: None,
            target_override: None,
        });

        assert!(built.game_args.contains(&"--username".to_string()));
        assert!(built.game_args.contains(&"Steve".to_string()));
        assert!(built.game_args.contains(&"--accessToken".to_string()));
        assert!(built.game_args.contains(&"--width".to_string()));
        assert!(built.game_args.contains(&"1280".to_string()));
    }

    #[test]
    fn component_security_jvm_flags_win_last_flag_precedence_over_extra_jvm_args() {
        use core_java::JavaArch;

        let vj = VersionJson {
            id: "1.12.2".to_string(),
            inherits_from: None,
            main_class: "net.minecraft.client.main.Main".to_string(),
            assets: Some("1.12".to_string()),
            asset_index: None,
            downloads: None,
            java_version: None,
            libraries: Vec::new(),
            minecraft_arguments: Some("--username ${auth_player_name}".to_string()),
            arguments: None,
            logging: None,
            version_type: Some("release".to_string()),
        };
        let java = JavaRuntimeInfo {
            executable_path: "java".to_string(),
            javaw_path: "javaw".to_string(),
            java_version: "1.8.0_412".to_string(),
            major_version: 8,
            arch: JavaArch::X86_64,
            vendor: None,
            is_managed: true,
        };
        let defenses = vec!["-Dlog4j2.formatMsgNoLookups=true".to_string()];

        let built = build_launch_command(&LaunchArgContext {
            version_json: &vj,
            java: &java,
            game_dir: Path::new("D:/mc"),
            natives_dir: Path::new("D:/natives"),
            assets_root: Path::new("D:/assets"),
            virtual_assets_dir: None,
            libraries_dir: Path::new("D:/libs"),
            client_jar_filename: "1.12.2.jar",
            classpath_jars: &[],
            player_name: "Steve",
            player_uuid: "00000000000000000000000000000000",
            access_token: "tok123",
            user_type: "legacy",
            max_memory_mb: 2048,
            total_ram_mb: 16384,
            gc_preset: "g1gc",
            extra_jvm_args: Some(
                "-Dlog4j2.formatMsgNoLookups=false -XX:+UnlockExperimentalVMOptions",
            ),
            extra_component_jvm_args: &defenses,
            authlib_jvm_args: &[],
            token_argfile_cli: None,
            target_override: None,
        });

        let user_pos = built
            .jvm_args
            .iter()
            .position(|a| a == "-Dlog4j2.formatMsgNoLookups=false")
            .expect("user flag present");
        let defense_pos = built
            .jvm_args
            .iter()
            .position(|a| a == "-Dlog4j2.formatMsgNoLookups=true")
            .expect("defense flag present");
        assert!(
            defense_pos > user_pos,
            "component security flags MUST come after user/modpack extra_jvm_args for JVM last-flag precedence"
        );
    }
}
