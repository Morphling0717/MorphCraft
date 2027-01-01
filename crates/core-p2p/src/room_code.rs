//! `Scaffolding-MC` 21-character Base34 mod-7 room code codec (`U/NNNN-NNNN-SSSS-SSSS`).
//!
//! 100% wire-compatible with HMCL Terracotta (`terracotta-rs`) and PCL2 CE:
//! - Alphabet: 34 unambiguous uppercase characters (`0-9`, `A-Z` excluding `I` and `O`).
//! - Checksum: Little-Endian Base34 value `V = sum(v_i * 34^i for i in 0..16)` satisfies `V % 7 == 0`.
//! - EasyTier identity mapping:
//!   - `network_name   = "scaffolding-mc-NNNN-NNNN"`
//!   - `network_secret = "SSSS-SSSS"`

use std::sync::OnceLock;

use core_types::{AppError, AppResult};
use rand::Rng as _;
use rand::rngs::OsRng;
use regex::Regex;
use serde::{Deserialize, Serialize};
use specta::Type;

pub const ROOM_CODE_ALPHABET: &[u8; 34] = b"0123456789ABCDEFGHJKLMNPQRSTUVWXYZ";
pub const ROOM_CODE_PREFIX: &str = "U/";
pub const ROOM_CODE_DIGITS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ParsedRoomCode {
    /// Canonical formatted code: `U/NNNN-NNNN-SSSS-SSSS`.
    pub canonical: String,
    /// EasyTier `network_name`: `scaffolding-mc-NNNN-NNNN`.
    pub network_name: String,
    /// EasyTier `network_secret`: `SSSS-SSSS`.
    pub network_secret: String,
}

fn char_to_base34(c: char) -> Option<u8> {
    let b = c.to_ascii_uppercase() as u8;
    ROOM_CODE_ALPHABET
        .iter()
        .position(|&ch| ch == b)
        .map(|idx| idx as u8)
}

fn compute_le_base34_u128(digits: &[u8; ROOM_CODE_DIGITS]) -> u128 {
    let mut acc: u128 = 0;
    let mut weight: u128 = 1;
    for &d in digits {
        acc += u128::from(d) * weight;
        weight *= 34;
    }
    acc
}

fn format_from_digits(digits: &[u8; ROOM_CODE_DIGITS]) -> ParsedRoomCode {
    let chars: Vec<char> = digits
        .iter()
        .map(|&d| ROOM_CODE_ALPHABET[d as usize] as char)
        .collect();
    let g1: String = chars[0..4].iter().collect();
    let g2: String = chars[4..8].iter().collect();
    let g3: String = chars[8..12].iter().collect();
    let g4: String = chars[12..16].iter().collect();

    ParsedRoomCode {
        canonical: format!("{ROOM_CODE_PREFIX}{g1}-{g2}-{g3}-{g4}"),
        network_name: format!("scaffolding-mc-{g1}-{g2}"),
        network_secret: format!("{g3}-{g4}"),
    }
}

/// Generates a fresh cryptographically random `Scaffolding-MC` room code using uniform
/// rejection sampling over `OsRng` (expected 7 iterations, zero modulo bias).
pub fn generate_room_code() -> ParsedRoomCode {
    let mut rng = OsRng;
    let mut digits = [0u8; ROOM_CODE_DIGITS];
    loop {
        for slot in &mut digits {
            *slot = rng.gen_range(0..34u8);
        }
        if compute_le_base34_u128(&digits).is_multiple_of(7) {
            return format_from_digits(&digits);
        }
    }
}

fn extract_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)U/\s*([0-9A-Z]{4})\s*[-_]\s*([0-9A-Z]{4})\s*[-_]\s*([0-9A-Z]{4})\s*[-_]\s*([0-9A-Z]{4})(?-u:\b)",
        )
        .expect("valid room code extraction regex")
    })
}

fn compact_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)U/\s*([0-9A-Z]{16})(?-u:\b)").expect("valid compact room code regex")
    })
}

/// Parses and validates a `Scaffolding-MC` room code from user input or pasted chat messages.
///
/// Tolerantly normalizes full-width hyphens (`－`, `—`, `–`), lowercase letters, and surrounding
/// chat text (e.g. `"来联机 U/ynze-u61d-2206-hxrg"`), while strictly enforcing the `U/` prefix,
/// 34-character unambiguous alphabet (no `I` or `O`), and Little-Endian `u128 % 7 == 0` checksum.
pub fn parse_room_code(raw: &str) -> AppResult<ParsedRoomCode> {
    let normalized = raw
        .replace(['－', '—', '–', '‐', '‑', '‒', '―'], "-")
        .replace(['／', '＼'], "/");

    let compact_16: String = if let Some(caps) = extract_regex().captures(&normalized) {
        format!("{}{}{}{}", &caps[1], &caps[2], &caps[3], &caps[4])
    } else if let Some(caps) = compact_regex().captures(&normalized) {
        caps[1].to_string()
    } else {
        return Err(AppError::Validation(
            "房间口令格式不正确（需以 U/ 开头，例如 U/XXXX-XXXX-XXXX-XXXX）。".to_string(),
        ));
    };

    let upper = compact_16.to_ascii_uppercase();
    if upper.contains('I') || upper.contains('O') {
        return Err(AppError::Validation(
            "房间口令中不包含字母 I 或 O，请检查是否将数字 1 或 0 输错。".to_string(),
        ));
    }

    let mut digits = [0u8; ROOM_CODE_DIGITS];
    for (idx, ch) in upper.chars().enumerate() {
        digits[idx] = char_to_base34(ch).ok_or_else(|| {
            AppError::Validation(format!(
                "房间口令包含不支持的字符 '{ch}'，请核对后重新输入。"
            ))
        })?;
    }

    if !compute_le_base34_u128(&digits).is_multiple_of(7) {
        return Err(AppError::Validation(
            "房间口令校验未通过，请确认是否输错或漏复制了一位字符。".to_string(),
        ));
    }

    Ok(format_from_digits(&digits))
}

/// Produces a redacted preview safe for diagnostic traces (never exposes secret segment).
pub fn redact_room_code_for_log(canonical: &str) -> String {
    if canonical.len() == 21 && canonical.starts_with(ROOM_CODE_PREFIX) {
        format!("{}-****-****-****", &canonical[0..6])
    } else {
        "<REDACTED_ROOM_CODE>".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_ascii_word_boundary_rejects_long_url_segments_while_matching_cjk() {
        assert!(
            parse_room_code("https://cdn.example.com/u/YNZEU61D2206HXRGABCD1234").is_err(),
            "20+ char URL path segments must not be truncated into false 16-char matches"
        );
        assert!(
            parse_room_code("U/YNZE-U61D-2206-HXRG99").is_err(),
            "overlong trailing alphanumeric characters must not truncate"
        );
        let cjk_hyphen = parse_room_code("房间码U/YNZE-U61D-2206-HXRG快来玩").expect("CJK hyphen");
        let cjk_compact = parse_room_code("房间码U/YNZEU61D2206HXRG快来玩").expect("CJK compact");
        assert_eq!(cjk_hyphen.canonical, "U/YNZE-U61D-2206-HXRG");
        assert_eq!(cjk_compact.canonical, "U/YNZE-U61D-2206-HXRG");
    }
}
