use std::fs;
use std::path::Path;

/// 5-generation `options.txt` Chinese language initializer (Stage 4-C HMCL rule):
/// - `1.0 ~ 1.4.1` and `13w16a ~ 13w23b`: MUST skip writing `lang:` (causes NPE!).
/// - `1.4.2 ~ 1.10.x`: MUST write uppercase `lang:zh_CN` (`zh_cn` causes NPE in 1.4.2~1.5!).
/// - `1.11+` (and `26.x+`): MUST write lowercase `lang:zh_cn` (`zh_CN` silently falls back to English in 1.13+!).
///
/// Never overwrites an already-existing `options.txt`.
pub fn ensure_default_chinese_options(game_dir: &Path, mc_version: &str) {
    let options_path = game_dir.join("options.txt");
    if options_path.exists() {
        return;
    }
    let Some(lang_code) = desired_lang_code(mc_version) else {
        return;
    };
    let _ = fs::write(&options_path, format!("lang:{lang_code}\n"));
}

pub fn desired_lang_code(mc_version: &str) -> Option<&'static str> {
    let v = mc_version.trim();

    // Known 13w16a ~ 13w23b snapshot NPE range
    if let Some(rest) = v.strip_prefix("13w")
        && let Some(week) = rest.get(0..2).and_then(|w| w.parse::<u32>().ok())
        && (16..=23).contains(&week)
    {
        return None;
    }

    // Standard `X.Y[.Z]` parsing (supports both `1.x` and `26.x+`)
    let mut parts = v.split(['.', '-', ' ']);
    let major: u32 = parts.next()?.parse().ok()?;
    if major >= 26 {
        return Some("zh_cn");
    }
    if major < 1 {
        return None;
    }
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);

    if minor < 4 || (minor == 4 && patch <= 1) {
        None
    } else if minor <= 10 {
        Some("zh_CN")
    } else {
        Some("zh_cn")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_exact_five_generation_chinese_lang_code() {
        assert_eq!(desired_lang_code("1.2.5"), None);
        assert_eq!(desired_lang_code("1.4.1"), None);
        assert_eq!(desired_lang_code("13w18a"), None);
        assert_eq!(desired_lang_code("1.4.2"), Some("zh_CN"));
        assert_eq!(desired_lang_code("1.7.10"), Some("zh_CN"));
        assert_eq!(desired_lang_code("1.10.2"), Some("zh_CN"));
        assert_eq!(desired_lang_code("1.11"), Some("zh_cn"));
        assert_eq!(desired_lang_code("1.12.2"), Some("zh_cn"));
        assert_eq!(desired_lang_code("1.21.4"), Some("zh_cn"));
        assert_eq!(desired_lang_code("26.1"), Some("zh_cn"));
    }
}
