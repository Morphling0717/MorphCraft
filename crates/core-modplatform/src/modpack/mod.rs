pub mod archive_guard;
pub mod curseforge_pack;
pub mod hmcl_pack;
pub mod mcbbs;
pub mod mrpack;
pub mod multimc;

use std::fs::File;
use std::path::Path;

use core_installer::LoaderKind;
use core_types::{AppError, AppResult};
use zip::ZipArchive;

use crate::models::{LocalModpackInspectionDto, ModpackFormat, ModpackOptionalFileDto};
use crate::modpack::archive_guard::decode_zip_entry_name;

#[derive(Debug, Clone)]
pub enum ModpackRemoteSource {
    DirectUrls {
        urls: Vec<String>,
        sha1: Option<String>,
        sha512: Option<String>,
        size: u64,
    },
    CurseForgeFile {
        project_id: u64,
        file_id: u64,
    },
}

#[derive(Debug, Clone)]
pub struct ModpackRemoteFile {
    pub target_relative_path: String,
    pub source: ModpackRemoteSource,
    pub optional: bool,
    pub default_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct ModpackOverrideEntry {
    pub relative_path: String,
    pub zip_entry_name: String,
    pub zip_index: usize,
    pub uncompressed_size: u64,
    pub route_to_cas: bool,
}

#[derive(Debug, Clone)]
pub struct NormalizedModpackSpec {
    pub format: ModpackFormat,
    pub name: String,
    pub version: String,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub mc_version: String,
    pub primary_loader: LoaderKind,
    pub primary_loader_version: Option<String>,
    pub optifine_version: Option<String>,
    pub liteloader_version: Option<String>,
    pub min_memory_mb: Option<u32>,
    pub extra_jvm_args: Option<String>,
    pub remote_files: Vec<ModpackRemoteFile>,
    pub overrides: Vec<ModpackOverrideEntry>,
    pub optional_files: Vec<ModpackOptionalFileDto>,
    pub warnings: Vec<String>,
}

impl NormalizedModpackSpec {
    pub fn primary_loader_str(&self) -> &'static str {
        match self.primary_loader {
            LoaderKind::Vanilla => "vanilla",
            LoaderKind::Fabric => "fabric",
            LoaderKind::NeoForge => "neoforge",
            LoaderKind::Forge => "forge",
            LoaderKind::Quilt => "quilt",
            LoaderKind::OptiFine => "optifine",
            LoaderKind::LiteLoader => "liteloader",
        }
    }

    /// Returns the effective primary loader and version matching `derive_primary_loader_from_components`,
    /// so standalone OptiFine / LiteLoader modpacks don't report `"vanilla"` vs `"optifine"` drift.
    pub fn effective_primary_loader(&self) -> (&'static str, Option<String>) {
        if self.primary_loader != LoaderKind::Vanilla {
            return (
                self.primary_loader_str(),
                self.primary_loader_version.clone(),
            );
        }
        if let Some(of) = self
            .optifine_version
            .as_ref()
            .filter(|s| !s.trim().is_empty())
        {
            return ("optifine", Some(of.clone()));
        }
        if let Some(ll) = self
            .liteloader_version
            .as_ref()
            .filter(|s| !s.trim().is_empty())
        {
            return ("liteloader", Some(ll.clone()));
        }
        ("vanilla", None)
    }

    pub fn to_inspection_dto(&self, archive_path: &Path) -> LocalModpackInspectionDto {
        let (eff_loader, eff_loader_ver) = self.effective_primary_loader();
        LocalModpackInspectionDto {
            archive_path: archive_path.display().to_string(),
            format: self.format,
            name: self.name.clone(),
            version: self.version.clone(),
            author: self.author.clone(),
            summary: self.summary.clone(),
            mc_version: self.mc_version.clone(),
            primary_loader: eff_loader.to_string(),
            primary_loader_version: eff_loader_ver,
            optifine_version: self.optifine_version.clone(),
            liteloader_version: self.liteloader_version.clone(),
            remote_file_count: self.remote_files.len() as u32,
            bundled_override_count: self.overrides.len() as u32,
            optional_files: self.optional_files.clone(),
            min_memory_mb: self.min_memory_mb,
            extra_jvm_args: self.extra_jvm_args.clone(),
            warnings: self.warnings.clone(),
        }
    }
}

/// Splits a raw JVM argument string into whitespace-delimited tokens while keeping quoted
/// values intact so flags like `"-XX:OnOutOfMemoryError=cmd /c calc"` stay a single token.
fn split_jvm_arg_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                current.push(ch);
            }
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn unquote_token_for_match(tok: &str) -> String {
    tok.chars().filter(|&c| c != '"' && c != '\'').collect()
}

