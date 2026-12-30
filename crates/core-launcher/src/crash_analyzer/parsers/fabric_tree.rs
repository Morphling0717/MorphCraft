// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::crash_analyzer::types::MissingModRequirement;

/// Track 1 (Language-independent Fabric Loader 0.15+ solver lines):
/// `[main/INFO]: Reason: [HARD_DEP sodium-extra 0.5.4 {depends sodium @ [>=0.5.6]}]`
static FABRIC_HARD_DEP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"HARD_DEP\s+(?P<req_by>[A-Za-z0-9_-]+)\s+[^\s\{]+\s*\{depends\s+(?P<dep>[A-Za-z0-9_-]+)\s*@\s*\[(?P<range>[^\]]+)\]",
    )
    .expect("valid fabric HARD_DEP regex")
});

/// Track 1B: `Fix: add [add:fabric-api 1 ([(-∞,∞)]), add:sodium 0.5.6 ([[0.5.6,∞)])]`
static FABRIC_FIX_ADD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"add:(?P<dep>[A-Za-z0-9_-]+)\s+(?P<ver>[^\s(,\]]+)")
        .expect("valid fabric Fix add regex")
});

/// Track 2A (English FormattedException):
/// `- Install fabric, version 0.83.0 or later.` / `Mod 'Sodium Extra' (sodium-extra) 0.5.4 requires version 0.5.6 or later of sodium, which is missing!`
static FABRIC_EN_MISSING_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"Mod '[^']+' \((?P<req_by>[A-Za-z0-9_-]+)\)[^\r\n]*?requires (?:version (?P<range>[^\r\n]+?) of|any version of) (?P<dep>[A-Za-z0-9_-]+)(?:,\s*which is missing|(?:\s*\([^)]+\))?,\s*which is missing)",
    )
    .expect("valid fabric english missing regex")
});

static FABRIC_EN_INSTALL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*-\s*Install\s+(?P<dep>[A-Za-z0-9_-]+),\s*(?P<range>[^.\r\n]+)")
        .expect("valid fabric english install regex")
});

/// Track 2B (Chinese localized Fabric Loader 0.15+ FormattedException):
/// `模组 'Sodium Extra' (sodium-extra) ... 需要 sodium 的 0.5.6 及以上版本，但没有安装`
static FABRIC_ZH_MISSING_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"模组\s*'[^']+'\s*\((?P<req_by>[A-Za-z0-9_-]+)\)[^\r\n]*?需要\s*(?P<dep>[A-Za-z0-9_-]+)\s*(?:的\s*(?P<range>[^\r\n，,]+))?[^。\r\n]*(?:没有安装|未安装|缺失)",
    )
    .expect("valid fabric chinese missing regex")
});

static FABRIC_ZH_INSTALL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*-\s*安装\s+(?P<dep>[A-Za-z0-9_-]+)[，,\s]+(?P<range>[^。\r\n]+)")
        .expect("valid fabric chinese install regex")
});

#[derive(Debug, Clone, Default)]
pub struct FabricResolutionFindings {
    pub missing_mods: Vec<MissingModRequirement>,
    pub requires_loader_upgrade: Option<(String, String)>, // (loader_uid, min_range)
    pub incompatible_mc_mods: Vec<(String, String)>,       // (mod_id, required_mc_range)
    pub evidence_lines: Vec<String>,
}

pub fn humanize_fabric_mod_id(mod_id: &str) -> String {
    match mod_id.to_ascii_lowercase().as_str() {
        "fabric" | "fabric-api" => "Fabric API".to_string(),
        "fabricloader" => "Fabric Loader".to_string(),
        "quilt_loader" => "Quilt Loader".to_string(),
        "quilted_fabric_api" | "qsl" => "Quilted Fabric API (QFAPI)".to_string(),
        "fabric-language-kotlin" => "Fabric Language Kotlin".to_string(),
        "java" => "Java Runtime".to_string(),
        "minecraft" => "Minecraft".to_string(),
        _ => mod_id.to_string(),
    }
}

