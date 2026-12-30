// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

static STACK_FRAME_PKG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^\s*at\s+(?:[A-Za-z0-9_$.]+/)?(?P<cls>[a-z][a-z0-9_]*(?:\.[a-z0-9_]+){1,4})\.[A-Z]",
    )
    .expect("valid stack frame package regex")
});

const IGNORED_PACKAGE_PREFIXES: &[&str] = &[
    "java.",
    "javax.",
    "sun.",
    "jdk.",
    "com.sun.",
    "net.minecraft.",
    "com.mojang.",
    "net.minecraftforge.",
    "net.neoforged.",
    "net.fabricmc.",
    "org.quiltmc.",
    "cpw.mods.",
    "org.lwjgl.",
    "org.spongepowered.",
    "io.netty.",
    "com.google.",
    "org.apache.",
    "org.slf4j.",
    "org.objectweb.",
    "it.unimi.",
    "com.electronwill.",
    "org.jetbrains.",
    "kotlin.",
    "scala.",
    "oshi.",
    "jna.",
    "com.sun.jna.",
];

#[derive(Debug, Clone)]
pub struct ExceptionChainNode {
    pub depth: usize,
    pub exception_class: String,
    pub message: String,
    pub raw_segment: String,
    pub is_generic_wrapper: bool,
}

/// Unwraps nested Java `Caused by:` exception chains so the deepest leaf root cause gets boosted
/// over outer reflection/wrapper shells (`InvocationTargetException`, `ReportedException`, etc.).
pub fn unwrap_java_exception_chain(stack_block: &str) -> Vec<ExceptionChainNode> {
    let mut nodes = Vec::new();
    for (depth, raw_part) in stack_block.split("\nCaused by: ").enumerate() {
        let first_line = raw_part.lines().next().unwrap_or("").trim();
        let cleaned = first_line
            .strip_prefix("Exception in thread \"main\" ")
            .or_else(|| first_line.strip_prefix("Exception in thread \"Render thread\" "))
            .unwrap_or(first_line);
        let (exc_cls, msg) = match cleaned.split_once(':') {
            Some((c, m)) => (c.trim().to_owned(), m.trim().to_owned()),
            None => (cleaned.to_owned(), String::new()),
        };
        let is_wrapper = matches!(
            exc_cls.as_str(),
            "java.lang.reflect.InvocationTargetException"
                | "java.util.concurrent.ExecutionException"
                | "java.io.UncheckedIOException"
                | "java.lang.RuntimeException"
                | "net.minecraft.util.ReportedException"
                | "net.minecraft.ReportedException"
                | "org.spongepowered.asm.mixin.transformer.throwables.MixinTransformerError"
                | "net.minecraftforge.fml.ModLoadingException"
                | "net.neoforged.fml.ModLoadingException"
        );
        nodes.push(ExceptionChainNode {
            depth,
            exception_class: exc_cls,
            message: msg,
            raw_segment: raw_part.to_owned(),
            is_generic_wrapper: is_wrapper,
        });
    }
    nodes
}

/// Confidence multiplier favoring deep root-cause leaves over shallow generic wrapper shells.
pub fn root_cause_depth_multiplier(node: &ExceptionChainNode, max_depth: usize) -> f32 {
    if node.is_generic_wrapper && max_depth > node.depth {
        0.35
    } else if node.depth == max_depth && max_depth > 0 {
        1.35
    } else {
        1.0 + (node.depth as f32 * 0.08).min(0.25)
    }
}

/// Extracts top non-vanilla/non-loader Java package namespaces from stack traces as fallback
/// suspect keywords when no specific known rule matched.
pub fn extract_fallback_suspect_packages(corpus: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut suspects = Vec::new();

    for caps in STACK_FRAME_PKG_RE.captures_iter(corpus) {
        let Some(pkg_m) = caps.name("cls") else {
            continue;
        };
        let pkg = pkg_m.as_str();
        let with_dot = format!("{pkg}.");
        if IGNORED_PACKAGE_PREFIXES
            .iter()
            .any(|ignored| with_dot.starts_with(ignored))
        {
            continue;
        }
        // Take the most identifying 2-3 package segments (e.g. `com.simibubi.create` -> `create`)
        let segs: Vec<&str> = pkg.split('.').collect();
        let keyword = segs
            .get(2)
            .or_else(|| segs.get(1))
            .copied()
            .unwrap_or(pkg)
            .to_string();
        if keyword.len() >= 3
            && !matches!(
                keyword.as_str(),
                "mod" | "mods" | "common" | "client" | "core" | "util" | "api" | "impl" | "mixin"
            )
            && seen.insert(keyword.clone())
        {
            suspects.push(keyword);
            if suspects.len() >= 8 {
                break;
            }
        }
    }
    suspects
}
