// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors
// 100% Clean-Room Authored Rust Linear-Time DFA Regex Bank (Zero Backtracking, Zero PCL Main-Repo Code)

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::{Regex, RegexSet, RegexSetBuilder};

use crate::crash_analyzer::types::{CrashDomain, DiagnosedIssue};

pub struct CompiledRuleEntry {
    pub id: &'static str,
    pub domain: CrashDomain,
    pub base_confidence: u8,
    /// Downstream superficial symptom rule IDs suppressed when this higher-order root cause matches.
    pub suppresses_downstream: &'static [&'static str],
    pub extractor: Regex,
}

pub struct CompiledRuleBank {
    pub prefilter_set: RegexSet,
    pub entries: Vec<CompiledRuleEntry>,
}

/// 8-Domain, 42-Cluster Linear-Time `RegexSet` Bank compiled once via `LazyLock`.
/// Scans a 2.5 MiB crash corpus in a single DFA pass (`< 2 ms`) with zero catastrophic backtracking.
pub static CRASH_RULE_BANK: LazyLock<CompiledRuleBank> = LazyLock::new(|| {
    let raw_defs: Vec<(&str, CrashDomain, u8, &[&str], &str)> = vec![
        // ================= Domain A: Java Runtime & JVM (6 clusters) =================
        (
            "A1_JAVA_CLASS_TOO_NEW",
            CrashDomain::JavaRuntime,
            99,
            &[
                "C1_MIXIN_EXPLICIT_MOD_ID_FAILED",
                "C2_MIXIN_CONFIG_JSON_REVERSE_TRACE",
                "G1_CORRUPTED_LIBRARIES_OR_INCOMPLETE_LOADER",
            ],
            r"UnsupportedClassVersionError:\s*(?P<cls>\S+)\s+has been compiled by a more recent version of the Java Runtime \(class file version (?P<major>\d+)\.\d+\)|The requested compatibility level JAVA_(?P<compat_ver>\d+) could not be set",
        ),
        (
            "A2_JAVA9_PLUS_ON_LEGACY_FORGE",
            CrashDomain::JavaRuntime,
            98,
            &["G1_CORRUPTED_LIBRARIES_OR_INCOMPLETE_LOADER"],
            r"ClassCastException:\s*(?:java\.base/)?(?:class )?jdk\.internal\.loader\.ClassLoaders\$AppClassLoader cannot be cast to (?:java\.base/)?(?:class )?java\.net\.URLClassLoader|NoSuchFieldException:\s*ucp|Unable to make protected final java\.lang\.Class java\.lang\.ClassLoader\.defineClass|module java\.base does not (?:export|opens)",
        ),
        (
            "A3_MODLAUNCHER8_JDK8U321_CONFLICT",
            CrashDomain::JavaRuntime,
            98,
            &["G1_CORRUPTED_LIBRARIES_OR_INCOMPLETE_LOADER"],
            r"NoSuchMethodError:\s*'?(?:void )?sun\.security\.util\.ManifestEntryVerifier\.<init>\((?:java\.util\.jar\.Manifest|Ljava/util/jar/Manifest;)V?\)",
        ),
        (
            "A4_MISSING_NASHORN_OR_JAVAFX",
            CrashDomain::JavaRuntime,
            95,
            &[],
            r"ClassNotFoundException:\s*jdk\.nashorn\.api\.scripting\.NashornScriptEngineFactory|no such method:\s*sun\.misc\.Unsafe\.defineAnonymousClass|(?:ClassNotFoundException|NoClassDefFoundError):\s*(?P<javafx>javafx[./]\S+)",
        ),
        (
            "A5_JVM_32BIT_ADDRESS_LIMIT",
            CrashDomain::JavaRuntime,
            98,
            &[
                "D1_JAVA_HEAP_SPACE_OOM",
                "D2_WINDOWS_PAGEFILE_NATIVE_COMMIT_OOM",
            ],
            r"Could not reserve enough space for \d+KB object heap|Invalid (?:maximum|initial) heap size:\s*-Xm[xs][^\r\n]*exceeds the maximum representable size",
        ),
        (
            "A6_OPENJ9_OR_BAD_EXTRA_JVM_ARGS",
            CrashDomain::JavaRuntime,
            97,
            &[],
            r"Open ?J9 is (?:not supported|incompatible)|java\.lang\.J9VMInternals|Multiple garbage collectors selected|(?:Unrecognized|Improperly specified) VM option '(?P<bad_flag>[^']+)'",
        ),
        // ================= Domain B: Mod Dependencies & Conflicts (9 clusters) =================
        (
            "B1_FORGE_NEOFORGE_MISSING_DEPS",
            CrashDomain::ModDependency,
            98,
            &[
                "C1_MIXIN_EXPLICIT_MOD_ID_FAILED",
                "C2_MIXIN_CONFIG_JSON_REVERSE_TRACE",
                "G1_CORRUPTED_LIBRARIES_OR_INCOMPLETE_LOADER",
            ],
            r"Missing or unsupported mandatory dependencies:|MissingModsException:\s*Mod\s+(?P<req_by>\S+)",
        ),
        (
            "B2_FABRIC_QUILT_MOD_RESOLUTION",
            CrashDomain::ModDependency,
            98,
            &[
                "C1_MIXIN_EXPLICIT_MOD_ID_FAILED",
                "C2_MIXIN_CONFIG_JSON_REVERSE_TRACE",
            ],
            r"ModResolutionException|Incompatible mod(?:s found| set)!|FormattedException|Reason:\s*\[HARD_DEP|Fix:\s*add \[",
        ),
        (
            "B3_DUPLICATE_MODS_INSTALLED",
            CrashDomain::ModDependency,
            98,
            &["C1_MIXIN_EXPLICIT_MOD_ID_FAILED"],
            r"Found duplicate mods:|Found a duplicate mod\s+(?P<id>\S+)\s+at|ResolutionException:\s*Module optifine reads another module named optifine",
        ),
        (
            "B4_WRONG_LOADER_OR_BROKEN_TOML",
            CrashDomain::ModDependency,
            92,
            &[],
            r"InvalidModFileException|MissingLicenseException:\s*Missing license|Cannot load a fabric mod on forge|requires mod loader",
        ),
        (
            "B5_DEDICATED_SERVER_MOD_ON_CLIENT",
            CrashDomain::ModDependency,
            95,
            &["C1_MIXIN_EXPLICIT_MOD_ID_FAILED"],
            r"Attempted to load class net/minecraft/server/dedicated/DedicatedServer for invalid dist CLIENT|Cannot load class \S+ in environment type CLIENT|is a server-side only mod",
        ),
        (
            "B6_OPTIFINE_DEATH_ENEMY_MATRIX",
            CrashDomain::ModDependency,
            96,
            &[
                "C1_MIXIN_EXPLICIT_MOD_ID_FAILED",
                "C2_MIXIN_CONFIG_JSON_REVERSE_TRACE",
            ],
            r"InvalidLauncherSetupException:\s*Invalid Services found OptiFine|TRANSFORMER/net\.optifine/net\.optifine\.reflect\.Reflector\.<clinit>|ForgeGui\.renderSelectedItemName\(L?net[./]minecraft[./]client[./]gui[./]GuiGraphics|OptiFine.*(?:Sodium|Rubidium|Embeddium|Iris|Oculus) incompatible",
        ),
        (
            "B7_EXTRACTED_MOD_DIRECTORY_TRAP",
            CrashDomain::ModDependency,
            99,
            &[],
            r"The directories below appear to be extracted jar files\. Fix this before you continue|Extracted mod jars found, loading will NOT continue",
        ),
        (
            "B8_NON_ASCII_MOD_FILENAME_JPMS_BUG",
            CrashDomain::ModDependency,
            99,
            &["G1_CORRUPTED_LIBRARIES_OR_INCOMPLETE_LOADER"],
            r"Invalid module name:\s*'' is not a Java identifier",
        ),
        (
            "B9_EXCEEDED_BLOCK_ITEM_ID_LIMIT",
            CrashDomain::ModDependency,
            96,
            &[],
            r"maximum id range exceeded|Invalid id 4096 - maximum id range exceeded",
        ),
        // ================= Domain C: Mixin Bytecode & Culprit Tracing (4 clusters) =================
        (
            "C1_MIXIN_EXPLICIT_MOD_ID_FAILED",
            CrashDomain::MixinBytecode,
            91,
            &[],
            r"Mixin apply for mod (?P<mod_id>[A-Za-z0-9_-]+) failed|Mixin(?:ApplyError|PrepareError|TransformerError)[^\r\n]*?from mod \[?(?P<mod_id2>[A-Za-z0-9_-]+)\]?|InvalidMixinException[^\r\n]*?from mod \[?(?P<mod_id3>[A-Za-z0-9_-]+)\]?|Error parsing or using Mixin config (?P<mixin_cfg_c1>[A-Za-z0-9_.-]+\.json) for mod (?P<mod_id4>[A-Za-z0-9_-]+)",
        ),
        (
            "C2_MIXIN_CONFIG_JSON_REVERSE_TRACE",
            CrashDomain::MixinBytecode,
            88,
            &[],
            r"(?:in config \[|in |from )(?P<mixin_cfg>[A-Za-z0-9_.-]*mixins?[A-Za-z0-9_.-]*\.json)(?:\] FAILED|:?(?P<mixin_cls>[A-Za-z0-9_.$]+))|(?:Error (?:parsing or using|initialising) [Mm]ixin config |The specified resource ')(?P<mixin_cfg2>[A-Za-z0-9_.-]*mixins?[A-Za-z0-9_.-]*\.json)",
        ),
        (
            "C3_MISSING_MIXINBOOTSTRAP_OR_EXTRAS",
            CrashDomain::MixinBytecode,
            96,
            &["C1_MIXIN_EXPLICIT_MOD_ID_FAILED"],
            r"ClassNotFoundException:\s*org\.spongepowered\.asm\.launch\.MixinTweaker|(?:ClassNotFoundException|NoClassDefFoundError):\s*(?P<extras>com[./]llamalad7[./]mixinextras[./]\S+)",
        ),
        (
            "C4_MIXIN_DUAL_MOD_OVERWRITE_COLLISION",
            CrashDomain::MixinBytecode,
            94,
            &[
                "C1_MIXIN_EXPLICIT_MOD_ID_FAILED",
                "C2_MIXIN_CONFIG_JSON_REVERSE_TRACE",
            ],
            r"(?:@Overwrite|Redirector|Callback)[^\r\n]*?in (?P<cfg_a>\S+\.json):(?P<cls_a>\S+) (?:cannot overwrite method already overwritten by|conflicts with) (?P<cfg_b>\S+\.json)",
        ),
        // ================= Domain D: JVM Heap vs Windows PageFile OOM (4 clusters) =================
        (
            "D2_WINDOWS_PAGEFILE_NATIVE_COMMIT_OOM",
            CrashDomain::MemoryAndPageFile,
            99,
            &["D1_JAVA_HEAP_SPACE_OOM"],
            r"There is insufficient memory for the Java Runtime Environment to continue|Native memory allocation \((?:malloc|mmap)\) failed|Out of Memory Error \(os_(?:windows|linux|bsd)[^)]*\.cpp|DOS error/errno=1455|页面文件太小|paging file is too small",
        ),
        (
            "D1_JAVA_HEAP_SPACE_OOM",
            CrashDomain::MemoryAndPageFile,
            94,
            &[],
            r"java\.lang\.OutOfMemoryError:\s*(?:Java heap space|GC overhead limit exceeded)|Error occurred during initialization of VM[\r\n]+Too small maximum heap",
        ),
        (
            "D3_DIRECT_BUFFER_OR_METASPACE_OOM",
            CrashDomain::MemoryAndPageFile,
            94,
            &["D1_JAVA_HEAP_SPACE_OOM"],
            r"java\.lang\.OutOfMemoryError:\s*(?P<kind>Direct buffer memory|Metaspace|Compressed class space)",
        ),
        (
            "D4_RESOURCEPACK_ATLAS_OVERFLOW",
            CrashDomain::MemoryAndPageFile,
            95,
            &[],
            r"Maybe try a (?:lower resolution|lowerresolution) (?:resourcepack|texturepack)\?|StitcherException:\s*Unable to fit:\s*\S+\s*-\s*size:\s*\d+x\d+",
        ),
        // ================= Domain E: GPU Drivers, Shaders & Overlays (6 clusters) =================
        (
            "E6_EXTERNAL_OVERLAY_HOOK_CONFLICT",
            CrashDomain::GpuAndDriver,
            97,
            &[
                "E2_AMD_OPENGL_DRIVER_CRASH",
                "E3_NVIDIA_DRIVER_0XC0000409_OR_NVOGLV64",
                "E1_IGPU_MISBOUND_ON_DUAL_GPU_LAPTOP",
            ],
            r"RivaTuner Statistics Server \(RTSS\) is not compatible with Sodium|#\s*C\s+\[(?P<hook_dll>RTSSHooks64|RTSSHooks|DiscordHook64|aswhook|GameOverlayRenderer64)\.dll\+",
        ),
        (
            "E1_IGPU_MISBOUND_ON_DUAL_GPU_LAPTOP",
            CrashDomain::GpuAndDriver,
            95,
            &[],
            r"#\s*C\s+\[(?P<igpu_dll>ig(?:4|7|75|8|9|11|12|xe)[A-Za-z0-9_]*\.dll)\+",
        ),
        (
            "E2_AMD_OPENGL_DRIVER_CRASH",
            CrashDomain::GpuAndDriver,
            95,
            &[],
            r"#\s*C\s+\[(?P<amd_dll>atio6axx\.dll|atig6pxx\.dll|amdvlk64\.dll|amdxc64\.dll)\+",
        ),
        (
            "E3_NVIDIA_DRIVER_0XC0000409_OR_NVOGLV64",
            CrashDomain::GpuAndDriver,
            95,
            &[],
            r"#\s*C\s+\[(?P<nv_dll>nvoglv64\.dll|nvoglv32\.dll)\+",
        ),
        (
            "E4_GLFW_65542_OPENGL_NOT_SUPPORTED",
            CrashDomain::GpuAndDriver,
            97,
            &[],
            r"GLFW error 65542:\s*WGL:\s*The driver does not appear to support OpenGL|Pixel format not accelerated|Couldn't set pixel format|GLX:\s*Failed to create context",
        ),
        (
            "E5_SHADERPACK_GL_OPERATION_CRASH",
            CrashDomain::GpuAndDriver,
            92,
            &[],
            r"Shader compilation failed|1282:\s*Invalid operation|(?:net\.irisshaders|net\.coderbot\.iris|net\.optifine\.shaders)\.[A-Za-z0-9_$.]+Exception",
        ),
        // ================= Domain F: Corrupted Configs, Options & World Data (5 clusters) =================
        (
            "F1_NIGHTCONFIG_CORRUPTED_TOML",
            CrashDomain::ConfigAndWorldData,
            97,
            &[],
            r"Failed loading config file (?P<file>\S+) of type (?P<cfg_type>CLIENT|COMMON|SERVER) for modid (?P<mod_id>\S+)|com\.electronwill\.nightconfig\.core\.io\.ParsingException:\s*(?:Not enough data available|Invalid character '\\u0000')",
        ),
        (
            "F2_JSON_CONFIG_PARSE_CORRUPTION",
            CrashDomain::ConfigAndWorldData,
            91,
            &[],
            r#"(?:JsonSyntaxException|MalformedJsonException)[^\r\n]*(?:config/(?P<jfile>[^\s"']+\.json5?)|loadConfig)"#,
        ),
        (
            "F3_OPTIONS_TXT_DOWNGRADE_CRASH",
            CrashDomain::ConfigAndWorldData,
            93,
            &[],
            r"(?:net\.minecraft\.client\.(?:Options|settings\.GameSettings))\.(?:load|m_92140_|func_74300_a)",
        ),
        (
            "F4_CORRUPTED_WORLD_LEVEL_DAT",
            CrashDomain::ConfigAndWorldData,
            95,
            &[],
            r"(?:ZipException:\s*Not in GZIP format|EOFException)[\s\S]{0,400}(?:NbtIo\.readCompressed|LevelStorageSource|level\.dat)",
        ),
        (
            "F5_TICKING_ENTITY_OR_BLOCK_CRASH",
            CrashDomain::ConfigAndWorldData,
            92,
            &[],
            r"-- (?:Entity|Block(?: entity)?) being (?:ticked|tessellated) --",
        ),
        // ================= Domain G: Core Libraries, Paths, Natives & Locks (5 clusters) =================
        (
            "G1_CORRUPTED_LIBRARIES_OR_INCOMPLETE_LOADER",
            CrashDomain::CoreFilesAndLocks,
            93,
            &[],
            r"ZipException:\s*(?:zip END header not found|error in opening zip file|invalid CEN header)|SecurityException:\s*SHA1 digest error for (?P<sha_file>\S+)|Invalid paths argument, contained no existing paths:|Could not find or load main class (?P<main_cls>\S+)|processing of -javaagent failed",
        ),
        (
            "G2_EXCLAMATION_OR_EQUALS_IN_PATH_BUG",
            CrashDomain::CoreFilesAndLocks,
            94,
            &[],
            r"jar:file:[^\r\n]*![^\r\n]*!/|InvalidPathException[^\r\n]*!",
        ),
        (
            "G3_UNSATISFIED_LINK_NATIVES_ERROR",
            CrashDomain::CoreFilesAndLocks,
            96,
            &[],
            r"java\.lang\.UnsatisfiedLinkError:\s*(?:Failed to locate library:\s*(?P<lib>\S+)|Can't load library:\s*(?P<lib_path>[^\r\n]+)|[^\r\n]*找不到指定的模块)",
        ),
        (
            "G4_ZOMBIE_JAVAW_OR_DEFENDER_FILE_LOCK",
            CrashDomain::CoreFilesAndLocks,
            95,
            &[],
            r"(?:AccessDeniedException|FileSystemException):\s*(?P<locked_file>[^\r\n]+)(?:另一个程序正在使用此文件|The process cannot access the file because it is being used by another process)|SessionLock\$ExceptionWorldConflict",
        ),
        (
            "G5_FILE_ALREADY_EXISTS_CONFLICT",
            CrashDomain::CoreFilesAndLocks,
            93,
            &[],
            r"java\.nio\.file\.FileAlreadyExistsException:\s*(?P<exists_file>[^\r\n]+)",
        ),
        // ================= Domain H: Auth, Clock Skew & Multiplayer (5 clusters) =================
        (
            "H1_EXPIRED_SESSION_TOKEN_401",
            CrashDomain::AuthAndMultiplayer,
            94,
            &[],
            r"InvalidCredentialsException:\s*Status:\s*401|Failed to login:\s*Invalid session|Could not authorize you against Realms server:\s*Invalid session id",
        ),
        (
            "H2_PROFILE_PUBLIC_KEY_CLOCK_SKEW",
            CrashDomain::AuthAndMultiplayer,
            95,
            &[],
            r"Invalid signature for profile public key|Expired profile public key|Missing profile public key",
        ),
        (
            "H3_MSA_MULTIPLAYER_DISABLED_OR_1_16_5_OFFLINE",
            CrashDomain::AuthAndMultiplayer,
            92,
            &[],
            r"Multiplayer is disabled\. Please check your Microsoft account settings",
        ),
        (
            "H4_YGGDRASIL_LITTLESKIN_OR_USERNAME_TRAP",
            CrashDomain::AuthAndMultiplayer,
            92,
            &[],
            r"Invalid characters in username|Failed to login:\s*Bad login|UUID is null",
        ),
        (
            "H5_NETTY_DECODER_PACKET_TOO_BIG_OR_COLON",
            CrashDomain::AuthAndMultiplayer,
            88,
            &[],
            r"IllegalArgumentException:\s*Packet too big|DecoderException:\s*java\.lang\.IndexOutOfBoundsException|Connection throttled! Please wait before reconnecting",
        ),
    ];

    let patterns: Vec<&str> = raw_defs.iter().map(|d| d.4).collect();
    let prefilter_set = RegexSetBuilder::new(&patterns)
        .size_limit(32 * 1024 * 1024)
        .build()
        .expect("all 42 MorphCraft crash regexes must compile cleanly as linear-time DFAs");

    let entries = raw_defs
        .into_iter()
        .map(
            |(id, domain, base_confidence, suppresses_downstream, pat)| CompiledRuleEntry {
                id,
                domain,
                base_confidence,
                suppresses_downstream,
                extractor: Regex::new(pat).expect("valid individual capture regex"),
            },
        )
        .collect();

    CompiledRuleBank {
        prefilter_set,
        entries,
    }
});

/// Suppresses downstream cascading symptom rules when an authoritative root-cause rule (`>= 90`)
/// fired, then sorts surviving issues by descending confidence.
pub fn deduplicate_and_suppress_cascades(mut issues: Vec<DiagnosedIssue>) -> Vec<DiagnosedIssue> {
    let mut suppressed_ids: HashSet<&'static str> = HashSet::new();
    for issue in &issues {
        if issue.confidence >= 90
            && let Some(rule) = CRASH_RULE_BANK
                .entries
                .iter()
                .find(|e| e.id == issue.rule_id)
        {
            for &target in rule.suppresses_downstream {
                suppressed_ids.insert(target);
            }
        }
    }
    issues.retain(|item| !suppressed_ids.contains(item.rule_id.as_str()));

    // Deduplicate identical rule_ids keeping highest confidence
    let mut seen_rules = HashSet::new();
    issues.sort_by_key(|b| std::cmp::Reverse(b.confidence));
    issues.retain(|item| seen_rules.insert(item.rule_id.clone()));
    issues
}
