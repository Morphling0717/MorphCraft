use std::fs;
use std::path::{Path, PathBuf};

const MAX_PRODUCTION_LINES: usize = 700;

const ALLOWED_CLEAN_ROOM_BINARY_ASSETS: &[&str] = &[
    "crates/core-installer/assets/MorphTransformerDiscoveryService-1.0.jar",
    "crates/core-installer/assets/MultiJarLauncher.class",
    "crates/core-modplatform/assets/mcmod_mod.csv.zst",
    "crates/core-modplatform/assets/mcmod_modpack.csv.zst",
    "src-tauri/icons/128x128.png",
    "src-tauri/icons/128x128@2x.png",
    "src-tauri/icons/32x32.png",
    "src-tauri/icons/icon.icns",
    "src-tauri/icons/icon.ico",
    "src-tauri/icons/icon.png",
];

fn collect_source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(
            name.as_str(),
            "target" | "node_modules" | "dist" | ".git" | "gen"
        ) {
            continue;
        }
        if p.is_dir() {
            collect_source_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

fn is_under_integration_tests_dir(rel_path: &Path) -> bool {
    rel_path
        .components()
        .any(|c| c.as_os_str().to_string_lossy() == "tests")
}

fn is_test_mod_header(trimmed: &str) -> bool {
    trimmed.starts_with("mod ")
        || trimmed.starts_with("pub mod ")
        || trimmed.starts_with("pub(crate) mod ")
        || trimmed.starts_with("pub(super) mod ")
}

fn count_brace_delta(line: &str) -> isize {
    let code_part = line.split("//").next().unwrap_or(line);
    let mut delta = 0isize;
    for ch in code_part.chars() {
        if ch == '{' {
            delta += 1;
        } else if ch == '}' {
            delta -= 1;
        }
    }
    delta
}

fn count_rust_production_lines(content: &str) -> usize {
    let lines: Vec<&str> = content.lines().collect();
    let mut count = 0usize;
    let mut idx = 0usize;
    while idx < lines.len() {
        let trimmed = lines[idx].trim_start();
        if trimmed.starts_with("#[cfg(test)]") {
            let mut lookahead = idx + 1;
            while lookahead < lines.len() {
                let next_trim = lines[lookahead].trim_start();
                if next_trim.is_empty() || next_trim.starts_with('#') || next_trim.starts_with("//")
                {
                    lookahead += 1;
                    continue;
                }
                break;
            }
            if lookahead < lines.len() {
                let mod_line = lines[lookahead].trim();
                if is_test_mod_header(mod_line) {
                    // Single-line external test module declaration `#[cfg(test)] mod foo;`
                    if mod_line.ends_with(';') && !mod_line.contains('{') {
                        idx = lookahead + 1;
                        continue;
                    }
                    // Inline `#[cfg(test)] mod tests { ... }`: skip balanced brace block
                    let mut depth = 0isize;
                    let mut entered = false;
                    let mut cur = lookahead;
                    while cur < lines.len() {
                        let d = count_brace_delta(lines[cur]);
                        if lines[cur].contains('{') {
                            entered = true;
                        }
                        depth += d;
                        cur += 1;
                        if entered && depth <= 0 {
                            break;
                        }
                    }
                    idx = cur;
                    continue;
                }
            }
        }
        count += 1;
        idx += 1;
    }
    count
}

#[test]
fn architecture_hygiene_guard() {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root");

    let mut files = Vec::new();
    for root_sub in ["crates", "src-tauri", "src"] {
        collect_source_files(&workspace_root.join(root_sub), &mut files);
    }
    let index_html = workspace_root.join("index.html");
    if index_html.is_file() {
        files.push(index_html);
    }
    assert!(!files.is_empty(), "must scan workspace source files");

    let forbidden_tokens = [
        concat!("MODULE_", "PHASE"),
        concat!("Phase 6 ", "kernel"),
        concat!("Phase 0 ", "kernel"),
        concat!("start_benchmark_", "3000_tasks"),
        concat!("startBenchmark", "3000Tasks"),
        concat!("test_instance_", "mutex_conflict"),
        concat!("testInstance", "MutexConflict"),
        concat!("trigger_sample_", "error"),
        concat!("triggerSample", "Error"),
        concat!("MutexDemo", "ResultDto"),
        concat!("Stress", "Benchmark"),
    ];
    let inline_png_magic = concat!("iVBORw0K", "Ggo");
    let forbidden_dark_ui_tokens = [
        concat!("slate-", "800"),
        concat!("slate-", "900"),
        concat!("slate-", "950"),
        concat!("backdrop-", "blur"),
    ];

    let mut phase_named_paths = Vec::new();
    let mut unapproved_binaries = Vec::new();
    let mut forbidden_hits = Vec::new();
    let mut dark_ui_regressions = Vec::new();
    let mut oversized_files = Vec::new();

    for file in &files {
        let rel = file
            .strip_prefix(workspace_root)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");

        if rel == "src-tauri/src/architecture_guard_tests.rs" {
            continue;
        }

        // 1. Zero `phase*` filenames or directories anywhere in crates/, src-tauri/, src/
        for comp in Path::new(&rel).components() {
            let seg = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
            if seg.contains("phase") {
                phase_named_paths.push(rel.clone());
                break;
            }
        }

        let ext = file
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        // 2. Clean-room binary & image asset allowlist (zero Mojang textures/JARs in Git!)
        if matches!(
            ext.as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "gif"
                | "ico"
                | "icns"
                | "dat"
                | "zip"
                | "jar"
                | "class"
                | "zst"
        ) && !ALLOWED_CLEAN_ROOM_BINARY_ASSETS.contains(&rel.as_str())
        {
            unapproved_binaries.push(rel.clone());
        }

        if !matches!(ext.as_str(), "rs" | "ts" | "tsx" | "css" | "html") {
            continue;
        }

        let content =
            fs::read_to_string(file).unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));

        // 3. Zero forbidden milestone/demo identifiers & zero inline base64 PNGs
        for tok in &forbidden_tokens {
            if content.contains(tok) {
                forbidden_hits.push(format!("{rel} contains `{tok}`"));
            }
        }
        if content.contains(inline_png_magic) {
            forbidden_hits.push(format!(
                "{rel} contains inline base64 PNG `{inline_png_magic}`"
            ));
        }

        // 4. Zero legacy dark-slate SaaS Tailwind regressions in frontend UI (`src/**` & `index.html`)
        if (rel == "index.html" || rel.starts_with("src/")) && rel != "src/bindings.ts" {
            for dark_tok in &forbidden_dark_ui_tokens {
                if content.contains(dark_tok) {
                    dark_ui_regressions.push(format!("{rel} contains legacy `{dark_tok}`"));
                }
            }
        }

        // 5. Anti-God-File budget: <= 700 production lines (relative path check!)
        if rel == "src/bindings.ts" || is_under_integration_tests_dir(Path::new(&rel)) {
            continue;
        }
        if rel.ends_with(".test.ts") || rel.ends_with(".test.tsx") {
            continue;
        }

        let prod_lines = if ext == "rs" {
            count_rust_production_lines(&content)
        } else {
            content.lines().count()
        };
        if prod_lines > MAX_PRODUCTION_LINES {
            oversized_files.push(format!(
                "{rel} ({prod_lines} prod lines > {MAX_PRODUCTION_LINES})"
            ));
        }
    }

    assert!(
        phase_named_paths.is_empty(),
        "Found forbidden `phase*` file/directory names:\n{}",
        phase_named_paths.join("\n")
    );
    assert!(
        unapproved_binaries.is_empty(),
        "Found unapproved binary/image assets outside clean-room allowlist:\n{}",
        unapproved_binaries.join("\n")
    );
    assert!(
        forbidden_hits.is_empty(),
        "Found forbidden milestone constants, demo identifiers, or inline base64 PNGs:\n{}",
        forbidden_hits.join("\n")
    );
    assert!(
        dark_ui_regressions.is_empty(),
        "Found legacy dark-slate / backdrop-blur classes in Vanilla UI:\n{}",
        dark_ui_regressions.join("\n")
    );
    assert!(
        oversized_files.is_empty(),
        "Found God-Files exceeding {MAX_PRODUCTION_LINES} production lines:\n{}",
        oversized_files.join("\n")
    );

    // 6. Strict zero-bigint contract in generated `src/bindings.ts`
    let bindings_path = workspace_root.join("src/bindings.ts");
    let bindings = fs::read_to_string(&bindings_path).expect("src/bindings.ts must exist");
    assert!(
        bindings.contains("export type SafeJsUint = number;"),
        "SafeJsUint must export as number in src/bindings.ts"
    );
    assert!(
        !bindings.contains(": bigint") && !bindings.contains("= bigint"),
        "src/bindings.ts must contain zero `bigint` types"
    );
}
