use std::path::Path;

pub(super) fn is_redactable_ipv4(ip: &str) -> bool {
    let parts: Vec<u8> = ip.split('.').filter_map(|p| p.parse::<u8>().ok()).collect();
    if parts.len() != 4 {
        return false;
    }
    if parts[0] == 127 || (parts[0] == 0 && parts[1] == 0 && parts[2] == 0 && parts[3] == 0) {
        return false;
    }
    if parts[0] <= 2 && !(parts[0] == 1 && (parts[1] == 1 || parts[1] == 0)) {
        return false;
    }
    true
}

pub(super) fn build_home_path_variants(home: &Path) -> Vec<String> {
    let native = dunce::simplified(home).to_string_lossy().to_string();
    let trimmed = native.trim_end_matches(['\\', '/']).to_string();
    let mut out = Vec::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };

    push_unique(trimmed.clone());
    push_unique(trimmed.replace('\\', "/"));
    push_unique(trimmed.replace('\\', "\\\\"));

    let slash_form = trimmed.replace('\\', "/");
    let encoded: String = slash_form
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    push_unique(encoded);

    #[cfg(target_os = "windows")]
    if let Some(short) = windows_short_path(home) {
        let short_trimmed = short.trim_end_matches(['\\', '/']).to_string();
        push_unique(short_trimmed.clone());
        push_unique(short_trimmed.replace('\\', "/"));
        push_unique(short_trimmed.replace('\\', "\\\\"));
    }

    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out
}

#[cfg(target_os = "windows")]
fn windows_short_path(path: &Path) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = vec![0u16; 512];
    let len = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 || len as usize >= buf.len() {
        return None;
    }
    Some(
        std::ffi::OsString::from_wide(&buf[..len as usize])
            .to_string_lossy()
            .into_owned(),
    )
}

pub(super) fn replace_hostname_word_bounded(
    haystack: &mut String,
    host: &str,
    replacement: &str,
) -> u32 {
    if host.is_empty() {
        return 0;
    }
    let bytes = haystack.as_bytes();
    let host_bytes = host.as_bytes();
    let hlen = host_bytes.len();
    let mut out = String::with_capacity(haystack.len());
    let mut hits = 0u32;
    let mut pos = 0usize;

    while pos < bytes.len() {
        if pos + hlen <= bytes.len()
            && haystack.is_char_boundary(pos + hlen)
            && bytes[pos..pos + hlen].eq_ignore_ascii_case(host_bytes)
        {
            let prev_ok =
                pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric() && bytes[pos - 1] != b'_';
            let next_ok = pos + hlen == bytes.len()
                || !bytes[pos + hlen].is_ascii_alphanumeric() && bytes[pos + hlen] != b'_';
            if prev_ok && next_ok {
                out.push_str(replacement);
                pos += hlen;
                hits += 1;
                continue;
            }
        }
        let ch = haystack[pos..].chars().next().unwrap();
        out.push(ch);
        pos += ch.len_utf8();
    }
    if hits > 0 {
        *haystack = out;
    }
    hits
}

/// Replaces `needle` matching ASCII letters case-insensitively while matching non-ASCII UTF-8 bytes
/// verbatim, requiring a path-separator or delimiter boundary right after `needle` so `C:\Users\Jo`
/// never tears `C:\Users\John`.
pub(super) fn replace_home_path_bounded(
    haystack: &mut String,
    needle: &str,
    replacement: &str,
) -> u32 {
    if needle.is_empty() {
        return 0;
    }
    let needle_bytes = needle.as_bytes();
    let nlen = needle_bytes.len();
    let bytes = haystack.as_bytes();
    let mut result = String::with_capacity(haystack.len());
    let mut hits = 0u32;
    let mut pos = 0usize;

    while pos < bytes.len() {
        if pos + nlen <= bytes.len()
            && haystack.is_char_boundary(pos + nlen)
            && bytes[pos..pos + nlen].eq_ignore_ascii_case(needle_bytes)
        {
            let boundary_ok = match haystack[pos + nlen..].chars().next() {
                None => true,
                Some(next_ch) => !next_ch.is_alphanumeric() && !matches!(next_ch, '_' | '-'),
            };
            if boundary_ok {
                result.push_str(replacement);
                pos += nlen;
                hits += 1;
                continue;
            }
        }
        let ch = haystack[pos..].chars().next().unwrap();
        result.push(ch);
        pos += ch.len_utf8();
    }
    if hits > 0 {
        *haystack = result;
    }
    hits
}
