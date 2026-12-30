use crate::mirror::{
    BMCLAPI_ROOT, CandidateUrl, MCIM_ROOT, MirrorPreference, UpstreamPool, build_candidate_urls,
};

/// Normalizes `1.8` / `1.9` to `1.8.0` / `1.9.0` for OptiFine lookups on BMCLAPI and `optifine.net`.
pub fn bmclapi_optifine_mc_version(mc_version: &str) -> String {
    match mc_version {
        "1.8" => "1.8.0".to_string(),
        "1.9" => "1.9.0".to_string(),
        other => other.to_string(),
    }
}

/// Normalizes `1.7.10-pre4` to `1.7.10_pre4` for Forge index lookups.
pub fn bmclapi_forge_lookup_mc(mc_version: &str) -> String {
    if mc_version == "1.7.10-pre4" {
        "1.7.10_pre4".to_string()
    } else {
        mc_version.to_string()
    }
}

/// Builds 3-tier download candidates for a Forge installer JAR, covering legacy `1.7.10` / `1.8.9`
/// double-MC-suffix Maven coordinates (`{mc}-{forge}-{mc}`) and BMCLAPI's redirect endpoint.
pub fn build_forge_installer_candidates(
    mc_version: &str,
    forge_version: &str,
    branch: Option<&str>,
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    let lookup_mc = bmclapi_forge_lookup_mc(mc_version);
    let mut coords = Vec::new();
    if let Some(b) = branch.filter(|s| !s.is_empty()) {
        coords.push(format!("{lookup_mc}-{forge_version}-{b}"));
    }
    coords.push(format!("{lookup_mc}-{forge_version}"));
    coords.push(format!("{lookup_mc}-{forge_version}-{lookup_mc}"));

    let mut out = Vec::new();
    if pref == MirrorPreference::SmartDomestic {
        for coord in &coords {
            let enc = encode_uri_component(coord);
            out.push(CandidateUrl {
                url: format!(
                    "{BMCLAPI_ROOT}/maven/net/minecraftforge/forge/{enc}/forge-{enc}-installer.jar"
                ),
                pool: UpstreamPool::Bmclapi,
            });
        }
        let mut dl_url = format!(
            "{BMCLAPI_ROOT}/forge/download?mcversion={}&version={}&category=installer&format=jar",
            encode_uri_component(&lookup_mc),
            encode_uri_component(forge_version),
        );
        if let Some(b) = branch.filter(|s| !s.is_empty()) {
            dl_url.push_str("&branch=");
            dl_url.push_str(&encode_uri_component(b));
        }
        out.push(CandidateUrl {
            url: dl_url,
            pool: UpstreamPool::Bmclapi,
        });
    }
    for coord in &coords {
        let enc = encode_uri_component(coord);
        out.push(CandidateUrl {
            url: format!(
                "https://maven.minecraftforge.net/net/minecraftforge/forge/{enc}/forge-{enc}-installer.jar"
            ),
            pool: UpstreamPool::Official,
        });
    }
    out
}

/// Builds multi-source candidates for a NeoForge installer JAR.
pub fn build_neoforge_installer_candidates(
    is_legacy_1201_fork: bool,
    neoforge_version: &str,
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    let artifact = if is_legacy_1201_fork {
        "forge"
    } else {
        "neoforge"
    };
    let enc_ver = encode_uri_component(neoforge_version);
    let official_url = format!(
        "https://maven.neoforged.net/releases/net/neoforged/{artifact}/{enc_ver}/{artifact}-{enc_ver}-installer.jar"
    );
    let mut cands = build_candidate_urls(&official_url, pref);
    if pref == MirrorPreference::SmartDomestic {
        cands.insert(
            1.min(cands.len()),
            CandidateUrl {
                url: format!("{BMCLAPI_ROOT}/neoforge/version/{enc_ver}/download/installer.jar"),
                pool: UpstreamPool::Bmclapi,
            },
        );
    }
    cands
}

/// Builds BMCLAPI download candidates for an OptiFine installer under `SmartDomestic`.
pub fn build_optifine_installer_candidates(
    mc_version: &str,
    of_type: &str,
    of_patch: &str,
) -> Vec<CandidateUrl> {
    build_optifine_installer_candidates_with_pref(
        mc_version,
        of_type,
        of_patch,
        MirrorPreference::SmartDomestic,
    )
}

/// Builds BMCLAPI download candidates for an OptiFine installer honoring `MirrorPreference`
/// (returns empty under `OfficialOnly` so caller proceeds directly to `optifine.net` official resolver).
pub fn build_optifine_installer_candidates_with_pref(
    mc_version: &str,
    of_type: &str,
    of_patch: &str,
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    if pref == MirrorPreference::OfficialOnly {
        return Vec::new();
    }
    let lookup_mc = bmclapi_optifine_mc_version(mc_version);
    let prefix = if of_patch.to_ascii_lowercase().starts_with("pre") {
        "preview_OptiFine"
    } else {
        "OptiFine"
    };
    let enc_mc = encode_uri_component(&lookup_mc);
    let enc_type = encode_uri_component(of_type);
    let enc_patch = encode_uri_component(of_patch);
    let direct_maven = format!(
        "{BMCLAPI_ROOT}/maven/com/optifine/{enc_mc}/{prefix}_{enc_mc}_{enc_type}_{enc_patch}.jar"
    );
    let redirect_endpoint = format!("{BMCLAPI_ROOT}/optifine/{enc_mc}/{enc_type}/{enc_patch}");

    vec![
        CandidateUrl {
            url: redirect_endpoint.clone(),
            pool: UpstreamPool::Bmclapi,
        },
        CandidateUrl {
            url: direct_maven.clone(),
            pool: UpstreamPool::Bmclapi,
        },
        CandidateUrl {
            url: redirect_endpoint,
            pool: UpstreamPool::Bmclapi,
        },
        CandidateUrl {
            url: direct_maven,
            pool: UpstreamPool::Bmclapi,
        },
    ]
}

/// Builds CurseForge REST API candidates respecting key-free domestic `MCIM` routing.
pub fn build_curseforge_api_candidates(
    path_and_query: &str,
    has_api_key: bool,
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    let normalized = if path_and_query.starts_with('/') {
        path_and_query.to_string()
    } else {
        format!("/{path_and_query}")
    };
    let mcim = CandidateUrl {
        url: format!("{MCIM_ROOT}/curseforge{normalized}"),
        pool: UpstreamPool::Mcim,
    };
    let official = CandidateUrl {
        url: format!("https://api.curseforge.com{normalized}"),
        pool: UpstreamPool::Official,
    };

    if !has_api_key {
        return vec![mcim];
    }

    match pref {
        MirrorPreference::SmartDomestic => vec![mcim, official],
        MirrorPreference::OfficialOnly => vec![official],
    }
}

fn encode_uri_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
