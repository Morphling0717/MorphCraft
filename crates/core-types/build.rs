use std::env;
use std::fs;
use std::path::PathBuf;

const KEYS: &[&str] = &["MORPHCRAFT_MS_CLIENT_ID", "MORPHCRAFT_CURSEFORGE_API_KEY"];

fn main() {
    for &key in KEYS {
        println!("cargo:rerun-if-env-changed={key}");
    }

    let Some(manifest_dir) = env::var_os("CARGO_MANIFEST_DIR") else {
        return;
    };
    let env_local_path = PathBuf::from(manifest_dir).join("../../.env.local");
    println!("cargo:rerun-if-changed={}", env_local_path.display());

    let Ok(raw) = fs::read_to_string(&env_local_path) else {
        return;
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if !KEYS.contains(&key) {
            continue;
        }
        // Explicit process environment variables (e.g. GitHub Actions Secrets) take precedence.
        if env::var(key)
            .ok()
            .is_some_and(|existing| !existing.trim().is_empty())
        {
            continue;
        }
        let val = v.trim().trim_matches('"').trim_matches('\'').trim();
        if !val.is_empty() {
            println!("cargo:rustc-env={key}={val}");
        }
    }
}
