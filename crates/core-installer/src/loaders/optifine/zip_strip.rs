use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

use core_types::{AppError, AppResult};
use uuid::Uuid;
use zip::{ZipArchive, ZipWriter};

pub(super) fn clear_readonly_attribute(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

/// Zero-recompression ZIP entry stripper via `ZipWriter::raw_copy_file` (< 5ms!).
/// Used to proactively remove `/META-INF/mods.toml` from both OptiFine dual artifacts
/// and to strip Mojang `.DSA`/`.SF` signatures from pre-1.6 instance client JAR copies.
pub fn strip_zip_entries_raw_copy(jar_path: &Path, entries_to_strip: &[&str]) -> AppResult<bool> {
    let f = File::open(jar_path).map_err(|e| AppError::io("打开待剥离条目 JAR", e))?;
    let mut archive = ZipArchive::new(BufReader::new(f))
        .map_err(|e| AppError::Internal(format!("打开 ZIP 归档失败: {e}")))?;

    let has_any = (0..archive.len()).any(|i| {
        archive.by_index_raw(i).is_ok_and(|e| {
            let clean = e.name().trim_start_matches('/');
            entries_to_strip
                .iter()
                .any(|target| clean.eq_ignore_ascii_case(target))
        })
    });
    if !has_any {
        return Ok(false);
    }

    let tmp_path = jar_path.with_file_name(format!(
        ".{}.{}.strip.tmp",
        jar_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("archive"),
        Uuid::now_v7().simple()
    ));
    struct TmpStripGuard(Option<std::path::PathBuf>);
    impl Drop for TmpStripGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let mut tmp_guard = TmpStripGuard(Some(tmp_path.clone()));
    {
        let out_file = File::create(&tmp_path).map_err(|e| AppError::io("创建剥离临时 JAR", e))?;
        let mut writer = ZipWriter::new(out_file);
        for i in 0..archive.len() {
            let raw_entry = archive
                .by_index_raw(i)
                .map_err(|e| AppError::Internal(format!("读取 ZIP 原始条目失败: {e}")))?;
            let clean_name = raw_entry.name().trim_start_matches('/');
            if entries_to_strip
                .iter()
                .any(|target| clean_name.eq_ignore_ascii_case(target))
            {
                continue;
            }
            writer
                .raw_copy_file(raw_entry)
                .map_err(|e| AppError::Internal(format!("零重压缩拷贝 ZIP 条目失败: {e}")))?;
        }
        writer
            .finish()
            .map_err(|e| AppError::Internal(format!("完成 ZIP 剥离写入失败: {e}")))?;
    }
    drop(archive);

    clear_readonly_attribute(jar_path);
    fs::rename(&tmp_path, jar_path).map_err(|e| AppError::io("原子替换剥离后的 JAR", e))?;
    tmp_guard.0 = None;
    Ok(true)
}

pub(super) fn extract_zip_entry_atomic_idempotent<R: Read>(
    entry: &mut zip::read::ZipFile<'_, R>,
    dst: &Path,
    label: &str,
) -> AppResult<()> {
    let expected_size = entry.size();
    if expected_size > 0 && fs::metadata(dst).is_ok_and(|m| m.is_file() && m.len() == expected_size)
    {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::io(format!("创建 {label} 目录"), e))?;
    }
    let tmp = dst.with_extension(format!("jar.{}.tmp", Uuid::now_v7().simple()));
    let write_res = (|| -> AppResult<()> {
        let mut out =
            File::create(&tmp).map_err(|e| AppError::io(format!("写出 {label} 暂存文件"), e))?;
        std::io::copy(entry, &mut out).map_err(|e| AppError::io(format!("解压 {label}"), e))?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    clear_readonly_attribute(dst);
    if let Err(err) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        if !(expected_size > 0
            && fs::metadata(dst).is_ok_and(|m| m.is_file() && m.len() == expected_size))
        {
            return Err(AppError::io(format!("原子落盘 {label}"), err));
        }
    }
    Ok(())
}
