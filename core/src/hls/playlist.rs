use super::Chunk;
use bytes::Bytes;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use url::Url;

pub struct Playlist {
    pub body: Bytes,
    pub references: Vec<String>,
    /// Served variants of a master in order: at most 1 without adaptive bitrate.
    pub variants: Vec<String>,
    pub chunks: Vec<Chunk>,
    pub durations: Vec<u64>,
    pub target_ms: u64,
    pub is_master: bool,
    pub is_static: bool,
    pub is_vod: bool,
}

impl Playlist {
    pub fn parse(text: &str, base: &str) -> Self {
        Self::parse_with(text, base, false)
    }

    pub fn parse_with(text: &str, base: &str, adaptive_bitrate: bool) -> Self {
        #[cfg(test)]
        { super::work::url(); super::work::pass(); }
        let base = Url::parse(base).ok();
        let mut result = Self { body: Bytes::new(), references: Vec::new(), variants: Vec::new(), chunks: Vec::new(), durations: Vec::new(), target_ms: 0, is_master: false, is_static: false, is_vod: false };
        let mut body = String::with_capacity(text.len());
        let mut first_line = true;
        let mut streams = 0;
        let mut dropping = false;
        let mut variant_next = false;
        let mut init: Option<Arc<str>> = None;
        let mut duration = None;
        let mut timing_valid = true;
        let mut has_segments = false;
        let mut media = Vec::new();
        let mut kept_groups = HashSet::new();
        let mut cut_groups = HashSet::new();
        for line in text.split('\n') {
            let trimmed = line.trim();
            let is_uri = !trimmed.is_empty() && !trimmed.starts_with('#');
            let mut resolved = String::new();
            if is_uri {
                let url = resolve(&base, trimmed);
                if is_http(&url) { result.references.push(url.clone()); }
                if variant_next && (result.variants.is_empty() || adaptive_bitrate) && !result.variants.contains(&url) {
                    result.variants.push(url.clone());
                }
                if !dropping && !variant_next {
                    result.chunks.push(Chunk { segment: url.clone(), init: init.clone() });
                    match duration.take() {
                        Some(ms) => result.durations.push(ms),
                        None => timing_valid = false,
                    }
                }
                if is_http(&url) { resolved.push_str("./"); }
                resolved.push_str(&url);
                if line.ends_with('\r') { resolved.push('\r'); }
            } else {
                let mut rest = line;
                while let Some((prefix, after)) = rest.split_once("URI=\"") {
                    resolved.push_str(prefix);
                    resolved.push_str("URI=\"");
                    let Some((uri, tail)) = after.split_once('"') else { rest = after; break };
                    let url = if uri.is_empty() { String::new() } else { resolve(&base, uri) };
                    if trimmed.starts_with("#EXT-X-MAP") && !dropping { init = Some(Arc::from(url.as_str())); }
                    if is_http(&url) {
                        result.references.push(url.clone());
                        resolved.push_str("./");
                    }
                    resolved.push_str(&url);
                    resolved.push('"');
                    rest = tail;
                }
                resolved.push_str(rest);
            }
            if trimmed.starts_with("#EXT-X-STREAM-INF") {
                streams += 1;
                result.is_master = true;
                dropping = streams > 1 && !adaptive_bitrate;
                variant_next = true;
                let groups = if dropping { &mut cut_groups } else { &mut kept_groups };
                groups.extend(named_groups(trimmed));
            } else {
                variant_next = false;
                if let Some(value) = trimmed.strip_prefix("#EXT-X-TARGETDURATION:") {
                    match value.parse::<u64>().ok().and_then(|seconds| seconds.checked_mul(1000)) {
                        Some(ms) => result.target_ms = ms,
                        None => timing_valid = false,
                    }
                }
                if let Some(value) = trimmed.strip_prefix("#EXTINF:") {
                    has_segments = true;
                    duration = value.split(',').next().and_then(|value| value.trim().parse::<f64>().ok()).map(|seconds| (seconds * 1000.0).round() as u64);
                }
                if trimmed == "#EXT-X-ENDLIST" { result.is_vod = true; }
                if dropping && is_uri { dropping = false; continue; }
            }
            if !dropping {
                let start = body.len();
                if !first_line { body.push('\n'); }
                first_line = false;
                body.push_str(&resolved);
                if let Some(group) = media_group(trimmed) { media.push((start..body.len(), group)); }
            }
        }
        media.retain(|(_, group)| cut_groups.contains(group) && !kept_groups.contains(group));
        if !media.is_empty() { body = without(&body, media.into_iter().map(|(range, _)| range)); }
        result.is_static = result.is_vod || (result.is_master && !has_segments);
        result.is_vod &= timing_valid && !result.chunks.is_empty() && result.chunks.len() == result.durations.len();
        if result.target_ms == 0 {
            result.target_ms = result.durations.iter().copied().max().unwrap_or(0).div_ceil(1000).saturating_mul(1000);
        }
        body.shrink_to_fit();
        result.body = Bytes::from(body);
        result
    }

