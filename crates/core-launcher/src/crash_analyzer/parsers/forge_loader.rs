// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::crash_analyzer::types::MissingModRequirement;

static FORGE_MISSING_DEP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"Mod ID:\s*'(?P<dep>[^']+)',\s*Requested by:\s*'(?P<req_by>[^']+)',\s*Expected range:\s*'(?P<range>[^']+)',\s*Actual version:\s*'(?P<actual>[^']+)'",
    )
    .expect("valid forge missing dep regex")
});

static LEGACY_FORGE_MISSING_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"MissingModsException:\s*Mod\s+(?P<req_by>\S+)[^\r\n]*?requires\s+\[(?P<deps>[^\]]+)\]",
    )
    .expect("valid legacy forge missing regex")
});

static FORGE_DUP_MOD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Mod ID:\s*'(?P<id>[^']+)'\s+from mod files:\s*(?P<files>[^\r\n]+)")
        .expect("valid forge dup mod regex")
});

static LEGACY_FORGE_DUP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Found a duplicate mod\s+(?P<id>\S+)\s+at\s+\[(?P<files>[^\]]+)\]")
        .expect("valid legacy forge dup regex")
});

static NIGHTCONFIG_FAILED_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"Failed loading config file\s+(?P<file>\S+)\s+of type\s+(?P<cfg_type>CLIENT|COMMON|SERVER)\s+for modid\s+(?P<mod_id>\S+)",
    )
    .expect("valid nightconfig failed regex")
});

#[derive(Debug, Clone)]
pub struct DuplicateModCluster {
    pub mod_id: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CorruptedConfigHit {
    pub file_name: String,
    pub config_type: String, // "CLIENT" | "COMMON" | "SERVER"
    pub mod_id: String,
}

#[derive(Debug, Clone, Default)]
pub struct ForgeLoaderFindings {
    pub missing_mods: Vec<MissingModRequirement>,
    pub requires_loader_upgrade: Option<(String, String)>, // (uid, range)
    pub duplicate_clusters: Vec<DuplicateModCluster>,
    pub corrupted_configs: Vec<CorruptedConfigHit>,
    pub has_nightconfig_eof_or_null: bool,
    pub evidence_lines: Vec<String>,
}

pub fn parse_forge_loader_findings(corpus: &str) -> ForgeLoaderFindings {
    let mut out = ForgeLoaderFindings::default();
    let mut seen_deps = HashSet::new();

    // 1. Modern Forge / NeoForge mandatory dependencies
    for caps in FORGE_MISSING_DEP_RE.captures_iter(corpus) {
        let dep = caps["dep"].trim().to_ascii_lowercase();
        let req_by = caps["req_by"].trim().to_string();
        let range = caps["range"].trim().to_string();

        if dep == "forge" {
            out.requires_loader_upgrade = Some(("net.minecraftforge".to_string(), range));
            out.evidence_lines.push(caps[0].to_string());
            continue;
        }
        if dep == "neoforge" {
            out.requires_loader_upgrade = Some(("net.neoforged".to_string(), range));
            out.evidence_lines.push(caps[0].to_string());
            continue;
        }
        if dep == "minecraft" || dep == "java" {
            continue;
        }

        if seen_deps.insert(dep.clone()) {
            out.missing_mods.push(MissingModRequirement {
                display_name: dep.clone(),
                mod_id: dep,
                version_range_expr: range,
                requested_by_mod: Some(req_by),
            });
            out.evidence_lines.push(caps[0].to_string());
        }
    }

    // 2. Legacy 1.7.10 ~ 1.12.2 Forge MissingModsException
    for caps in LEGACY_FORGE_MISSING_RE.captures_iter(corpus) {
        let req_by = caps["req_by"].trim().to_string();
        for item in caps["deps"].split(',') {
            let token = item.trim();
            let dep_id = token
                .split(['@', '[', '(', ' '])
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if dep_id.is_empty() || dep_id == "forge" || dep_id == "minecraft" || dep_id == "fml" {
                continue;
            }
            if seen_deps.insert(dep_id.clone()) {
                out.missing_mods.push(MissingModRequirement {
                    display_name: dep_id.clone(),
                    mod_id: dep_id,
                    version_range_expr: token.to_string(),
                    requested_by_mod: Some(req_by.clone()),
                });
                out.evidence_lines.push(caps[0].to_string());
            }
        }
    }

    // 3. Duplicate mods (modern + legacy)
    for caps in FORGE_DUP_MOD_RE.captures_iter(corpus) {
        let files: Vec<String> = caps["files"]
            .trim()
            .trim_matches(['[', ']'])
            .split(',')
            .map(|s| {
                s.trim()
                    .trim_matches(['\'', '"'])
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(s.trim())
                    .to_string()
            })
            .filter(|s| !s.is_empty())
            .collect();
        out.duplicate_clusters.push(DuplicateModCluster {
            mod_id: caps["id"].trim().to_string(),
            files,
        });
        out.evidence_lines.push(caps[0].to_string());
    }
    for caps in LEGACY_FORGE_DUP_RE.captures_iter(corpus) {
        let files: Vec<String> = caps["files"]
            .split(',')
            .map(|s| {
                s.trim()
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(s.trim())
                    .to_string()
            })
            .filter(|s| !s.is_empty())
            .collect();
        out.duplicate_clusters.push(DuplicateModCluster {
            mod_id: caps["id"].trim().to_string(),
            files,
        });
        out.evidence_lines.push(caps[0].to_string());
    }

    // 4. NightConfig corrupted TOML (CLIENT / COMMON / SERVER inside saves/*/serverconfig/)
    for caps in NIGHTCONFIG_FAILED_RE.captures_iter(corpus) {
        out.corrupted_configs.push(CorruptedConfigHit {
            file_name: caps["file"].trim().to_string(),
            config_type: caps["cfg_type"].trim().to_string(),
            mod_id: caps["mod_id"].trim().to_string(),
        });
        out.evidence_lines.push(caps[0].to_string());
    }
    if corpus.contains(
        "com.electronwill.nightconfig.core.io.ParsingException: Not enough data available",
    ) || corpus.contains("ParsingException: Invalid character '\\u0000'")
    {
        out.has_nightconfig_eof_or_null = true;
    }

    out
}
