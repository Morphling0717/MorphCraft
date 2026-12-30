use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use core_types::{AppError, AppResult};
use sha1::{Digest as _, Sha1};
use sha2::Sha256;

const STREAM_BUF_SIZE: usize = 64 * 1024;
const MAGIC_HEADER_CAPTURE_LEN: usize = 4100;

/// CurseForge MurmurHash2 whitespace filter:
/// Strictly strips ONLY the 4 ASCII bytes `[9 (\t), 10 (\n), 13 (\r), 32 (' ')]`.
/// NEVER use `u8::is_ascii_whitespace()`, which wrongly strips `0x0C` (Form Feed) and breaks
/// fingerprint parity with CurseForge's official `/v1/fingerprints/432` index!
#[inline(always)]
pub const fn is_cf_whitespace(b: u8) -> bool {
    matches!(b, 9 | 10 | 13 | 32)
}

/// Streaming CurseForge MurmurHash2 (32-bit, `seed = 1`) with `O(1)` memory footprint.
pub struct CfMurmur2Hasher {
    h: u32,
    tail: [u8; 4],
    tail_len: usize,
}

impl CfMurmur2Hasher {
    const M: u32 = 0x5bd1_e995;
    const R: u32 = 24;

    pub const fn new(effective_non_ws_len: u32) -> Self {
        Self {
            h: 1 ^ effective_non_ws_len,
            tail: [0; 4],
            tail_len: 0,
        }
    }

    pub fn update(&mut self, chunk: &[u8]) {
        for &b in chunk {
            if is_cf_whitespace(b) {
                continue;
            }
            self.tail[self.tail_len] = b;
            self.tail_len += 1;
            if self.tail_len == 4 {
                let mut k = u32::from_le_bytes(self.tail);
                k = k.wrapping_mul(Self::M);
                k ^= k >> Self::R;
                k = k.wrapping_mul(Self::M);
                self.h = self.h.wrapping_mul(Self::M) ^ k;
                self.tail_len = 0;
            }
        }
    }

    pub fn finalize(mut self) -> u32 {
        if self.tail_len == 3 {
            self.h ^= u32::from(self.tail[2]) << 16;
        }
        if self.tail_len >= 2 {
            self.h ^= u32::from(self.tail[1]) << 8;
        }
        if self.tail_len >= 1 {
            self.h ^= u32::from(self.tail[0]);
            self.h = self.h.wrapping_mul(Self::M);
        }
        self.h ^= self.h >> 13;
        self.h = self.h.wrapping_mul(Self::M);
        self.h ^= self.h >> 15;
        self.h
    }
}

/// Convenience in-memory helper for unit tests and small buffers.
pub fn compute_cf_murmur2_bytes(data: &[u8]) -> u32 {
    let eff_len = data.iter().filter(|&&b| !is_cf_whitespace(b)).count() as u32;
    let mut h = CfMurmur2Hasher::new(eff_len);
    h.update(data);
    h.finalize()
}

#[derive(Debug, Clone)]
pub struct StreamedFileHashes {
    pub sha256: String,
    pub sha1: String,
    pub murmur2: u32,
    pub file_size: u64,
    pub header_bytes: Vec<u8>,
}

/// Computes `SHA-256`, `SHA-1`, CurseForge `MurmurHash2`, `file_size`, and the leading 4,100-byte
/// magic header using a constant 64 KiB stack buffer (zero multi-hundred-MB allocations on huge packs).
pub fn compute_file_hashes_streaming(path: &Path) -> AppResult<StreamedFileHashes> {
    let mut buf = [0u8; STREAM_BUF_SIZE];
    let mut sha256 = Sha256::new();
    let mut sha1 = Sha1::new();
    let mut file_size = 0u64;
    let mut non_ws_len = 0u64;
    let mut header_bytes = Vec::with_capacity(MAGIC_HEADER_CAPTURE_LEN);

    {
        let mut f = File::open(path)
            .map_err(|e| AppError::io(format!("打开待哈希文件 {}", path.display()), e))?;
        loop {
            let n = f
                .read(&mut buf)
                .map_err(|e| AppError::io(format!("流式读取文件 {}", path.display()), e))?;
            if n == 0 {
                break;
            }
            let slice = &buf[..n];
            file_size = file_size.saturating_add(n as u64);
            sha256.update(slice);
            sha1.update(slice);
            if header_bytes.len() < MAGIC_HEADER_CAPTURE_LEN {
                let take = (MAGIC_HEADER_CAPTURE_LEN - header_bytes.len()).min(n);
                header_bytes.extend_from_slice(&slice[..take]);
            }
            non_ws_len += slice.iter().filter(|&&b| !is_cf_whitespace(b)).count() as u64;
        }
    }

    // Pass 2 (reads from warm OS page cache in 64 KiB chunks) to finalize CurseForge MurmurHash2
    let mut murmur = CfMurmur2Hasher::new(non_ws_len as u32);
    {
        let mut f = File::open(path)
            .map_err(|e| AppError::io(format!("二次流式哈希 {}", path.display()), e))?;
        loop {
            let n = f
                .read(&mut buf)
                .map_err(|e| AppError::io(format!("计算 Murmur2 指纹 {}", path.display()), e))?;
            if n == 0 {
                break;
            }
            murmur.update(&buf[..n]);
        }
    }

    Ok(StreamedFileHashes {
        sha256: hex::encode(sha256.finalize()),
        sha1: hex::encode(sha1.finalize()),
        murmur2: murmur.finalize(),
        file_size,
        header_bytes,
    })
}