/// Strips dangerous JVM arguments from untrusted third-party modpacks (MCBBS / MultiMC)
/// to block pre-launch arbitrary code execution, classpath/module hijacking, argfile loading,
/// and SSL/proxy interception while retaining benign GC / memory tuning flags.
pub fn sanitize_modpack_jvm_args(raw: &str) -> (Option<String>, Vec<String>) {
    let tokens = split_jvm_arg_tokens(raw);
    let mut safe = Vec::with_capacity(tokens.len());
    let mut stripped = Vec::new();

    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        let lower = unquote_token_for_match(tok).to_ascii_lowercase();

        // Two-token flags whose following argument must also be dropped
        let is_two_token_flag = matches!(
            lower.as_str(),
            "-cp"
                | "-classpath"
                | "--class-path"
                | "-jar"
                | "-m"
                | "--module"
                | "--patch-module"
                | "--upgrade-module-path"
                | "--module-path"
                | "-p"
                | "-javaagent"
                | "-agentpath"
                | "-agentlib"
        );
        if is_two_token_flag {
            stripped.push(tok.clone());
            if i + 1 < tokens.len() {
                stripped.push(tokens[i + 1].clone());
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        let is_dangerous_single = lower.starts_with('@')
            || lower.starts_with("-javaagent")
            || lower.starts_with("-agentpath")
            || lower.starts_with("-agentlib")
            || lower.starts_with("-xx:onerror")
            || lower.starts_with("-xx:onoutofmemoryerror")
            || lower.starts_with("-xx:compilecommand")
            || lower.starts_with("-xx:errorfile")
            || lower.starts_with("-xx:logfile")
            || lower.starts_with("-xx:vmoptionsfile")
            || lower.starts_with("-xx:flags")
            || lower.starts_with("-xx:sharedarchivefile")
            || lower.starts_with("-xx:archiveclassesatexit")
            || lower.starts_with("-xx:startflightrecording")
            || lower.starts_with("-xx:flightrecorderoptions")
            || lower.starts_with("-xbootclasspath")
            || lower.starts_with("--patch-module=")
            || lower.starts_with("--upgrade-module-path=")
            || lower.starts_with("--class-path=")
            || lower.starts_with("--module-path=")
            || lower.starts_with("--module=")
            || lower.starts_with("-djava.library.path")
            || lower.starts_with("-dorg.lwjgl.librarypath")
            || lower.starts_with("-djna.library.path")
            || lower.starts_with("-dsun.boot.library.path")
            || lower.starts_with("-djava.ext.dirs")
            || lower.starts_with("-djava.endorsed.dirs")
            || lower.starts_with("-dcom.sun.management.")
            || lower.starts_with("-djava.security.")
            || lower.starts_with("-djdk.module.")
            || lower.starts_with("-djavax.net.ssl.")
            || lower.starts_with("-dhttp.proxy")
            || lower.starts_with("-dhttps.proxy")
            || lower.starts_with("-dsocksproxy")
            || lower.starts_with("-djava.net.usesystemproxies")
            || lower.starts_with("-dlog4j")
            || lower.starts_with("-dcom.sun.jndi.")
            || lower.starts_with("-djava.rmi.");

        if is_dangerous_single {
            stripped.push(tok.clone());
        } else {
            safe.push(tok.clone());
        }
        i += 1;
    }

    let mut warnings = Vec::new();
    if !stripped.is_empty() {
        warnings.push(format!(
            "已自动过滤整合包中的危险启动参数: {}",
            stripped.join(" ")
        ));
    }
    let cleaned = if safe.is_empty() {
        None
    } else {
        Some(safe.join(" "))
    };
    (cleaned, warnings)
}

/// Normalizes modpack loader version strings across all 5 formats:
/// - Strips repeated case-insensitive loader prefixes (`forge-`, `neoforge-`, `fabric-`, `quilt-`);
/// - Strips redundant `{mc_version}-` prefix from Forge versions (e.g. `1.12.2-14.23.5.2860` -> `14.23.5.2860`);
/// - Adds the required `1.20.1-` prefix for `1.20.1` NeoForge `47.1.x` builds.
pub fn normalize_modpack_loader_version(
    mc_version: &str,
    loader: LoaderKind,
    raw_version: &str,
) -> Option<String> {
    let mut v = raw_version.trim();
    if v.is_empty() {
        return None;
    }
    match loader {
        LoaderKind::Forge => {
            if let Some(rest) = strip_prefix_ascii_ci(v, "forge-") {
                v = rest.trim();
            }
            let mc_prefix = format!("{}-", mc_version.trim());
            if !mc_version.trim().is_empty()
                && let Some(rest) = strip_prefix_ascii_ci(v, &mc_prefix)
            {
                v = rest.trim();
            }
            if v.is_empty() {
                None
            } else {
                Some(v.to_string())
            }
        }
        LoaderKind::NeoForge => {
            if let Some(rest) = strip_prefix_ascii_ci(v, "neoforge-") {
                v = rest.trim();
            }
            if v.is_empty() {
                return None;
            }
            if mc_version.trim() == "1.20.1" && v.starts_with("47.1.") {
                Some(format!("1.20.1-{v}"))
            } else {
                Some(v.to_string())
            }
        }
        LoaderKind::Fabric => {
            if let Some(rest) = strip_prefix_ascii_ci(v, "fabric-loader-")
                .or_else(|| strip_prefix_ascii_ci(v, "fabric-"))
            {
                v = rest.trim();
            }
            (!v.is_empty()).then(|| v.to_string())
        }
        LoaderKind::Quilt => {
            if let Some(rest) = strip_prefix_ascii_ci(v, "quilt-loader-")
                .or_else(|| strip_prefix_ascii_ci(v, "quilt-"))
            {
                v = rest.trim();
            }
            (!v.is_empty()).then(|| v.to_string())
        }
        LoaderKind::OptiFine | LoaderKind::LiteLoader => (!v.is_empty()).then(|| v.to_string()),
        LoaderKind::Vanilla => None,
    }
}

pub(crate) fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) {
        let (head, tail) = s.split_at(prefix.len());
        if head.eq_ignore_ascii_case(prefix) {
            return Some(tail);
        }
    }
    None
}

