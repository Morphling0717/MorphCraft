pub mod installers;
pub mod ssrf;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use specta::Type;
use url::Url;

pub use installers::{
    bmclapi_forge_lookup_mc, bmclapi_optifine_mc_version, build_curseforge_api_candidates,
    build_forge_installer_candidates, build_neoforge_installer_candidates,
    build_optifine_installer_candidates_with_pref,
};
pub use ssrf::{
    is_dns_resolved_ip_safe, is_lan_permitted_dns_ip_safe, is_public_ip, is_safe_public_https_url,
    is_safe_redirect_hop,
};

pub const BMCLAPI_ROOT: &str = "https://bmclapi2.bangbang93.com";
pub const MCIM_ROOT: &str = "https://mod.mcimirror.top";
pub const TENCENT_MAVEN_MIRROR: &str =
    "https://mirrors.cloud.tencent.com/nexus/repository/maven-public/";
pub const ALIYUN_MAVEN_MIRROR: &str = "https://maven.aliyun.com/repository/public/";
pub const TUNA_ADOPTIUM_MIRROR: &str = "https://mirrors.tuna.tsinghua.edu.cn/Adoptium";
pub const NEOFORGE_FORGECDN_ROOT: &str = "https://neoforged.forgecdn.net";
pub const HMCL_META_MIRROR_ROOT: &str = "https://alist.8mi.tech/d/mirror/HMCL-Metadata/Auto";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UpstreamPool {
    Bmclapi,
    Official,
    Mcim,
    MavenMirror,
    JavaMirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MirrorPreference {
    #[default]
    SmartDomestic,
    OfficialFirst,
    OfficialOnly,
}

fn order_mirrors_and_official(
    mut mirrors: Vec<CandidateUrl>,
    official: CandidateUrl,
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    match pref {
        MirrorPreference::SmartDomestic => {
            mirrors.push(official);
            mirrors
        }
        MirrorPreference::OfficialFirst => {
            let mut out = Vec::with_capacity(1 + mirrors.len());
            out.push(official);
            out.extend(mirrors);
            out
        }
        MirrorPreference::OfficialOnly => vec![official],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateUrl {
    pub url: String,
    pub pool: UpstreamPool,
}

/// Recovers the canonical official Mojang / Fabric / Maven URL when an upstream manifest fetched
/// through BMCLAPI contains pre-rewritten `https://bmclapi2.bangbang93.com/...` URLs.
pub fn try_recover_official_url_from_bmclapi(path_and_query: &str) -> Option<String> {
    if let Some(rest) = path_and_query.strip_prefix("/assets/") {
        return Some(format!("https://resources.download.minecraft.net/{rest}"));
    }
    if let Some(rest) = path_and_query.strip_prefix("/fabric-meta/") {
        return Some(format!("https://meta.fabricmc.net/{rest}"));
    }
    if path_and_query.starts_with("/mc/game/")
        || path_and_query.starts_with("/v1/packages/")
        || path_and_query.starts_with("/v1/products/")
    {
        return Some(format!("https://piston-meta.mojang.com{path_and_query}"));
    }
    if path_and_query.starts_with("/v1/objects/") {
        return Some(format!("https://piston-data.mojang.com{path_and_query}"));
    }
    if let Some(rest) = path_and_query.strip_prefix("/maven/") {
        if rest.starts_with("net/neoforged/") {
            return Some(format!("https://maven.neoforged.net/releases/{rest}"));
        }
        if rest.starts_with("net/minecraftforge/") {
            return Some(format!("https://maven.minecraftforge.net/{rest}"));
        }
        if rest.starts_with("net/fabricmc/") {
            return Some(format!("https://maven.fabricmc.net/{rest}"));
        }
        return Some(format!("https://libraries.minecraft.net/{rest}"));
    }
    None
}

/// Rewrites an official Minecraft / Mod / Library URL into ordered domestic mirror + official fallback candidates.
///
/// Enforces the 5 non-rewrite `404` blacklists:
/// 1. NeoForge non-`/releases/` URLs are NEVER rewritten to BMCLAPI (`/releases/` strips `/releases`).
/// 2. Quilt `org.quiltmc` Maven & Quilt Meta are NEVER rewritten to BMCLAPI.
/// 3. LegacyFabric Meta & Maven are NEVER rewritten to BMCLAPI.
/// 4. Maven Central (`repo1.maven.org`) routes to Tencent/Aliyun Maven mirrors, NOT BMCLAPI.
/// 5. MCIM uses asymmetric prefixes: `api.modrinth.com` -> `/modrinth`, `api.curseforge.com` -> `/curseforge`,
///    while `cdn.modrinth.com` & `edge.forgecdn.net` / `mediafilez.forgecdn.net` map directly to `mod.mcimirror.top`.
pub fn build_candidate_urls(official_url: &str, pref: MirrorPreference) -> Vec<CandidateUrl> {
    let Ok(parsed) = Url::parse(official_url) else {
        return vec![CandidateUrl {
            url: official_url.to_string(),
            pool: UpstreamPool::Official,
        }];
    };
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };

    // Recognize pre-rewritten `bmclapi2.bangbang93.com` URLs so they are NEVER mislabeled as
    // `UpstreamPool::Official` (preserving 35ms pacing, edge reroll, Official fallback, and OfficialOnly!).
    if host == "bmclapi2.bangbang93.com" {
        let bmcl = CandidateUrl {
            url: official_url.to_string(),
            pool: UpstreamPool::Bmclapi,
        };
        if let Some(recovered) = try_recover_official_url_from_bmclapi(&path_and_query) {
            let off = CandidateUrl {
                url: recovered,
                pool: UpstreamPool::Official,
            };
            return match pref {
                MirrorPreference::OfficialOnly => vec![off],
                MirrorPreference::OfficialFirst => vec![off, bmcl],
                MirrorPreference::SmartDomestic => vec![bmcl, off],
            };
        }
        return match pref {
            MirrorPreference::OfficialOnly => Vec::new(),
            MirrorPreference::OfficialFirst | MirrorPreference::SmartDomestic => vec![bmcl],
        };
    }

    let official = CandidateUrl {
        url: official_url.to_string(),
        pool: UpstreamPool::Official,
    };

    if pref == MirrorPreference::OfficialOnly {
        return vec![official];
    }

    // Blacklist #4: Maven Central -> Tencent / Aliyun Maven mirror (NOT BMCLAPI)
    if host == "repo1.maven.org" || host == "repo.maven.apache.org" {
        if let Some(rel) = path_and_query.strip_prefix("/maven2/") {
            return order_mirrors_and_official(
                vec![
                    CandidateUrl {
                        url: format!("{TENCENT_MAVEN_MIRROR}{rel}"),
                        pool: UpstreamPool::MavenMirror,
                    },
                    CandidateUrl {
                        url: format!("{ALIYUN_MAVEN_MIRROR}{rel}"),
                        pool: UpstreamPool::MavenMirror,
                    },
                ],
                official,
                pref,
            );
        }
        return vec![official];
    }

    // Blacklist #2 & #3: Quilt & LegacyFabric must NEVER be rewritten to BMCLAPI
    if host.ends_with("quiltmc.org")
        || host.ends_with("legacyfabric.net")
        || path_and_query.contains("/org/quiltmc/")
    {
        return vec![official];
    }

    // Blacklist #1: NeoForge Maven selective rewrite (with ForgeCDN fallback)
    if host == "maven.neoforged.net" {
        if let Some(stripped) = path_and_query.strip_prefix("/releases/") {
            let bmcl = CandidateUrl {
                url: format!("{BMCLAPI_ROOT}/maven/{stripped}"),
                pool: UpstreamPool::Bmclapi,
            };
            let forgecdn = CandidateUrl {
                url: format!("{NEOFORGE_FORGECDN_ROOT}/releases/{stripped}"),
                pool: UpstreamPool::Official,
            };
            return match pref {
                MirrorPreference::SmartDomestic => vec![bmcl, official, forgecdn],
                MirrorPreference::OfficialFirst => vec![official, forgecdn, bmcl],
                MirrorPreference::OfficialOnly => vec![official, forgecdn],
            };
        }
        return vec![official];
    }

    // Blacklist #5: MCIM asymmetric Modrinth & CurseForge routing
    if host == "api.modrinth.com" {
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: format!("{MCIM_ROOT}/modrinth{path_and_query}"),
                pool: UpstreamPool::Mcim,
            }],
            official,
            pref,
        );
    }
    if host == "api.curseforge.com" {
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: format!("{MCIM_ROOT}/curseforge{path_and_query}"),
                pool: UpstreamPool::Mcim,
            }],
            official,
            pref,
        );
    }
    if host == "cdn.modrinth.com"
        || host == "edge.forgecdn.net"
        || host == "mediafilez.forgecdn.net"
        || host == "media.forgecdn.net"
    {
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: format!("{MCIM_ROOT}{path_and_query}"),
                pool: UpstreamPool::Mcim,
            }],
            official,
            pref,
        );
    }

    // Mojang core endpoints -> BMCLAPI mirror + Official fallback
    if host == "launchermeta.mojang.com"
        || host == "launcher.mojang.com"
        || host == "piston-meta.mojang.com"
        || host == "piston-data.mojang.com"
    {
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: format!("{BMCLAPI_ROOT}{path_and_query}"),
                pool: UpstreamPool::Bmclapi,
            }],
            official,
            pref,
        );
    }

    if host == "resources.download.minecraft.net" {
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: format!("{BMCLAPI_ROOT}/assets{path_and_query}"),
                pool: UpstreamPool::Bmclapi,
            }],
            official,
            pref,
        );
    }

    if host == "libraries.minecraft.net"
        || host == "maven.minecraftforge.net"
        || host == "files.minecraftforge.net"
        || host == "maven.fabricmc.net"
        || host == "dl.liteloader.com"
    {
        let lower_path = parsed.path().to_ascii_lowercase();
        if lower_path.ends_with("/versions.json")
            || lower_path.ends_with("/promotions_slim.json")
            || lower_path.ends_with("/promotions.json")
        {
            return vec![official];
        }
        let rel = path_and_query
            .strip_prefix("/maven/")
            .or_else(|| path_and_query.strip_prefix("/versions/"))
            .unwrap_or(path_and_query.trim_start_matches('/'));
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: format!("{BMCLAPI_ROOT}/maven/{rel}"),
                pool: UpstreamPool::Bmclapi,
            }],
            official,
            pref,
        );
    }

    if host == "hmcl.glavo.site"
        && let Some(stripped) = path_and_query.strip_prefix("/metadata/")
    {
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: format!("{HMCL_META_MIRROR_ROOT}/{stripped}"),
                pool: UpstreamPool::MavenMirror,
            }],
            official,
            pref,
        );
    }

    if host == "github.com"
        && let Some(tuna_url) = try_rewrite_adoptium_github_to_tuna(parsed.path())
    {
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: tuna_url,
                pool: UpstreamPool::JavaMirror,
            }],
            official,
            pref,
        );
    }

    if host == "meta.fabricmc.net" {
        return order_mirrors_and_official(
            vec![CandidateUrl {
                url: format!("{BMCLAPI_ROOT}/fabric-meta{path_and_query}"),
                pool: UpstreamPool::Bmclapi,
            }],
            official,
            pref,
        );
    }

    vec![official]
}

