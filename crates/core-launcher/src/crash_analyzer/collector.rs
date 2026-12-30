// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const HEAD_BOOT_LINES_CAP: usize = 300;
const TAIL_RING_LINES_CAP: usize = 2000;
const LOG_HEAD_BYTES_CAP: u64 = 512 * 1024;
const LOG_TAIL_BYTES_CAP: u64 = 2 * 1024 * 1024;
const FAT_MTIME_TOLERANCE: Duration = Duration::from_secs(2);

/// Dual-zone in-memory process capture: pins the first 300 boot lines (loader discovery & early
/// dependency tables) while ring-buffering the last 2000 death-site lines.
pub struct DualZoneProcessBuffer {
    head_lines: Vec<String>,
    tail_ring: VecDeque<String>,
    pub saw_lwjgl_ready: bool,
    pub saw_launchwrapper_fatal_marker: bool,
    pub crash_report_path_hint: Option<PathBuf>,
    pub hs_err_path_hint: Option<PathBuf>,
    expect_hs_err_next_line: bool,
}

impl Default for DualZoneProcessBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl DualZoneProcessBuffer {
    pub fn new() -> Self {
        Self {
            head_lines: Vec::with_capacity(HEAD_BOOT_LINES_CAP),
            tail_ring: VecDeque::with_capacity(TAIL_RING_LINES_CAP),
            saw_lwjgl_ready: false,
            saw_launchwrapper_fatal_marker: false,
            crash_report_path_hint: None,
            hs_err_path_hint: None,
            expect_hs_err_next_line: false,
        }
    }

    pub fn push_line(&mut self, line: String) {
        if !self.saw_lwjgl_ready {
            let lower = line.to_ascii_lowercase();
            if lower.contains("lwjgl version")
                || lower.contains("lwjgl openal")
                || lower.contains("backend library: lwjgl")
                || lower.contains("setting user:")
            {
                self.saw_lwjgl_ready = true;
            }
        }

        // Capture exact `#@!@# Game crashed! Crash report saved to: #@!@# <path>` hint
        if let Some(idx) = line.find("Crash report saved to:") {
            let tail = line[idx + "Crash report saved to:".len()..]
                .trim()
                .trim_start_matches("#@!@#")
                .trim();
            if !tail.is_empty() && !tail.starts_with("<") {
                self.crash_report_path_hint = Some(PathBuf::from(tail));
            }
        } else if let Some(idx) = line.find("This crash report has been saved to:") {
            let tail = line[idx + "This crash report has been saved to:".len()..].trim();
            if !tail.is_empty() {
                self.crash_report_path_hint = Some(PathBuf::from(tail));
            }
        }

        // Capture JVM `# An error report file with more information is saved as:\n# <path>`
        if self.expect_hs_err_next_line {
            self.expect_hs_err_next_line = false;
            let trimmed = line.trim().trim_start_matches('#').trim();
            if !trimmed.is_empty() {
                self.hs_err_path_hint = Some(PathBuf::from(trimmed));
            }
        } else if line.contains("An error report file with more information is saved as:") {
            self.expect_hs_err_next_line = true;
        }

        // Capture legacy 1.7.10~1.12.2 LaunchWrapper exit_code == 0 fake-normal crash markers
        if !self.saw_launchwrapper_fatal_marker
            && (line.contains("Crash report saved to")
                || line.contains("This crash report has been saved to:")
                || line.contains("Could not save crash report to")
                || line.contains("Unable to launch")
                || line.contains(
                    "An exception was thrown, the game will display an error screen and halt.",
                )
                || line.contains("A fatal error has been detected by the Java Runtime Environment"))
        {
            self.saw_launchwrapper_fatal_marker = true;
        }

        if self.head_lines.len() < HEAD_BOOT_LINES_CAP {
            self.head_lines.push(line);
        } else {
            if self.tail_ring.len() >= TAIL_RING_LINES_CAP {
                self.tail_ring.pop_front();
            }
            self.tail_ring.push_back(line);
        }
    }

    pub fn export_combined(&self) -> String {
        let mut out = String::with_capacity((self.head_lines.len() + self.tail_ring.len()) * 96);
        for l in &self.head_lines {
            out.push_str(l);
            out.push('\n');
        }
        if !self.tail_ring.is_empty() {
            out.push_str("... [MorphCraft RingBuffer Boundary] ...\n");
            for l in &self.tail_ring {
                out.push_str(l);
                out.push('\n');
            }
        }
        out
    }
}

