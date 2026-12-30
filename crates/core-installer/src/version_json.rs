use std::collections::HashMap;

use core_java::JavaArch;
use serde::{Deserialize, Serialize};

/// Target-JVM-aware evaluation context (Stage 3-A Prism `RuntimeContext` + `isLegacyArch()` firewall).
#[derive(Debug, Clone, Copy)]
pub struct RuntimeContext {
    pub os_name: &'static str,
    pub java_arch: JavaArch,
}

impl RuntimeContext {
    pub const fn for_target_java(java_arch: JavaArch) -> Self {
        let os_name = if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "macos") {
            "osx"
        } else {
            "linux"
        };
        Self { os_name, java_arch }
    }

    /// True ONLY when target JVM is x86/x86_64. Blocks legacy x86 native DLLs on ARM64 JVMs!
    pub const fn is_legacy_arch(self) -> bool {
        matches!(self.java_arch, JavaArch::X86_64 | JavaArch::X86)
    }

    pub const fn mojang_arch_str(self) -> &'static str {
        match self.java_arch {
            JavaArch::X86_64 => "x64",
            JavaArch::Aarch64 => "arm64",
            JavaArch::X86 => "x86",
        }
    }

    pub const fn arch_bits_str(self) -> &'static str {
        if self.java_arch.is_64bit() {
            "64"
        } else {
            "32"
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionJson {
    pub id: String,
    #[serde(default)]
    pub inherits_from: Option<String>,
    #[serde(default)]
    pub main_class: String,
    #[serde(default)]
    pub assets: Option<String>,
    #[serde(default)]
    pub asset_index: Option<AssetIndexRef>,
    #[serde(default)]
    pub downloads: Option<VersionDownloads>,
    #[serde(default)]
    pub java_version: Option<JavaVersionSpec>,
    #[serde(default)]
    pub libraries: Vec<LibrarySpec>,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub arguments: Option<VersionArguments>,
    #[serde(default)]
    pub logging: Option<serde_json::Value>,
    #[serde(default, rename = "type")]
    pub version_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexRef {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    #[serde(default)]
    pub total_size: Option<u64>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionDownloads {
    #[serde(default)]
    pub client: Option<DownloadArtifact>,
    #[serde(default)]
    pub client_mappings: Option<DownloadArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadArtifact {
    pub path: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersionSpec {
    pub component: String,
    pub major_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibrarySpec {
    pub name: String,
    #[serde(default)]
    pub downloads: Option<LibraryDownloads>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub natives: Option<HashMap<String, String>>,
    #[serde(default)]
    pub extract: Option<ExtractSpec>,
    #[serde(default)]
    pub rules: Option<Vec<RuleSpec>>,
    #[serde(default)]
    pub checksums: Option<Vec<String>>,
    #[serde(default)]
    pub clientreq: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryDownloads {
    #[serde(default)]
    pub artifact: Option<DownloadArtifact>,
    #[serde(default)]
    pub classifiers: Option<HashMap<String, DownloadArtifact>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractSpec {
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleSpec {
    pub action: String,
    #[serde(default)]
    pub os: Option<OsRule>,
    #[serde(default)]
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionArguments {
    #[serde(default)]
    pub game: Vec<ArgumentEntry>,
    #[serde(default)]
    pub jvm: Vec<ArgumentEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArgumentEntry {
    Simple(String),
    Conditional {
        #[serde(default)]
        rules: Vec<RuleSpec>,
        value: StringOrVec,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

impl StringOrVec {
    pub fn as_slice_owned(&self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s.clone()],
            Self::Many(v) => v.clone(),
        }
    }
}

/// Evaluates Mojang `rules[]` sequentially (last matching rule wins; empty/None defaults to allow).
pub fn evaluate_rules(
    rules: Option<&[RuleSpec]>,
    ctx: RuntimeContext,
    active_features: &HashMap<String, bool>,
) -> bool {
    let Some(list) = rules else {
        return true;
    };
    if list.is_empty() {
        return true;
    }

    let mut allowed = false;
    for rule in list {
        if rule_matches(rule, ctx, active_features) {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

fn rule_matches(
    rule: &RuleSpec,
    ctx: RuntimeContext,
    active_features: &HashMap<String, bool>,
) -> bool {
    if let Some(os) = &rule.os {
        if let Some(name) = &os.name
            && !os_name_matches(name, ctx)
        {
            return false;
        }
        if let Some(arch) = &os.arch
            && !arch_matches(arch, ctx.java_arch)
        {
            return false;
        }
    }

    if let Some(features) = &rule.features {
        for (feat_key, expected) in features {
            let actual = active_features.get(feat_key).copied().unwrap_or(false);
            if actual != *expected {
                return false;
            }
        }
    }

    true
}

fn os_name_matches(rule_os: &str, ctx: RuntimeContext) -> bool {
    match rule_os {
        "windows-arm64" => ctx.os_name == "windows" && ctx.java_arch == JavaArch::Aarch64,
        "osx-arm64" => ctx.os_name == "osx" && ctx.java_arch == JavaArch::Aarch64,
        "linux-arm64" => ctx.os_name == "linux" && ctx.java_arch == JavaArch::Aarch64,
        other => other == ctx.os_name,
    }
}

fn arch_matches(rule_arch: &str, java_arch: JavaArch) -> bool {
    match rule_arch.to_ascii_lowercase().as_str() {
        "x86" | "i386" | "i686" => java_arch == JavaArch::X86,
        "x64" | "x86_64" | "amd64" => java_arch == JavaArch::X86_64,
        "arm64" | "aarch64" => java_arch == JavaArch::Aarch64,
        _ => false,
    }
}

/// Resolves the native classifier key for a library honoring the double ARM64 firewall (`is_legacy_arch`).
pub fn resolve_native_classifier(
    lib: &LibrarySpec,
    ctx: RuntimeContext,
) -> Option<(String, &DownloadArtifact)> {
    let natives = lib.natives.as_ref()?;
    let classifiers = lib.downloads.as_ref()?.classifiers.as_ref()?;

    let arch_specific_key = match (ctx.os_name, ctx.java_arch) {
        ("windows", JavaArch::Aarch64) => Some("windows-arm64"),
        ("osx", JavaArch::Aarch64) => Some("osx-arm64"),
        ("linux", JavaArch::Aarch64) => Some("linux-arm64"),
        _ => None,
    };

    let raw_classifier = arch_specific_key.and_then(|k| natives.get(k)).or_else(|| {
        if ctx.is_legacy_arch() {
            natives.get(ctx.os_name)
        } else {
            None
        }
    })?;

    let resolved_key = raw_classifier.replace("${arch}", ctx.arch_bits_str());
    classifiers
        .get(&resolved_key)
        .map(|art| (resolved_key, art))
}

/// Converts Maven coordinates `group:artifact:version[:classifier][@ext]` into a normalized relative path.
pub fn maven_coord_to_path(coord: &str) -> Option<String> {
    let (main_part, ext) = match coord.split_once('@') {
        Some((m, e)) => (m, e),
        None => (coord, "jar"),
    };
    let parts: Vec<&str> = main_part.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let group_path = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let file_name = if parts.len() >= 4 && !parts[3].is_empty() {
        format!("{artifact}-{version}-{}.{ext}", parts[3])
    } else {
        format!("{artifact}-{version}.{ext}")
    };
    Some(format!("{group_path}/{artifact}/{version}/{file_name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_multiple_allow_rules_as_union_and_blocks_x86_natives_on_arm64() {
        let rules = vec![
            RuleSpec {
                action: "allow".to_string(),
                os: Some(OsRule {
                    name: Some("windows".to_string()),
                    arch: None,
                    version: None,
                }),
                features: None,
            },
            RuleSpec {
                action: "allow".to_string(),
                os: Some(OsRule {
                    name: Some("linux".to_string()),
                    arch: None,
                    version: None,
                }),
                features: None,
            },
        ];

        let empty = HashMap::new();
        let win_ctx = RuntimeContext {
            os_name: "windows",
            java_arch: JavaArch::X86_64,
        };
        let mac_ctx = RuntimeContext {
            os_name: "osx",
            java_arch: JavaArch::Aarch64,
        };
        assert!(evaluate_rules(Some(&rules), win_ctx, &empty));
        assert!(!evaluate_rules(Some(&rules), mac_ctx, &empty));

        // ARM64 firewall check: legacy `"windows"` classifier must NOT extract onto ARM64 JVM
        let mut natives = HashMap::new();
        natives.insert("windows".to_string(), "natives-windows".to_string());
        let mut classifiers = HashMap::new();
        classifiers.insert(
            "natives-windows".to_string(),
            DownloadArtifact {
                path: Some("org/lwjgl/lwjgl-natives-windows.jar".to_string()),
                sha1: None,
                size: None,
                url: "https://libraries.minecraft.net/org/lwjgl/lwjgl-natives-windows.jar"
                    .to_string(),
            },
        );
        let lib = LibrarySpec {
            name: "org.lwjgl:lwjgl:3.3.1".to_string(),
            downloads: Some(LibraryDownloads {
                artifact: None,
                classifiers: Some(classifiers),
            }),
            url: None,
            natives: Some(natives),
            extract: None,
            rules: None,
            checksums: None,
            clientreq: None,
        };

        assert!(resolve_native_classifier(&lib, win_ctx).is_some());
        let win_arm64 = RuntimeContext {
            os_name: "windows",
            java_arch: JavaArch::Aarch64,
        };
        assert!(resolve_native_classifier(&lib, win_arm64).is_none());
    }

    #[test]
    fn converts_four_segment_maven_coordinates_cleanly() {
        assert_eq!(
            maven_coord_to_path("org.lwjgl:lwjgl:3.3.3:natives-windows"),
            Some("org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar".to_string())
        );
        assert_eq!(
            maven_coord_to_path("net.minecraftforge:forge:1.20.1-47.3.0:universal@jar"),
            Some(
                "net/minecraftforge/forge/1.20.1-47.3.0/forge-1.20.1-47.3.0-universal.jar"
                    .to_string()
            )
        );
    }
}