    pub fn memory_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.body.len()
            + self.references.capacity() * std::mem::size_of::<String>() + self.references.iter().map(String::capacity).sum::<usize>()
            + self.variants.capacity() * std::mem::size_of::<String>() + self.variants.iter().map(String::capacity).sum::<usize>()
            + self.chunks.capacity() * std::mem::size_of::<Chunk>() + self.chunks.iter().map(|chunk| chunk.segment.capacity()).sum::<usize>()
            + self.map_bytes()
            + self.durations.capacity() * std::mem::size_of::<u64>()
    }

    fn map_bytes(&self) -> usize {
        let counters = 2 * std::mem::size_of::<usize>();
        let mut previous: Option<&Arc<str>> = None;
        let mut bytes = 0;
        for init in self.chunks.iter().filter_map(|chunk| chunk.init.as_ref()) {
            if !previous.is_some_and(|last| Arc::ptr_eq(last, init)) {
                bytes += counters + init.len();
            }
            previous = Some(init);
        }
        bytes
    }
}

fn named_groups(line: &str) -> impl Iterator<Item = (&str, &str)> {
    attributes(line)
        .filter(|(name, _)| matches!(*name, "AUDIO" | "VIDEO" | "SUBTITLES" | "CLOSED-CAPTIONS"))
        .filter_map(|(name, value)| Some((name, unquote(value)?)))
}

fn media_group(line: &str) -> Option<(&str, &str)> {
    if !line.starts_with("#EXT-X-MEDIA:") { return None; }
    let mut kind = None;
    let mut group = None;
    for (name, value) in attributes(line) {
        match name {
            "TYPE" => kind = Some(value),
            "GROUP-ID" => group = unquote(value),
            _ => {}
        }
    }
    kind.zip(group)
}

fn attributes(line: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut list = line.split_once(':').map_or("", |(_, list)| list);
    std::iter::from_fn(move || {
        let (name, rest) = list.split_once('=')?;
        let end = match rest.strip_prefix('"') {
            Some(quoted) => quoted.find('"').map_or(rest.len(), |quote| quote + 2),
            None => rest.find(',').unwrap_or(rest.len()),
        };
        let (value, tail) = rest.split_at(end);
        list = tail.split_once(',').map_or("", |(_, next)| next);
        Some((name.trim(), value))
    })
}

fn unquote(value: &str) -> Option<&str> {
    value.strip_prefix('"')?.strip_suffix('"')
}

fn without(body: &str, ranges: impl Iterator<Item = Range<usize>>) -> String {
    let mut result = String::with_capacity(body.len());
    let mut from = 0;
    for range in ranges {
        result.push_str(&body[from..range.start]);
        from = range.end;
    }
    result.push_str(&body[from..]);
    result
}

fn resolve(base: &Option<Url>, value: &str) -> String {
    base.as_ref().and_then(|base| base.join(value).ok()).map(String::from).unwrap_or_else(|| value.to_string())
}

fn is_http(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}
