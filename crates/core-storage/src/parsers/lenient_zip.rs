use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use core_types::{AppError, AppResult};
use flate2::read::DeflateDecoder;
use zip::ZipArchive;

const EOCDR_SIG: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const CD_ENTRY_SIG: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];
const LOCAL_HEADER_SIG: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
const MAX_EOCDR_TAIL_SCAN: u64 = 65_557;
const MAX_CD_SCAN_BYTES: usize = 32 * 1024 * 1024;
const MAX_ENTRIES_CAP: usize = 100_000;

#[derive(Debug, Clone)]
struct ScannedEntry {
    compression_method: u16,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

enum ZipBackend {
    Standard(ZipArchive<BufReader<File>>),
    LenientCdScan {
        file: File,
        entries: HashMap<String, ScannedEntry>,
    },
}

/// Fault-tolerant ZIP/JAR reader:
/// - Uses standard `zip::ZipArchive` for 99% of well-formed files;
/// - Automatically falls back to JVM-style Central Directory byte scanning when obfuscated
///   Chinese PBR resourcepacks or PackSquash set EOCDR `diskNumber = 0xFFFF` / `totalEntries = 0`.
pub struct LenientZipReader {
    backend: ZipBackend,
    names: Vec<String>,
    /// Lowercase -> (normalized entry name, optional direct `ZipArchive` index for O(1) lookup)
    lower_index: HashMap<String, (String, Option<usize>)>,
}

/// Decodes raw ZIP entry name bytes with strict `UTF-8 -> GB18030` fallback BEFORE normalizing
/// `\` to `/` so GB18030 double-byte characters whose trail byte is `0x5C` (e.g. `餐`, `乗`)
/// are NEVER split into fake subdirectories.
pub fn decode_zip_name_bytes(raw: &[u8]) -> String {
    let decoded = match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::GB18030.decode(raw);
            cow.into_owned()
        }
    };
    decoded.replace('\\', "/")
}

impl LenientZipReader {
    pub fn open(path: &Path) -> AppResult<Self> {
        let f = File::open(path)
            .map_err(|e| AppError::io(format!("打开压缩归档 {}", path.display()), e))?;
        if let Ok(mut archive) = ZipArchive::new(BufReader::new(f))
            && !archive.is_empty()
        {
            let mut names = Vec::with_capacity(archive.len().min(MAX_ENTRIES_CAP));
            let mut lower_index = HashMap::with_capacity(archive.len().min(MAX_ENTRIES_CAP));
            for i in 0..archive.len().min(MAX_ENTRIES_CAP) {
                if let Ok(raw) = archive.by_index_raw(i) {
                    let norm = decode_zip_name_bytes(raw.name_raw());
                    lower_index.insert(norm.to_ascii_lowercase(), (norm.clone(), Some(i)));
                    names.push(norm);
                }
            }
            return Ok(Self {
                backend: ZipBackend::Standard(archive),
                names,
                lower_index,
            });
        }

        // Fallback: Central Directory byte scanner for 0xFFFF / PackSquash obfuscated packs
        let mut fallback_file = File::open(path)
            .map_err(|e| AppError::io(format!("打开容错归档 {}", path.display()), e))?;
        let entries = scan_central_directory_lenient(&mut fallback_file)?;
        if entries.is_empty() {
            return Err(AppError::Validation(format!(
                "无法识别或已损坏的 ZIP/JAR 归档: {}",
                path.display()
            )));
        }

        let mut names = Vec::with_capacity(entries.len());
        let mut lower_index = HashMap::with_capacity(entries.len());
        for key in entries.keys() {
            lower_index.insert(key.to_ascii_lowercase(), (key.clone(), None));
            names.push(key.clone());
        }
        names.sort();

        Ok(Self {
            backend: ZipBackend::LenientCdScan {
                file: fallback_file,
                entries,
            },
            names,
            lower_index,
        })
    }

    pub fn entry_names(&self) -> &[String] {
        &self.names
    }

    pub fn is_lenient_fallback(&self) -> bool {
        matches!(self.backend, ZipBackend::LenientCdScan { .. })
    }

    pub fn resolve_name(&self, name: &str) -> Option<&str> {
        let clean = name.trim_start_matches('/').replace('\\', "/");
        self.lower_index
            .get(&clean.to_ascii_lowercase())
            .map(|(n, _)| n.as_str())
    }

    pub fn has_entry(&self, name: &str) -> bool {
        self.resolve_name(name).is_some()
    }

