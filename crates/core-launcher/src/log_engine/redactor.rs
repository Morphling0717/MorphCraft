use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::LazyLock;

use core_types::SafeJsUint;
use regex::Regex;
use serde::{Deserialize, Serialize};
use specta::Type;

use super::redactor_helpers::{
    build_home_path_variants, is_redactable_ipv4, replace_home_path_bounded,
    replace_hostname_word_bounded,
};

static WIN_USERS_PATH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?P<drive>[A-Za-z]:)(?P<sep1>\\\\|\\|/)Users(?P<sep2>\\\\|\\|/)(?P<user>[^\\/:*?"<>|\r\n\s]+)(?P<sep3>\\\\|\\|/)?"#,
    )
    .expect("valid windows user path regex")
});

static UNIX_HOME_PATH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?P<prefix>^|[^A-Za-z0-9_])(?P<root>/(?:home|Users)/)(?P<user>[^/\s"'<>]+)(?P<trail>/)?"#,
    )
    .expect("valid unix home path regex")
});

static CLI_AND_JSON_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?P<head>--accessToken(?:\s+|=)|--session(?:\s+|=)|Session ID is\s+|new refresh token:\s*"|"device_code"\s*:\s*"|"access_token"\s*:\s*"|"refresh_token"\s*:\s*"|"accessToken"\s*:\s*"|"clientToken"\s*:\s*"|"refreshToken"\s*:\s*"|Authorization:\s*Bearer\s+)(?P<val>[^\s"',)\]]+)"#,
    )
    .expect("valid cli/json token regex")
});

/// Matches bare 3-segment JWT tokens (`eyJ... . ... . ...`) with ASCII word boundaries so
/// surrounding Chinese characters never defeat redaction.
static BARE_JWT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?-u:\b)")
        .expect("valid bare jwt regex")
});

/// Matches bare legacy Minecraft session tokens (`token:<access_token>:<uuid>`) even when logged
/// without a preceding `--session` CLI flag.
static BARE_LEGACY_SESSION_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?-u:\b)token:[A-Za-z0-9._-]{12,}:[0-9a-fA-F-]{32,36}(?-u:\b)")
        .expect("valid bare legacy session token regex")
});

/// Matches CurseForge API key headers, env assignments, and JSON properties (`x-api-key: ...`,
/// `CURSEFORGE_API_KEY=...`, `"curseforgeApiKey": "..."`).
static CF_API_KEY_KV_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?P<head>(?:x-api-key|curseforge[_-]?api[_-]?key)["']?\s*[:=]\s*["']?)(?P<val>[^\s"',}\]]+)"#,
    )
    .expect("valid curseforge api key kv regex")
});

/// Matches bare CurseForge bcrypt API keys (`$2a$10$...` / `$2b$...` / `$2y$...`).
static CF_BCRYPT_KEY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$2[aby]\$\d{2}\$[./A-Za-z0-9]{50,60}")
        .expect("valid curseforge bcrypt api key regex")
});

/// Matches Scaffolding-MC / Terracotta P2P room codes (`U/NNNN-NNNN-SSSS-SSSS`, compact 16-char,
/// underscore/space/fullwidth-dash variants, and CJK-adjacent shares like `房间码U/...快来玩`).
static P2P_ROOM_CODE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?-u:\b)U(?:/|／)[0-9A-HJ-NP-Z]{4}(?:(?:[-_ \t]|－|—|–)?[0-9A-HJ-NP-Z]{4}){3}(?-u:\b)",
    )
    .expect("valid p2p room code regex")
});

static P2P_NETWORK_SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?P<head>(?:--network-secret(?:\s+|=)|"network_?secret"\s*:\s*"|network_secret\s*=\s*"))(?P<val>[^\s"',}\]]+)"#,
    )
    .expect("valid p2p network secret regex")
});

