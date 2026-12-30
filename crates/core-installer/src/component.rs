use std::cmp::Ordering;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::version_json::{AssetIndexRef, LibrarySpec, VersionArguments, VersionDownloads};

// Standardized ordered component UIDs & priorities (Stage 3-A & Stage 4-A HMCL/Prism unified table)
pub const UID_LWJGL2: &str = "org.lwjgl";
pub const UID_LWJGL3: &str = "org.lwjgl3";
pub const UID_MINECRAFT: &str = "net.minecraft";
pub const UID_OPTIFINE: &str = "optifine.OptiFine";
pub const UID_FORGE: &str = "net.minecraftforge";
pub const UID_NEOFORGE: &str = "net.neoforged";
pub const UID_FABRIC: &str = "net.fabricmc.fabric-loader";
pub const UID_QUILT: &str = "org.quiltmc.quilt-loader";
pub const UID_LEGACY_FABRIC: &str = "net.legacyfabric.fabric-loader";
pub const UID_CLEANROOM: &str = "com.cleanroommc";
pub const UID_LITELOADER: &str = "com.mumfrey.liteloader";

pub const PRIORITY_LWJGL: i64 = -20;
pub const PRIORITY_MC: i64 = 0;
pub const PRIORITY_OPTIFINE: i64 = 10_000;
pub const PRIORITY_LOADER: i64 = 30_000;
pub const PRIORITY_LITELOADER: i64 = 60_000;

/// Mod loader categories exposed across IPC & UI wizards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LoaderKind {
    Vanilla,
    Fabric,
    NeoForge,
    Forge,
    Quilt,
    OptiFine,
    LiteLoader,
}

impl LoaderKind {
    pub const fn component_uid(self) -> &'static str {
        match self {
            Self::Vanilla => UID_MINECRAFT,
            Self::Fabric => UID_FABRIC,
            Self::NeoForge => UID_NEOFORGE,
            Self::Forge => UID_FORGE,
            Self::Quilt => UID_QUILT,
            Self::OptiFine => UID_OPTIFINE,
            Self::LiteLoader => UID_LITELOADER,
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Vanilla => "Minecraft",
            Self::Fabric => "Fabric",
            Self::NeoForge => "NeoForge",
            Self::Forge => "Forge",
            Self::Quilt => "Quilt",
            Self::OptiFine => "OptiFine",
            Self::LiteLoader => "LiteLoader",
        }
    }

    pub const fn default_priority(self) -> i64 {
        match self {
            Self::Vanilla => PRIORITY_MC,
            Self::OptiFine => PRIORITY_OPTIFINE,
            Self::Fabric | Self::NeoForge | Self::Forge | Self::Quilt => PRIORITY_LOADER,
            Self::LiteLoader => PRIORITY_LITELOADER,
        }
    }

    pub fn from_uid(uid: &str) -> Option<Self> {
        match uid {
            UID_MINECRAFT => Some(Self::Vanilla),
            UID_FABRIC => Some(Self::Fabric),
            UID_NEOFORGE => Some(Self::NeoForge),
            UID_FORGE => Some(Self::Forge),
            UID_QUILT => Some(Self::Quilt),
            UID_OPTIFINE => Some(Self::OptiFine),
            UID_LITELOADER => Some(Self::LiteLoader),
            _ => None,
        }
    }
}

/// Validates component UID against anchored pattern `^[a-zA-Z0-9-_]+(?:\.[a-zA-Z0-9-_]+)*$`
/// to prevent path traversal into `store/components/` or `patches/` (Stage 3-A).
pub fn validate_component_uid(uid: &str) -> AppResult<()> {
    if uid.is_empty() || uid.len() > 128 {
        return Err(AppError::InvalidPath {
            path: uid.to_string(),
            reason: "组件 UID 长度不合法".to_string(),
        });
    }
    for segment in uid.split('.') {
        if segment.is_empty()
            || !segment
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(AppError::InvalidPath {
                path: uid.to_string(),
                reason: "组件 UID 含非法字符或路径穿越序列".to_string(),
            });
        }
    }
    Ok(())
}

/// Five-segment Maven coordinate (`group:artifact:version[:classifier][@ext]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MavenCoordinate {
    pub group_id: String,
    pub artifact_id: String,
    pub version: String,
    pub classifier: Option<String>,
    pub extension: String,
}

