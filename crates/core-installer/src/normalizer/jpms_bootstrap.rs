use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;

use crate::component::{MavenCoordinate, compare_versions};
use crate::version_json::{ArgumentEntry, LibrarySpec};

pub(super) fn find_library_version(
    libs: &[LibrarySpec],
    group_id: &str,
    artifact_id: &str,
) -> Option<String> {
    libs.iter()
        .filter_map(|l| MavenCoordinate::parse(&l.name))
        .find(|c| c.is(group_id, artifact_id))
        .map(|c| c.version)
}

/// Aligns JAR paths inside `-p` / `--module-path` JVM arguments to the final winning library versions.
pub(super) fn align_module_path_versions(
    jvm_args: &mut [ArgumentEntry],
    active_libs: &[LibrarySpec],
) {
    let winning_by_slot: HashMap<(String, String, Option<String>), MavenCoordinate> = active_libs
        .iter()
        .filter_map(|l| MavenCoordinate::parse(&l.name))
        .map(|c| {
            (
                (
                    c.group_id.clone(),
                    c.artifact_id.clone(),
                    c.classifier.clone(),
                ),
                c,
            )
        })
        .collect();

    let mut next_is_module_path = false;
    for entry in jvm_args.iter_mut() {
        let ArgumentEntry::Simple(tok) = entry else {
            continue;
        };
        if next_is_module_path {
            next_is_module_path = false;
            *tok = rewrite_module_path_value(tok, &winning_by_slot);
            continue;
        }
        if tok == "-p" || tok == "--module-path" {
            next_is_module_path = true;
        } else if let Some(rest) = tok.strip_prefix("--module-path=") {
            *tok = format!(
                "--module-path={}",
                rewrite_module_path_value(rest, &winning_by_slot)
            );
        }
    }
}

fn rewrite_module_path_value(
    raw: &str,
    winning: &HashMap<(String, String, Option<String>), MavenCoordinate>,
) -> String {
    let sep = if raw.contains("${classpath_separator}") {
        "${classpath_separator}"
    } else if raw.contains(';') {
        ";"
    } else {
        ":"
    };

    raw.split(sep)
        .map(|part| {
            let Some((prefix, rel)) = split_library_dir_prefix(part) else {
                return part.to_string();
            };
            let Some(coord) = parse_maven_coord_from_rel_path(rel) else {
                return part.to_string();
            };
            if let Some(winner) =
                winning.get(&(coord.group_id, coord.artifact_id, coord.classifier))
            {
                format!("{prefix}{}", winner.to_relative_path())
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(sep)
}

fn split_library_dir_prefix(part: &str) -> Option<(&str, &str)> {
    for marker in ["${library_directory}/", "${libraries_directory}/"] {
        if let Some(rest) = part.strip_prefix(marker) {
            return Some((marker, rest));
        }
    }
    None
}

fn parse_maven_coord_from_rel_path(rel: &str) -> Option<MavenCoordinate> {
    let norm = rel.replace('\\', "/");
    let segs: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() < 4 {
        return None;
    }
    let filename = segs[segs.len() - 1];
    let version = segs[segs.len() - 2];
    let artifact_id = segs[segs.len() - 3];
    let group_id = segs[..segs.len() - 3].join(".");

    let (stem, ext) = filename.rsplit_once('.')?;
    let expected_prefix = format!("{artifact_id}-{version}");
    let classifier = if stem == expected_prefix {
        None
    } else {
        stem.strip_prefix(&format!("{expected_prefix}-"))
            .map(ToString::to_string)
    };

    Some(MavenCoordinate {
        group_id,
        artifact_id: artifact_id.to_string(),
        version: version.to_string(),
        classifier,
        extension: ext.to_string(),
    })
}

/// Sanitizes `-DignoreList=` for `BootstrapLauncher` across both historical eras:
/// - `>= 0.1.17`: idempotently appends `,${primary_jar_filename}` to prevent JPMS Split-Package crash;
/// - `< 0.1.17`: rewrites short substring tokens (`asm`, `client-extra`, etc.) into exact paths
///   matched strictly by pure filename so paths like `C:\Users\asm\...` NEVER wipe the classpath!
pub(super) fn sanitize_bootstraplauncher_ignore_list(
    jvm_args: &mut [ArgumentEntry],
    bootstrap_version: &str,
    active_libs: &[LibrarySpec],
    primary_jar_filename: &str,
    libraries_dir: &Path,
) {
    let is_legacy_substring_matcher =
        compare_versions(bootstrap_version, "0.1.17") == Ordering::Less;

    for entry in jvm_args.iter_mut() {
        let ArgumentEntry::Simple(tok) = entry else {
            continue;
        };
        let Some(raw_list) = tok.strip_prefix("-DignoreList=") else {
            continue;
        };

        let existing_items: Vec<&str> = raw_list
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();

        if !is_legacy_substring_matcher {
            let mut next: Vec<String> = existing_items.iter().map(|s| (*s).to_string()).collect();
            if !next
                .iter()
                .any(|x| x == primary_jar_filename || x == "${primary_jar_name}")
            {
                next.push(primary_jar_filename.to_string());
            }
            *tok = format!("-DignoreList={}", next.join(","));
        } else {
            let mut exact_paths: Vec<String> = Vec::new();
            let lib_dir_clean = dunce::simplified(libraries_dir)
                .to_string_lossy()
                .to_string();
            let sep = std::path::MAIN_SEPARATOR;

            for lib in active_libs {
                let Some(coord) = MavenCoordinate::parse(&lib.name) else {
                    continue;
                };
                let fname = coord.filename();
                if existing_items.iter().any(|pattern| fname.contains(pattern)) {
                    let rel_platform = coord.to_relative_path().replace('/', &sep.to_string());
                    let full = format!("{lib_dir_clean}{sep}{rel_platform}");
                    let safe_entry = full.rsplit(',').next().unwrap_or(&full).to_string();
                    if !exact_paths.contains(&safe_entry) {
                        exact_paths.push(safe_entry);
                    }
                }
            }
            if !exact_paths.iter().any(|p| p == primary_jar_filename) {
                exact_paths.push(primary_jar_filename.to_string());
            }
            *tok = format!("-DignoreList={}", exact_paths.join(","));
        }
    }
}
