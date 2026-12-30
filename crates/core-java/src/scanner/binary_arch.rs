use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::JavaArch;

fn read_up_to(file: &mut File, buf: &mut [u8]) -> Option<usize> {
    let mut total = 0;
    while total < buf.len() {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    Some(total)
}

/// Inspects PE (Windows), ELF (Linux), or Mach-O / Universal Fat (macOS) binary headers
/// to identify the true JVM architecture.
pub fn detect_binary_arch(path: &Path) -> Option<JavaArch> {
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; 64];
    let n = read_up_to(&mut file, &mut header)?;
    if n < 8 {
        return None;
    }

    // Windows PE (`MZ`)
    if &header[0..2] == b"MZ" && n >= 64 {
        let pe_offset = u32::from_le_bytes([header[60], header[61], header[62], header[63]]) as u64;
        file.seek(SeekFrom::Start(pe_offset)).ok()?;
        let mut pe_hdr = [0u8; 6];
        file.read_exact(&mut pe_hdr).ok()?;
        if &pe_hdr[0..4] == b"PE\0\0" {
            let machine = u16::from_le_bytes([pe_hdr[4], pe_hdr[5]]);
            return match machine {
                0x8664 => Some(JavaArch::X86_64),
                0xAA64 => Some(JavaArch::Aarch64),
                0x014C => Some(JavaArch::X86),
                _ => None,
            };
        }
    }

    // Linux ELF (`\x7FELF`)
    if &header[0..4] == b"\x7FELF" && n >= 20 {
        let little = header[5] == 1;
        let machine = if little {
            u16::from_le_bytes([header[18], header[19]])
        } else {
            u16::from_be_bytes([header[18], header[19]])
        };
        return match machine {
            62 => Some(JavaArch::X86_64),
            183 => Some(JavaArch::Aarch64),
            3 => Some(JavaArch::X86),
            _ => None,
        };
    }

    // macOS Mach-O Universal Fat binary (`0xCAFEBABE` big-endian)
    let magic_be = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
    if magic_be == 0xCAFE_BABE {
        let nfat = u32::from_be_bytes([header[4], header[5], header[6], header[7]]).min(16);
        let mut arches = Vec::new();
        for idx in 0..nfat {
            let off = 8u64 + u64::from(idx) * 20;
            if file.seek(SeekFrom::Start(off)).is_err() {
                break;
            }
            let mut cpu_buf = [0u8; 4];
            if file.read_exact(&mut cpu_buf).is_err() {
                break;
            }
            let cputype = u32::from_be_bytes(cpu_buf);
            match cputype {
                0x0100_000C => arches.push(JavaArch::Aarch64),
                0x0100_0007 => arches.push(JavaArch::X86_64),
                0x0000_0007 => arches.push(JavaArch::X86),
                _ => {}
            }
        }
        let host = JavaArch::host_arch();
        if arches.contains(&host) {
            return Some(host);
        }
        return arches.into_iter().next();
    }

    // macOS Mach-O 64-bit thin binary (little-endian `0xFEEDFACF` or big-endian `0xFEEDFACF`)
    let magic_le = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    if magic_le == 0xFEED_FACF {
        let cputype = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        return match cputype {
            0x0100_000C => Some(JavaArch::Aarch64),
            0x0100_0007 => Some(JavaArch::X86_64),
            _ => None,
        };
    }
    if magic_be == 0xFEED_FACF {
        let cputype = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
        return match cputype {
            0x0100_000C => Some(JavaArch::Aarch64),
            0x0100_0007 => Some(JavaArch::X86_64),
            _ => None,
        };
    }

    None
}
