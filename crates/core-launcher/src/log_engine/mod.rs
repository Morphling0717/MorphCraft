//! Dual-channel Log4j2 XML + multi-generation plaintext parser, 5-layer zero-leak privacy redactor,
//! `mclo.gs` dual-threshold uploader, and redacted diagnostic ZIP bundle exporter.

pub mod parser;
pub mod redactor;
mod redactor_helpers;
pub mod uploader;

pub use parser::{ParsedLogEvent, StreamLogParser, classify_plain_line, is_potential_log4j_start};
pub use redactor::{
    RedactionContext, RedactionPreviewDto, RedactionResult, RedactionSummaryDto,
    redact_log_five_layers,
};
pub use uploader::{
    DiagnosticExportDto, HistoricalLogFileDto, MclogsUploadResultDto, export_diagnostic_bundle_zip,
    list_instance_log_files, read_instance_historical_log, truncate_log_for_mclogs,
    upload_to_mclogs,
};