/// Dual-track parser: parses language-independent Fabric/Quilt solver tuples (`Reason:` / `Fix:`)
/// FIRST, then merges Chinese & English `FormattedException` lines with deduplication.
pub fn parse_fabric_resolution(corpus: &str) -> FabricResolutionFindings {
    let mut findings = FabricResolutionFindings::default();
    let mut seen_deps: HashSet<String> = HashSet::new();

    let mut push_dep = |dep_raw: &str, range: &str, req_by: Option<String>, evidence: String| {
        let dep_lower = dep_raw.trim().to_ascii_lowercase();
        if dep_lower.is_empty() || dep_lower == "java" {
            return;
        }
        if dep_lower == "fabricloader" {
            findings.requires_loader_upgrade = Some((
                "net.fabricmc.fabric-loader".to_string(),
                range.trim().to_string(),
            ));
            findings.evidence_lines.push(evidence);
            return;
        }
        if dep_lower == "quilt_loader" {
            findings.requires_loader_upgrade = Some((
                "org.quiltmc.quilt-loader".to_string(),
                range.trim().to_string(),
            ));
            findings.evidence_lines.push(evidence);
            return;
        }
        if dep_lower == "minecraft" {
            if let Some(req) = req_by {
                findings
                    .incompatible_mc_mods
                    .push((req, range.trim().to_string()));
                findings.evidence_lines.push(evidence);
            }
            return;
        }

        // Normalize legacy `fabric` alias to `fabric-api` for Modrinth/MCIM searches
        let normalized_id = if dep_lower == "fabric" {
            "fabric-api".to_string()
        } else {
            dep_lower
        };
        if seen_deps.insert(normalized_id.clone()) {
            findings.missing_mods.push(MissingModRequirement {
                display_name: humanize_fabric_mod_id(&normalized_id),
                mod_id: normalized_id,
                version_range_expr: range.trim().to_string(),
                requested_by_mod: req_by,
            });
            findings.evidence_lines.push(evidence);
        }
    };

    // Track 1: Language-independent `HARD_DEP` tuples
    for caps in FABRIC_HARD_DEP_RE.captures_iter(corpus) {
        let req_by = caps["req_by"].to_string();
        let dep = &caps["dep"];
        let range = &caps["range"];
        push_dep(dep, range, Some(req_by), caps[0].to_string());
    }

    // Track 1B: Language-independent `Fix: add [...]`
    for line in corpus.lines() {
        if line.contains("Fix: add [") {
            for caps in FABRIC_FIX_ADD_RE.captures_iter(line) {
                let dep = &caps["dep"];
                let ver = &caps["ver"];
                push_dep(dep, ver, None, line.trim().to_string());
            }
        }
    }

    // Track 2: English & Chinese FormattedException fallback
    for caps in FABRIC_EN_MISSING_RE.captures_iter(corpus) {
        let req_by = caps["req_by"].to_string();
        let dep = &caps["dep"];
        let range = caps.name("range").map(|m| m.as_str()).unwrap_or("*");
        push_dep(dep, range, Some(req_by), caps[0].to_string());
    }
    for caps in FABRIC_EN_INSTALL_RE.captures_iter(corpus) {
        let dep = &caps["dep"];
        let range = &caps["range"];
        push_dep(dep, range, None, caps[0].trim().to_string());
    }
    for caps in FABRIC_ZH_MISSING_RE.captures_iter(corpus) {
        let req_by = caps["req_by"].to_string();
        let dep = &caps["dep"];
        let range = caps.name("range").map(|m| m.as_str()).unwrap_or("*");
        push_dep(dep, range, Some(req_by), caps[0].to_string());
    }
    for caps in FABRIC_ZH_INSTALL_RE.captures_iter(corpus) {
        let dep = &caps["dep"];
        let range = &caps["range"];
        push_dep(dep, range, None, caps[0].trim().to_string());
    }

    findings
}
