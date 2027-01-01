use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use core_java::safe_join_under;
use core_net::{DownloadRequest, NetClient};
use core_types::{AppError, AppResult, TaskNode};
use futures_util::stream::{self, StreamExt};
use zip::ZipArchive;

use crate::component::MavenCoordinate;
use crate::processors::pipeline::DataEntry;
use crate::version_json::LibrarySpec;

fn normalize_abs_path_lexically(raw: &Path) -> AppResult<(PathBuf, Vec<std::ffi::OsString>)> {
    let raw_str = raw.to_string_lossy();
    if raw_str.trim().is_empty() || raw_str.contains('\0') {
        return Err(AppError::InvalidPath {
            path: raw_str.into_owned(),
            reason: "安全拦截：处理器路径为空或包含非法空字节".to_string(),
        });
    }
    let simplified = dunce::simplified(raw);
    if !simplified.is_absolute() {
        return Err(AppError::InvalidPath {
            path: raw.display().to_string(),
            reason: "安全拦截：处理器输出路径必须为绝对路径".to_string(),
        });
    }

    let mut prefix_root = PathBuf::new();
    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    for comp in simplified.components() {
        match comp {
            Component::Prefix(p) => prefix_root.push(p.as_os_str()),
            Component::RootDir => prefix_root.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::Normal(seg) => stack.push(seg.to_os_string()),
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(AppError::InvalidPath {
                        path: raw.display().to_string(),
                        reason: "安全拦截：处理器输出路径包含越界 `..` 跳转".to_string(),
                    });
                }
            }
        }
    }

    Ok((prefix_root, stack))
}

fn os_str_eq_for_fs(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

fn check_containment_and_no_symlinks(
    cand_root: &Path,
    cand_stack: &[std::ffi::OsString],
    base_root: &Path,
    base_stack: &[std::ffi::OsString],
    allow_equal_to_base: bool,
    original_raw: &Path,
) -> AppResult<Option<PathBuf>> {
    if !os_str_eq_for_fs(cand_root.as_os_str(), base_root.as_os_str()) {
        return Ok(None);
    }
    if cand_stack.len() < base_stack.len() {
        return Ok(None);
    }
    if !allow_equal_to_base && cand_stack.len() == base_stack.len() {
        return Ok(None);
    }
    for (c, b) in cand_stack.iter().zip(base_stack.iter()) {
        if !os_str_eq_for_fs(c, b) {
            return Ok(None);
        }
    }

    let mut cur = base_root.to_path_buf();
    for seg in base_stack {
        cur.push(seg);
    }
    for rel_seg in &cand_stack[base_stack.len()..] {
        cur.push(rel_seg);
        if let Ok(meta) = fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            return Err(AppError::InvalidPath {
                path: original_raw.display().to_string(),
                reason: "安全拦截：处理器输出路径包含符号链接或目录联接越界".to_string(),
            });
        }
    }
    Ok(Some(cur))
}

/// Lexically normalizes a resolved processor output path (eliminating `.` and `..` without
/// escaping) and verifies it is strictly contained within `store_dir` (or `temp_root`),
/// rejecting relative paths, root-escaping `..`, outside directories, and symlinks.
pub fn validate_processor_output_path(
    raw_path: &Path,
    store_dir: &Path,
    temp_root: Option<&Path>,
    allow_directory_root: bool,
) -> AppResult<PathBuf> {
    let (cand_root, cand_stack) = normalize_abs_path_lexically(raw_path)?;
    let (store_root, store_stack) = normalize_abs_path_lexically(store_dir)?;

    if let Some(valid) = check_containment_and_no_symlinks(
        &cand_root,
        &cand_stack,
        &store_root,
        &store_stack,
        allow_directory_root,
        raw_path,
    )? {
        return Ok(valid);
    }

    if let Some(tmp) = temp_root {
        let (tmp_root, tmp_stack) = normalize_abs_path_lexically(tmp)?;
        if let Some(valid) = check_containment_and_no_symlinks(
            &cand_root,
            &cand_stack,
            &tmp_root,
            &tmp_stack,
            allow_directory_root,
            raw_path,
        )? {
            return Ok(valid);
        }
    }

    Err(AppError::InvalidPath {
        path: raw_path.display().to_string(),
        reason: "安全拦截：加载器处理器输出路径越出受控 store_dir 沙箱，已阻断写入与删除"
            .to_string(),
    })
}