/// Rewrites Adoptium GitHub release archive paths to Tsinghua TUNA mirror URLs.
pub fn try_rewrite_adoptium_github_to_tuna(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/adoptium/temurin")?;
    let (major_str, after_major) = rest.split_once("-binaries/releases/download/")?;
    let major: u32 = major_str.parse().ok()?;
    let filename = after_major.rsplit('/').next()?;
    if filename.is_empty() {
        return None;
    }
    let (_, after_dash) = filename.split_once('-')?;
    let mut parts = after_dash.split('_');
    let pkg_type = parts.next()?;
    let raw_arch = parts.next()?;
    let tuna_arch = if raw_arch == "x86-32" {
        "x32"
    } else {
        raw_arch
    };
    let os = parts.next()?;
    if !matches!(pkg_type, "jre" | "jdk") {
        return None;
    }
    Some(format!(
        "{TUNA_ADOPTIUM_MIRROR}/{major}/{pkg_type}/{tuna_arch}/{os}/{filename}"
    ))
}

/// Rewrites Modrinth and CurseForge icon/avatar URLs to the domestic `MCIM` mirror under `SmartDomestic`.
pub fn rewrite_icon_url_for_mirror(raw: &str, pref: MirrorPreference) -> String {
    let trimmed = raw.trim();
    if pref != MirrorPreference::SmartDomestic || trimmed.is_empty() {
        return trimmed.to_string();
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return trimmed.to_string();
    };
    if parsed.scheme() != "https" {
        return trimmed.to_string();
    }
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if matches!(
        host.as_str(),
        "cdn.modrinth.com" | "media.forgecdn.net" | "mediafilez.forgecdn.net"
    ) {
        let path_and_query = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_string(),
        };
        return format!("{MCIM_ROOT}{path_and_query}");
    }
    trimmed.to_string()
}