/// Line-level hybrid `UTF-8 -> GB18030` lossless decoder immune to mixed UTF-8 Log4j & Windows CP936
/// C++ error lines (e.g. `error='页面文件太小，无法完成操作。'`) in the same log file!
pub fn decode_hybrid_utf8_gb18030(raw: &[u8]) -> String {
    if let Ok(valid_utf8) = std::str::from_utf8(raw) {
        return valid_utf8.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    for line_bytes in raw.split(|&b| b == b'\n') {
        let trimmed = line_bytes.strip_suffix(b"\r").unwrap_or(line_bytes);
        match std::str::from_utf8(trimmed) {
            Ok(s) => out.push_str(s),
            Err(_) => {
                let (cow, _) = encoding_rs::GB18030.decode_without_bom_handling(trimmed);
                out.push_str(&cow);
            }
        }
        out.push('\n');
    }
    out
}

/// Bounded dual-window log reader (`Head 512 KiB + Tail 2 MiB`) immune to 10+ GB infinite-loop logs.
pub fn read_log_bounded_safe(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let total_len = file.metadata()?.len();
    if total_len <= LOG_HEAD_BYTES_CAP + LOG_TAIL_BYTES_CAP {
        let mut buf = Vec::with_capacity(total_len as usize);
        file.read_to_end(&mut buf)?;
        return Ok(decode_hybrid_utf8_gb18030(&buf));
    }

    let mut head_buf = vec![0u8; LOG_HEAD_BYTES_CAP as usize];
    file.read_exact(&mut head_buf)?;
    if let Some(pos) = head_buf.iter().rposition(|&b| b == b'\n') {
        head_buf.truncate(pos + 1);
    }

    file.seek(SeekFrom::End(-(LOG_TAIL_BYTES_CAP as i64)))?;
    let mut tail_buf = Vec::with_capacity(LOG_TAIL_BYTES_CAP as usize);
    file.read_to_end(&mut tail_buf)?;
    let tail_slice = match tail_buf.iter().position(|&b| b == b'\n') {
        Some(pos) => &tail_buf[pos + 1..],
        None => &tail_buf[..],
    };

    let mut merged = decode_hybrid_utf8_gb18030(&head_buf);
    merged.push_str("\n... [MorphCraft Truncated Middle Log Loop] ...\n");
    merged.push_str(&decode_hybrid_utf8_gb18030(tail_slice));
    Ok(merged)
}

/// Anti-stale-report firewall: verifies `mtime >= process_start - 2s` (accommodating FAT32/exFAT 2s granularity).
pub fn is_fresh_from_current_run(path: &Path, process_start_wallclock: SystemTime) -> bool {
    let floor = process_start_wallclock
        .checked_sub(FAT_MTIME_TOLERANCE)
        .unwrap_or(process_start_wallclock);
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|mtime| mtime >= floor)
        .unwrap_or(false)
}

/// Locates `hs_err_pid{child_pid}.log` belonging strictly to the crashed child process.
/// Security firewall: rejects untrusted `stdout_hint` paths outside `game_dir` (except genuine
/// `hs_err_pid*.log` files inside `std::env::temp_dir()`).
pub fn locate_fresh_hs_err(
    game_dir: &Path,
    child_pid: u32,
    process_start: SystemTime,
    stdout_hint: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(hint) = stdout_hint {
        let candidate = if hint.is_absolute() {
            hint.to_path_buf()
        } else {
            game_dir.join(hint)
        };
        if let Ok(canon_cand) = dunce::canonicalize(&candidate)
            && fs::symlink_metadata(&candidate)
                .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
        {
            let in_game_dir =
                dunce::canonicalize(game_dir).is_ok_and(|cg| canon_cand.starts_with(&cg));
            let in_temp_hserr = dunce::canonicalize(std::env::temp_dir()).is_ok_and(|ct| {
                canon_cand.starts_with(&ct)
                    && canon_cand
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| {
                            let lower = n.to_ascii_lowercase();
                            lower.starts_with("hs_err_pid") && lower.ends_with(".log")
                        })
            });
            if (in_game_dir || in_temp_hserr)
                && is_fresh_from_current_run(&canon_cand, process_start)
            {
                return Some(canon_cand);
            }
        }
    }
    if child_pid > 0 {
        let exact_name = format!("hs_err_pid{child_pid}.log");
        for d in [game_dir.to_path_buf(), std::env::temp_dir()] {
            let candidate = d.join(&exact_name);
            if candidate.is_file() && is_fresh_from_current_run(&candidate, process_start) {
                return Some(candidate);
            }
        }
    }
    None
}

#[derive(Debug, Clone, Default)]
pub struct ForensicBundle {
    pub exit_code: i32,
    pub child_pid: u32,
    pub crashed_before_window_ready: bool,
    pub stdout_text: String,
    pub crash_report_text: Option<String>,
    pub latest_log_text: Option<String>,
    pub debug_log_text: Option<String>,
    pub hs_err_text: Option<String>,
    pub collected_sources: Vec<String>,
}