/// Five-tuple deduplication key used by `LaunchManifestNormalizer::unique_libraries`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LibrarySlotKey {
    pub group_id: String,
    pub artifact_id: String,
    pub classifier: Option<String>,
    pub extension: String,
    pub is_native: bool,
}

impl MavenCoordinate {
    pub fn parse(raw: &str) -> Option<Self> {
        let normalized = raw.trim().replace('\\', "/");
        let (coord_part, ext) = match normalized.split_once('@') {
            Some((left, right)) if !right.is_empty() => (left, right.to_string()),
            _ => (normalized.as_str(), "jar".to_string()),
        };
        let parts: Vec<&str> = coord_part.split(':').collect();
        if parts.len() < 3 || parts.len() > 4 {
            return None;
        }
        let group_id = parts[0].trim();
        let artifact_id = parts[1].trim();
        let version = parts[2].trim();
        if group_id.is_empty() || artifact_id.is_empty() || version.is_empty() {
            return None;
        }
        let classifier = parts
            .get(3)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        Some(Self {
            group_id: group_id.to_string(),
            artifact_id: artifact_id.to_string(),
            version: version.to_string(),
            classifier,
            extension: ext,
        })
    }

    pub fn slot_key(&self, is_native: bool) -> LibrarySlotKey {
        LibrarySlotKey {
            group_id: self.group_id.clone(),
            artifact_id: self.artifact_id.clone(),
            classifier: self.classifier.clone(),
            extension: self.extension.clone(),
            is_native,
        }
    }

    pub fn to_relative_path(&self) -> String {
        let group_path = self.group_id.replace('.', "/");
        match &self.classifier {
            Some(cls) => format!(
                "{group_path}/{}/{}/{}-{}-{cls}.{}",
                self.artifact_id, self.version, self.artifact_id, self.version, self.extension
            ),
            None => format!(
                "{group_path}/{}/{}/{}-{}.{}",
                self.artifact_id, self.version, self.artifact_id, self.version, self.extension
            ),
        }
    }

    pub fn filename(&self) -> String {
        match &self.classifier {
            Some(cls) => format!(
                "{}-{}-{cls}.{}",
                self.artifact_id, self.version, self.extension
            ),
            None => format!("{}-{}.{}", self.artifact_id, self.version, self.extension),
        }
    }

    pub fn with_classifier(&self, classifier: Option<String>) -> Self {
        Self {
            group_id: self.group_id.clone(),
            artifact_id: self.artifact_id.clone(),
            version: self.version.clone(),
            classifier,
            extension: self.extension.clone(),
        }
    }

    pub fn to_descriptor(&self) -> String {
        let mut s = format!("{}:{}:{}", self.group_id, self.artifact_id, self.version);
        if let Some(cls) = &self.classifier {
            s.push(':');
            s.push_str(cls);
        }
        if self.extension != "jar" {
            s.push('@');
            s.push_str(&self.extension);
        }
        s
    }

    pub fn is(&self, group_id: &str, artifact_id: &str) -> bool {
        self.group_id == group_id && self.artifact_id == artifact_id
    }
}

/// Immutable declarative component patch persisted in `store/components/<uid>/<version>.json`
/// or inline in `instance_components.custom_patch_json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentPatch {
    pub uid: String,
    pub name: String,
    pub version: String,
    pub priority_order: i64,
    #[serde(default)]
    pub main_class: Option<String>,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub arguments: Option<VersionArguments>,
    #[serde(default)]
    pub libraries: Vec<LibrarySpec>,
    /// Explicit `group:artifact` exclusions for L3 geek override patches.
    #[serde(default)]
    pub remove_libraries: Vec<String>,
    /// When true (L3 geek overrides), libraries in this patch override lower-priority libraries
    /// even if the version is older (intentional downgrade support — fixes Prism limitation!).
    #[serde(default)]
    pub force_override_libraries: bool,
    #[serde(default)]
    pub jvm_args: Vec<String>,
    #[serde(default)]
    pub tweakers: Vec<String>,
    #[serde(default)]
    pub traits: Vec<String>,
    #[serde(default)]
    pub clear_logging: bool,
    #[serde(default)]
    pub java_major: Option<u32>,
    #[serde(default)]
    pub asset_index: Option<AssetIndexRef>,
    #[serde(default)]
    pub assets: Option<String>,
    #[serde(default)]
    pub downloads: Option<VersionDownloads>,
    #[serde(default)]
    pub version_type: Option<String>,
    /// OptiFine `buildof.txt` timestamp string (used to guard Forge 1.17.1 < H1_pre2).
    #[serde(default)]
    pub optifine_buildof: Option<String>,
    /// Relative paths under `store/libraries/` emitted by modern Forge/NeoForge install processors
    /// (enables self-healing regeneration even when processor outputs are absent from `version.json`).
    #[serde(default)]
    pub processor_outputs: Vec<String>,
}

