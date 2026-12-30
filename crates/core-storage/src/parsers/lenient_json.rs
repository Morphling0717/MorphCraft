use std::fmt::Write as _;

use serde::de::DeserializeOwned;

/// Three-tier lenient JSON parser compatible with Fabric Loader (Gson lenient), `pack.mcmeta`,
/// and legacy `mcmod.info` files:
/// 1. Strips leading UTF-8 BOM (`\u{FEFF}`) and attempts fast zero-copy `serde_json::from_str`;
/// 2. Escapes raw unescaped control chars (`\n`, `\r`, `\t`, `< 0x20`) inside string literals and retries;
/// 3. Falls back to `json5::from_str` (supports `//`, `/* */` comments, trailing commas, single quotes).
pub fn parse_lenient_json<T: DeserializeOwned>(raw: &str) -> Result<T, String> {
    let src = raw.strip_prefix('\u{FEFF}').unwrap_or(raw).trim();
    if let Ok(val) = serde_json::from_str::<T>(src) {
        return Ok(val);
    }
    if let Ok(val) = json5::from_str::<T>(src) {
        return Ok(val);
    }
    let rescued = escape_raw_control_chars_in_json_strings(src);
    if let Ok(val) = serde_json::from_str::<T>(&rescued) {
        return Ok(val);
    }
    json5::from_str::<T>(&rescued).map_err(|e| e.to_string())
}

pub fn escape_raw_control_chars_in_json_strings(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 32);
    let mut in_string = false;
    let mut escaped = false;

    for ch in src.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }
        if in_string && ch == '\\' {
            out.push(ch);
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_string = !in_string;
            out.push(ch);
            continue;
        }
        if in_string && (ch as u32) < 0x20 {
            match ch {
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c => {
                    let _ = write!(out, "\\u{:04x}", c as u32);
                }
            }
            continue;
        }
        out.push(ch);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rescues_bom_raw_newlines_and_json5_comments() {
        let broken = "\u{FEFF}{\n  // Hand-edited mcmod.info\n  \"id\": \"demo\",\n  \"description\": \"Line 1\nLine 2\tTabbed\",\n}";
        let val: serde_json::Value = parse_lenient_json(broken).expect("lenient parse");
        assert_eq!(val["id"], "demo");
        assert_eq!(val["description"], "Line 1\nLine 2\tTabbed");
    }
}