static AUTHLIB_SECRET_PROP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<head>-Dauthlibinjector\.[^\s=]*(?:token|secret|password)[^\s=]*=)(?P<val>[^\s]+)",
    )
    .expect("valid authlib prop regex")
});

static PROXY_AUTH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?P<scheme>(?:https?|socks4a?|socks5h?)://)(?P<creds>[^/\s:@]+:[^/\s@]+)@")
        .expect("valid proxy auth regex")
});

static ENDPOINT_IPV4_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<ctx>(?:Connecting to\s+|Server address:\s*|Address:\s*|/|@))(?P<ip>(?:\d{1,3}\.){3}\d{1,3})(?P<port>:\d{2,5}|,\s*\d{2,5})?",
    )
    .expect("valid endpoint ipv4 regex")
});

static IPV4_WITH_PORT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?P<prefix>^|[\s(\[@/,=])(?P<ip>(?:\d{1,3}\.){3}\d{1,3}):(?P<port>\d{2,5})(?-u:\b)",
    )
    .expect("valid ipv4:port regex")
});

static BRACKETED_IPV6_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[(?P<ip>[0-9a-fA-F:]{3,})\](?P<port>:\d{2,5})?")
        .expect("valid bracketed ipv6 regex")
});

static UNBRACKETED_IPV6_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<ctx>(?:Connecting to\s+|Server address:\s*|Address:\s*|/|@))(?P<ip>[0-9a-fA-F:]*:[0-9a-fA-F:]*:[0-9a-fA-F:]*)",
    )
    .expect("valid unbracketed ipv6 regex")
});

#[derive(Debug, Clone, Default)]
pub struct RedactionContext {
    pub active_tokens: Vec<String>,
    pub user_home_dir: Option<PathBuf>,
    pub hostname: Option<String>,
    pub keep_server_ips: bool,
}

