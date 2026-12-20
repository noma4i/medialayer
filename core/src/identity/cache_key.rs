use super::request_identity::cache_namespace;
use crate::hls::is_manifest_url;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::HashMap;

const NAMESPACE_MARK: &str = "#ns:";

/// The key of a url outside a layer, where no `KeyRule` exists.
pub fn cache_key(url: &str) -> String {
    url.to_string()
}

/// A compiled rewrite: the matches of `pattern` become `replacement` (`$1` groups allowed).
#[derive(Clone, Debug)]
pub struct Rewrite {
    pattern: Regex,
    replacement: String,
}

impl Rewrite {
    /// The error names the pattern.
    pub fn compile(pattern: &str, replacement: &str) -> Result<Rewrite, String> {
        let compiled = Regex::new(pattern).map_err(|error| format!("cache key pattern `{pattern}` is invalid: {error}"))?;
        Ok(Rewrite { pattern: compiled, replacement: replacement.to_string() })
    }
}

/// What makes two requests one cache entry: the url after the rewrites, plus the listed header values.
#[derive(Clone, Debug, Default)]
pub struct KeyRule {
    pub namespace_headers: Vec<String>,
    pub rewrites: Vec<Rewrite>,
}

impl KeyRule {
    pub fn new(namespace_headers: Vec<String>, rewrites: Vec<Rewrite>) -> KeyRule {
        KeyRule { namespace_headers, rewrites }
    }

    /// True when some key can differ from its url.
    pub fn rekeys(&self) -> bool {
        !self.namespace_headers.is_empty() || !self.rewrites.is_empty()
    }

    /// The key of a request: the url after the rewrites in order (a playlist url stays whole), then the namespace of the listed header values.
    pub fn key(&self, url: &str, headers: &HashMap<String, String>) -> String {
        let base = self.rewritten(url);
        let selected: HashMap<String, String> = headers
            .iter()
            .filter(|(name, value)| !value.is_empty() && self.namespace_headers.iter().any(|listed| listed.eq_ignore_ascii_case(name)))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        if selected.is_empty() {
            return base.into_owned();
        }
        format!("{base}{NAMESPACE_MARK}{}", cache_namespace(&base, &selected))
    }

    fn rewritten<'a>(&self, url: &'a str) -> Cow<'a, str> {
        if self.rewrites.is_empty() || is_manifest_url(url) {
            return Cow::Borrowed(url);
        }
        let mut current = Cow::Borrowed(url);
        for rewrite in &self.rewrites {
            if let Cow::Owned(changed) = rewrite.pattern.replace_all(&current, rewrite.replacement.as_str()) {
                current = Cow::Owned(changed);
            }
        }
        current
    }
}

pub fn hex_lower(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    hex_into(bytes, &mut text);
    text
}

pub fn hex_into(bytes: &[u8], text: &mut String) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for byte in bytes {
        text.push(DIGITS[usize::from(byte >> 4)] as char);
        text.push(DIGITS[usize::from(byte & 15)] as char);
    }
}

pub fn key_file_name(key: &str) -> String {
    hex_lower(&Sha256::digest(key.as_bytes()))
}
