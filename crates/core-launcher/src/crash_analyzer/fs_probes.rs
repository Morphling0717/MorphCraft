use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use core_db::{Database, InstanceRow};

use crate::crash_analyzer::types::{
    CrashDomain, DiagnosedIssue, FilenameRenamePair, FixAction, SuspectModFile,
};

pub(super) async fn detect_optifine_coexistence_conflict(
    db: &Database,
    instance: &InstanceRow,
) -> Option<DiagnosedIssue> {
    let rows = db
        .list_instance_files_with_blobs(&instance.id, Some("mods"))
        .await
        .ok()?;
    let mut optifine_paths = Vec::new();
    let mut conflicting_modern = Vec::new();
    for r in rows {
        if !r.file.enabled {
            continue;
        }
        let lower_path = r.file.relative_path.to_ascii_lowercase();
        let lower_id = r.blob.mod_id.as_deref().unwrap_or("").to_ascii_lowercase();
        if lower_path.contains("optifine") || lower_id == "optifine" {
            optifine_paths.push(r.file.relative_path.clone());
        }
        if matches!(
            lower_id.as_str(),
            "sodium" | "embeddium" | "rubidium" | "iris" | "oculus" | "vulkanmod"
        ) {
            conflicting_modern.push(lower_id);
        }
    }
    let has_optifine_comp = db
        .list_instance_components(&instance.id)
        .await
        .ok()
        .is_some_and(|cs| {
            cs.iter()
                .any(|c| c.enabled && c.component_uid == "optifine.OptiFine")
        });

    if (has_optifine_comp || !optifine_paths.is_empty())
        && (!conflicting_modern.is_empty() || instance.primary_loader == "neoforge")
    {
        let modern_stack = modern_shader_stack_for_loader(&instance.primary_loader);
        return Some(DiagnosedIssue {
            rule_id: "B6_OPTIFINE_DEATH_ENEMY_MATRIX".to_string(),
            domain: CrashDomain::ModDependency,
            confidence: 95,
            title_zh: "OptiFine 与当前加载器或其他渲染 Mod 冲突".to_string(),
            explanation_zh: format!(
                "当前版本同时启用了 OptiFine 与 {}，两者无法共存，建议改用 {}。",
                if conflicting_modern.is_empty() {
                    "NeoForge".to_string()
                } else {
                    conflicting_modern.join(" / ")
                },
                modern_stack.join(" + ")
            ),
            evidence_snippet: format!("Detected OptiFine + {:?}", conflicting_modern),
            primary_button_label: Some(format!(
                "卸载 OptiFine 并安装 {}",
                modern_stack.join(" + ")
            )),
            primary_fix: Some(FixAction::ReplaceOptiFineWithModernShaderStack {
                optifine_paths_to_disable: optifine_paths,
                install_mods: modern_stack,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        });
    }
    None
}

pub(super) async fn find_optifine_mod_paths(
    db: &Database,
    instance: &InstanceRow,
    game_dir: &Path,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rows) = db
        .list_instance_files_with_blobs(&instance.id, Some("mods"))
        .await
    {
        for r in rows {
            if r.file.enabled
                && r.file
                    .relative_path
                    .to_ascii_lowercase()
                    .contains("optifine")
            {
                out.push(r.file.relative_path);
            }
        }
    }
    if out.is_empty()
        && let Ok(entries) = fs::read_dir(game_dir.join("mods"))
    {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.to_ascii_lowercase().contains("optifine")
                && name.to_ascii_lowercase().ends_with(".jar")
            {
                out.push(format!("mods/{name}"));
            }
        }
    }
    out
}

pub(super) fn modern_shader_stack_for_loader(primary_loader: &str) -> Vec<String> {
    match primary_loader.to_ascii_lowercase().as_str() {
        "fabric" | "quilt" | "neoforge" => vec!["sodium".to_string(), "iris".to_string()],
        _ => vec!["embeddium".to_string(), "oculus".to_string()],
    }
}

pub(super) async fn find_wrong_loader_mods_in_db(
    db: &Database,
    instance: &InstanceRow,
) -> Vec<SuspectModFile> {
    let expected = instance.primary_loader.to_ascii_lowercase();
    if !matches!(expected.as_str(), "fabric" | "quilt" | "forge" | "neoforge") {
        return Vec::new();
    }
    let Ok(rows) = db
        .list_instance_files_with_blobs(&instance.id, Some("mods"))
        .await
    else {
        return Vec::new();
    };
    let has_connector = rows.iter().any(|r| {
        r.file.enabled
            && r.blob
                .mod_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case("connector"))
    });
    if has_connector {
        return Vec::new();
    }

    let mut out = Vec::new();
    for r in rows {
        if !r.file.enabled {
            continue;
        }
        let Some(flags_json) = r.blob.loader_flags.as_deref() else {
            continue;
        };
        let Ok(flags) = serde_json::from_str::<Vec<String>>(flags_json) else {
            continue;
        };
        if flags.is_empty() {
            continue;
        }
        let lower_flags: HashSet<String> = flags.iter().map(|f| f.to_ascii_lowercase()).collect();
        let compatible = match expected.as_str() {
            "fabric" => lower_flags.contains("fabric"),
            "quilt" => lower_flags.contains("quilt") || lower_flags.contains("fabric"),
            "forge" => lower_flags.contains("forge"),
            "neoforge" => {
                lower_flags.contains("neoforge")
                    || (instance.mc_version == "1.20.1" && lower_flags.contains("forge"))
            }
            _ => true,
        };
        if !compatible {
            out.push(SuspectModFile {
                relative_path: r.file.relative_path,
                mod_id: r.blob.mod_id,
                mod_name: r.blob.mod_name,
                origin: r.file.origin,
                matched_via: format!("wrong_loader: {:?} in {expected}", flags),
            });
        }
    }
    out
}

