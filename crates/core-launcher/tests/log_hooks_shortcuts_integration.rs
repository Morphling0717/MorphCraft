// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::fs;
use std::path::Path;

use core_installer::VersionJson;
use core_java::{JavaArch, JavaRuntimeInfo};
use core_launcher::{
    HookEnvContext, LaunchArgContext, LaunchTargetOverride, LogLevel, LogStreamKind,
    RedactionContext, StreamLogParser, build_clean_launch_env, build_launch_command,
    cleanup_registered_shortcuts_in_dir, escape_freedesktop_exec_arg, is_potential_log4j_start,
    normalize_server_address, prepare_hook_argv, quote_posix_shell_arg, quote_windows_argv,
    redact_log_five_layers, redact_sensitive_text, split_hook_command, truncate_log_for_mclogs,
};

#[test]
fn log4j2_xml_throwable_and_emoticon_immunity_plus_five_layer_redaction() {
    assert_eq!(is_potential_log4j_start("Player said <3 >w< hello!"), None);
    assert_eq!(
        is_potential_log4j_start(r#"<log4j:Event logger="net.minecraft" level="ERROR">"#),
        Some(0)
    );

    let mut parser = StreamLogParser::new(LogStreamKind::Stdout);
    let events1 = parser.push_line(
        r#"<log4j:Event logger="net.minecraft.client.Minecraft" timestamp="1700000000000" level="ERROR" thread="Render thread">"#,
    );
    assert!(events1.is_empty());
    let events2 =
        parser.push_line("<log4j:Message><![CDATA[Render loop failed!]]></log4j:Message>");
    assert!(events2.is_empty());
    let events3 = parser.push_line(
        "<log4j:Throwable><![CDATA[java.lang.NullPointerException: boom\n\tat com.example.Mod.tick(Mod.java:42)]]></log4j:Throwable></log4j:Event>",
    );
    assert!(events3.len() >= 3);
    assert_eq!(events3[0].level, LogLevel::Error);
    assert!(events3[0].text.contains("Render loop failed!"));
    assert!(
        events3
            .iter()
            .any(|e| e.text.contains("NullPointerException: boom"))
    );
    assert!(events3.iter().any(|e| e.text.contains("Mod.java:42")));

    let raw = concat!(
        "[01:47:44] [main/INFO]: Loading Minecraft 1.20.1 with Fabric Loader 0.20.1\n",
        "Launching with --accessToken eyJhbGciOiJIUzI1NiJ9.supersecret.sig12345\n",
        r#"User path: C:\Users\ZhangSan\AppData\Roaming\.minecraft and D:\Users\Alice\mods\create-1.20.1.4.jar"#,
        "\n",
        "Proxy: http://admin:myS3cretPass@proxy.corp.local:8080\n",
        "Connecting to 203.0.113.42:25565 and [2001:db8::42]:25565 (local 127.0.0.1:25565 / [::1]:25565 ok)\n",
        "Host: WORKSTATION-99 and lowercase workstation-99\n",
    );
    let ctx = RedactionContext {
        active_tokens: vec!["eyJhbGciOiJIUzI1NiJ9.supersecret.sig12345".to_string()],
        user_home_dir: Some(std::path::PathBuf::from(r"C:\Users\ZhangSan")),
        hostname: Some("WORKSTATION-99".to_string()),
        keep_server_ips: false,
    };
    let red = redact_log_five_layers(raw, &ctx);
    assert!(red.sanitized_text.contains("[01:47:44]"));
    assert!(!red.sanitized_text.contains("2001:db8::42"));
    assert!(red.sanitized_text.contains("[::1]:25565"));
    assert!(!red.sanitized_text.contains("supersecret"));
    assert!(!red.sanitized_text.contains("ZhangSan"));
    assert!(!red.sanitized_text.contains("Alice"));
    assert!(!red.sanitized_text.contains("myS3cretPass"));
    assert!(!red.sanitized_text.contains("203.0.113.42"));
    assert!(!red.sanitized_text.contains("WORKSTATION-99"));
    assert!(
        !red.sanitized_text.contains("workstation-99"),
        "hostname redaction MUST be case-insensitive!"
    );
    assert!(red.sanitized_text.contains("create-1.20.1.4.jar"));
    assert!(red.sanitized_text.contains("127.0.0.1:25565"));
    assert!(red.summary.total_redactions >= 5);

    let mut big = String::new();
    big.push_str("HEAD_LINE_ZERO\n");
    for i in 1..29_999 {
        big.push_str(&format!("middle log line {i}\n"));
    }
    big.push_str("TAIL_CRASH_LINE_LAST\n");
    let (compacted, was_truncated) = truncate_log_for_mclogs(&big);
    assert!(was_truncated);
    assert!(compacted.contains("HEAD_LINE_ZERO"));
    assert!(compacted.contains("TAIL_CRASH_LINE_LAST"));
    assert!(compacted.lines().count() <= 25_000);
}

#[test]
fn five_layer_redactor_handles_cjk_adjacent_room_codes_compact_codes_network_secret_and_home_boundaries()
 {
    let raw = concat!(
        r#"{"accessToken":"camelSecretTok999","clientToken":"clientSecretTok888","networkSecret":"etJsonSecret555"}"#,
        "\n",
        "Legacy --session token:legacyTok777:deadbeef\n",
        "Bare JWT中文包裹eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3OCJ9.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c请勿泄露\n",
        "房间码U/YNZE-U61D-2206-HXRG快来玩 | 紧凑码U／YNZEU61D2206HXRG和U/YNZE_U61D_2206_HXRG\n",
        "Connecting to 2408:8207:1920::42\n",
        "Short prefix home: C:/Users/Jo/Desktop vs sibling C:/Users/John/mods\n",
        "Host: asus runs pegasus modpack\n",
    );
    let ctx = RedactionContext {
        active_tokens: Vec::new(),
        user_home_dir: Some(std::path::PathBuf::from(r"C:\Users\Jo")),
        hostname: Some("ASUS".to_string()),
        keep_server_ips: false,
    };
    let red = redact_log_five_layers(raw, &ctx);

    assert!(!red.sanitized_text.contains("camelSecretTok999"));
    assert!(!red.sanitized_text.contains("clientSecretTok888"));
    assert!(!red.sanitized_text.contains("etJsonSecret555"));
    assert!(!red.sanitized_text.contains("legacyTok777"));
    assert!(
        !red.sanitized_text
            .contains("SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c")
    );
    assert!(
        !red.sanitized_text.contains("YNZE"),
        "CJK-adjacent, compact, and underscore P2P room codes MUST all be redacted: {}",
        red.sanitized_text
    );
    assert!(!red.sanitized_text.contains("2408:8207:1920::42"));
    assert!(red.sanitized_text.contains("<USER_HOME>/Desktop"));
    assert!(
        !red.sanitized_text.contains("<USER_HOME>hn"),
        "C:/Users/Jo MUST NOT partially tear C:/Users/John: {}",
        red.sanitized_text
    );
    assert!(red.sanitized_text.contains("Host: <HOSTNAME>"));
    assert!(red.sanitized_text.contains("pegasus"));

    // Live stream redactor also scrubs CJK-adjacent room codes and JSON network secrets
    let live = redact_sensitive_text(
        r#"聊天: 房间码U/YNZE-U61D-2206-HXRG快来玩 {"networkSecret":"topSecret123"}"#.to_string(),
        &[],
    );
    assert!(!live.contains("YNZE"));
    assert!(!live.contains("topSecret123"));
}

#[test]
fn hooks_shortcuts_and_quickplay_ipv6_launch_args_work_across_mc_generations() {
    let tokens =
        split_hook_command(r#""C:\Program Files\My Tool\sync.exe" --dir "$INST_MC_DIR" -v"#)
            .expect("split");
    assert_eq!(
        tokens,
        vec![
            r"C:\Program Files\My Tool\sync.exe",
            "--dir",
            "$INST_MC_DIR",
            "-v"
        ]
    );

    let dir = tempfile::tempdir().unwrap();
    let evil_name = "My Pack & calc.exe";
    let hctx = HookEnvContext {
        instance_id: "inst-evil",
        instance_name: evil_name,
        instance_root: dir.path(),
        game_dir: &dir.path().join(".minecraft"),
        java_executable: Some(r"C:\Java\bin\javaw.exe"),
        java_args_joined: Some("-Xmx4G"),
        exit_code: Some(1),
        exit_reason: Some("crashed"),
    };
    let (clean_env, var_map) = build_clean_launch_env(&hctx);
    assert!(!clean_env.contains_key("_JAVA_OPTIONS"));
    assert!(!clean_env.contains_key("JAVA_TOOL_OPTIONS"));
    assert_eq!(
        var_map.get("INST_EXIT_REASON").map(String::as_str),
        Some("crashed")
    );

    let full_argv = prepare_hook_argv(
        r#"notify.exe --name "$INST_NAME" --code $INST_EXIT_CODE"#,
        &var_map,
    )
    .unwrap();
    assert_eq!(
        full_argv,
        vec!["notify.exe", "--name", "My Pack & calc.exe", "--code", "1"]
    );

    // Server address normalization: Chinese colon, case-insensitive HTTP(S), bare IPv6, invalid port
    assert_eq!(
        normalize_server_address("mc.hypixel.net：25565"),
        Some(("mc.hypixel.net".to_string(), Some(25565)))
    );
    assert_eq!(
        normalize_server_address("HTTPS://play.example.cn/"),
        Some(("play.example.cn".to_string(), None))
    );
    assert_eq!(
        normalize_server_address("2001:db8::1"),
        Some(("[2001:db8::1]".to_string(), None))
    );
    assert_eq!(
        normalize_server_address("[::1]:51234"),
        Some(("[::1]".to_string(), Some(51234)))
    );
    assert_eq!(normalize_server_address("example.com:0"), None);
    assert_eq!(normalize_server_address("example.com:99999"), None);

    // QuickPlay on `23w14a` snapshot + bare IPv6 bracketing in `build_launch_command`
    let snap_vj = VersionJson {
        id: "23w14a".to_string(),
        inherits_from: None,
        main_class: "net.minecraft.client.main.Main".to_string(),
        assets: Some("5".to_string()),
        asset_index: None,
        downloads: None,
        java_version: None,
        libraries: Vec::new(),
        minecraft_arguments: None,
        arguments: None,
        logging: None,
        version_type: Some("snapshot".to_string()),
    };
    let java = JavaRuntimeInfo {
        executable_path: "java".to_string(),
        javaw_path: "javaw".to_string(),
        java_version: "21.0.4".to_string(),
        major_version: 21,
        arch: JavaArch::X86_64,
        vendor: None,
        is_managed: true,
    };
    let built_qp = build_launch_command(&LaunchArgContext {
        version_json: &snap_vj,
        java: &java,
        game_dir: Path::new("D:/mc"),
        natives_dir: Path::new("D:/natives"),
        assets_root: Path::new("D:/assets"),
        virtual_assets_dir: None,
        libraries_dir: Path::new("D:/libs"),
        client_jar_filename: "23w14a.jar",
        classpath_jars: &[],
        player_name: "Steve",
        player_uuid: "00000000000000000000000000000000",
        access_token: "tok123",
        user_type: "msa",
        max_memory_mb: 4096,
        total_ram_mb: 16384,
        gc_preset: "g1gc",
        extra_jvm_args: None,
        extra_component_jvm_args: &[],
        authlib_jvm_args: &[],
        token_argfile_cli: None,
        target_override: Some(&LaunchTargetOverride {
            server_host: Some("2001:db8::9".to_string()),
            server_port: Some(25565),
            singleplayer_world: None,
        }),
    });
    assert!(
        built_qp
            .game_args
            .windows(2)
            .any(|w| w == ["--quickPlayMultiplayer", "[2001:db8::9]:25565"]),
        "23w14a + bare IPv6 MUST emit bracketed --quickPlayMultiplayer [2001:db8::9]:25565: {:?}",
        built_qp.game_args
    );

    // Shortcuts escaping & desktop cleanup fence
    let quoted = quote_windows_argv(&[r"C:\Games\My Pack\".to_string(), "--launch".to_string()]);
    assert_eq!(quoted, r#""C:\Games\My Pack\\" --launch"#);
    assert_eq!(
        quote_posix_shell_arg("My'$(calc)`id`World"),
        r#"'My'\''$(calc)`id`World'"#
    );
    let escaped = escape_freedesktop_exec_arg("World %u\nExec=evil \"$HOME\"");
    assert!(!escaped.contains('\n'));
    assert!(escaped.contains("%%u"));
    assert!(escaped.contains(r#"\$HOME"#));

    let desktop = dir.path().join("Desktop");
    let outside = dir.path().join("OtherDir");
    fs::create_dir_all(&desktop).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let good_lnk = desktop.join("MyPack.lnk");
    let outside_lnk = outside.join("Precious.lnk");
    fs::write(&good_lnk, b"lnk").unwrap();
    fs::write(&outside_lnk, b"precious").unwrap();
    let json = serde_json::to_string(&vec![
        good_lnk.display().to_string(),
        outside_lnk.display().to_string(),
    ])
    .unwrap();
    let removed = cleanup_registered_shortcuts_in_dir(Some(&json), &desktop);
    assert_eq!(removed, 1);
    assert!(!good_lnk.exists());
    assert!(outside_lnk.exists());
}
