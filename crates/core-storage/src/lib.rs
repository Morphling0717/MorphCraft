//! `core-storage`: Global read-only CAS blob store, Win32 `FileDispositionInfoEx`
//! hardlink unlinking, cross-device copy fallback, 7-level archive sniffer,
//! `WorldArchivePeeler`, running-game deferred mutations, and Instance Time Machine snapshots.

#![warn(clippy::large_futures)]

pub mod cas;
pub mod fs_fingerprint;
pub mod linker;
pub mod murmur2;
pub mod mutations;
pub mod parsers;
pub mod snapshot;
pub mod sync;
pub mod world_nbt;
pub mod world_peeler;

pub use cas::{
    CasGcReport, CasStorageStatsDto, ParsedBlobMetadata, ScopedInstallJobPin, blob_path_for_sha256,
    detect_raster_icon_mime, gc_cas_blobs, get_cas_storage_stats, hold_cas_gc_read_guard,
    icon_path_for_sha1, ingest_file_into_cas, ingest_file_into_cas_with_provenance,
    ingest_file_into_cas_with_provenance_and_pin,
    ingest_file_into_cas_with_provenance_uris_and_pin, load_icon_data_uri, store_icon_png,
};
pub use fs_fingerprint::{
    FileStatFingerprint, probe_instance_dirs_fingerprint, stat_dir_dev_id, stat_file_fingerprint,
};
pub use linker::{
    LinkMode, decouple_hardlink_to_writable_copy, materialize_blob_to_instance,
    paths_refer_to_same_physical_file, remove_dir_all_preserving_cas_readonly,
    rename_preserving_case_only_change, seal_file_readonly, unlink_cas_entry, unseal_file_writable,
};
pub use murmur2::{
    CfMurmur2Hasher, StreamedFileHashes, compute_file_hashes_streaming,
    copy_and_hash_file_streaming,
};
pub use mutations::{
    BatchAddBlobSpec, MutationResultDto, PendingMutation, PendingMutationDto,
    apply_add_blob_with_state_now, apply_add_blobs_batch_now, apply_pending_mutations,
    cancel_pending_mutation, decouple_instance_file_to_copy, list_pending_mutation_dtos,
    remove_instance_file, toggle_instance_file,
};
pub use parsers::icon_extractor::{
    extract_archive_icon_bytes, extract_representative_item_sprite_bytes,
};
pub use parsers::mod_metadata::{DetectedResourceKind, parse_archive_metadata};
pub use parsers::sniffer::{
    DroppedPathAction, DroppedPathInspection, inspect_dropped_path, normalize_mod_filename,
    strip_disabled_suffix,
};
pub use snapshot::{
    InstanceSnapshotDto, RollbackReportDto, create_instance_snapshot,
    delete_instance_snapshot_and_archive, list_instance_snapshots_dtos,
    resolve_snapshot_archive_path, rollback_instance_snapshot,
};
pub use sync::{
    ContentDomain, ImportPathsReport, ImportedItemSummary, InstanceContentItemDto,
    InstanceContentListDto, InstanceSyncReport, disk_path_for_instance_file,
    import_local_paths_to_instance, inspect_dropped_paths_batch, invalidate_synced_dir_fingerprint,
    list_instance_content_dtos, peek_clean_synced_dir_report, sync_instance_content,
};
pub use world_nbt::{ParsedWorldLevelDat, parse_level_dat_summary};
pub use world_peeler::{
    WorldArchivePeelPlan, WorldSaveSummaryDto, analyze_nested_world_archive,
    compute_and_persist_world_save_sizes, copy_world_folder_to_saves, extract_peeled_world_archive,
    list_instance_saves, list_instance_saves_cached,
};