    pub fn read_entry_bytes(&mut self, name: &str, max_bytes: usize) -> Option<Vec<u8>> {
        let clean = name.trim_start_matches('/').replace('\\', "/");
        let (exact_name, direct_idx) = self.lower_index.get(&clean.to_ascii_lowercase())?.clone();
        match &mut self.backend {
            ZipBackend::Standard(archive) => {
                let entry = if let Some(idx) = direct_idx {
                    archive.by_index(idx).ok()?
                } else {
                    archive.by_name(&exact_name).ok()?
                };
                let mut out = Vec::with_capacity((entry.size() as usize).min(max_bytes));
                entry.take(max_bytes as u64).read_to_end(&mut out).ok()?;
                Some(out)
            }
            ZipBackend::LenientCdScan { file, entries } => {
                let meta = entries.get(&exact_name)?.clone();
                read_lenient_entry_bytes(file, &meta, max_bytes).ok()
            }
        }
    }

    pub fn read_entry_string(&mut self, name: &str, max_bytes: usize) -> Option<String> {
        let bytes = self.read_entry_bytes(name, max_bytes)?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn scan_central_directory_lenient(file: &mut File) -> AppResult<HashMap<String, ScannedEntry>> {
    let file_len = file
        .metadata()
        .map_err(|e| AppError::io("读取归档长度", e))?
        .len();
    if file_len < 22 {
        return Ok(HashMap::new());
    }

    // 1. Locate EOCDR (`PK\x05\x06`) in the trailing <= 65,557 bytes
    let tail_len = file_len.min(MAX_EOCDR_TAIL_SCAN) as usize;
    let tail_start = file_len - tail_len as u64;
    file.seek(SeekFrom::Start(tail_start))
        .map_err(|e| AppError::io("定位 EOCDR", e))?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail)
        .map_err(|e| AppError::io("读取 EOCDR 尾部", e))?;

    let mut cd_offset_opt: Option<(u64, usize)> = None;
    for pos in (0..=tail_len.saturating_sub(22)).rev() {
        if tail[pos..pos + 4] == EOCDR_SIG {
            let cd_size = u32::from_le_bytes([
                tail[pos + 12],
                tail[pos + 13],
                tail[pos + 14],
                tail[pos + 15],
            ]) as usize;
            let cd_off = u32::from_le_bytes([
                tail[pos + 16],
                tail[pos + 17],
                tail[pos + 18],
                tail[pos + 19],
            ]) as u64;
            if cd_off < file_len && cd_size > 0 && cd_size <= MAX_CD_SCAN_BYTES {
                cd_offset_opt = Some((cd_off, cd_size.min((file_len - cd_off) as usize)));
                break;
            }
        }
    }

    // If EOCDR had spoofed cd_size/offset (or 0), scan the last <= 2 MiB for `PK\x01\x02`
    let (scan_start, scan_len) = match cd_offset_opt {
        Some(pair) => pair,
        None => {
            let fallback_len = file_len.min(2 * 1024 * 1024) as usize;
            (file_len - fallback_len as u64, fallback_len)
        }
    };

    file.seek(SeekFrom::Start(scan_start))
        .map_err(|e| AppError::io("定位中央目录", e))?;
    let mut buf = vec![0u8; scan_len];
    file.read_exact(&mut buf)
        .map_err(|e| AppError::io("读取中央目录区", e))?;

    let mut entries = HashMap::new();
    let mut cursor = 0usize;

    // Advance to first `PK\x01\x02` signature if we entered fallback tail scan
    while cursor + 46 <= buf.len() {
        if buf[cursor..cursor + 4] != CD_ENTRY_SIG {
            cursor += 1;
            continue;
        }
        let compression = u16::from_le_bytes([buf[cursor + 10], buf[cursor + 11]]);
        let comp_size = u32::from_le_bytes([
            buf[cursor + 20],
            buf[cursor + 21],
            buf[cursor + 22],
            buf[cursor + 23],
        ]) as u64;
        let uncomp_size = u32::from_le_bytes([
            buf[cursor + 24],
            buf[cursor + 25],
            buf[cursor + 26],
            buf[cursor + 27],
        ]) as u64;
        let name_len = u16::from_le_bytes([buf[cursor + 28], buf[cursor + 29]]) as usize;
        let extra_len = u16::from_le_bytes([buf[cursor + 30], buf[cursor + 31]]) as usize;
        let comment_len = u16::from_le_bytes([buf[cursor + 32], buf[cursor + 33]]) as usize;
        let local_off = u32::from_le_bytes([
            buf[cursor + 42],
            buf[cursor + 43],
            buf[cursor + 44],
            buf[cursor + 45],
        ]) as u64;

        let header_end = cursor + 46 + name_len + extra_len + comment_len;
        if header_end > buf.len() {
            // Decoy `PK\x01\x02` inside compressed payload during fallback tail scan: advance past sig
            cursor += 4;
            continue;
        }

        let name = decode_zip_name_bytes(&buf[cursor + 46..cursor + 46 + name_len]);
        if !name.is_empty() && local_off < file_len {
            entries.insert(
                name,
                ScannedEntry {
                    compression_method: compression,
                    compressed_size: comp_size,
                    uncompressed_size: uncomp_size,
                    local_header_offset: local_off,
                },
            );
            if entries.len() >= MAX_ENTRIES_CAP {
                break;
            }
        }
        cursor = header_end;
    }

    Ok(entries)
}

fn read_lenient_entry_bytes(
    file: &mut File,
    entry: &ScannedEntry,
    max_bytes: usize,
) -> AppResult<Vec<u8>> {
    file.seek(SeekFrom::Start(entry.local_header_offset))
        .map_err(|e| AppError::io("定位本地条目头", e))?;

    let mut lfh = [0u8; 30];
    file.read_exact(&mut lfh)
        .map_err(|e| AppError::io("读取本地条目头", e))?;
    if lfh[0..4] != LOCAL_HEADER_SIG {
        return Err(AppError::Validation(
            "无效的 ZIP Local File Header".to_string(),
        ));
    }

    let name_len = u16::from_le_bytes([lfh[26], lfh[27]]) as u64;
    let extra_len = u16::from_le_bytes([lfh[28], lfh[29]]) as u64;
    file.seek(SeekFrom::Current((name_len + extra_len) as i64))
        .map_err(|e| AppError::io("跳过本地头变长字段", e))?;

    if entry.compression_method == 0 && entry.compressed_size == 0 && entry.uncompressed_size == 0 {
        return Ok(Vec::new());
    }

    let bounded_comp = if entry.compressed_size == 0 || entry.compressed_size == u64::from(u32::MAX)
    {
        (max_bytes as u64).saturating_mul(4).max(65536)
    } else {
        entry
            .compressed_size
            .min((max_bytes as u64).saturating_mul(4).max(65536))
    };
    let mut compressed = Vec::with_capacity((bounded_comp as usize).min(64 * 1024));
    file.by_ref()
        .take(bounded_comp)
        .read_to_end(&mut compressed)
        .map_err(|e| AppError::io("读取压缩条目数据", e))?;

    match entry.compression_method {
        0 => {
            compressed.truncate(max_bytes);
            Ok(compressed)
        }
        8 => {
            let decoder = DeflateDecoder::new(compressed.as_slice());
            let mut out = Vec::with_capacity((entry.uncompressed_size as usize).min(max_bytes));
            decoder
                .take(max_bytes as u64)
                .read_to_end(&mut out)
                .map_err(|e| AppError::io("解压 Deflate 条目", e))?;
            Ok(out)
        }
        other => Err(AppError::Validation(format!(
            "不支持的 ZIP 压缩方法 ({other})"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn rescues_0xffff_obfuscated_pbr_resourcepack_central_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pack_path = dir.path().join("obfuscated_pbr.zip");

        {
            let f = File::create(&pack_path).expect("create");
            let mut w = zip::ZipWriter::new(f);
            w.start_file("pack.mcmeta", SimpleFileOptions::default())
                .expect("start");
            w.write_all(br#"{"pack":{"pack_format":15,"description":"Obfuscated PBR Pack"}}"#)
                .expect("write");
            w.start_file(
                "assets/minecraft/textures/block/stone.png",
                SimpleFileOptions::default(),
            )
            .expect("start2");
            w.write_all(b"\x89PNG\r\n\x1a\nFAKE").expect("write2");
            w.finish().expect("finish");
        }

        // Tamper EOCDR: set diskNumber = 0xFFFF and entryCount = 0 (classic Chinese PBR / PackSquash obfuscation!)
        let mut raw = std::fs::read(&pack_path).expect("read zip");
        let eocdr_pos = raw
            .windows(4)
            .rposition(|w| w == EOCDR_SIG)
            .expect("find EOCDR");
        raw[eocdr_pos + 4] = 0xFF; // diskNumber low
        raw[eocdr_pos + 5] = 0xFF; // diskNumber high
        raw[eocdr_pos + 6] = 0xFF; // cdStartDisk low
        raw[eocdr_pos + 7] = 0xFF; // cdStartDisk high
        raw[eocdr_pos + 8] = 0x00; // entriesOnDisk = 0
        raw[eocdr_pos + 9] = 0x00;
        raw[eocdr_pos + 10] = 0x00; // totalEntries = 0
        raw[eocdr_pos + 11] = 0x00;
        std::fs::write(&pack_path, &raw).expect("write tampered");

        // Confirm standard ZipArchive either rejects it or is tricked into seeing 0 entries!
        let std_res = ZipArchive::new(BufReader::new(File::open(&pack_path).unwrap()));
        assert!(
            std_res.as_ref().map_or(true, ZipArchive::is_empty),
            "standard ZipArchive must fail or see 0 entries on obfuscated EOCDR"
        );

        // LenientZipReader must rescue it cleanly via Central Directory scan!
        let mut reader = LenientZipReader::open(&pack_path).expect("lenient open");
        assert!(reader.is_lenient_fallback());
        assert!(reader.has_entry("pack.mcmeta"));
        let mcmeta = reader
            .read_entry_string("pack.mcmeta", 64 * 1024)
            .expect("read pack.mcmeta");
        assert!(mcmeta.contains("Obfuscated PBR Pack"));
    }
}