impl ForensicBundle {
    /// Combined corpus ordered by forensic priority for single-pass `RegexSet` prefiltering.
    pub fn combined_corpus(&self) -> String {
        let mut out = String::new();
        if let Some(cr) = &self.crash_report_text {
            out.push_str(cr);
            out.push('\n');
        }
        if let Some(hs) = &self.hs_err_text {
            out.push_str(hs);
            out.push('\n');
        }
        if !self.stdout_text.is_empty() {
            out.push_str(&self.stdout_text);
            out.push('\n');
        }
        if let Some(ll) = &self.latest_log_text {
            out.push_str(ll);
            out.push('\n');
        }
        if let Some(dl) = &self.debug_log_text {
            out.push_str(dl);
            out.push('\n');
        }
        out
    }
}

/// Collects all fresh forensic artifacts for a crashed process (or the latest on-disk logs when
/// `process_start` is `None` for manual user-triggered diagnosis).
pub fn collect_forensic_bundle(
    game_dir: &Path,
    exit_code: i32,
    child_pid: u32,
    process_start: Option<SystemTime>,
    live_buf: Option<&DualZoneProcessBuffer>,
) -> ForensicBundle {
    let mut bundle = ForensicBundle {
        exit_code,
        child_pid,
        crashed_before_window_ready: live_buf.map(|b| !b.saw_lwjgl_ready).unwrap_or(false),
        ..Default::default()
    };

    // P0: In-memory dual-zone process output
    if let Some(buf) = live_buf {
        let text = buf.export_combined();
        if !text.trim().is_empty() {
            bundle.stdout_text = text;
            bundle.collected_sources.push("stdout_ring".to_string());
        }
    }

    // P1: Structured `crash-reports/crash-*.txt`
    let cr_hint = live_buf.and_then(|b| b.crash_report_path_hint.as_deref());
    let fresh_cr = locate_crash_report(game_dir, process_start, cr_hint);
    if let Some(cr_path) = fresh_cr
        && let Ok(text) = read_log_bounded_safe(&cr_path)
    {
        if let Some(fname) = cr_path.file_name() {
            bundle
                .collected_sources
                .push(fname.to_string_lossy().into_owned());
        }
        bundle.crash_report_text = Some(text);
    }

    // P2: `logs/latest.log` and `logs/debug.log`
    let latest_path = game_dir.join("logs").join("latest.log");
    if latest_path.is_file()
        && process_start.is_none_or(|st| is_fresh_from_current_run(&latest_path, st))
        && let Ok(text) = read_log_bounded_safe(&latest_path)
    {
        bundle.latest_log_text = Some(text);
        bundle.collected_sources.push("logs/latest.log".to_string());
    }

    let debug_path = game_dir.join("logs").join("debug.log");
    if debug_path.is_file()
        && process_start.is_none_or(|st| is_fresh_from_current_run(&debug_path, st))
        && let Ok(text) = read_log_bounded_safe(&debug_path)
    {
        bundle.debug_log_text = Some(text);
        bundle.collected_sources.push("logs/debug.log".to_string());
    }

    // P3: JVM Native dump `hs_err_pid*.log`
    let hs_hint = live_buf.and_then(|b| b.hs_err_path_hint.as_deref());
    let hs_path = match process_start {
        Some(st) => locate_fresh_hs_err(game_dir, child_pid, st, hs_hint),
        None => find_newest_matching_file(game_dir, "hs_err_pid", ".log", None),
    };
    if let Some(p) = hs_path
        && let Ok(text) = read_log_bounded_safe(&p)
    {
        if let Some(fname) = p.file_name() {
            bundle
                .collected_sources
                .push(fname.to_string_lossy().into_owned());
        }
        bundle.hs_err_text = Some(text);
    }

    bundle
}

fn locate_crash_report(
    game_dir: &Path,
    process_start: Option<SystemTime>,
    hint: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(h) = hint {
        let candidate = if h.is_absolute() {
            h.to_path_buf()
        } else {
            game_dir.join(h)
        };
        // Security firewall: untrusted stdout/chat lines MUST NOT read arbitrary host files!
        if let (Ok(canon_game), Ok(canon_cand)) = (
            dunce::canonicalize(game_dir),
            dunce::canonicalize(&candidate),
        ) && canon_cand.starts_with(&canon_game)
            && fs::symlink_metadata(&candidate)
                .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
            && process_start.is_none_or(|st| is_fresh_from_current_run(&canon_cand, st))
        {
            return Some(canon_cand);
        }
    }
    let cr_dir = game_dir.join("crash-reports");
    find_newest_matching_file(&cr_dir, "crash-", ".txt", process_start)
}

fn find_newest_matching_file(
    dir: &Path,
    prefix: &str,
    suffix: &str,
    min_start: Option<SystemTime>,
) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with(prefix) || !name.ends_with(suffix) {
            continue;
        }
        if let Some(st) = min_start
            && !is_fresh_from_current_run(&p, st)
        {
            continue;
        }
        let mtime = fs::metadata(&p)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(bt, _)| mtime > *bt) {
            best = Some((mtime, p));
        }
    }
    best.map(|(_, p)| p)
}

pub fn format_exit_code_hex(code: i32) -> String {
    format!("0x{:08X}", code as u32)
}
