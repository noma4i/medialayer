use crate::fetch::header_value;
use crate::hls::restore_rewritten;
use std::collections::HashMap;
use url::{form_urlencoded, Url};

const QUERY_ROUTE_PREFIX: &str = "/request.";
const QUERY_PARAMETER: &str = "url";
const FALLBACK_EXTENSION: &str = "bin";
const MAX_EXTENSION_LENGTH: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    From { start: u64, end: Option<u64> },
    Suffix(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeOutcome {
    Full,
    Partial { start: u64, end: u64 },
    Unsatisfiable,
}

pub fn content_range_total(headers: &HashMap<String, String>) -> Option<u64> {
    header_value(headers, "content-range").and_then(|value| value.rsplit_once('/')).and_then(|(_, total)| total.trim().parse().ok())
}

fn answered_span(value: &str) -> Option<(u64, u64)> {
    let span = value.trim().strip_prefix("bytes ")?.split_once('/')?.0;
    let (first, last) = span.split_once('-')?;
    let (first, last) = (first.trim().parse().ok()?, last.trim().parse().ok()?);
    (first <= last).then_some((first, last))
}

pub fn answered_length(headers: &HashMap<String, String>, start: u64, end: Option<u64>) -> Result<Option<u64>, String> {
    match header_value(headers, "content-range").and_then(answered_span) {
        Some((first, last)) if first != start || end.is_some_and(|end| last > end) => {
            Err(format!("origin answered bytes {first}-{last} for {start}-{}", end.map_or_else(String::new, |end| end.to_string())))
        }
        Some((first, last)) => Ok(Some(last - first + 1)),
        None => Ok(header_value(headers, "content-length").and_then(|value| value.trim().parse().ok())),
    }
}

/// Whether the answer is exactly the bytes from `start` to the end of an object of `total` bytes.
pub fn is_remainder(headers: &HashMap<String, String>, start: u64, total: u64) -> bool {
    header_value(headers, "content-range").and_then(answered_span) == Some((start, total - 1)) && content_range_total(headers) == Some(total)
}

/// The validator usable in `If-Range`: a weak one does not promise equal bytes.
pub fn strong_etag(headers: &HashMap<String, String>) -> Option<&str> {
    header_value(headers, "etag").filter(|tag| tag.len() > 1 && tag.starts_with('"') && tag.ends_with('"'))
}

pub fn proxy_url(port: u16, original: &str) -> String {
    let encoded: String = form_urlencoded::byte_serialize(original.as_bytes()).collect();
    format!("http://127.0.0.1:{port}{QUERY_ROUTE_PREFIX}{}?{QUERY_PARAMETER}={encoded}", extension_of(original))
}

pub fn target_url(path: &str, query: Option<&str>) -> Option<String> {
    if path.starts_with(QUERY_ROUTE_PREFIX) {
        return form_urlencoded::parse(query?.as_bytes())
            .find(|(name, _)| name == QUERY_PARAMETER)
            .map(|(_, value)| value.into_owned())
            .filter(|value| is_http(value));
    }
    let embedded = ["/https://", "/http://"].iter().filter_map(|marker| path.rfind(marker)).max()?;
    let restored = restore_rewritten(&path[embedded + 1..]);
    Some(match query {
        Some(query) => format!("{restored}?{query}"),
        None => restored,
    })
}

pub fn parse_range(value: &str) -> Option<ByteRange> {
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (first, last) = spec.split_once('-')?;
    if first.is_empty() {
        return last.parse().ok().map(ByteRange::Suffix);
    }
    let start = first.parse().ok()?;
    let end = if last.is_empty() { None } else { Some(last.parse().ok()?) };
    if end.is_some_and(|end| end < start) {
        return None;
    }
    Some(ByteRange::From { start, end })
}

pub fn resolve_range(range: Option<ByteRange>, total: u64) -> RangeOutcome {
    match range {
        None => RangeOutcome::Full,
        Some(ByteRange::Suffix(0)) => RangeOutcome::Unsatisfiable,
        Some(ByteRange::Suffix(length)) if total > 0 => {
            RangeOutcome::Partial { start: total.saturating_sub(length), end: total - 1 }
        }
        Some(ByteRange::From { start, end }) if start < total => {
            RangeOutcome::Partial { start, end: end.map_or(total - 1, |end| end.min(total - 1)) }
        }
        Some(_) => RangeOutcome::Unsatisfiable,
    }
}

pub fn block_key(key: &str, block: u64) -> String {
    format!("{key}#{block}")
}

fn is_http(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}

pub fn content_type_for(url: &str, origin: Option<&str>) -> String {
    let known = match extension_of(url).as_str() {
        "mp4" | "m4v" => Some("video/mp4"),
        "ts" => Some("video/mp2t"),
        "m4s" => Some("video/iso.segment"),
        "mov" => Some("video/quicktime"),
        "webm" => Some("video/webm"),
        "aac" => Some("audio/aac"),
        "mp3" => Some("audio/mpeg"),
        "m4a" => Some("audio/mp4"),
        "m3u8" => Some("application/vnd.apple.mpegurl"),
        _ => None,
    };
    origin.or(known).unwrap_or("application/octet-stream").to_string()
}


fn extension_of(original: &str) -> String {
    let extension = Url::parse(original)
        .ok()
        .and_then(|parsed| parsed.path_segments().and_then(|mut segments| segments.next_back().map(str::to_string)))
        .and_then(|segment| segment.rsplit_once('.').map(|(_, extension)| extension.to_lowercase()))
        .filter(|extension| {
            !extension.is_empty()
                && extension.len() <= MAX_EXTENSION_LENGTH
                && extension.chars().all(|character| character.is_ascii_alphanumeric())
        });
    extension.unwrap_or_else(|| FALLBACK_EXTENSION.to_string())
}
