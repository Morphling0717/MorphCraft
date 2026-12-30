// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::sync::LazyLock;

use regex::Regex;

static PROBLEMATIC_FRAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#\s*C\s+\[(?P<dll>[A-Za-z0-9_.-]+\.(?:dll|so|dylib))(?:\+0x[0-9a-fA-F]+)?\]")
        .expect("valid hs_err problematic frame regex")
});

static HS_ERR_MEMORY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"Memory:\s*\d+k page,\s*physical\s+(?P<phys_tot>\d+)k\((?P<phys_free>\d+)k free\),\s*swap\s+(?P<swap_tot>\d+)k\((?P<swap_free>\d+)k free\)",
    )
    .expect("valid hs_err memory regex")
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeDllKind {
    IntelIgpu,
    AmdGpu,
    NvidiaGpu,
    OverlayHook,
    Other,
}

#[derive(Debug, Clone, Default)]
pub struct HsErrFindings {
    pub problematic_dll: Option<String>,
    pub dll_kind: Option<NativeDllKind>,
    pub phys_free_mb: Option<u32>,
    pub swap_free_mb: Option<u32>,
    pub is_pagefile_or_native_oom: bool,
    pub evidence: Option<String>,
}

pub fn parse_hs_err_findings(corpus: &str) -> HsErrFindings {
    let mut out = HsErrFindings::default();

    if let Some(caps) = PROBLEMATIC_FRAME_RE.captures(corpus) {
        let dll = caps["dll"].to_string();
        let lower = dll.to_ascii_lowercase();
        let kind = if lower.starts_with("ig")
            && (lower.contains("icd") || lower.contains("ogl") || lower.starts_with("igxe"))
        {
            NativeDllKind::IntelIgpu
        } else if matches!(
            lower.as_str(),
            "atio6axx.dll" | "atig6pxx.dll" | "amdvlk64.dll" | "amdxc64.dll"
        ) {
            NativeDllKind::AmdGpu
        } else if lower == "nvoglv64.dll" || lower == "nvoglv32.dll" || lower == "nvwgf2umx.dll" {
            NativeDllKind::NvidiaGpu
        } else if matches!(
            lower.as_str(),
            "rtsshooks64.dll"
                | "rtsshooks.dll"
                | "discordhook64.dll"
                | "aswhook.dll"
                | "gameoverlayrenderer64.dll"
        ) {
            NativeDllKind::OverlayHook
        } else {
            NativeDllKind::Other
        };
        out.problematic_dll = Some(dll);
        out.dll_kind = Some(kind);
        out.evidence = Some(caps[0].to_string());
    }

    if let Some(caps) = HS_ERR_MEMORY_RE.captures(corpus) {
        out.phys_free_mb = caps["phys_free"]
            .parse::<u64>()
            .ok()
            .map(|k| (k / 1024) as u32);
        out.swap_free_mb = caps["swap_free"]
            .parse::<u64>()
            .ok()
            .map(|k| (k / 1024) as u32);
    }

    if corpus.contains("There is insufficient memory for the Java Runtime Environment to continue")
        || corpus.contains("Native memory allocation (malloc) failed")
        || corpus.contains("Native memory allocation (mmap) failed")
        || corpus.contains("DOS error/errno=1455")
        || corpus.contains("页面文件太小")
        || corpus.contains("paging file is too small")
        || corpus.contains("Out of Memory Error (os_windows.cpp")
        || corpus.contains("Out of Memory Error (os_linux.cpp")
    {
        out.is_pagefile_or_native_oom = true;
    }

    out
}
