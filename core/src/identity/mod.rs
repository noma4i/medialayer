mod cache_key;
mod request_identity;

pub use cache_key::{cache_key, hex_into, hex_lower, key_file_name, KeyRule, Rewrite};
pub use request_identity::cache_namespace;

#[cfg(test)]
mod cache_key_tests;
#[cfg(test)]
mod key_rule_tests;
#[cfg(test)]
mod request_identity_tests;