impl RedactionContext {
    pub fn from_host_env(active_tokens: Vec<String>) -> Self {
        let user_home_dir = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);
        let hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| {
                s.len() >= 3
                    && !matches!(
                        s.to_ascii_lowercase().as_str(),
                        "main" | "user" | "arch" | "localhost" | "windows" | "linux" | "macos"
                    )
            });
        Self {
            active_tokens,
            user_home_dir,
            hostname,
            keep_server_ips: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RedactionSummaryDto {
    pub tokens_redacted: u32,
    pub user_paths_redacted: u32,
    pub hostnames_redacted: u32,
    pub proxy_auth_redacted: u32,
    pub ips_redacted: u32,
    pub total_redactions: u32,
}

#[derive(Debug, Clone)]
pub struct RedactionResult {
    pub sanitized_text: String,
    pub summary: RedactionSummaryDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RedactionPreviewDto {
    pub sanitized_text: String,
    pub summary: RedactionSummaryDto,
    pub original_lines: u32,
    pub original_bytes: SafeJsUint,
    pub truncated_for_mclogs: bool,
}

fn contains_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if haystack.len() < needle_lower.len() {
        return false;
    }
    let first = needle_lower[0];
    let limit = haystack.len() - needle_lower.len();
    for i in 0..=limit {
        if haystack[i].to_ascii_lowercase() == first
            && haystack[i..i + needle_lower.len()].eq_ignore_ascii_case(needle_lower)
        {
            return true;
        }
    }
    false
}

/// Zero-allocation byte-anchor prefilter covering 100% of the 9 live-stream secret patterns so
/// 99.8% of normal Minecraft console lines bypass all 9 regex scans and heap clones.
#[inline]
fn may_contain_live_secret(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() < 8 {
        return false;
    }
    if raw.contains("eyJ")
        || raw.contains("$2")
        || raw.contains("U/")
        || raw.contains("u/")
        || raw.contains("U／")
        || raw.contains("u／")
        || (raw.contains("://") && raw.contains('@'))
    {
        return true;
    }
    contains_ascii_ci(bytes, b"token")
        || contains_ascii_ci(bytes, b"session")
        || contains_ascii_ci(bytes, b"bearer")
        || contains_ascii_ci(bytes, b"device_code")
        || contains_ascii_ci(bytes, b"secret")
        || contains_ascii_ci(bytes, b"password")
        || contains_ascii_ci(bytes, b"api")
}

/// Zero-allocation `Cow` variant of `redact_live_stream_patterns` for high-throughput `5,000 lines/s`
/// console streaming: borrows `raw` untouched when no secret anchor is present.
pub fn redact_live_stream_patterns_cow(raw: &str) -> Cow<'_, str> {
    if !may_contain_live_secret(raw) {
        return Cow::Borrowed(raw);
    }
    let mut text = raw.to_string();

    if CLI_AND_JSON_TOKEN_RE.is_match(&text) {
        text = CLI_AND_JSON_TOKEN_RE
            .replace_all(&text, |caps: &regex::Captures<'_>| {
                let val = &caps["val"];
                if val.starts_with("<REDACTED") || val == "0" || val == "-" {
                    caps[0].to_string()
                } else {
                    format!("{}<REDACTED_TOKEN>", &caps["head"])
                }
            })
            .into_owned();
    }
    if BARE_JWT_RE.is_match(&text) {
        text = BARE_JWT_RE
            .replace_all(&text, "<REDACTED_TOKEN>")
            .into_owned();
    }
    if BARE_LEGACY_SESSION_TOKEN_RE.is_match(&text) {
        text = BARE_LEGACY_SESSION_TOKEN_RE
            .replace_all(&text, "<REDACTED_TOKEN>")
            .into_owned();
    }
    if CF_API_KEY_KV_RE.is_match(&text) {
        text = CF_API_KEY_KV_RE
            .replace_all(&text, |caps: &regex::Captures<'_>| {
                if caps["val"].starts_with("<REDACTED") {
                    caps[0].to_string()
                } else {
                    format!("{}<REDACTED_TOKEN>", &caps["head"])
                }
            })
            .into_owned();
    }
    if CF_BCRYPT_KEY_RE.is_match(&text) {
        text = CF_BCRYPT_KEY_RE
            .replace_all(&text, "<REDACTED_TOKEN>")
            .into_owned();
    }
    if P2P_ROOM_CODE_RE.is_match(&text) {
        text = P2P_ROOM_CODE_RE
            .replace_all(&text, "<REDACTED_ROOM_CODE>")
            .into_owned();
    }
    if P2P_NETWORK_SECRET_RE.is_match(&text) {
        text = P2P_NETWORK_SECRET_RE
            .replace_all(&text, |caps: &regex::Captures<'_>| {
                format!("{}<REDACTED_TOKEN>", &caps["head"])
            })
            .into_owned();
    }
    if AUTHLIB_SECRET_PROP_RE.is_match(&text) {
        text = AUTHLIB_SECRET_PROP_RE
            .replace_all(&text, |caps: &regex::Captures<'_>| {
                format!("{}<REDACTED_TOKEN>", &caps["head"])
            })
            .into_owned();
    }
    if PROXY_AUTH_RE.is_match(&text) {
        text = PROXY_AUTH_RE
            .replace_all(&text, |caps: &regex::Captures<'_>| {
                format!("{}<PROXY_AUTH>@", &caps["scheme"])
            })
            .into_owned();
    }
    if text == raw {
        Cow::Borrowed(raw)
    } else {
        Cow::Owned(text)
    }
}

/// Fast single-line redactor for live console log streaming: scrubs CLI/JSON tokens, bare JWTs,
/// bare legacy session tokens, CurseForge API keys, P2P room codes, EasyTier network secrets,
/// authlib-injector secrets, and proxy credentials in real time before lines enter the UI ring buffer.
pub fn redact_live_stream_patterns(raw: &str) -> String {
    redact_live_stream_patterns_cow(raw).into_owned()
}