pub(super) fn scan_extracted_mod_dirs(game_dir: &Path) -> Vec<String> {
    let mut bad = Vec::new();
    let mods_dir = game_dir.join("mods");
    let Ok(entries) = fs::read_dir(&mods_dir) else {
        return bad;
    };
    for e in entries.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let looks_like_extracted_jar = p.join("META-INF").join("mods.toml").is_file()
            || p.join("META-INF").join("neoforge.mods.toml").is_file()
            || p.join("fabric.mod.json").is_file()
            || p.join("mcmod.info").is_file();
        if looks_like_extracted_jar {
            bad.push(format!("mods/{}", e.file_name().to_string_lossy()));
        }
    }
    bad
}

pub(super) async fn scan_non_ascii_jpms_mod_filenames(
    db: &Database,
    instance: &InstanceRow,
    game_dir: &Path,
) -> Vec<FilenameRenamePair> {
    let mut pairs = Vec::new();
    let mut mod_id_by_rel: HashMap<String, String> = HashMap::new();
    if let Ok(rows) = db
        .list_instance_files_with_blobs(&instance.id, Some("mods"))
        .await
    {
        for r in rows {
            if let Some(mid) = r.blob.mod_id {
                mod_id_by_rel.insert(r.file.relative_path.to_ascii_lowercase(), mid);
            }
        }
    }

    let mods_dir = game_dir.join("mods");
    let Ok(entries) = fs::read_dir(&mods_dir) else {
        return pairs;
    };
    let mut idx = 1u32;
    for e in entries.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let fname = e.file_name().to_string_lossy().to_string();
        if !fname.to_ascii_lowercase().ends_with(".jar") {
            continue;
        }
        let stem = fname
            .strip_suffix(".jar")
            .or_else(|| fname.strip_suffix(".JAR"))
            .unwrap_or(&fname);
        let has_ascii_alpha = stem.chars().any(|c| c.is_ascii_alphabetic());
        if !has_ascii_alpha {
            let old_rel = format!("mods/{fname}");
            let safe_prefix = mod_id_by_rel
                .get(&old_rel.to_ascii_lowercase())
                .map(|id| {
                    id.chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect::<String>()
                })
                .filter(|s| s.chars().any(|c| c.is_ascii_alphabetic()))
                .unwrap_or_else(|| format!("mcmod_{idx}"));
            idx += 1;
            let new_rel = format!("mods/{safe_prefix}_{idx}.jar");
            pairs.push(FilenameRenamePair {
                old_rel_path: old_rel,
                new_rel_path: new_rel,
            });
        }
    }
    pairs
}

pub(super) fn extract_sortable_mod_version(rel_path: &str, mod_version: Option<&str>) -> String {
    if let Some(v) = mod_version.map(str::trim).filter(|s| !s.is_empty()) {
        return v.to_string();
    }
    let fname = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let stem = fname
        .strip_suffix(".disabled")
        .unwrap_or(fname)
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(fname);
    for (idx, ch) in stem.char_indices() {
        if ch.is_ascii_digit()
            && (idx == 0
                || stem[..idx]
                    .chars()
                    .last()
                    .is_some_and(|p| matches!(p, '-' | '_' | '+' | ' ' | 'v' | 'V')))
        {
            return stem[idx..].to_string();
        }
    }
    stem.to_string()
}

pub(super) fn find_world_with_valid_level_dat_old(game_dir: &Path) -> Option<String> {
    let saves = fs::read_dir(game_dir.join("saves")).ok()?;
    for entry in saves.flatten() {
        let wp = entry.path();
        if !wp.is_dir() {
            continue;
        }
        let old = wp.join("level.dat_old");
        let cur = wp.join("level.dat");
        if old.is_file()
            && has_valid_gzip_stream(&old)
            && (!cur.is_file() || !has_valid_gzip_stream(&cur))
        {
            return Some(entry.file_name().to_string_lossy().into_owned());
        }
    }
    None
}

/// Validates that `path` is a complete, non-truncated GZIP stream (including CRC32 trailer),
/// catching half-written power-loss `level.dat` and `level.dat_old` files that still start with `1F 8B`.
pub fn has_valid_gzip_stream(path: &Path) -> bool {
    use std::io::Read as _;
    let Ok(f) = fs::File::open(path) else {
        return false;
    };
    let mut decoder = flate2::read::GzDecoder::new(f);
    let mut limited = (&mut decoder).take(64 * 1024 * 1024);
    let Ok(n) = std::io::copy(&mut limited, &mut std::io::sink()) else {
        return false;
    };
    if n == 0 {
        return false;
    }
    let mut extra = [0u8; 1];
    matches!(decoder.read(&mut extra), Ok(0))
}

pub fn has_gzip_magic(path: &Path) -> bool {
    has_valid_gzip_stream(path)
}

pub(super) fn trim_snippet(raw: &str) -> String {
    let lines: Vec<&str> = raw.lines().take(4).collect();
    let joined = lines.join("\n");
    if joined.len() > 360 {
        let mut cut = 360;
        while cut > 0 && !joined.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}...", &joined[..cut])
    } else {
        joined
    }
}

pub(super) fn extract_context_block(
    corpus: &str,
    marker: &str,
    max_lines: usize,
) -> Option<String> {
    let pos = corpus.find(marker)?;
    let lines: Vec<&str> = corpus[pos..].lines().take(max_lines).collect();
    Some(lines.join("\n"))
}
