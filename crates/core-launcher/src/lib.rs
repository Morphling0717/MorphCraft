//! `core-launcher`: Game process lifecycle, isolated natives extraction, 5-generation `options.txt`,
//! Java 9+ pure-ASCII `@argfile` token isolation, Log4j2 XML + UTF-8/GB18030 log engine,
//! 5-layer zero-leak privacy redactor & `mclo.gs` uploader, 8-domain 42-cluster crash analyzer &
//! 16-variant `FixAction` self-healing engine, 4-stage zero-injection hooks, zero-hook IME guard,
//! cross-platform desktop shortcuts, and cross-restart `running_processes` reconciliation.

#![warn(clippy::large_futures)]

pub mod argfile;
pub mod args;
pub mod crash_analyzer;
pub mod hooks;
pub mod ime_guard;
pub mod log_engine;
pub mod log_stream;
pub mod natives;
pub mod options_lang;
pub mod process_tracker;
pub mod shortcuts;

pub use argfile::{SecretArgFileGuard, sweep_orphaned_argfiles};
pub use args::{
    BuiltLaunchCommand, LaunchArgContext, LaunchTargetOverride, build_launch_command,
    normalize_server_address, split_args_quote_aware,
};
pub use crash_analyzer::{
    CrashAnalyzerEngine,
    collector::{
        DualZoneProcessBuffer, ForensicBundle, collect_forensic_bundle, decode_hybrid_utf8_gb18030,
        format_exit_code_hex, is_fresh_from_current_run, locate_fresh_hs_err,
        read_log_bounded_safe,
    },
    fixer::{
        execute_fix_action, execute_fix_action_with_context, is_zero_or_null_corrupted_file,
        reset_corrupted_configs_safely, restore_world_level_dat_from_old,
        validate_single_mod_rel_path,
    },
    has_valid_gzip_stream,
    types::{
        AlternativeFixOption, CrashDiagnosisReport, CrashDomain, DiagnosedIssue,
        FilenameRenamePair, FixAction, FixExecutionResultDto, MissingModRequirement,
        SuspectModFile,
    },
};
pub use hooks::{
    HookEnvContext, build_clean_launch_env, expand_vars_in_token, prepare_hook_argv,
    run_lifecycle_hook_checked, split_hook_command,
};
pub use ime_guard::{
    ImeSessionGuard, InputGuardStatusDto, detect_instance_ingame_ime_mod, get_input_guard_status,
    is_five_shift_sticky_keys_hotkey_enabled, set_five_shift_sticky_keys_hotkey,
    watch_and_bind_game_window,
};
pub use log_engine::{
    DiagnosticExportDto, HistoricalLogFileDto, MclogsUploadResultDto, ParsedLogEvent,
    RedactionContext, RedactionPreviewDto, RedactionResult, RedactionSummaryDto, StreamLogParser,
    export_diagnostic_bundle_zip, is_potential_log4j_start, list_instance_log_files,
    read_instance_historical_log, redact_log_five_layers, truncate_log_for_mclogs,
    upload_to_mclogs,
};
pub use log_stream::{
    GameLogBatch, GameLogLine, LogLevel, LogStreamKind, MAX_LOG_LINE_BYTES, classify_log_level,
    decode_resilient_line, redact_sensitive_text,
};
pub use natives::{
    FORCE_ASCII_NATIVES_MARKER, cleanup_stale_natives_dirs, extract_natives_isolated,
    prepare_natives_cached,
};
pub use options_lang::{desired_lang_code, ensure_default_chinese_options};
pub use process_tracker::{GameProcessManager, RunningInstanceInfo, resolve_game_dir};
pub use shortcuts::{
    CreatedShortcutDto, cleanup_registered_shortcuts, cleanup_registered_shortcuts_in_dir,
    create_desktop_shortcut, escape_freedesktop_exec_arg, quote_posix_shell_arg,
    quote_windows_argv,
};