pub(super) async fn extract_embedded_maven_jars(
    installer_jar: &Path,
    libraries_dir: &Path,
) -> AppResult<()> {
    let jar_path = installer_jar.to_path_buf();
    let lib_root = libraries_dir.to_path_buf();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        let f = File::open(&jar_path).map_err(|e| AppError::io("打开加载器安装包", e))?;
        let mut archive = ZipArchive::new(BufReader::new(f))
            .map_err(|e| AppError::Internal(format!("解析安装包 ZIP 失败: {e}")))?;

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| AppError::Internal(format!("读取安装包条目失败: {e}")))?;
            if entry.is_dir() {
                continue;
            }
            let Some(rel) = entry.name().strip_prefix("maven/") else {
                continue;
            };
            if rel.is_empty() {
                continue;
            }
            let dst = safe_join_under(&lib_root, rel)?;
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建内置库目录", e))?;
            }
            let expected_size = entry.size();
            if expected_size > 0
                && fs::metadata(&dst).is_ok_and(|m| m.is_file() && m.len() == expected_size)
            {
                continue;
            }
            let tmp = dst.with_extension(format!("jar.{}.tmp", uuid::Uuid::now_v7().simple()));
            let copy_res = (|| -> AppResult<()> {
                let mut out =
                    File::create(&tmp).map_err(|e| AppError::io("写入内置库暂存文件", e))?;
                std::io::copy(&mut entry, &mut out)
                    .map_err(|e| AppError::io("解压内置库文件", e))?;
                Ok(())
            })();
            if let Err(err) = copy_res {
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
            if let Err(err) = fs::rename(&tmp, &dst) {
                let _ = fs::remove_file(&tmp);
                if !(expected_size > 0
                    && fs::metadata(&dst).is_ok_and(|m| m.is_file() && m.len() == expected_size))
                {
                    return Err(AppError::io("原子落盘内置库文件", err));
                }
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("解压内置构件线程异常: {e}")))?
}

pub(super) async fn extract_profile_data_entries(
    installer_jar: &Path,
    data: &HashMap<String, DataEntry>,
    temp_root: &Path,
    libraries_dir: &Path,
) -> AppResult<HashMap<String, String>> {
    let jar_path = installer_jar.to_path_buf();
    let data_owned = data.clone();
    let temp_owned = temp_root.to_path_buf();
    let libs_owned = libraries_dir.to_path_buf();

    tokio::task::spawn_blocking(move || -> AppResult<HashMap<String, String>> {
        let f = File::open(&jar_path).map_err(|e| AppError::io("打开安装包提取 data", e))?;
        let mut archive = ZipArchive::new(BufReader::new(f))
            .map_err(|e| AppError::Internal(format!("解析安装包失败: {e}")))?;

        let mut resolved = HashMap::new();
        for (key, entry) in data_owned {
            let val = entry.client.trim();
            if val.starts_with('[') && val.ends_with(']') {
                let inner = &val[1..val.len() - 1];
                let p = resolve_maven_artifact_path(inner, &libs_owned)?;
                resolved.insert(key, dunce::simplified(&p).to_string_lossy().to_string());
            } else if val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2 {
                resolved.insert(key, val[1..val.len() - 1].to_string());
            } else if let Some(entry_name) = val.strip_prefix('/') {
                let dst = safe_join_under(&temp_owned.join("data"), entry_name)?;
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| AppError::io("创建 data 临时目录", e))?;
                }
                if let Ok(mut zip_entry) = archive.by_name(entry_name) {
                    let mut out =
                        File::create(&dst).map_err(|e| AppError::io("写出安装包 data 文件", e))?;
                    std::io::copy(&mut zip_entry, &mut out)
                        .map_err(|e| AppError::io("解压 data 条目", e))?;
                    resolved.insert(key, dunce::simplified(&dst).to_string_lossy().to_string());
                } else {
                    resolved.insert(key, val.to_string());
                }
            } else {
                resolved.insert(key, val.to_string());
            }
        }
        Ok(resolved)
    })
    .await
    .map_err(|e| AppError::Internal(format!("提取 data 字典线程异常: {e}")))?
}

pub(super) async fn download_profile_libraries(
    net: &NetClient,
    libraries: &[LibrarySpec],
    libraries_dir: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    let mut requests = Vec::new();
    for lib in libraries {
        let Some(coord) = MavenCoordinate::parse(&lib.name) else {
            continue;
        };
        let rel = lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .and_then(|a| a.path.clone())
            .unwrap_or_else(|| coord.to_relative_path());
        let dest = safe_join_under(libraries_dir, &rel)?;

        let (url_opt, sha1_opt, size_opt) =
            if let Some(art) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
                (
                    (!art.url.trim().is_empty()).then(|| art.url.clone()),
                    art.sha1.clone(),
                    art.size,
                )
            } else if let Some(base) = lib.url.as_deref().filter(|u| !u.trim().is_empty()) {
                (
                    Some(format!("{}/{}", base.trim_end_matches('/'), rel)),
                    None,
                    None,
                )
            } else {
                (None, None, None)
            };

        let url = match url_opt {
            Some(u) => u,
            None => {
                if dest.is_file() {
                    continue;
                }
                format!("https://libraries.minecraft.net/{rel}")
            }
        };
        let valid_sha1 = crate::vanilla::non_empty_sha1(sha1_opt.as_deref());
        if dest.is_file() && valid_sha1.is_none() && fs::metadata(&dest).is_ok_and(|m| m.len() > 0)
        {
            continue;
        }
        requests.push(DownloadRequest::from_official(
            &url,
            net.mirror_preference(),
            dest,
            valid_sha1,
            size_opt,
        ));
    }

    if requests.is_empty() {
        return Ok(());
    }

    if let Some(node) = task_node {
        node.set_message(format!(
            "正在下载加载器处理器依赖库（共 {} 个）...",
            requests.len()
        ));
    }

    let results: Vec<AppResult<_>> = stream::iter(requests)
        .map(|req| {
            let net_ref = net.clone();
            let node_ref = task_node.cloned();
            async move {
                if let Some(n) = &node_ref
                    && n.is_canceled()
                {
                    return Err(AppError::Canceled);
                }
                net_ref
                    .download_file(&req, node_ref.as_deref().map(|n| (n, None)))
                    .await
            }
        })
        .buffer_unordered(16)
        .collect()
        .await;

    for r in results {
        r?;
    }
    Ok(())
}

