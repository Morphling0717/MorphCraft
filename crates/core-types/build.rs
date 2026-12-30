use std::fs;
use std::path::Path;

const FORWARDED_KEYS: &[&str] = &["MORPHCRAFT_MS_CLIENT_ID", "MORPHCRAFT_CURSEFORGE_API_KEY"];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let env_local = Path::new("../../.env.local");
    if env_local.exists() {
        println!("cargo:rerun-if-changed={}", env_local.display());
    }
    for key in FORWARDED_KEYS {
        println!("cargo:rerun-if-env-changed={key}");
    }

    if let Ok(content) = fs::read_to_string(env_local) {
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim().trim_matches('"').trim_matches('\'');
                if FORWARDED_KEYS.contains(&key)
                    && !val.is_empty()
                    && std::env::var_os(key).is_none()
                {
                    println!("cargo:rustc-env={key}={val}");
                }
            }
        }
    }
}
