mod apply;

use std::path::Path;

use core_db::Database;
use core_types::{AppError, AppResult, ResolvedAppPaths, SafeJsUint, unix_timestamp_ms};
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::{info, warn};

use crate::sync::ContentDomain;

pub use apply::{BatchAddBlobSpec, apply_add_blob_with_state_now, apply_add_blobs_batch_now};
pub(crate) use apply::{
    apply_add_blob_now, apply_decouple_now, apply_remove_file_now, apply_set_enabled_now,
};

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum PendingMutation {
    AddBlob {
        domain: ContentDomain,
        file_name: String,
        blob_sha256: String,
        force_copy: bool,
        origin: String,
    },
    SetEnabled {
        relative_path: String,
        enabled: bool,
    },
    RemoveFile {
        relative_path: String,
    },
    DecoupleToCopy {
        relative_path: String,
    },
}

fn short_file_name(relative_path: &str) -> &str {
    relative_path
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(relative_path)
}

impl PendingMutation {
    pub fn target_relative_path(&self) -> String {
        match self {
            Self::AddBlob {
                domain, file_name, ..
            } => format!("{}/{file_name}", domain.as_dir_name()),
            Self::SetEnabled { relative_path, .. }
            | Self::RemoveFile { relative_path }
            | Self::DecoupleToCopy { relative_path } => relative_path.clone(),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::AddBlob { file_name, .. } => format!("安装 {file_name}"),
            Self::SetEnabled {
                relative_path,
                enabled,
            } => format!(
                "{} {}",
                if *enabled { "启用" } else { "禁用" },
                short_file_name(relative_path)
            ),
            Self::RemoveFile { relative_path } => {
                format!("删除 {}", short_file_name(relative_path))
            }
            Self::DecoupleToCopy { relative_path } => {
                format!("转为独立文件 {}", short_file_name(relative_path))
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingMutationDto {
    pub id: SafeJsUint,
    pub summary: String,
    pub mutation: PendingMutation,
    pub created_at_ms: SafeJsUint,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MutationResultDto {
    pub applied_immediately: bool,
    pub queued_for_exit: bool,
    pub message: String,
}

/// Lists all currently queued running-game mutations for `instance_id`.
pub async fn list_pending_mutation_dtos(
    db: &Database,
    instance_id: &str,
) -> AppResult<Vec<PendingMutationDto>> {
    let rows = db.list_pending_mutations(instance_id).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        if let Ok(mutation) = serde_json::from_str::<PendingMutation>(&row.mutation_json) {
            out.push(PendingMutationDto {
                id: SafeJsUint::new_saturating(row.id.max(0) as u64),
                summary: mutation.describe(),
                mutation,
                created_at_ms: SafeJsUint::new_saturating(row.created_at.max(0) as u64),
            });
        }
    }
    Ok(out)
}

/// Enqueues a single deferred mutation into `pending_instance_mutations` with idempotent
/// same-path coalescing so contradictory rapid clicks never pile up duplicate operations.
pub async fn enqueue_mutation(
    db: &Database,
    instance_id: &str,
    mutation: &PendingMutation,
) -> AppResult<i64> {
    let target_rel = mutation.target_relative_path();
    let target_lower = target_rel.to_ascii_lowercase();
    let existing = db.list_pending_mutations(instance_id).await?;
    let mut had_pending_add = false;
    let mut delete_ids = Vec::new();

    for row in existing {
        let Ok(prev) = serde_json::from_str::<PendingMutation>(&row.mutation_json) else {
            continue;
        };
        if prev.target_relative_path().to_ascii_lowercase() != target_lower {
            continue;
        }
        match (mutation, &prev) {
            (PendingMutation::RemoveFile { .. }, PendingMutation::AddBlob { .. }) => {
                had_pending_add = true;
                delete_ids.push(row.id);
            }
            (PendingMutation::RemoveFile { .. }, _) => {
                delete_ids.push(row.id);
            }
            (PendingMutation::SetEnabled { .. }, PendingMutation::SetEnabled { .. }) => {
                delete_ids.push(row.id);
            }
            (PendingMutation::SetEnabled { .. }, PendingMutation::AddBlob { .. }) => {
                had_pending_add = true;
            }
            (PendingMutation::AddBlob { .. }, _) => {
                delete_ids.push(row.id);
            }
            (PendingMutation::DecoupleToCopy { .. }, PendingMutation::DecoupleToCopy { .. }) => {
                delete_ids.push(row.id);
            }
            _ => {}
        }
    }

    let now = unix_timestamp_ms() as i64;
    if matches!(mutation, PendingMutation::RemoveFile { .. })
        && had_pending_add
        && db
            .get_instance_file(instance_id, &target_rel)
            .await?
            .is_none()
    {
        return db
            .apply_coalesced_pending_mutation(instance_id, &delete_ids, None, now)
            .await;
    }
    if let PendingMutation::SetEnabled {
        relative_path,
        enabled,
    } = mutation
        && !had_pending_add
        && let Some(disk_row) = db.get_instance_file(instance_id, relative_path).await?
        && disk_row.enabled == *enabled
    {
        return db
            .apply_coalesced_pending_mutation(instance_id, &delete_ids, None, now)
            .await;
    }

    let json = serde_json::to_string(mutation)?;
    db.apply_coalesced_pending_mutation(instance_id, &delete_ids, Some(&json), now)
        .await
}

/// Cancels a single queued pending mutation before the game exits.
pub async fn cancel_pending_mutation(
    db: &Database,
    instance_id: &str,
    mutation_id: i64,
) -> AppResult<bool> {
    db.delete_pending_mutation(instance_id, mutation_id).await
}

/// Enables or disables a managed instance file (`.jar <-> .jar.disabled`),
/// seamlessly queueing into `pending_instance_mutations` if the game is currently running.
pub async fn toggle_instance_file(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    relative_path: &str,
    enabled: bool,
    is_running: bool,
) -> AppResult<MutationResultDto> {
    let existing = db
        .get_instance_file(instance_id, relative_path)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到实例资源条目: {relative_path}")))?;

    if is_running {
        enqueue_mutation(
            db,
            instance_id,
            &PendingMutation::SetEnabled {
                relative_path: relative_path.to_string(),
                enabled,
            },
        )
        .await?;
        return Ok(MutationResultDto {
            applied_immediately: false,
            queued_for_exit: true,
            message: format!(
                "游戏运行中，退出后{} {}",
                if enabled { "启用" } else { "禁用" },
                short_file_name(relative_path)
            ),
        });
    }

    apply_set_enabled_now(db, paths, instance_id, game_dir, &existing, enabled).await?;
    Ok(MutationResultDto {
        applied_immediately: true,
        queued_for_exit: false,
        message: format!(
            "已{} {}",
            if enabled { "启用" } else { "禁用" },
            short_file_name(relative_path)
        ),
    })
}

/// Removes a managed instance file (unlinking only the instance directory entry via Win32
/// `FileDispositionInfoEx`, preserving CAS read-only immutability), or queues it when running.
pub async fn remove_instance_file(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    relative_path: &str,
    is_running: bool,
) -> AppResult<MutationResultDto> {
    let existing = db
        .get_instance_file(instance_id, relative_path)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到实例资源条目: {relative_path}")))?;

    if is_running {
        enqueue_mutation(
            db,
            instance_id,
            &PendingMutation::RemoveFile {
                relative_path: relative_path.to_string(),
            },
        )
        .await?;
        return Ok(MutationResultDto {
            applied_immediately: false,
            queued_for_exit: true,
            message: format!("游戏运行中，退出后删除 {}", short_file_name(relative_path)),
        });
    }

    apply_remove_file_now(db, paths, instance_id, game_dir, &existing).await?;
    Ok(MutationResultDto {
        applied_immediately: true,
        queued_for_exit: false,
        message: format!("已删除 {}", short_file_name(relative_path)),
    })
}

/// Decouples a hardlinked instance file into an independent writable physical copy
/// (Geek Mode escape hatch for legacy self-mutating mods), or queues it when running.
pub async fn decouple_instance_file_to_copy(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    relative_path: &str,
    is_running: bool,
) -> AppResult<MutationResultDto> {
    let existing = db
        .get_instance_file(instance_id, relative_path)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到实例资源条目: {relative_path}")))?;

    if is_running {
        enqueue_mutation(
            db,
            instance_id,
            &PendingMutation::DecoupleToCopy {
                relative_path: relative_path.to_string(),
            },
        )
        .await?;
        return Ok(MutationResultDto {
            applied_immediately: false,
            queued_for_exit: true,
            message: format!(
                "游戏运行中，退出后转为独立文件 {}",
                short_file_name(relative_path)
            ),
        });
    }

    apply_decouple_now(db, paths, instance_id, game_dir, &existing).await?;
    Ok(MutationResultDto {
        applied_immediately: true,
        queued_for_exit: false,
        message: format!("已转为独立文件 {}", short_file_name(relative_path)),
    })
}

/// Applies all `pending_instance_mutations` right after the Minecraft process exits,
/// deleting each SQLite row ONLY AFTER its disk/DB effect commits (zero lost-queue on lock!).
/// Returns the number of mutations applied.
pub async fn apply_pending_mutations(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
) -> AppResult<u32> {
    let rows = db.list_pending_mutations(instance_id).await?;
    if rows.is_empty() {
        return Ok(0);
    }

    let mut applied = 0u32;
    for row in rows {
        let mutation: PendingMutation = match serde_json::from_str(&row.mutation_json) {
            Ok(m) => m,
            Err(err) => {
                warn!(instance_id = %instance_id, id = row.id, error = %err, "Dropping malformed pending mutation JSON");
                let _ = db.delete_pending_mutation(instance_id, row.id).await;
                continue;
            }
        };

        let res = match &mutation {
            PendingMutation::AddBlob {
                domain,
                file_name,
                blob_sha256,
                force_copy,
                origin,
            } => {
                apply_add_blob_now(
                    db,
                    paths,
                    instance_id,
                    game_dir,
                    *domain,
                    file_name,
                    blob_sha256,
                    *force_copy,
                    origin,
                )
                .await
            }
            PendingMutation::SetEnabled {
                relative_path,
                enabled,
            } => match db.get_instance_file(instance_id, relative_path).await? {
                Some(existing) => {
                    apply_set_enabled_now(db, paths, instance_id, game_dir, &existing, *enabled)
                        .await
                }
                None => Ok(()),
            },
            PendingMutation::RemoveFile { relative_path } => {
                match db.get_instance_file(instance_id, relative_path).await? {
                    Some(existing) => {
                        apply_remove_file_now(db, paths, instance_id, game_dir, &existing).await
                    }
                    None => Ok(()),
                }
            }
            PendingMutation::DecoupleToCopy { relative_path } => {
                match db.get_instance_file(instance_id, relative_path).await? {
                    Some(existing) => {
                        apply_decouple_now(db, paths, instance_id, game_dir, &existing).await
                    }
                    None => Ok(()),
                }
            }
        };

        match res {
            Ok(()) => {
                let _ = db.delete_pending_mutation(instance_id, row.id).await;
                applied += 1;
            }
            Err(err) => {
                warn!(
                    instance_id = %instance_id,
                    id = row.id,
                    mutation = %mutation.describe(),
                    error = %err,
                    "Failed to apply deferred pending mutation on exit; retaining row for retry"
                );
            }
        }
    }

    if applied > 0 {
        info!(instance_id = %instance_id, applied, "Applied pending running-game mutations");
    }
    Ok(applied)
}
