mod chunks;
mod eviction;
mod resolve;
mod settings;

pub use chunks::LeadingChunks;
pub use eviction::{effective_limits, eviction_target, kind_budget, kind_eviction_target};
pub use resolve::resolve;
pub use settings::{EvictionStrategy, Limits, LimitsError, MAX_CHUNKS_AHEAD};
pub(crate) use settings::MIB;

#[cfg(test)]
mod eviction_tests;
#[cfg(test)]
mod resolve_tests;
#[cfg(test)]
mod settings_tests;