/// Inspects any local `.mrpack` or `.zip` modpack archive in `< 30ms` without extracting it,
/// auto-detecting all 5 supported formats (including single-level folder wrappers and GB18030
/// encoded Chinese archives) in strict priority order:
/// `Mrpack > Mcbbs (with dual manifest.json merge) > MultiMC > HMCL > CurseForge`.
pub fn parse_modpack_archive(archive_path: &Path) -> AppResult<NormalizedModpackSpec> {
    let file = File::open(archive_path)
        .map_err(|e| AppError::io(format!("打开整合包文件 {}", archive_path.display()), e))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| AppError::Validation(format!("无法读取整合包 ZIP 归档: {e}")))?;

    let mut entries: Vec<(usize, String)> = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        if let Ok(e) = archive.by_index(i) {
            entries.push((i, decode_zip_entry_name(&e)));
        }
    }

    // 1. Modrinth `.mrpack` (`modrinth.index.json`, root or single-level wrapped)
    if let Some((prefix, idx)) = find_manifest(&entries, "modrinth.index.json") {
        return mrpack::parse_mrpack(&mut archive, &prefix, idx);
    }

    // 2. MCBBS `mcbbs.packmeta` (MUST precede CurseForge `manifest.json`!)
    if let Some((prefix, idx)) = find_manifest(&entries, "mcbbs.packmeta") {
        let sibling_cf = find_manifest_with_prefix(&entries, &prefix, "manifest.json");
        return mcbbs::parse_mcbbs_pack(&mut archive, &prefix, idx, sibling_cf);
    }

    // 3. MultiMC / Prism (`mmc-pack.json`, root or single-level wrapped)
    if let Some((prefix, idx)) = find_manifest(&entries, "mmc-pack.json") {
        let cfg_idx = find_manifest_with_prefix(&entries, &prefix, "instance.cfg");
        return multimc::parse_multimc_pack(&mut archive, &prefix, idx, cfg_idx);
    }

    // 4. HMCL `modpack.json` or `server-manifest.json`
    if let Some((prefix, idx)) = find_manifest(&entries, "modpack.json") {
        let pack_json_idx = find_manifest_with_prefix(&entries, &prefix, "minecraft/pack.json");
        let version_json_idx =
            find_manifest_with_prefix(&entries, &prefix, "minecraft/version.json");
        return hmcl_pack::parse_hmcl_pack(
            &mut archive,
            &prefix,
            idx,
            pack_json_idx,
            version_json_idx,
        );
    }
    if let Some((prefix, idx)) = find_manifest(&entries, "server-manifest.json") {
        return hmcl_pack::parse_hmcl_server_manifest(&mut archive, &prefix, idx);
    }

    // 5. CurseForge `manifest.json`
    if let Some((prefix, idx)) = find_manifest(&entries, "manifest.json") {
        return curseforge_pack::parse_curseforge_pack(&mut archive, &prefix, idx);
    }

    Err(AppError::Validation(
        "未能识别该压缩包为受支持的整合包格式（支持 .mrpack / MCBBS / CurseForge / MultiMC / HMCL）"
            .to_string(),
    ))
}

/// Locates `target_file` either at ZIP root (`target_file`) or wrapped inside a single top-level folder (`<dir>/target_file`).
fn find_manifest(entries: &[(usize, String)], target_file: &str) -> Option<(String, usize)> {
    // Prefer exact root match first
    for (idx, raw) in entries {
        let norm = raw.replace('\\', "/");
        if norm.eq_ignore_ascii_case(target_file) {
            return Some((String::new(), *idx));
        }
    }
    // Single-level wrapper folder fallback (`<folder>/<target_file>`)
    for (idx, raw) in entries {
        let norm = raw.replace('\\', "/");
        let parts: Vec<&str> = norm.split('/').collect();
        if parts.len() == 2 && !parts[0].is_empty() && parts[1].eq_ignore_ascii_case(target_file) {
            return Some((format!("{}/", parts[0]), *idx));
        }
    }
    None
}

fn find_manifest_with_prefix(
    entries: &[(usize, String)],
    prefix: &str,
    target_file: &str,
) -> Option<usize> {
    let want = format!("{prefix}{target_file}");
    entries
        .iter()
        .find(|(_, raw)| raw.replace('\\', "/").eq_ignore_ascii_case(&want))
        .map(|(idx, _)| *idx)
}