/// Evaluates a processor argument or `outputs` token with full support for:
/// `{VAR}`, `'literal'`, `[group:artifact:version[:classifier][@ext]]`, and inline `{VAR}` interpolation.
pub fn resolve_literal_or_tokens(
    raw: &str,
    vars: &HashMap<String, String>,
    libraries_dir: &Path,
) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        if let Ok(p) = resolve_maven_artifact_path(inner, libraries_dir) {
            return dunce::simplified(&p).to_string_lossy().to_string();
        }
    }
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        return trimmed[1..trimmed.len() - 1].to_string();
    }

    let mut out = String::with_capacity(trimmed.len() + 16);
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{'
            && let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == '}')
        {
            let key: String = chars[i + 1..i + 1 + end_rel].iter().collect();
            if let Some(val) = vars.get(&key) {
                out.push_str(val);
            } else {
                out.push('{');
                out.push_str(&key);
                out.push('}');
            }
            i += end_rel + 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }

    if out.starts_with('[') && out.ends_with(']') && out.len() >= 2 {
        let inner = &out[1..out.len() - 1];
        if let Ok(p) = resolve_maven_artifact_path(inner, libraries_dir) {
            return dunce::simplified(&p).to_string_lossy().to_string();
        }
    }
    out
}

pub fn resolve_maven_artifact_path(coord_str: &str, libraries_dir: &Path) -> AppResult<PathBuf> {
    let coord = MavenCoordinate::parse(coord_str)
        .ok_or_else(|| AppError::Internal(format!("无法解析处理器 Maven 坐标：{coord_str}")))?;
    safe_join_under(libraries_dir, &coord.to_relative_path())
}

/// Reads `Main-Class` from a JAR's `META-INF/MANIFEST.MF`, honoring Oracle's 72-byte continuation lines.
pub fn read_jar_main_class(jar_path: &Path) -> AppResult<String> {
    let f = File::open(jar_path)
        .map_err(|e| AppError::io(format!("打开处理器 JAR {}", jar_path.display()), e))?;
    let mut archive = ZipArchive::new(BufReader::new(f))
        .map_err(|e| AppError::Internal(format!("读取处理器 JAR 失败: {e}")))?;
    let mut manifest = archive.by_name("META-INF/MANIFEST.MF").map_err(|_| {
        AppError::Internal(format!(
            "处理器 JAR 缺少 META-INF/MANIFEST.MF：{}",
            jar_path.display()
        ))
    })?;
    let mut raw = String::new();
    manifest
        .read_to_string(&mut raw)
        .map_err(|e| AppError::io("读取 MANIFEST.MF", e))?;

    let mut unfolded_lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(cont) = line.strip_prefix(' ') {
            if let Some(last) = unfolded_lines.last_mut() {
                last.push_str(cont);
            }
        } else {
            unfolded_lines.push(line.to_string());
        }
    }

    for line in unfolded_lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("Main-Class")
        {
            let mc = v.trim();
            if !mc.is_empty() {
                return Ok(mc.to_string());
            }
        }
    }

    Err(AppError::Internal(format!(
        "处理器 {} 的 MANIFEST.MF 中未声明 Main-Class",
        jar_path.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_output_containment_blocks_dotdot_escape_and_sibling_prefix() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("store");
        let temp = store.join(".tmp").join("proc_1");
        fs::create_dir_all(store.join("libraries")).unwrap();
        fs::create_dir_all(&temp).unwrap();

        let good_lib = store.join("libraries/net/minecraft/client/1.20.1/client-srg.jar");
        let norm_good =
            validate_processor_output_path(&good_lib, &store, Some(&temp), false).unwrap();
        assert!(norm_good.starts_with(dunce::simplified(&store)));

        let escape_parent = store.join("libraries/../../../outside_victim.jar");
        assert!(
            validate_processor_output_path(&escape_parent, &store, Some(&temp), false).is_err()
        );

        let sibling_prefix = dir.path().join("store_evil/pwn.jar");
        assert!(
            validate_processor_output_path(&sibling_prefix, &store, Some(&temp), false).is_err()
        );

        assert!(
            validate_processor_output_path(Path::new("relative/out.jar"), &store, None, false)
                .is_err()
        );
        assert!(validate_processor_output_path(&store, &store, None, false).is_err());
        assert!(validate_processor_output_path(&store, &store, None, true).is_ok());
    }
}
