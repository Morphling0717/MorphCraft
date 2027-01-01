use std::sync::LazyLock;

use quick_xml::Reader;
use quick_xml::events::Event;
use regex::Regex;

use crate::log_stream::{LogLevel, LogStreamKind};

/// Hard ceiling on buffered unclosed `<log4j:Event>` XML accumulation to prevent OOM on malformed streams.
const MAX_XML_PARTIAL_BYTES: usize = 256 * 1024;

static MODERN_LOG_HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\[[^\]]+\]\s*\[[^/\]]+/(?P<level>TRACE|DEBUG|INFO|WARN|WARNING|ERROR|FATAL|CRITICAL|SEVERE)\]")
        .expect("valid modern log header regex")
});

static BARE_EXCEPTION_CLASS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-zA-Z0-9_$.]+(?:Exception|Error|Throwable)$")
        .expect("valid bare exception class regex")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLogEvent {
    pub level: LogLevel,
    pub text: String,
}

/// Checks whether a line contains a genuine `<log4j:Event` start tag (case-insensitive)
/// bounded by whitespace, `>`, `/`, or end-of-line.
///
/// Immune to chat kaomoji like `happy >w<`, generics `List<log>`, or words like `<log4j:eventually`.
pub fn is_potential_log4j_start(line: &str) -> Option<usize> {
    if !line.as_bytes().contains(&b'<') {
        return None;
    }
    let lower = line.to_ascii_lowercase();
    let needle = "<log4j:event";
    let mut search_from = 0;
    while let Some(rel) = lower[search_from..].find(needle) {
        let pos = search_from + rel;
        let after = pos + needle.len();
        let next_byte = lower.as_bytes().get(after).copied();
        let valid_boundary = matches!(
            next_byte,
            None | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n') | Some(b'>') | Some(b'/')
        );
        if valid_boundary {
            return Some(pos);
        }
        search_from = after;
    }
    None
}

/// Per-stream (stdout or stderr independently) stateful parser supporting mixed Log4j2 XML events
/// (extracting BOTH `<log4j:Message>` and `<log4j:Throwable>`!) and multi-generation plaintext
/// logs with stack-trace continuation coloring.
pub struct StreamLogParser {
    stream: LogStreamKind,
    xml_partial_buf: String,
    in_xml_event: bool,
    last_emitted_level: LogLevel,
}

impl StreamLogParser {
    pub fn new(stream: LogStreamKind) -> Self {
        Self {
            stream,
            xml_partial_buf: String::new(),
            in_xml_event: false,
            last_emitted_level: LogLevel::Info,
        }
    }

    pub fn push_line(&mut self, line: &str) -> Vec<ParsedLogEvent> {
        let mut out = Vec::new();

        if self.in_xml_event {
            self.xml_partial_buf.push('\n');
            self.xml_partial_buf.push_str(line);

            if self.xml_partial_buf.len() > MAX_XML_PARTIAL_BYTES {
                // Malformed unclosed XML guard: degrade gracefully to plaintext without losing lines
                let spilled = std::mem::take(&mut self.xml_partial_buf);
                self.in_xml_event = false;
                for raw in spilled.lines() {
                    out.push(self.emit_plain(raw));
                }
                return out;
            }

            self.drain_complete_xml_events(&mut out);
            return out;
        }

        if let Some(xml_start) = is_potential_log4j_start(line) {
            let prefix = line[..xml_start].trim_end();
            if !prefix.is_empty() {
                out.push(self.emit_plain(prefix));
            }
            self.in_xml_event = true;
            self.xml_partial_buf.clear();
            self.xml_partial_buf.push_str(&line[xml_start..]);
            self.drain_complete_xml_events(&mut out);
            return out;
        }

        out.push(self.emit_plain(line));
        out
    }

    /// Flushes any trailing unclosed XML buffer when the child pipe hits EOF.
    pub fn finish(&mut self) -> Vec<ParsedLogEvent> {
        let mut out = Vec::new();
        if self.in_xml_event && !self.xml_partial_buf.is_empty() {
            self.drain_complete_xml_events(&mut out);
            if !self.xml_partial_buf.is_empty() {
                let rem = std::mem::take(&mut self.xml_partial_buf);
                self.in_xml_event = false;
                for raw in rem.lines() {
                    out.push(self.emit_plain(raw));
                }
            }
        }
        out
    }

