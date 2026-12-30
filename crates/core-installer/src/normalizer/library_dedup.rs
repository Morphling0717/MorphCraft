use std::cmp::Ordering;

use crate::component::{MavenCoordinate, compare_versions};
use crate::version_json::{DownloadArtifact, LibrarySpec};

fn metadata_score(lib: &LibrarySpec) -> u32 {
    let mut score = 0;
    if let Some(dl) = &lib.downloads
        && let Some(art) = &dl.artifact
    {
        if art.sha1.as_deref().is_some_and(|s| !s.is_empty()) {
            score += 8;
        }
        if !art.url.trim().is_empty() {
            score += 4;
        }
        if art.size.is_some_and(|sz| sz > 0) {
            score += 2;
        }
    } else if lib.url.as_deref().is_some_and(|u| !u.trim().is_empty()) {
        score += 2;
    }
    if lib.checksums.as_ref().is_some_and(|c| !c.is_empty()) {
        score += 1;
    }
    score
}

/// Decides whether `candidate` should replace `existing` in the same 5-tuple slot:
/// higher semantic version wins; on equal versions, richer download/SHA-1 metadata wins!
pub(super) fn should_replace_library(
    existing: &LibrarySpec,
    candidate: &LibrarySpec,
    force: bool,
) -> bool {
    if force {
        return true;
    }
    let (Some(ce), Some(cc)) = (
        MavenCoordinate::parse(&existing.name),
        MavenCoordinate::parse(&candidate.name),
    ) else {
        return metadata_score(candidate) > metadata_score(existing);
    };
    match compare_versions(&cc.version, &ce.version) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => metadata_score(candidate) > metadata_score(existing),
    }
}

/// Enforces the 5 cross-era Maven coordinate supersession rules:
/// 1. LWJGL 3 (`org.lwjgl:lwjgl`) supersedes all LWJGL 2 (`org.lwjgl.lwjgl:*`);
/// 2. LegacyFabric modern `org.ow2.asm:asm` supersedes `org.ow2.asm:asm-all`;
/// 3. `com.ibm.icu:icu4j` supersedes `com.ibm.icu:icu4j-core-mojang`;
/// 4. `net.java.dev.jna:jna-platform` supersedes `net.java.dev.jna:platform`;
/// 5. `com.github.oshi:oshi-common` (or `< 6.12.0` `com.github.oshi:oshi-core*`) supersedes `oshi-project:oshi-core`.
pub(super) fn apply_cross_era_coordinate_supersession(
    libs: &mut Vec<LibrarySpec>,
    natives: &mut Vec<(LibrarySpec, String, DownloadArtifact)>,
    has_legacy_fabric: bool,
) {
    let coords: Vec<MavenCoordinate> = libs
        .iter()
        .filter_map(|l| MavenCoordinate::parse(&l.name))
        .collect();

    let has_lwjgl3 = coords.iter().any(|c| c.is("org.lwjgl", "lwjgl"));
    let has_modern_asm = coords.iter().any(|c| c.is("org.ow2.asm", "asm"));
    let icu4j_ver = coords
        .iter()
        .find(|c| c.is("com.ibm.icu", "icu4j"))
        .map(|c| c.version.clone());
    let jna_platform_ver = coords
        .iter()
        .find(|c| c.is("net.java.dev.jna", "jna-platform"))
        .map(|c| c.version.clone());
    let has_modern_oshi_replacement = coords.iter().any(|c| {
        c.is("com.github.oshi", "oshi-common")
            || (c.group_id == "com.github.oshi"
                && c.artifact_id.starts_with("oshi-core")
                && compare_versions(&c.version, "6.12.0") == Ordering::Less)
    });

    let is_superseded = |name: &str| -> bool {
        let Some(c) = MavenCoordinate::parse(name) else {
            return false;
        };
        if has_lwjgl3 && c.group_id == "org.lwjgl.lwjgl" {
            return true;
        }
        if has_legacy_fabric && has_modern_asm && c.is("org.ow2.asm", "asm-all") {
            return true;
        }
        if let Some(ref iv) = icu4j_ver
            && c.is("com.ibm.icu", "icu4j-core-mojang")
            && compare_versions(iv, &c.version) != Ordering::Less
        {
            return true;
        }
        if let Some(ref jv) = jna_platform_ver
            && c.is("net.java.dev.jna", "platform")
            && compare_versions(jv, &c.version) != Ordering::Less
        {
            return true;
        }
        if has_modern_oshi_replacement && c.is("oshi-project", "oshi-core") {
            return true;
        }
        false
    };

    libs.retain(|l| !is_superseded(&l.name));
    natives.retain(|(l, _, _)| !is_superseded(&l.name));
}
