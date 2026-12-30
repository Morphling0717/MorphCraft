use std::collections::HashMap;

use super::IssueBuildContext;
use crate::crash_analyzer::fs_probes::{
    extract_sortable_mod_version, find_optifine_mod_paths, find_wrong_loader_mods_in_db,
    modern_shader_stack_for_loader, scan_extracted_mod_dirs, scan_non_ascii_jpms_mod_filenames,
};
use crate::crash_analyzer::mixin_locator::MixinCulpritLocator;
use crate::crash_analyzer::types::{
    CrashDomain, DiagnosedIssue, FixAction, MissingModRequirement, SuspectModFile,
};

pub(super) async fn try_build_mod_or_mixin_issue(
    rule_id: &str,
    domain: CrashDomain,
    confidence: u8,
    snippet: &str,
    caps: Option<&regex::Captures<'_>>,
    ctx: &IssueBuildContext<'_>,
) -> Option<DiagnosedIssue> {
    match rule_id {
        "B1_FORGE_NEOFORGE_MISSING_DEPS" => {
            if !ctx.forge.missing_mods.is_empty() {
                let names: Vec<String> = ctx
                    .forge
                    .missing_mods
                    .iter()
                    .map(|m| format!("{} ({})", m.display_name, m.version_range_expr))
                    .collect();
                Some(DiagnosedIssue {
                    rule_id: rule_id.to_string(),
                    domain,
                    confidence,
                    title_zh: format!("缺少 {} 个前置 Mod", ctx.forge.missing_mods.len()),
                    explanation_zh: format!("缺少以下前置 Mod：{}。", names.join("、")),
                    evidence_snippet: ctx.forge.evidence_lines.join("\n"),
                    primary_button_label: Some("安装缺失前置并重启".to_string()),
                    primary_fix: Some(FixAction::InstallMissingDependencies {
                        requirements: ctx.forge.missing_mods.clone(),
                        auto_relaunch: true,
                    }),
                    alternative_fixes: Vec::new(),
                })
            } else if let Some((uid, range)) = &ctx.forge.requires_loader_upgrade {
                Some(DiagnosedIssue {
                    rule_id: rule_id.to_string(),
                    domain,
                    confidence,
                    title_zh: format!("加载器版本过低（需要 {range}）"),
                    explanation_zh: format!("有 Mod 需要更高版本的加载器 `{uid}`（{range}）。"),
                    evidence_snippet: ctx.forge.evidence_lines.join("\n"),
                    primary_button_label: Some("更新加载器并重启".to_string()),
                    primary_fix: Some(FixAction::UpgradeLoaderVersion {
                        loader_uid: uid.clone(),
                        recommended_min_version: None,
                        auto_relaunch: true,
                    }),
                    alternative_fixes: Vec::new(),
                })
            } else {
                None
            }
        }
        "B2_FABRIC_QUILT_MOD_RESOLUTION" => {
            if !ctx.fabric.missing_mods.is_empty() {
                let names: Vec<String> = ctx
                    .fabric
                    .missing_mods
                    .iter()
                    .map(|m| m.display_name.clone())
                    .collect();
                Some(DiagnosedIssue {
                    rule_id: rule_id.to_string(),
                    domain,
                    confidence,
                    title_zh: format!("缺少前置 Mod：{}", names.join("、")),
                    explanation_zh: format!("当前版本缺少以下前置 Mod：{}。", names.join("、")),
                    evidence_snippet: ctx.fabric.evidence_lines.join("\n"),
                    primary_button_label: Some("安装缺失前置并重启".to_string()),
                    primary_fix: Some(FixAction::InstallMissingDependencies {
                        requirements: ctx.fabric.missing_mods.clone(),
                        auto_relaunch: true,
                    }),
                    alternative_fixes: Vec::new(),
                })
            } else if let Some((uid, range)) = &ctx.fabric.requires_loader_upgrade {
                Some(DiagnosedIssue {
                    rule_id: rule_id.to_string(),
                    domain,
                    confidence,
                    title_zh: format!("加载器版本过低（需要 {range}）"),
                    explanation_zh: "有 Mod 需要更新版本的加载器。".to_string(),
                    evidence_snippet: ctx.fabric.evidence_lines.join("\n"),
                    primary_button_label: Some("更新加载器并重启".to_string()),
                    primary_fix: Some(FixAction::UpgradeLoaderVersion {
                        loader_uid: uid.clone(),
                        recommended_min_version: None,
                        auto_relaunch: true,
                    }),
                    alternative_fixes: Vec::new(),
                })
            } else if !ctx.fabric.incompatible_mc_mods.is_empty() {
                let bad_ids: Vec<String> = ctx
                    .fabric
                    .incompatible_mc_mods
                    .iter()
                    .map(|(id, _)| id.clone())
                    .collect();
                let suspects = MixinCulpritLocator::resolve_to_instance_jars(
                    ctx.db,
                    &ctx.instance.id,
                    ctx.game_dir,
                    &bad_ids,
                    &[],
                )
                .await;
                Some(DiagnosedIssue {
                    rule_id: rule_id.to_string(),
                    domain,
                    confidence,
                    title_zh: format!("存在不兼容 MC {} 的 Mod", ctx.instance.mc_version),
                    explanation_zh: format!(
                        "Mod {} 不支持当前游戏版本 MC {}。",
                        bad_ids.join("、"),
                        ctx.instance.mc_version
                    ),
                    evidence_snippet: ctx.fabric.evidence_lines.join("\n"),
                    primary_button_label: (!suspects.is_empty())
                        .then(|| "禁用不兼容 Mod 并重启".to_string()),
                    primary_fix: (!suspects.is_empty()).then_some(FixAction::DisableSuspectMods {
                        targets: suspects,
                        create_snapshot_first: true,
                        auto_relaunch: true,
                    }),
                    alternative_fixes: Vec::new(),
                })
            } else {
                None
            }
        }
        "B3_DUPLICATE_MODS_INSTALLED" => {
            let mut targets_to_disable: Vec<SuspectModFile> = Vec::new();
            let mut summary_parts = Vec::new();
            let installed_rows = ctx
                .db
                .list_instance_files_with_blobs(&ctx.instance.id, Some("mods"))
                .await
                .unwrap_or_default();

            for cluster in &ctx.forge.duplicate_clusters {
                summary_parts.push(format!(
                    "`{}` ({})",
                    cluster.mod_id,
                    cluster.files.join(" / ")
                ));
                let mut matched: Vec<(String, SuspectModFile)> = cluster
                    .files
                    .iter()
                    .filter_map(|fname| {
                        let rel = format!("mods/{fname}");
                        let found = installed_rows.iter().find(|r| {
                            r.file.enabled
                                && (r.file.relative_path.eq_ignore_ascii_case(&rel)
                                    || r.file
                                        .relative_path
                                        .rsplit('/')
                                        .next()
                                        .is_some_and(|b| b.eq_ignore_ascii_case(fname)))
                        });
                        if let Some(row) = found {
                            let ver_key = extract_sortable_mod_version(
                                &row.file.relative_path,
                                row.blob.mod_version.as_deref(),
                            );
                            Some((
                                ver_key,
                                SuspectModFile {
                                    relative_path: row.file.relative_path.clone(),
                                    mod_id: Some(cluster.mod_id.clone()),
                                    mod_name: row.blob.mod_name.clone(),
                                    origin: row.file.origin.clone(),
                                    matched_via: format!("duplicate_mod_id: {}", cluster.mod_id),
                                },
                            ))
                        } else if ctx.game_dir.join("mods").join(fname).is_file() {
                            let ver_key = extract_sortable_mod_version(&rel, None);
                            Some((
                                ver_key,
                                SuspectModFile {
                                    relative_path: rel,
                                    mod_id: Some(cluster.mod_id.clone()),
                                    mod_name: Some(fname.clone()),
                                    origin: "user".to_string(),
                                    matched_via: format!("duplicate_mod_id: {}", cluster.mod_id),
                                },
                            ))
                        } else {
                            None
                        }
                    })
                    .collect();

                if matched.len() >= 2 {
                    matched.sort_by(|(va, a), (vb, b)| {
                        core_installer::compare_versions(va, vb)
                            .then_with(|| a.relative_path.cmp(&b.relative_path))
                    });
                    matched.pop();
                    targets_to_disable.extend(matched.into_iter().map(|(_, s)| s));
                }
            }

            if targets_to_disable.is_empty() {
                let mut by_id: HashMap<String, Vec<(String, SuspectModFile)>> = HashMap::new();
                for row in &installed_rows {
                    if row.file.enabled
                        && let Some(mid) = row.blob.mod_id.as_deref()
                    {
                        let ver_key = extract_sortable_mod_version(
                            &row.file.relative_path,
                            row.blob.mod_version.as_deref(),
                        );
                        by_id.entry(mid.to_ascii_lowercase()).or_default().push((
                            ver_key,
                            SuspectModFile {
                                relative_path: row.file.relative_path.clone(),
                                mod_id: Some(mid.to_string()),
                                mod_name: row.blob.mod_name.clone(),
                                origin: row.file.origin.clone(),
                                matched_via: format!("db_duplicate_mod_id: {mid}"),
                            },
                        ));
                    }
                }
                for (mid, mut list) in by_id {
                    if list.len() >= 2 {
                        summary_parts.push(format!("`{mid}` ({} 份)", list.len()));
                        list.sort_by(|(va, a), (vb, b)| {
                            core_installer::compare_versions(va, vb)
                                .then_with(|| a.relative_path.cmp(&b.relative_path))
                        });
                        list.pop();
                        targets_to_disable.extend(list.into_iter().map(|(_, s)| s));
                    }
                }
            }

            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: "重复安装了同一 Mod 的多个版本".to_string(),
                explanation_zh: format!(
                    "mods 文件夹中存在重复的 Mod：{}。建议保留最新版本，禁用旧版本。",
                    if summary_parts.is_empty() {
                        "请检查 mods 文件夹".to_string()
                    } else {
                        summary_parts.join("；")
                    }
                ),
                evidence_snippet: if ctx.forge.evidence_lines.is_empty() {
                    snippet.to_string()
                } else {
                    ctx.forge.evidence_lines.join("\n")
                },
                primary_button_label: (!targets_to_disable.is_empty())
                    .then(|| format!("禁用 {} 个重复 Mod 并重启", targets_to_disable.len())),
                primary_fix: (!targets_to_disable.is_empty()).then_some(
                    FixAction::DisableSuspectMods {
                        targets: targets_to_disable,
                        create_snapshot_first: true,
                        auto_relaunch: true,
                    },
                ),
                alternative_fixes: Vec::new(),
            })
        }
        "B4_WRONG_LOADER_OR_BROKEN_TOML" | "B5_DEDICATED_SERVER_MOD_ON_CLIENT" => {
            let is_server_only = rule_id == "B5_DEDICATED_SERVER_MOD_ON_CLIENT";
            let suspects = if !is_server_only {
                find_wrong_loader_mods_in_db(ctx.db, ctx.instance).await
            } else {
                Vec::new()
            };
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: if is_server_only {
                    "安装了服务端专用 Mod".to_string()
                } else {
                    format!(
                        "存在与当前 {} 加载器不匹配的 Mod",
                        ctx.instance.primary_loader
                    )
                },
                explanation_zh: if is_server_only {
                    "该 Mod 仅用于服务端，无法在客户端运行。".to_string()
                } else {
                    format!(
                        "mods 文件夹中存在不适用于 {} 的 Mod 文件。",
                        ctx.instance.primary_loader
                    )
                },
                evidence_snippet: snippet.to_string(),
                primary_button_label: (!suspects.is_empty())
                    .then(|| format!("禁用 {} 个不兼容 Mod 并重启", suspects.len())),
                primary_fix: (!suspects.is_empty()).then_some(FixAction::DisableSuspectMods {
                    targets: suspects,
                    create_snapshot_first: true,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "B6_OPTIFINE_DEATH_ENEMY_MATRIX" => {
            let opti_paths = find_optifine_mod_paths(ctx.db, ctx.instance, ctx.game_dir).await;
            let modern_stack = modern_shader_stack_for_loader(&ctx.instance.primary_loader);
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: "OptiFine 与当前加载器或其他优化 Mod 冲突".to_string(),
                explanation_zh: format!(
                    "OptiFine 与 NeoForge 以及 Sodium / Embeddium / Iris / Oculus 冲突，建议改用 {}（光影包文件会保留）。",
                    modern_stack.join(" + ")
                ),
                evidence_snippet: snippet.to_string(),
                primary_button_label: Some(format!("替换为 {} 并重启", modern_stack.join(" + "))),
                primary_fix: Some(FixAction::ReplaceOptiFineWithModernShaderStack {
                    optifine_paths_to_disable: opti_paths,
                    install_mods: modern_stack,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "B7_EXTRACTED_MOD_DIRECTORY_TRAP" => {
            let bad_dirs = scan_extracted_mod_dirs(ctx.game_dir);
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: "mods 文件夹内存在被解压的 Mod 文件夹".to_string(),
                explanation_zh: "Mod 需保持 .jar 文件格式放入 mods 文件夹，不能解压。".to_string(),
                evidence_snippet: snippet.to_string(),
                primary_button_label: (!bad_dirs.is_empty())
                    .then(|| format!("移出 {} 个误解压文件夹并重启", bad_dirs.len())),
                primary_fix: (!bad_dirs.is_empty()).then_some(
                    FixAction::CleanExtractedModDirectories {
                        offending_rel_dirs: bad_dirs,
                        auto_relaunch: true,
                    },
                ),
                alternative_fixes: Vec::new(),
            })
        }
        "B8_NON_ASCII_MOD_FILENAME_JPMS_BUG" => {
            let renames =
                scan_non_ascii_jpms_mod_filenames(ctx.db, ctx.instance, ctx.game_dir).await;
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: "纯中文 Mod 文件名导致加载失败".to_string(),
                explanation_zh:
                    "部分 Forge 版本不支持纯中文 Mod 文件名，重命名为含英文名称即可解决。"
                        .to_string(),
                evidence_snippet: snippet.to_string(),
                primary_button_label: (!renames.is_empty())
                    .then(|| format!("重命名 {} 个中文 Mod 并重启", renames.len())),
                primary_fix: (!renames.is_empty()).then_some(
                    FixAction::NormalizeNonAsciiModFilenames {
                        rename_pairs: renames,
                        auto_relaunch: true,
                    },
                ),
                alternative_fixes: Vec::new(),
            })
        }
        "B9_EXCEEDED_BLOCK_ITEM_ID_LIMIT" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "1.12.2 方块 ID 数量超出上限 (4096)".to_string(),
            explanation_zh: "安装了过多 Mod 导致方块 ID 不足，需要安装 ID 扩容 Mod（如 REID）。"
                .to_string(),
            evidence_snippet: snippet.to_string(),
            primary_button_label: Some("安装 REID 并重启".to_string()),
            primary_fix: Some(FixAction::InstallMissingDependencies {
                requirements: vec![MissingModRequirement {
                    mod_id: "reid".to_string(),
                    display_name: "Roughly Enough IDs (REID)".to_string(),
                    version_range_expr: "*".to_string(),
                    requested_by_mod: None,
                }],
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        "C1_MIXIN_EXPLICIT_MOD_ID_FAILED"
        | "C2_MIXIN_CONFIG_JSON_REVERSE_TRACE"
        | "C4_MIXIN_DUAL_MOD_OVERWRITE_COLLISION" => {
            let mut mod_ids = Vec::new();
            let mut mixin_jsons = Vec::new();
            if let Some(c) = caps {
                for key in ["mod_id", "mod_id2", "mod_id3", "mod_id4"] {
                    if let Some(m) = c.name(key) {
                        mod_ids.push(m.as_str().to_string());
                    }
                }
                for key in ["mixin_cfg", "mixin_cfg_c1", "mixin_cfg2", "cfg_a", "cfg_b"] {
                    if let Some(m) = c.name(key) {
                        mixin_jsons.push(m.as_str().to_string());
                    }
                }
            }
            let suspects = MixinCulpritLocator::resolve_to_instance_jars(
                ctx.db,
                &ctx.instance.id,
                ctx.game_dir,
                &mod_ids,
                &mixin_jsons,
            )
            .await;

            let title = if let Some(first) = suspects.first() {
                format!(
                    "Mod 冲突：{}",
                    first.mod_name.as_deref().unwrap_or(&first.relative_path)
                )
            } else {
                "Mod 冲突（Mixin 加载失败）".to_string()
            };
            let explanation = if !suspects.is_empty() {
                let list: Vec<String> = suspects
                    .iter()
                    .map(|s| {
                        format!(
                            "`{}`（{}）",
                            s.relative_path,
                            if s.origin == "user" {
                                "手动添加"
                            } else {
                                "整合包自带"
                            }
                        )
                    })
                    .collect();
                format!(
                    "可能导致崩溃的 Mod：{}。通常与当前游戏版本或其他 Mod 冲突。",
                    list.join("、")
                )
            } else {
                "某个 Mod 在加载时发生冲突，建议排查最近添加的 Mod 或恢复之前的备份。".to_string()
            };

            let disable_targets =
                if rule_id == "C4_MIXIN_DUAL_MOD_OVERWRITE_COLLISION" && suspects.len() >= 2 {
                    vec![suspects[0].clone()]
                } else {
                    suspects
                };

            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: title,
                explanation_zh: explanation,
                evidence_snippet: snippet.to_string(),
                primary_button_label: (!disable_targets.is_empty())
                    .then(|| format!("禁用 `{}` 并重启", disable_targets[0].relative_path)),
                primary_fix: (!disable_targets.is_empty()).then_some(
                    FixAction::DisableSuspectMods {
                        targets: disable_targets,
                        create_snapshot_first: true,
                        auto_relaunch: true,
                    },
                ),
                alternative_fixes: Vec::new(),
            })
        }
        "C3_MISSING_MIXINBOOTSTRAP_OR_EXTRAS" => {
            let is_extras = caps.and_then(|c| c.name("extras")).is_some();
            let req = if is_extras {
                MissingModRequirement {
                    mod_id: "mixinextras".to_string(),
                    display_name: "MixinExtras".to_string(),
                    version_range_expr: "*".to_string(),
                    requested_by_mod: None,
                }
            } else {
                MissingModRequirement {
                    mod_id: "mixinbooter".to_string(),
                    display_name: "MixinBooter".to_string(),
                    version_range_expr: "*".to_string(),
                    requested_by_mod: None,
                }
            };
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: format!("缺少前置库：{}", req.display_name),
                explanation_zh: format!("当前 Mod 需要前置库 {}。", req.display_name),
                evidence_snippet: snippet.to_string(),
                primary_button_label: Some(format!("安装 {} 并重启", req.display_name)),
                primary_fix: Some(FixAction::InstallMissingDependencies {
                    requirements: vec![req],
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        _ => None,
    }
}
