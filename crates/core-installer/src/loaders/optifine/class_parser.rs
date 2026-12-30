use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use core_types::{AppError, AppResult};
use zip::ZipArchive;

use crate::vanilla::validate_safe_single_segment;

use super::OptiFineInstallerMeta;

/// Pure-Rust zero-dependency JVM `.class` Constant Pool + `ConstantValue` field reader:
/// Reads `MC_VERSION`, `OF_EDITION`, `OF_RELEASE` from `Config.class` across Java 6 ~ Java 25+
/// and strictly validates each extracted segment against path traversal!
pub fn parse_optifine_config_class(class_bytes: &[u8]) -> AppResult<OptiFineInstallerMeta> {
    let mut cur = ClassCursor::new(class_bytes);
    let magic = cur.u32()?;
    if magic != 0xCAFE_BABE {
        return Err(AppError::Internal("无效的 Java Class 文件魔数".to_string()));
    }
    let _minor = cur.u16()?;
    let _major = cur.u16()?;

    let cp_count = cur.u16()? as usize;
    let mut utf8_pool: HashMap<u16, String> = HashMap::new();
    let mut string_refs: HashMap<u16, u16> = HashMap::new();

    let mut idx = 1usize;
    while idx < cp_count {
        let tag = cur.u8()?;
        match tag {
            1 => {
                let len = cur.u16()? as usize;
                let slice = cur.bytes(len)?;
                let text = String::from_utf8_lossy(slice).into_owned();
                utf8_pool.insert(idx as u16, text);
            }
            3 | 4 => cur.skip(4)?,
            5 | 6 => {
                cur.skip(8)?;
                idx += 1;
            }
            7 | 16 | 19 | 20 => cur.skip(2)?,
            8 => {
                let utf8_idx = cur.u16()?;
                string_refs.insert(idx as u16, utf8_idx);
            }
            9..=12 | 17 | 18 => cur.skip(4)?,
            15 => cur.skip(3)?,
            other => {
                return Err(AppError::Internal(format!(
                    "未知的 JVM 常量池标签: {other}"
                )));
            }
        }
        idx += 1;
    }

    cur.skip(6)?;
    let interfaces_count = cur.u16()? as usize;
    cur.skip(interfaces_count * 2)?;

    let fields_count = cur.u16()? as usize;
    let mut constants: HashMap<String, String> = HashMap::new();

    for _ in 0..fields_count {
        let _access = cur.u16()?;
        let name_idx = cur.u16()?;
        let _desc_idx = cur.u16()?;
        let attrs_count = cur.u16()? as usize;
        let field_name = utf8_pool.get(&name_idx).cloned().unwrap_or_default();

        for _ in 0..attrs_count {
            let attr_name_idx = cur.u16()?;
            let attr_len = cur.u32()? as usize;
            let attr_name = utf8_pool.get(&attr_name_idx).map(String::as_str);
            if attr_name == Some("ConstantValue") && attr_len == 2 {
                let const_val_idx = cur.u16()?;
                if let Some(&utf8_i) = string_refs.get(&const_val_idx)
                    && let Some(val) = utf8_pool.get(&utf8_i)
                {
                    constants.insert(field_name.clone(), val.clone());
                }
            } else {
                cur.skip(attr_len)?;
            }
        }
    }

    let raw_mc = constants
        .remove("MC_VERSION")
        .ok_or_else(|| AppError::Internal("Config.class 中未找到 MC_VERSION 常量".to_string()))?;
    let raw_ed = constants
        .remove("OF_EDITION")
        .ok_or_else(|| AppError::Internal("Config.class 中未找到 OF_EDITION 常量".to_string()))?;
    let raw_rel = constants
        .remove("OF_RELEASE")
        .ok_or_else(|| AppError::Internal("Config.class 中未找到 OF_RELEASE 常量".to_string()))?;

    let mc_version = validate_safe_single_segment(&raw_mc, "OptiFine MC_VERSION")?.to_string();
    let of_edition = validate_safe_single_segment(&raw_ed, "OptiFine OF_EDITION")?.to_string();
    let of_release = validate_safe_single_segment(&raw_rel, "OptiFine OF_RELEASE")?.to_string();

    Ok(OptiFineInstallerMeta {
        mc_version,
        of_edition,
        of_release,
        buildof: None,
    })
}

/// Inspects an OptiFine installer JAR across all three historical Config.class locations:
/// `Config.class` (<= 1.7.10) -> `net/optifine/Config.class` (1.8~1.12.2) -> `notch/net/optifine/Config.class` (1.13+).
pub fn parse_optifine_installer_jar(jar_path: &Path) -> AppResult<OptiFineInstallerMeta> {
    let f = File::open(jar_path).map_err(|e| AppError::io("打开 OptiFine 安装包", e))?;
    let mut archive = ZipArchive::new(BufReader::new(f))
        .map_err(|e| AppError::Internal(format!("OptiFine 安装包不是有效的 JAR: {e}")))?;

    let mut meta = None;
    for candidate in [
        "Config.class",
        "net/optifine/Config.class",
        "notch/net/optifine/Config.class",
    ] {
        if let Ok(mut entry) = archive.by_name(candidate) {
            let mut bytes = Vec::new();
            entry
                .read_to_end(&mut bytes)
                .map_err(|e| AppError::io("读取 Config.class", e))?;
            meta = Some(parse_optifine_config_class(&bytes)?);
            break;
        }
    }

    let mut meta = meta.ok_or_else(|| {
        AppError::Internal("未在 JAR 中找到 OptiFine Config.class 入口".to_string())
    })?;

    if let Ok(mut entry) = archive.by_name("buildof.txt") {
        let mut s = String::new();
        if entry.read_to_string(&mut s).is_ok() {
            let trimmed = s.trim().to_string();
            if !trimmed.is_empty() {
                meta.buildof = Some(trimmed);
            }
        }
    }

    Ok(meta)
}

struct ClassCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ClassCursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn bytes(&mut self, len: usize) -> AppResult<&'a [u8]> {
        if self.pos + len > self.data.len() {
            return Err(AppError::Internal("Class 文件意外截断".to_string()));
        }
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    fn skip(&mut self, len: usize) -> AppResult<()> {
        let _ = self.bytes(len)?;
        Ok(())
    }

    fn u8(&mut self) -> AppResult<u8> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> AppResult<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> AppResult<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
}