/// Single-source TOCTOU-free streaming copy + hash:
/// Opens `src` ONCE, copies its exact bytes into private `dst_tmp` while computing SHA-256,
/// SHA-1, `file_size`, and `non_ws_len`, flushes/syncs `dst_tmp`, and then computes CurseForge
/// MurmurHash2 directly from the immutable private `dst_tmp`.
pub fn copy_and_hash_file_streaming(src: &Path, dst_tmp: &Path) -> AppResult<StreamedFileHashes> {
    let mut buf = [0u8; STREAM_BUF_SIZE];
    let mut sha256 = Sha256::new();
    let mut sha1 = Sha1::new();
    let mut file_size = 0u64;
    let mut non_ws_len = 0u64;
    let mut header_bytes = Vec::with_capacity(MAGIC_HEADER_CAPTURE_LEN);

    {
        let mut src_f = File::open(src)
            .map_err(|e| AppError::io(format!("打开待入池源文件 {}", src.display()), e))?;
        let dst_f = File::create(dst_tmp)
            .map_err(|e| AppError::io(format!("创建 CAS 暂存文件 {}", dst_tmp.display()), e))?;
        let mut writer = BufWriter::with_capacity(128 * 1024, dst_f);

        loop {
            let n = src_f
                .read(&mut buf)
                .map_err(|e| AppError::io(format!("流式读取源文件 {}", src.display()), e))?;
            if n == 0 {
                break;
            }
            let slice = &buf[..n];
            writer
                .write_all(slice)
                .map_err(|e| AppError::io(format!("写入 CAS 暂存文件 {}", dst_tmp.display()), e))?;
            file_size = file_size.saturating_add(n as u64);
            sha256.update(slice);
            sha1.update(slice);
            if header_bytes.len() < MAGIC_HEADER_CAPTURE_LEN {
                let take = (MAGIC_HEADER_CAPTURE_LEN - header_bytes.len()).min(n);
                header_bytes.extend_from_slice(&slice[..take]);
            }
            non_ws_len += slice.iter().filter(|&&b| !is_cf_whitespace(b)).count() as u64;
        }

        let file = writer
            .into_inner()
            .map_err(|e| AppError::io("刷新 CAS 暂存缓冲区", e.into_error()))?;
        file.sync_all()
            .map_err(|e| AppError::io(format!("刷盘 CAS 暂存文件 {}", dst_tmp.display()), e))?;
    }

    // Pass 2 reads exclusively from our private, synced `dst_tmp` (zero external TOCTOU!)
    let mut murmur = CfMurmur2Hasher::new(non_ws_len as u32);
    {
        let mut tmp_f = File::open(dst_tmp)
            .map_err(|e| AppError::io(format!("打开暂存文件计算指纹 {}", dst_tmp.display()), e))?;
        loop {
            let n = tmp_f
                .read(&mut buf)
                .map_err(|e| AppError::io("计算 Murmur2 指纹", e))?;
            if n == 0 {
                break;
            }
            murmur.update(&buf[..n]);
        }
    }

    Ok(StreamedFileHashes {
        sha256: hex::encode(sha256.finalize()),
        sha1: hex::encode(sha1.finalize()),
        murmur2: murmur.finalize(),
        file_size,
        header_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn murmur2_strips_only_four_bytes_never_0x0c_form_feed() {
        // Known reference vector: whitespace bytes 9, 10, 13, 32 are ignored,
        // while 0x0B (\v) and 0x0C (\f) MUST remain intact in the hash input!
        let clean = b"hello\x0b\x0cworld";
        let with_ws = b" \t he\r\nllo\x0b\x0c wor\tld \n ";
        assert_eq!(
            compute_cf_murmur2_bytes(clean),
            compute_cf_murmur2_bytes(with_ws)
        );

        let without_ff = b"hello\x0bworld";
        assert_ne!(
            compute_cf_murmur2_bytes(clean),
            compute_cf_murmur2_bytes(without_ff),
            "0x0C (Form Feed) must NOT be stripped by CurseForge MurmurHash2"
        );

        let without_vt = b"hello\x0cworld";
        assert_ne!(
            compute_cf_murmur2_bytes(clean),
            compute_cf_murmur2_bytes(without_vt),
            "0x0B (Vertical Tab) must NOT be stripped by CurseForge MurmurHash2"
        );

        // Verify streaming file API matches in-memory bytes identically
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("sample.jar");
        std::fs::write(&p, with_ws).expect("write");
        let streamed = compute_file_hashes_streaming(&p).expect("stream");
        assert_eq!(streamed.murmur2, compute_cf_murmur2_bytes(clean));
        assert_eq!(streamed.file_size, with_ws.len() as u64);
    }
}
