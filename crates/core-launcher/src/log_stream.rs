use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use core_types::{SafeJsUint, unix_timestamp_ms};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;

use crate::argfile::SecretArgFileGuard;
use crate::crash_analyzer::collector::DualZoneProcessBuffer;
use crate::log_engine::parser::{StreamLogParser, classify_plain_line};
use crate::log_engine::redactor::redact_live_stream_patterns_cow;

/// Hard per-line byte cap (64 KiB) immune to Base64 texture dump OOM crashes.
pub const MAX_LOG_LINE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LogStreamKind {
    Stdout,
    Stderr,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GameLogLine {
    pub seq_id: SafeJsUint,
    pub timestamp_ms: SafeJsUint,
    pub stream: LogStreamKind,
    pub level: LogLevel,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GameLogBatch {
    pub instance_id: String,
    pub lines: Vec<GameLogLine>,
}

/// Decodes raw process bytes losslessly: tries strict UTF-8 first, then falls back to `GB18030`.
pub fn decode_resilient_line(raw: &[u8]) -> String {
    let trimmed = raw
        .strip_suffix(b"\r\n")
        .or_else(|| raw.strip_suffix(b"\n"))
        .or_else(|| raw.strip_suffix(b"\r"))
        .unwrap_or(raw);

    match std::str::from_utf8(trimmed) {
        Ok(valid) => valid.to_string(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::GB18030.decode(trimmed);
            cow.into_owned()
        }
    }
}

/// Redacts active session access tokens, JWTs, P2P room codes, and network secrets in real time
/// before pushing lines to the UI ring buffer.
pub fn redact_sensitive_text(mut text: String, secret_tokens: &[String]) -> String {
    if !secret_tokens.is_empty() {
        let mut sorted: Vec<&str> = secret_tokens
            .iter()
            .map(String::as_str)
            .filter(|s| s.len() >= 8)
            .collect();
        sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
        for secret in sorted {
            if text.contains(secret) {
                text = text.replace(secret, "<REDACTED_TOKEN>");
            }
        }
    }
    match redact_live_stream_patterns_cow(&text) {
        std::borrow::Cow::Borrowed(_) => text,
        std::borrow::Cow::Owned(redacted) => redacted,
    }
}

fn redact_sensitive_text_presorted(mut text: String, presorted_secrets: &[String]) -> String {
    for secret in presorted_secrets {
        if secret.len() >= 8 && text.contains(secret.as_str()) {
            text = text.replace(secret.as_str(), "<REDACTED_TOKEN>");
        }
    }
    match redact_live_stream_patterns_cow(&text) {
        std::borrow::Cow::Borrowed(_) => text,
        std::borrow::Cow::Owned(redacted) => redacted,
    }
}

/// Classifies plaintext log level while preserving `Error`/`Fatal` across indented Java stack traces
/// and exempting `[authlib-injector]` stderr informational lines.
pub fn classify_log_level(text: &str, stream: LogStreamKind, prev_level: LogLevel) -> LogLevel {
    classify_plain_line(text, stream, prev_level)
}

fn looks_like_jvm_boot_output(line: &str) -> bool {
    line.contains("<log4j:")
        || line.contains("[main/")
        || line.contains("Loading Minecraft")
        || line.contains("ModLauncher")
        || line.contains("Setting user:")
        || line.contains("[authlib-injector]")
        || line.contains("LWJGL")
}

/// Reads an async pipe with bounded line length (`64 KiB`), `UTF-8 -> GB18030` decoding,
/// per-stream Log4j2 XML (`<log4j:Message>` + `<log4j:Throwable>`) & plaintext parsing,
/// real-time token/room-code redaction, `DualZoneProcessBuffer` feeding, `@argfile` wipe,
/// and `33ms / 256-line` batched emission.
#[allow(clippy::too_many_arguments)]
pub async fn pump_resilient_log_stream<R>(
    reader: R,
    instance_id: String,
    stream_kind: LogStreamKind,
    secret_tokens: Arc<Vec<String>>,
    argfile_guard: Option<SecretArgFileGuard>,
    uses_wrapper: bool,
    seq_counter: Arc<AtomicU64>,
    forensic_buf: Option<Arc<Mutex<DualZoneProcessBuffer>>>,
    tx: mpsc::Sender<GameLogBatch>,
) where
    R: AsyncRead + Unpin + Send + 'static,
{
    let mut sorted = (*secret_tokens).clone();
    sorted.retain(|s| s.len() >= 8 && s != "0" && s != "-");
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let presorted = Arc::new(sorted);
    pump_resilient_log_stream_direct(
        reader,
        instance_id,
        stream_kind,
        presorted,
        argfile_guard,
        uses_wrapper,
        seq_counter,
        forensic_buf,
        move |batch| {
            let _ = tx.try_send(batch);
        },
    )
    .await;
}

/// Zero-intermediate-channel streaming log pump with a `33ms` idle flush timer so trailing lines
/// `< 256` flush immediately to the UI even when the JVM pipe goes silent after world load.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn pump_resilient_log_stream_direct<R, F>(
    mut reader: R,
    instance_id: String,
    stream_kind: LogStreamKind,
    presorted_secrets: Arc<Vec<String>>,
    argfile_guard: Option<SecretArgFileGuard>,
    uses_wrapper: bool,
    seq_counter: Arc<AtomicU64>,
    forensic_buf: Option<Arc<Mutex<DualZoneProcessBuffer>>>,
    on_batch: F,
) where
    R: AsyncRead + Unpin + Send + 'static,
    F: Fn(GameLogBatch) + Send + 'static,
{
    const FLUSH_INTERVAL: Duration = Duration::from_millis(33);
    let mut read_buf = [0u8; 8192];
    let mut line_buf: Vec<u8> = Vec::with_capacity(512);
    let mut batch: Vec<GameLogLine> = Vec::with_capacity(64);
    let mut last_flush = Instant::now();
    let mut parser = StreamLogParser::new(stream_kind);
    let mut truncated = false;

    loop {
        let flush_wait = async {
            if batch.is_empty() {
                std::future::pending::<()>().await;
            } else {
                let elapsed = last_flush.elapsed();
                if elapsed < FLUSH_INTERVAL {
                    tokio::time::sleep(FLUSH_INTERVAL - elapsed).await;
                }
            }
        };

        let n = tokio::select! {
            biased;
            read_res = reader.read(&mut read_buf) => match read_res {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            },
            () = flush_wait => {
                if !batch.is_empty() {
                    on_batch(GameLogBatch {
                        instance_id: instance_id.clone(),
                        lines: std::mem::take(&mut batch),
                    });
                    last_flush = Instant::now();
                }
                continue;
            }
        };

        // Direct JVM spawn: first output byte proves `libjli` finished reading `@argfile`.
        if !uses_wrapper && let Some(guard) = argfile_guard.as_ref() {
            guard.wipe_now();
        }

        for &byte in &read_buf[..n] {
            if byte == b'\n' {
                let mut decoded = decode_resilient_line(&line_buf);
                if truncated {
                    decoded.push_str(" ...[单行超 64 KiB 已安全截断]");
                }
                line_buf.clear();
                truncated = false;

                // Under a wrapper command, wipe `@argfile` as soon as the JVM itself emits output!
                if uses_wrapper
                    && looks_like_jvm_boot_output(&decoded)
                    && let Some(guard) = argfile_guard.as_ref()
                {
                    guard.wipe_now();
                }

                let clean = redact_sensitive_text_presorted(decoded, &presorted_secrets);
                for ev in parser.push_line(&clean) {
                    if let Some(buf) = forensic_buf.as_ref() {
                        buf.lock().push_line(ev.text.clone());
                    }
                    let seq = seq_counter.fetch_add(1, Ordering::Relaxed) + 1;
                    batch.push(GameLogLine {
                        seq_id: SafeJsUint::new_saturating(seq),
                        timestamp_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
                        stream: stream_kind,
                        level: ev.level,
                        text: ev.text,
                    });
                }

                if batch.len() >= 256 || last_flush.elapsed() >= FLUSH_INTERVAL {
                    on_batch(GameLogBatch {
                        instance_id: instance_id.clone(),
                        lines: std::mem::take(&mut batch),
                    });
                    last_flush = Instant::now();
                }
            } else if line_buf.len() < MAX_LOG_LINE_BYTES {
                line_buf.push(byte);
            } else {
                truncated = true;
            }
        }

        if !batch.is_empty() && last_flush.elapsed() >= FLUSH_INTERVAL {
            on_batch(GameLogBatch {
                instance_id: instance_id.clone(),
                lines: std::mem::take(&mut batch),
            });
            last_flush = Instant::now();
        }
    }

    if !line_buf.is_empty() {
        let decoded = decode_resilient_line(&line_buf);
        let clean = redact_sensitive_text_presorted(decoded, &presorted_secrets);
        for ev in parser.push_line(&clean) {
            if let Some(buf) = forensic_buf.as_ref() {
                buf.lock().push_line(ev.text.clone());
            }
            let seq = seq_counter.fetch_add(1, Ordering::Relaxed) + 1;
            batch.push(GameLogLine {
                seq_id: SafeJsUint::new_saturating(seq),
                timestamp_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
                stream: stream_kind,
                level: ev.level,
                text: ev.text,
            });
        }
    }

    for ev in parser.finish() {
        if let Some(buf) = forensic_buf.as_ref() {
            buf.lock().push_line(ev.text.clone());
        }
        let seq = seq_counter.fetch_add(1, Ordering::Relaxed) + 1;
        batch.push(GameLogLine {
            seq_id: SafeJsUint::new_saturating(seq),
            timestamp_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
            stream: stream_kind,
            level: ev.level,
            text: ev.text,
        });
    }

    if !batch.is_empty() {
        on_batch(GameLogBatch {
            instance_id,
            lines: batch,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_chinese_gbk_bytes_without_breaking_and_redacts_tokens_and_room_codes() {
        let (gbk_bytes, _, _) = encoding_rs::GB18030.encode("SocketException: 连接重置\r\n");
        let decoded = decode_resilient_line(&gbk_bytes);
        assert_eq!(decoded, "SocketException: 连接重置");

        let redacted = redact_sensitive_text(
            "Args: --accessToken eySecretToken9999 房间码U/YNZE-U61D-2206-HXRG快来玩".to_string(),
            &["eySecretToken9999".to_string()],
        );
        assert_eq!(
            redacted,
            "Args: --accessToken <REDACTED_TOKEN> 房间码<REDACTED_ROOM_CODE>快来玩"
        );

        assert_eq!(
            classify_log_level(
                "\tat net.minecraft.Main.main(Main.java:1)",
                LogStreamKind::Stdout,
                LogLevel::Error
            ),
            LogLevel::Error
        );
        assert_eq!(
            classify_log_level(
                "[authlib-injector] Logging in...",
                LogStreamKind::Stderr,
                LogLevel::Info
            ),
            LogLevel::Info
        );
    }
}