    fn drain_complete_xml_events(&mut self, out: &mut Vec<ParsedLogEvent>) {
        loop {
            let lower = self.xml_partial_buf.to_ascii_lowercase();
            let Some(end_pos) = lower.find("</log4j:event>") else {
                break;
            };
            let split_at = end_pos + "</log4j:event>".len();
            let event_xml = self.xml_partial_buf[..split_at].to_string();
            let remainder = self.xml_partial_buf[split_at..]
                .trim_start_matches(['\r', '\n'])
                .to_string();

            if let Some(parsed_lines) = parse_log4j_event_xml(&event_xml) {
                for ev in parsed_lines {
                    self.last_emitted_level = ev.level;
                    out.push(ev);
                }
            } else {
                for raw in event_xml.lines() {
                    out.push(self.emit_plain(raw));
                }
            }

            if remainder.is_empty() {
                self.xml_partial_buf.clear();
                self.in_xml_event = false;
                break;
            } else if let Some(next_start) = is_potential_log4j_start(&remainder) {
                let prefix = remainder[..next_start].trim();
                if !prefix.is_empty() {
                    out.push(self.emit_plain(prefix));
                }
                self.xml_partial_buf = remainder[next_start..].to_string();
            } else {
                self.xml_partial_buf.clear();
                self.in_xml_event = false;
                for raw in remainder.lines() {
                    out.push(self.emit_plain(raw));
                }
                break;
            }
        }
    }

    fn emit_plain(&mut self, line: &str) -> ParsedLogEvent {
        let (clean_text, explicit_level) = strip_inband_level_prefix(line);
        let level = explicit_level.unwrap_or_else(|| {
            classify_plain_line(clean_text, self.stream, self.last_emitted_level)
        });
        self.last_emitted_level = level;
        ParsedLogEvent {
            level,
            text: clean_text.to_string(),
        }
    }
}

fn strip_inband_level_prefix(line: &str) -> (&str, Option<LogLevel>) {
    if let Some(rest) = line.strip_prefix("!![")
        && let Some((tag, msg)) = rest.split_once("]!")
    {
        let lvl = map_level_str(tag);
        return (msg.trim_start_matches(' '), Some(lvl));
    }
    (line, None)
}

fn map_level_str(raw: &str) -> LogLevel {
    match raw.trim().to_ascii_uppercase().as_str() {
        "TRACE" | "DEBUG" | "FINE" | "FINER" | "FINEST" => LogLevel::Debug,
        "WARN" | "WARNING" => LogLevel::Warn,
        "ERROR" | "SEVERE" | "STDERR" => LogLevel::Error,
        "FATAL" | "CRITICAL" => LogLevel::Fatal,
        _ => LogLevel::Info,
    }
}

/// Parses a single complete `<log4j:Event ...>...</log4j:Event>` XML block, preserving BOTH
/// `<log4j:Message>` AND `<log4j:Throwable>` (never swallowing exception stack traces!).
fn parse_log4j_event_xml(xml: &str) -> Option<Vec<ParsedLogEvent>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    reader.config_mut().trim_text(false);

    let mut logger = String::new();
    let mut timestamp_ms: Option<u64> = None;
    let mut level_str = String::from("INFO");
    let mut thread = String::from("main");
    let mut message = String::new();
    let mut throwable = String::new();

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ActiveNode {
        None,
        Message,
        Throwable,
    }
    let mut active = ActiveNode::None;
    let mut found_event = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if tag_name == "log4j:event" || tag_name == "event" {
                    found_event = true;
                    for attr in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
                        let val = attr
                            .unescape_value()
                            .map(|c| c.into_owned())
                            .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).into_owned());
                        match key.as_str() {
                            "logger" => logger = val,
                            "timestamp" => timestamp_ms = val.parse::<u64>().ok(),
                            "level" => level_str = val,
                            "thread" => thread = val,
                            _ => {}
                        }
                    }
                } else if tag_name == "log4j:message" || tag_name == "message" {
                    active = ActiveNode::Message;
                } else if tag_name == "log4j:throwable" || tag_name == "throwable" {
                    active = ActiveNode::Throwable;
                }
            }
            Ok(Event::End(e)) => {
                let tag_name = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if tag_name == "log4j:message"
                    || tag_name == "message"
                    || tag_name == "log4j:throwable"
                    || tag_name == "throwable"
                {
                    active = ActiveNode::None;
                }
            }
            Ok(Event::CData(c)) => {
                let text = String::from_utf8_lossy(c.as_ref());
                match active {
                    ActiveNode::Message => message.push_str(&text),
                    ActiveNode::Throwable => throwable.push_str(&text),
                    ActiveNode::None => {}
                }
            }
            Ok(Event::Text(t)) => {
                let text = t
                    .unescape()
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| String::from_utf8_lossy(t.as_ref()).into_owned());
                match active {
                    ActiveNode::Message => message.push_str(&text),
                    ActiveNode::Throwable => throwable.push_str(&text),
                    ActiveNode::None => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }

    if !found_event {
        return None;
    }

    let level = map_level_str(&level_str);
    let time_hms = format_epoch_ms_hms(timestamp_ms);
    let short_logger = logger.rsplit('.').next().unwrap_or(&logger);
    let header_prefix = if short_logger.is_empty() {
        format!(
            "[{time_hms}] [{thread}/{}]:",
            level_str.to_ascii_uppercase()
        )
    } else {
        format!(
            "[{time_hms}] [{thread}/{}] [{short_logger}]:",
            level_str.to_ascii_uppercase()
        )
    };

    let mut events = Vec::new();
    let msg_trimmed = message.trim_end_matches(['\r', '\n']);
    let mut msg_lines = msg_trimmed.lines();
    if let Some(first) = msg_lines.next() {
        events.push(ParsedLogEvent {
            level,
            text: format!("{header_prefix} {first}"),
        });
        for extra in msg_lines {
            events.push(ParsedLogEvent {
                level,
                text: extra.to_string(),
            });
        }
    } else {
        events.push(ParsedLogEvent {
            level,
            text: header_prefix,
        });
    }

    // Critical Stage 3-C fix: ALWAYS emit `<log4j:Throwable>` lines colored with parent `level`!
    let throw_trimmed = throwable.trim_end_matches(['\r', '\n']);
    if !throw_trimmed.is_empty() {
        let throw_level = match level {
            LogLevel::Fatal => LogLevel::Fatal,
            _ => LogLevel::Error,
        };
        for line in throw_trimmed.lines() {
            events.push(ParsedLogEvent {
                level: throw_level,
                text: line.to_string(),
            });
        }
    }

    Some(events)
}

