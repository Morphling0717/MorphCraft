use std::fs;
use std::path::{Path, PathBuf};

const MAX_PRODUCTION_LINES: usize = 700;

fn collect_source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(name.as_str(), "target" | "node_modules" | "dist" | ".git") {
            continue;
        }
        if p.is_dir() {
            collect_source_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

fn is_under_integration_tests_dir(path: &Path) -> bool {
    path.components()
        .any(|c| c.as_os_str().to_string_lossy() == "tests")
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
                if next_trim.is_empty() || next_trim.starts_with('#') {
                    lookahead += 1;
                    continue;
                }
                break;
            }
            if lookahead < lines.len() && lines[lookahead].trim_start().starts_with("mod ") {
                break;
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
    for root_sub in ["crates", "src-tauri/src", "src"] {
        collect_source_files(&workspace_root.join(root_sub), &mut files);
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

    let mut phase_named_paths = Vec::new();
    let mut forbidden_hits = Vec::new();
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

        // 1. Zero `phase*` filenames or directories anywhere in crates/, src-tauri/src/, src/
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
        if !matches!(ext.as_str(), "rs" | "ts" | "tsx") {
            continue;
        }

        let content =
            fs::read_to_string(file).unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));

        // 2. Zero forbidden milestone/demo identifiers
        for tok in &forbidden_tokens {
            if content.contains(tok) {
                forbidden_hits.push(format!("{rel} contains `{tok}`"));
            }
        }

        // 3. Anti-God-File budget: <= 700 production lines (excluding auto-generated bindings.ts & integration tests/)
        if rel == "src/bindings.ts" || is_under_integration_tests_dir(file) {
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
        forbidden_hits.is_empty(),
        "Found forbidden milestone constants or retired Phase 0 demo identifiers:\n{}",
        forbidden_hits.join("\n")
    );
    assert!(
        oversized_files.is_empty(),
        "Found God-Files exceeding {MAX_PRODUCTION_LINES} production lines:\n{}",
        oversized_files.join("\n")
    );

    // 4. Strict zero-bigint contract in generated `src/bindings.ts`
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