/// Compares version strings numerically by segment (e.g. `9.10 > 9.3`, `14.23.5.2860 > 14.23.5.2768`,
/// `1.0.0 > 1.0.0-beta1`).
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn split_main_pre(s: &str) -> (&str, Option<&str>) {
        let base = s.split('+').next().unwrap_or(s);
        match base.split_once('-') {
            Some((m, p)) => (m, Some(p)),
            None => (base, None),
        }
    }

    let (a_main, a_pre) = split_main_pre(a.trim());
    let (b_main, b_pre) = split_main_pre(b.trim());

    let a_segs: Vec<&str> = a_main.split(['.', '_']).collect();
    let b_segs: Vec<&str> = b_main.split(['.', '_']).collect();
    let max_len = a_segs.len().max(b_segs.len());

    for i in 0..max_len {
        let sa = a_segs.get(i).copied().unwrap_or("0");
        let sb = b_segs.get(i).copied().unwrap_or("0");
        let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
            (Ok(na), Ok(nb)) => na.cmp(&nb),
            _ => sa.cmp(sb),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }

    match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(pa), Some(pb)) => compare_prerelease_tokens(pa, pb),
    }
}

/// Compares SemVer pre-release identifiers numerically by split segments (`beta.2 < beta.10`,
/// `pre2 < pre10`, `rc1 < rc12`).
fn compare_prerelease_tokens(pa: &str, pb: &str) -> Ordering {
    fn split_alnum(s: &str) -> Vec<String> {
        let mut parts = Vec::new();
        for seg in s.split(['.', '_', '-']).filter(|x| !x.is_empty()) {
            let mut cur = String::new();
            let mut cur_is_digit: Option<bool> = None;
            for ch in seg.chars() {
                let d = ch.is_ascii_digit();
                if cur_is_digit.is_some_and(|prev| prev != d) && !cur.is_empty() {
                    parts.push(std::mem::take(&mut cur));
                }
                cur.push(ch);
                cur_is_digit = Some(d);
            }
            if !cur.is_empty() {
                parts.push(cur);
            }
        }
        parts
    }

    let a_toks = split_alnum(pa);
    let b_toks = split_alnum(pb);
    for (ta, tb) in a_toks.iter().zip(b_toks.iter()) {
        let ord = match (ta.parse::<u64>(), tb.parse::<u64>()) {
            (Ok(na), Ok(nb)) => na.cmp(&nb),
            _ => ta.cmp(tb),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a_toks.len().cmp(&b_toks.len())
}

pub fn is_primary_loader_uid(uid: &str) -> bool {
    matches!(
        uid,
        UID_FORGE | UID_NEOFORGE | UID_FABRIC | UID_QUILT | UID_LEGACY_FABRIC | UID_CLEANROOM
    )
}

/// Validates component mutual exclusion & known historical broken combinations (Stage 4-A matrix).
/// Returns non-fatal user warnings on `Ok(warnings)`, or a hard error on impossible combinations.
pub fn validate_component_compatibility(
    mc_version: &str,
    components: &[(String, String, Option<String>)],
) -> AppResult<Vec<String>> {
    let mut warnings = Vec::new();
    let primaries: Vec<&str> = components
        .iter()
        .map(|(uid, _, _)| uid.as_str())
        .filter(|uid| is_primary_loader_uid(uid))
        .collect();

    if primaries.len() > 1 {
        let names: Vec<&str> = primaries
            .iter()
            .map(|uid| {
                LoaderKind::from_uid(uid)
                    .map(LoaderKind::display_name)
                    .unwrap_or(uid)
            })
            .collect();
        return Err(AppError::IncompatibleComponents {
            reason: format!(
                "主模组加载器两两互斥，不能在同一个实例同时安装：{}。",
                names.join(" + ")
            ),
            suggestion: Some(
                "请先移除现有的主模组加载器，或新建一个独立的游戏实例来使用另一个加载器。"
                    .to_string(),
            ),
        });
    }

    let primary = primaries.first().copied();
    let has_optifine = components.iter().any(|(u, _, _)| u == UID_OPTIFINE);
    let has_liteloader = components.iter().any(|(u, _, _)| u == UID_LITELOADER);

    if has_optifine
        && let Some(p) = primary
        && p != UID_FORGE
    {
        let name = LoaderKind::from_uid(p)
            .map(LoaderKind::display_name)
            .unwrap_or(p);
        return Err(AppError::IncompatibleComponents {
            reason: format!("OptiFine 不能与 {name} 共存。"),
            suggestion: Some(
                "对于 Fabric / NeoForge / Quilt，推荐在实例就绪后安装性能更强的 Sodium (钠) + Iris 光影模组！"
                    .to_string(),
            ),
        });
    }

    if has_liteloader {
        if let Some(p) = primary
            && p != UID_FORGE
        {
            return Err(AppError::IncompatibleComponents {
                reason: "LiteLoader 仅支持独立安装或与 1.12.2 及以下版本的 Forge 共存。"
                    .to_string(),
                suggestion: Some(
                    "请取消叠加 LiteLoader，或改用 1.12.2 / 1.7.10 的 Forge 实例。".to_string(),
                ),
            });
        }
        if compare_versions(mc_version, "1.12.2") == Ordering::Greater {
            return Err(AppError::IncompatibleComponents {
                reason: format!(
                    "LiteLoader 仅支持 Minecraft 1.12.2 及更早版本，不支持 Minecraft {mc_version}。"
                ),
                suggestion: Some(
                    "请移除 LiteLoader 组件，或选择 1.12.2 / 1.7.10 等经典版本安装。".to_string(),
                ),
            });
        }
    }

    // Check historical broken ranges
    let forge_ver = components
        .iter()
        .find(|(u, _, _)| u == UID_FORGE)
        .map(|(_, v, _)| v.as_str());
    let optifine_buildof = components
        .iter()
        .find(|(u, _, _)| u == UID_OPTIFINE)
        .and_then(|(_, _, b)| b.as_deref());

    if let Some(fv) = forge_ver {
        if has_optifine
            && mc_version == "1.20.1"
            && compare_versions(fv, "47.3.0") != Ordering::Less
        {
            return Err(AppError::IncompatibleComponents {
                reason: format!(
                    "Minecraft 1.20.1 下的 Forge {fv} (>= 47.3.0) 与停更于 2023 年底的 OptiFine HD_U_I6 存在底层字节码不兼容（启动时必报 NoSuchMethodError: ResourceLocation.parse 崩溃）。"
                ),
                suggestion: Some(
                    "方案 A：若需使用 OptiFine，请将 Forge 版本选为官方兼容版 47.2.18 ~ 47.2.32；方案 B：若使用最新 Forge 47.4.x，推荐改用性能与现代模组兼容性更好的 Embeddium + Oculus 组合。"
                        .to_string(),
                ),
            });
        }
        if has_optifine
            && mc_version.starts_with("1.17")
            && let Some(buildof) = optifine_buildof
            && buildof < "20210924-190833"
        {
            return Err(AppError::IncompatibleComponents {
                reason:
                    "Minecraft 1.17.1 下 Forge 仅兼容 OptiFine HD U H1 Pre2 (20210924) 及更新版本。"
                        .to_string(),
                suggestion: Some("请选择更新版本的 OptiFine。".to_string()),
            });
        }
        if has_liteloader
            && mc_version == "1.12.2"
            && compare_versions(fv, "14.23.5.2760") != Ordering::Less
            && compare_versions(fv, "14.23.5.2773") == Ordering::Less
        {
            warnings.push(
                "Forge 1.12.2 (2760~2772) 与 LiteLoader 存在事件总线冲突，建议将 Forge 升级至 14.23.5.2860。"
                    .to_string(),
            );
        }
        if has_optifine
            && mc_version == "1.14.4"
            && compare_versions(fv, "28.2.2") != Ordering::Less
        {
            warnings.push(
                "Forge 1.14.4 (>= 28.2.2) 可能与停更较早的 OptiFine 1.14.4 存在接口冲突。"
                    .to_string(),
            );
        }
    }

    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_component_uid_against_path_traversal() {
        assert!(validate_component_uid("net.minecraft").is_ok());
        assert!(validate_component_uid("net.fabricmc.fabric-loader").is_ok());
        assert!(validate_component_uid("../../etc/passwd").is_err());
        assert!(validate_component_uid("net..minecraft").is_err());
        assert!(validate_component_uid("net/minecraft").is_err());
    }

    #[test]
    fn enforces_loader_mutual_exclusion_and_historical_ranges() {
        // Fabric + NeoForge rejected
        assert!(
            validate_component_compatibility(
                "1.21.1",
                &[
                    (UID_FABRIC.into(), "0.16.9".into(), None),
                    (UID_NEOFORGE.into(), "21.1.72".into(), None),
                ]
            )
            .is_err()
        );
        // Fabric + OptiFine rejected with helpful hint
        let err = validate_component_compatibility(
            "1.20.1",
            &[
                (UID_FABRIC.into(), "0.16.9".into(), None),
                (UID_OPTIFINE.into(), "HD_U_I6".into(), None),
            ],
        )
        .unwrap_err();
        assert!(matches!(
            err,
            AppError::IncompatibleComponents {
                suggestion: Some(ref s),
                ..
            } if s.contains("Sodium")
        ));

        // Forge 1.20.1 >= 47.3.0 + OptiFine rejected with 47.2.x / Embeddium guidance,
        // while Forge 47.2.18 + OptiFine is cleanly allowed!
        let forge_of_err = validate_component_compatibility(
            "1.20.1",
            &[
                (UID_FORGE.into(), "47.4.32".into(), None),
                (UID_OPTIFINE.into(), "1.20.1_HD_U_I6".into(), None),
            ],
        )
        .unwrap_err();
        assert!(matches!(
            forge_of_err,
            AppError::IncompatibleComponents {
                suggestion: Some(ref s),
                ..
            } if s.contains("47.2.18") && s.contains("Embeddium")
        ));
        assert!(
            validate_component_compatibility(
                "1.20.1",
                &[
                    (UID_FORGE.into(), "47.2.18".into(), None),
                    (UID_OPTIFINE.into(), "1.20.1_HD_U_I6".into(), None),
                ],
            )
            .is_ok()
        );

        // LiteLoader on MC > 1.12.2 blocked
        assert!(matches!(
            validate_component_compatibility(
                "1.20.1",
                &[(UID_LITELOADER.into(), "1.12.2-SNAPSHOT".into(), None)],
            ),
            Err(AppError::IncompatibleComponents { .. })
        ));

        // Forge + OptiFine + LiteLoader on 1.12.2-2860 allowed cleanly
        let ok = validate_component_compatibility(
            "1.12.2",
            &[
                (UID_FORGE.into(), "14.23.5.2860".into(), None),
                (UID_OPTIFINE.into(), "HD_U_G5".into(), None),
                (UID_LITELOADER.into(), "1.12.2-SNAPSHOT".into(), None),
            ],
        )
        .unwrap();
        assert!(ok.is_empty());

        // Forge 1.17.1 + pre-H1_pre2 OptiFine blocked
        assert!(
            validate_component_compatibility(
                "1.17.1",
                &[
                    (UID_FORGE.into(), "37.1.1".into(), None),
                    (
                        UID_OPTIFINE.into(),
                        "HD_U_H1_pre1".into(),
                        Some("20210901-000000".into()),
                    ),
                ]
            )
            .is_err()
        );
    }

    #[test]
    fn compares_versions_numerically() {
        assert_eq!(compare_versions("9.10", "9.3"), Ordering::Greater);
        assert_eq!(
            compare_versions("14.23.5.2860", "14.23.5.2768"),
            Ordering::Greater
        );
        assert_eq!(compare_versions("1.0.0", "1.0.0-beta1"), Ordering::Greater);
        assert_eq!(
            compare_versions("1.0.0-beta.2", "1.0.0-beta.10"),
            Ordering::Less
        );
        assert_eq!(
            compare_versions("1.0.0-pre2", "1.0.0-pre10"),
            Ordering::Less
        );
        assert_eq!(compare_versions("6.12.0", "6.12.0"), Ordering::Equal);
    }
}