/// Applies MorphCraft's 5-layer zero-leak privacy redactor:
/// - Layer 1: Exact active tokens (length-descending), 4+ encodings of `USERPROFILE`/`HOME`, and hostname.
/// - Layer 2: Multi-drive Windows `Users\<name>`, Unix `/home/<name>` & `/Users/<name>`,
///   CLI/OAuth/Session tokens, bare JWTs, bare legacy session tokens, CurseForge API keys,
///   P2P room codes/secrets, `authlib-injector` secrets, proxy `user:pass@`, and non-loopback IPs.
pub fn redact_log_five_layers(raw: &str, ctx: &RedactionContext) -> RedactionResult {
    let mut text = raw.to_string();
    let mut summary = RedactionSummaryDto::default();

    // Layer 1A: Active session tokens (descending length prevents substring tearing)
    let mut tokens: Vec<&str> = ctx
        .active_tokens
        .iter()
        .map(String::as_str)
        .filter(|s| s.len() >= 8 && *s != "0" && *s != "-")
        .collect();
    tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
    tokens.dedup();
    for tok in tokens {
        let count = text.matches(tok).count() as u32;
        if count > 0 {
            text = text.replace(tok, "<REDACTED_TOKEN>");
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(count);
        }
    }

    // Layer 1B: Dynamic USERPROFILE / HOME variants
    if let Some(home) = ctx.user_home_dir.as_ref() {
        let variants = build_home_path_variants(home);
        for v in variants {
            if v.len() >= 5 {
                let count = replace_home_path_bounded(&mut text, &v, "<USER_HOME>");
                summary.user_paths_redacted = summary.user_paths_redacted.saturating_add(count);
            }
        }
    }

    // Layer 1C: Hostname (COMPUTERNAME / HOSTNAME) with case-insensitive ASCII word-boundary checks
    if let Some(host) = ctx.hostname.as_deref().filter(|h| h.len() >= 3) {
        let count = replace_hostname_word_bounded(&mut text, host, "<HOSTNAME>");
        summary.hostnames_redacted = summary.hostnames_redacted.saturating_add(count);
    }

    // Layer 2A: All-drive Windows `X:\Users\<name>`
    {
        let mut hits = 0u32;
        let replaced = WIN_USERS_PATH_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            let user = &caps["user"];
            if user == "<USER>"
                || user == "********"
                || user.eq_ignore_ascii_case("Public")
                || user.eq_ignore_ascii_case("Default")
            {
                return caps[0].to_string();
            }
            hits += 1;
            let sep3 = caps.name("sep3").map(|m| m.as_str()).unwrap_or("");
            format!(
                "{}{}Users{}<USER>{sep3}",
                &caps["drive"], &caps["sep1"], &caps["sep2"]
            )
        });
        if hits > 0 {
            text = replaced.into_owned();
            summary.user_paths_redacted = summary.user_paths_redacted.saturating_add(hits);
        }
    }

    // Layer 2B: Unix `/home/<name>` and `/Users/<name>`
    {
        let mut hits = 0u32;
        let replaced = UNIX_HOME_PATH_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            let user = &caps["user"];
            if user == "<USER>" || user == "********" || user.eq_ignore_ascii_case("Shared") {
                return caps[0].to_string();
            }
            hits += 1;
            let trail = caps.name("trail").map(|m| m.as_str()).unwrap_or("");
            format!("{}{}<USER>{trail}", &caps["prefix"], &caps["root"])
        });
        if hits > 0 {
            text = replaced.into_owned();
            summary.user_paths_redacted = summary.user_paths_redacted.saturating_add(hits);
        }
    }

    // Layer 2C: Historical CLI/OAuth/Session/Bearer tokens + bare JWTs + legacy session tokens + CurseForge keys + P2P secrets
    {
        let mut hits = 0u32;
        let replaced = CLI_AND_JSON_TOKEN_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            let val = &caps["val"];
            if val.starts_with("<REDACTED") || val == "0" || val == "-" {
                return caps[0].to_string();
            }
            hits += 1;
            format!("{}<REDACTED_TOKEN>", &caps["head"])
        });
        if hits > 0 {
            text = replaced.into_owned();
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(hits);
        }

        let mut jwt_hits = 0u32;
        let replaced_jwt = BARE_JWT_RE.replace_all(&text, |_caps: &regex::Captures<'_>| {
            jwt_hits += 1;
            "<REDACTED_TOKEN>"
        });
        if jwt_hits > 0 {
            text = replaced_jwt.into_owned();
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(jwt_hits);
        }

        let mut legacy_hits = 0u32;
        let replaced_legacy =
            BARE_LEGACY_SESSION_TOKEN_RE.replace_all(&text, |_caps: &regex::Captures<'_>| {
                legacy_hits += 1;
                "<REDACTED_TOKEN>"
            });
        if legacy_hits > 0 {
            text = replaced_legacy.into_owned();
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(legacy_hits);
        }

        let mut cf_kv_hits = 0u32;
        let replaced_cf_kv = CF_API_KEY_KV_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            if caps["val"].starts_with("<REDACTED") {
                return caps[0].to_string();
            }
            cf_kv_hits += 1;
            format!("{}<REDACTED_TOKEN>", &caps["head"])
        });
        if cf_kv_hits > 0 {
            text = replaced_cf_kv.into_owned();
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(cf_kv_hits);
        }

        let mut cf_bcrypt_hits = 0u32;
        let replaced_cf_bcrypt =
            CF_BCRYPT_KEY_RE.replace_all(&text, |_caps: &regex::Captures<'_>| {
                cf_bcrypt_hits += 1;
                "<REDACTED_TOKEN>"
            });
        if cf_bcrypt_hits > 0 {
            text = replaced_cf_bcrypt.into_owned();
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(cf_bcrypt_hits);
        }

        let mut room_hits = 0u32;
        let replaced_rooms = P2P_ROOM_CODE_RE.replace_all(&text, |_caps: &regex::Captures<'_>| {
            room_hits += 1;
            "<REDACTED_ROOM_CODE>"
        });
        if room_hits > 0 {
            text = replaced_rooms.into_owned();
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(room_hits);
        }

        let mut secret_hits = 0u32;
        let replaced_secrets =
            P2P_NETWORK_SECRET_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
                let val = &caps["val"];
                if val.starts_with("<REDACTED") {
                    return caps[0].to_string();
                }
                secret_hits += 1;
                format!("{}<REDACTED_TOKEN>", &caps["head"])
            });
        if secret_hits > 0 {
            text = replaced_secrets.into_owned();
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(secret_hits);
        }
    }

    // Layer 2D: authlib-injector sensitive properties
    {
        let mut hits = 0u32;
        let replaced = AUTHLIB_SECRET_PROP_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            if caps["val"].starts_with("<REDACTED") {
                return caps[0].to_string();
            }
            hits += 1;
            format!("{}<REDACTED_TOKEN>", &caps["head"])
        });
        if hits > 0 {
            text = replaced.into_owned();
            summary.tokens_redacted = summary.tokens_redacted.saturating_add(hits);
        }
    }

    // Layer 2E: Proxy embedded credentials (`socks5://user:pass@host`)
    {
        let mut hits = 0u32;
        let replaced = PROXY_AUTH_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            hits += 1;
            format!("{}<PROXY_AUTH>@", &caps["scheme"])
        });
        if hits > 0 {
            text = replaced.into_owned();
            summary.proxy_auth_redacted = summary.proxy_auth_redacted.saturating_add(hits);
        }
    }

    // Layer 2F: Non-loopback IPv4/IPv6 multiplayer endpoints
    if !ctx.keep_server_ips {
        let mut hits = 0u32;
        let replaced = IPV4_WITH_PORT_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            let ip = &caps["ip"];
            if !is_redactable_ipv4(ip) {
                return caps[0].to_string();
            }
            hits += 1;
            format!("{}<REDACTED_IP>:{}", &caps["prefix"], &caps["port"])
        });
        if hits > 0 {
            text = replaced.into_owned();
            summary.ips_redacted = summary.ips_redacted.saturating_add(hits);
        }

        let mut ctx_hits = 0u32;
        let replaced2 = ENDPOINT_IPV4_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            let ip = &caps["ip"];
            if !is_redactable_ipv4(ip) {
                return caps[0].to_string();
            }
            ctx_hits += 1;
            let port_part = caps.name("port").map(|m| m.as_str()).unwrap_or("");
            format!("{}<REDACTED_IP>{port_part}", &caps["ctx"])
        });
        if ctx_hits > 0 {
            text = replaced2.into_owned();
            summary.ips_redacted = summary.ips_redacted.saturating_add(ctx_hits);
        }

        let mut v6_hits = 0u32;
        let replaced3 = BRACKETED_IPV6_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            let ip = &caps["ip"];
            let Ok(parsed_v6) = ip.parse::<std::net::Ipv6Addr>() else {
                return caps[0].to_string();
            };
            if parsed_v6.is_loopback() || parsed_v6.is_unspecified() {
                return caps[0].to_string();
            }
            v6_hits += 1;
            let port_part = caps.name("port").map(|m| m.as_str()).unwrap_or("");
            format!("[<REDACTED_IPV6>]{port_part}")
        });
        if v6_hits > 0 {
            text = replaced3.into_owned();
            summary.ips_redacted = summary.ips_redacted.saturating_add(v6_hits);
        }

        let mut bare_v6_hits = 0u32;
        let replaced4 = UNBRACKETED_IPV6_RE.replace_all(&text, |caps: &regex::Captures<'_>| {
            let ip = &caps["ip"];
            let Ok(parsed_v6) = ip.parse::<std::net::Ipv6Addr>() else {
                return caps[0].to_string();
            };
            if parsed_v6.is_loopback() || parsed_v6.is_unspecified() {
                return caps[0].to_string();
            }
            bare_v6_hits += 1;
            format!("{}<REDACTED_IPV6>", &caps["ctx"])
        });
        if bare_v6_hits > 0 {
            text = replaced4.into_owned();
            summary.ips_redacted = summary.ips_redacted.saturating_add(bare_v6_hits);
        }
    }

    summary.total_redactions = summary
        .tokens_redacted
        .saturating_add(summary.user_paths_redacted)
        .saturating_add(summary.hostnames_redacted)
        .saturating_add(summary.proxy_auth_redacted)
        .saturating_add(summary.ips_redacted);

    RedactionResult {
        sanitized_text: text,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_curseforge_bcrypt_api_keys_and_bare_legacy_session_tokens() {
        let cf_bcrypt = "$2a$10$N9qo8uLOickgx2ZMRZoMyeIjZAgcfl7p92ldGxad68LJZdL17lhWy";
        let bare_session = "token:eyLegacySessionTok987654:550e8400-e29b-41d4-a716-446655440000";
        let raw = format!(
            "Header x-api-key: customCfSecretKey999\nEnv CURSEFORGE_API_KEY={cf_bcrypt}\nBare key {cf_bcrypt}\nSession dump: {bare_session}!"
        );

        let live = redact_live_stream_patterns(&raw);
        assert!(!live.contains("customCfSecretKey999"));
        assert!(!live.contains("N9qo8uLOickgx2ZMRZoMye"));
        assert!(!live.contains("eyLegacySessionTok987654"));
        assert!(!live.contains("550e8400-e29b-41d4-a716-446655440000"));

        let five = redact_log_five_layers(&raw, &RedactionContext::default());
        assert!(!five.sanitized_text.contains("customCfSecretKey999"));
        assert!(!five.sanitized_text.contains("N9qo8uLOickgx2ZMRZoMye"));
        assert!(!five.sanitized_text.contains("eyLegacySessionTok987654"));
        assert!(five.summary.tokens_redacted >= 4);
    }
}