fn format_epoch_ms_hms(ts_ms: Option<u64>) -> String {
    let Some(ms) = ts_ms else {
        return "00:00:00".to_string();
    };
    let secs_in_day = (ms / 1000) % 86_400;
    let h = secs_in_day / 3600;
    let m = (secs_in_day % 3600) / 60;
    let s = secs_in_day % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn fast_parse_modern_header_level(text: &str) -> Option<LogLevel> {
    let rest = text.strip_prefix('[')?;
    let (_, after_time) = rest.split_once(']')?;
    let after_ws = after_time.trim_start_matches([' ', '\t']);
    let bracket_body = after_ws.strip_prefix('[')?;
    let (inside, _) = bracket_body.split_once(']')?;
    let (_, lvl) = inside.rsplit_once('/')?;
    match lvl {
        "TRACE" | "DEBUG" => Some(LogLevel::Debug),
        "INFO" => Some(LogLevel::Info),
        "WARN" | "WARNING" => Some(LogLevel::Warn),
        "ERROR" | "SEVERE" => Some(LogLevel::Error),
        "FATAL" | "CRITICAL" => Some(LogLevel::Fatal),
        _ => None,
    }
}

/// Multi-generation plaintext log level classifier with multi-line exception stack continuation,
/// bare exception class detection, and `[authlib-injector]` stderr info exemption.
pub fn classify_plain_line(text: &str, stream: LogStreamKind, prev_level: LogLevel) -> LogLevel {
    if text.starts_with("[authlib-injector]") {
        return LogLevel::Info;
    }

    if let Some(fast_lvl) = fast_parse_modern_header_level(text) {
        return fast_lvl;
    }

    if text.starts_with('[')
        && let Some(caps) = MODERN_LOG_HEADER_RE.captures(text)
        && let Some(lvl) = caps.name("level")
    {
        return map_level_str(lvl.as_str());
    }

    if text.contains("overwriting existing")
        || text.contains("# A fatal error has been detected by the Java Runtime Environment")
        || text.contains("/FATAL]")
        || text.contains("[FATAL]")
    {
        return LogLevel::Fatal;
    }

    if text.contains("/ERROR]")
        || text.contains("[ERROR]")
        || text.contains("[SEVERE]")
        || text.contains("[STDERR]")
        || text.starts_with("Exception in thread")
        || text.starts_with("Caused by:")
        || text.starts_with("Suppressed:")
        || text.contains("Exception: ")
        || text.contains("Throwable: ")
        || BARE_EXCEPTION_CLASS_RE.is_match(text.trim())
    {
        return LogLevel::Error;
    }

    if text.contains("/WARN]") || text.contains("[WARN]") || text.contains("[WARNING]") {
        return LogLevel::Warn;
    }

    if text.contains("/DEBUG]") || text.contains("[DEBUG]") || text.contains("/TRACE]") {
        return LogLevel::Debug;
    }

    if text.contains("[INFO]") || text.contains("[CONFIG]") || text.contains("[FINE]") {
        return LogLevel::Info;
    }

    // Multi-line stack trace continuation frames inherit previous Error/Fatal/Warn coloring
    if text.starts_with('\t')
        || text.starts_with("  ")
        || text.trim_start().starts_with("at ")
        || text.trim_start().starts_with("... ")
    {
        if matches!(
            prev_level,
            LogLevel::Error | LogLevel::Fatal | LogLevel::Warn
        ) {
            return prev_level;
        }
        if text.trim_start().starts_with("at ") && text.contains('(') && text.contains(')') {
            return LogLevel::Error;
        }
    }

    if stream == LogStreamKind::Stderr {
        LogLevel::Error
    } else {
        LogLevel::Info
    }
}
