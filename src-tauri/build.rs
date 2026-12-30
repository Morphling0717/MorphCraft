use std::fs;
use std::path::Path;

fn main() {
    // Allow `cargo test --workspace` / `cargo clippy --workspace` on fresh checkouts or Linux CI
    // before Vite has built `../dist`, while keeping release `--features custom-protocol` strict.
    if std::env::var_os("CARGO_FEATURE_CUSTOM_PROTOCOL").is_none() {
        let dist_dir = Path::new("../dist");
        if !dist_dir.exists() {
            let _ = fs::create_dir_all(dist_dir);
            let placeholder = dist_dir.join("index.html");
            if !placeholder.exists() {
                let _ = fs::write(
                    &placeholder,
                    "<!doctype html><html><head><meta charset=\"utf-8\"><title>MorphCraft</title></head><body></body></html>\n",
                );
            }
        }
    }

    tauri_build::build();
}