/// Builds ordered `[MCIM, Official]` download candidates for Modrinth / CurseForge project icons,
/// even if `raw_url` was already rewritten to `https://mod.mcimirror.top/...`.
pub fn build_icon_download_candidates(raw_url: &str, pref: MirrorPreference) -> Vec<CandidateUrl> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(parsed) = Url::parse(trimmed) {
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        if host == "mod.mcimirror.top" {
            let path_and_query = match parsed.query() {
                Some(q) => format!("{}?{q}", parsed.path()),
                None => parsed.path().to_string(),
            };
            let recovered_officials: Vec<String> = if path_and_query.starts_with("/data/") {
                vec![format!("https://cdn.modrinth.com{path_and_query}")]
            } else if path_and_query.starts_with("/avatars/") {
                vec![
                    format!("https://mediafilez.forgecdn.net{path_and_query}"),
                    format!("https://media.forgecdn.net{path_and_query}"),
                ]
            } else {
                Vec::new()
            };
            let mcim = CandidateUrl {
                url: trimmed.to_string(),
                pool: UpstreamPool::Mcim,
            };
            let official_cands: Vec<CandidateUrl> = recovered_officials
                .into_iter()
                .map(|url| CandidateUrl {
                    url,
                    pool: UpstreamPool::Official,
                })
                .collect();
            return match pref {
                MirrorPreference::OfficialOnly => official_cands,
                MirrorPreference::OfficialFirst => {
                    let mut out = Vec::with_capacity(1 + official_cands.len());
                    out.extend(official_cands);
                    out.push(mcim);
                    out
                }
                MirrorPreference::SmartDomestic => {
                    let mut out = Vec::with_capacity(1 + official_cands.len());
                    out.push(mcim);
                    out.extend(official_cands);
                    out
                }
            };
        }
    }
    build_candidate_urls(trimmed, pref)
}

/// Expands modpack download URLs so domestic `MCIM` mirror candidates run first under `SmartDomestic`.
pub fn prepend_mcim_candidates_for_urls(
    urls: &[String],
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    let mut mirrors = Vec::new();
    let mut officials = Vec::new();
    let mut seen = HashSet::new();

    for raw in urls {
        for cand in build_candidate_urls(raw, pref) {
            if !seen.insert(cand.url.clone()) {
                continue;
            }
            if cand.pool == UpstreamPool::Mcim {
                mirrors.push(cand);
            } else {
                officials.push(cand);
            }
        }
    }

    if pref == MirrorPreference::OfficialFirst {
        officials.extend(mirrors);
        officials
    } else {
        mirrors.extend(officials);
        mirrors
    }
}
