// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors
// Knowledge base derived from PCLHelp (CC0-1.0) & HMCL CrashReportAnalyzer (GPL-3.0-or-later)

pub mod collector;
pub mod fixer;
pub mod fs_probes;
mod issue_builders;
pub mod mixin_locator;
pub mod parsers;
pub mod rules;
pub mod stacktrace;
pub mod types;

pub use fs_probes::{has_gzip_magic, has_valid_gzip_stream};

use std::path::Path;

use core_db::{Database, InstanceRow};
use core_types::{SafeJsUint, unix_timestamp_ms};

use crate::crash_analyzer::collector::{ForensicBundle, format_exit_code_hex};
use crate::crash_analyzer::fs_probes::{detect_optifine_coexistence_conflict, trim_snippet};
use crate::crash_analyzer::issue_builders::{
    IssueBuildContext, build_diagnosed_issue_for_rule, diagnose_exit_code_hardware_prior,
};
use crate::crash_analyzer::parsers::fabric_tree::parse_fabric_resolution;
use crate::crash_analyzer::parsers::forge_loader::parse_forge_loader_findings;
use crate::crash_analyzer::parsers::hs_err::parse_hs_err_findings;
use crate::crash_analyzer::rules::{CRASH_RULE_BANK, deduplicate_and_suppress_cascades};
use crate::crash_analyzer::stacktrace::{
    extract_fallback_suspect_packages, root_cause_depth_multiplier, unwrap_java_exception_chain,
};
use crate::crash_analyzer::types::{
    AlternativeFixOption, CrashDiagnosisReport, CrashDomain, DiagnosedIssue, FixAction,
};
use crate::log_engine::redactor::{RedactionContext, redact_log_five_layers};

pub struct CrashAnalyzerEngine;

impl CrashAnalyzerEngine {
    pub async fn diagnose(
        db: &Database,
        instance: &InstanceRow,
        game_dir: &Path,
        javaw_path_used: Option<&str>,
        current_xmx_mb: Option<u32>,
        bundle: &ForensicBundle,
    ) -> CrashDiagnosisReport {
        Self::diagnose_with_tokens(
            db,
            instance,
            game_dir,
            javaw_path_used,
            current_xmx_mb,
            bundle,
            Vec::new(),
        )
        .await
    }

    /// Runs the full 5-source forensic diagnosis pipeline (`< 15 ms` local offline analysis):
    /// matches rules and extracts config/path evidence on `raw_corpus` FIRST (so `!` inside a
    /// Windows username is never prematurely erased by `<USER>` before rule `G2` or config path
    /// extractors run), then applies 5-layer privacy redaction to all outgoing text snippets.
    pub async fn diagnose_with_tokens(
        db: &Database,
        instance: &InstanceRow,
        game_dir: &Path,
        javaw_path_used: Option<&str>,
        current_xmx_mb: Option<u32>,
        bundle: &ForensicBundle,
        active_tokens: Vec<String>,
    ) -> CrashDiagnosisReport {
        let raw_corpus = bundle.combined_corpus();
        let red_ctx = RedactionContext::from_host_env(active_tokens);

        let exception_nodes = unwrap_java_exception_chain(&raw_corpus);
        let max_depth = exception_nodes.iter().map(|n| n.depth).max().unwrap_or(0);

        let fabric_findings = parse_fabric_resolution(&raw_corpus);
        let forge_findings = parse_forge_loader_findings(&raw_corpus);
        let hs_err_findings = parse_hs_err_findings(&raw_corpus);

        let latest_snapshot = db
            .list_instance_snapshots(&instance.id)
            .await
            .ok()
            .and_then(|list| list.into_iter().next());

        let build_ctx = IssueBuildContext {
            db,
            instance,
            game_dir,
            javaw_path_used,
            current_xmx_mb,
            corpus: &raw_corpus,
            fabric: &fabric_findings,
            forge: &forge_findings,
            hs_err: &hs_err_findings,
        };

        let mut issues: Vec<DiagnosedIssue> = Vec::new();
        let matched_indices: Vec<usize> = CRASH_RULE_BANK
            .prefilter_set
            .matches(&raw_corpus)
            .into_iter()
            .collect();

        for idx in matched_indices {
            let entry = &CRASH_RULE_BANK.entries[idx];
            let caps = entry.extractor.captures(&raw_corpus);
            let snippet = caps
                .as_ref()
                .map(|c| trim_snippet(&c[0]))
                .unwrap_or_default();

            let mut confidence = entry.base_confidence;
            if let Some(c) = caps.as_ref()
                && let Some(m) = c.get(0)
            {
                let match_str = m.as_str();
                if let Some(node) = exception_nodes
                    .iter()
                    .rev()
                    .find(|n| n.raw_segment.contains(match_str))
                {
                    let mult = root_cause_depth_multiplier(node, max_depth);
                    confidence = ((confidence as f32 * mult).round() as i32).clamp(40, 99) as u8;
                }
            }

            if let Some(mut issue) = build_diagnosed_issue_for_rule(
                entry.id,
                entry.domain,
                confidence,
                snippet,
                caps.as_ref(),
                &build_ctx,
            )
            .await
            {
                if matches!(
                    issue.domain,
                    CrashDomain::ModDependency
                        | CrashDomain::MixinBytecode
                        | CrashDomain::ConfigAndWorldData
                ) && let Some(snap) = latest_snapshot.as_ref()
                {
                    issue.alternative_fixes.push(AlternativeFixOption {
                        label: format!("恢复备份「{}」", snap.snapshot.trigger_reason),
                        action: FixAction::RollbackToLastSnapshot {
                            snapshot_id: snap.snapshot.id.clone(),
                            snapshot_reason: snap.snapshot.trigger_reason.clone(),
                            auto_relaunch: true,
                        },
                    });
                }
                issues.push(issue);
            }
        }

        if !issues
            .iter()
            .any(|i| i.rule_id == "B6_OPTIFINE_DEATH_ENEMY_MATRIX")
            && let Some(opti_issue) = detect_optifine_coexistence_conflict(db, instance).await
        {
            issues.push(opti_issue);
        }

        if (issues.is_empty()
            || matches!(
                bundle.exit_code,
                -1073740791 | -805306369 | -1073741515 | -1073741701 | 137
            ))
            && let Some(prior_issue) = diagnose_exit_code_hardware_prior(
                bundle.exit_code,
                instance,
                current_xmx_mb,
                &hs_err_findings,
            )
        {
            issues.push(prior_issue);
        }

        let mut issues = deduplicate_and_suppress_cascades(issues);
        for issue in &mut issues {
            issue.title_zh = redact_log_five_layers(&issue.title_zh, &red_ctx).sanitized_text;
            issue.explanation_zh =
                redact_log_five_layers(&issue.explanation_zh, &red_ctx).sanitized_text;
            issue.evidence_snippet =
                redact_log_five_layers(&issue.evidence_snippet, &red_ctx).sanitized_text;
        }

        let fallback_suspect_keywords = if issues.is_empty() {
            let redacted_corpus = redact_log_five_layers(&raw_corpus, &red_ctx).sanitized_text;
            extract_fallback_suspect_packages(&redacted_corpus)
        } else {
            Vec::new()
        };

        CrashDiagnosisReport {
            instance_id: instance.id.clone(),
            instance_name: instance.name.clone(),
            exit_code: bundle.exit_code,
            exit_code_hex: format_exit_code_hex(bundle.exit_code),
            diagnosed_at_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
            crashed_before_window_ready: bundle.crashed_before_window_ready,
            issues,
            fallback_suspect_keywords,
            collected_sources: bundle.collected_sources.clone(),
        }
    }
}
