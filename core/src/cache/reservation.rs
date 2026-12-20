use super::error::CacheError;
use super::entry::Kind;
use super::evict::{evict_scoped, evict_to};
use super::inner::CacheShared;
use super::state::State;
use crate::limits::{eviction_target, kind_budget};
use std::sync::Arc;

pub struct SpaceReservation {
    inner: Arc<CacheShared>,
    kind: Kind,
    held: u64,
    written: u64,
    step: u64,
}

impl SpaceReservation {
    pub fn new(inner: Arc<CacheShared>, kind: Kind) -> SpaceReservation {
        let free = inner.measure_free();
        let limits = {
            let state = inner.state();
            inner.effective_limits(&state, free)
        };
        let budget = kind_budget(&limits, kind.index()).map_or(limits.budget, |cap| cap.min(limits.budget));
        let block = super::store::WRITE_CHUNK as u64;
        let step = if budget >= block { block } else { 1 };
        SpaceReservation { inner, kind, held: 0, written: 0, step }
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    pub async fn grow(&mut self, len: u64) -> Result<(), CacheError> {
        let next = self.written.checked_add(len).ok_or(CacheError::NotEnoughSpace)?;
        if next <= self.held {
            self.written = next;
            return Ok(());
        }
        let needed = next - self.held;
        let desired = needed.max(self.step);
        for attempt in 0..2 {
            let free = self.inner.measure_free();
            let (limits, cap_short, global_short) = {
                #[cfg(test)]
                self.inner.reservation_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let mut state = self.inner.state();
                let limits = self.inner.effective_limits(&state, free);
                let mut available = limits.budget.saturating_sub(state.used + state.retained_bytes + state.reserved);
                let global_short = available < needed;
                let cap = kind_budget(&limits, self.kind.index());
                let cap_available = cap.map(|cap| cap.saturating_sub(state.kind_bytes(self.kind) + state.kind_reserved[self.kind.index()]));
                if let Some(cap_available) = cap_available {
                    available = available.min(cap_available);
                }
                if available >= needed {
                    let grant = desired.min(available);
                    state.reserved += grant;
                    state.kind_reserved[self.kind.index()] += grant;
                    self.held += grant;
                    self.written = next;
                    return Ok(());
                }
                (limits, cap_available.is_some_and(|cap_available| cap_available < needed), global_short)
            };
            if attempt == 0 {
                let inner = self.inner.clone();
                if let Some(cap) = kind_budget(&limits, self.kind.index()).filter(|_| cap_short) {
                    let shrunk = (limits.shrink_to * cap as f64) as u64;
                    let target = shrunk.min(cap.saturating_sub(needed));
                    let kind = self.kind;
                    let scoped = inner.clone();
                    let _ = self.inner.handle.spawn(async move { evict_scoped(&scoped, Some(kind), target).await }).await;
                }
                if global_short {
                    let shrunk = eviction_target(&limits, limits.budget).unwrap_or(limits.budget);
                    let target = shrunk.min(limits.budget.saturating_sub(needed));
                    let _ = self.inner.handle.spawn(async move { evict_to(&inner, target).await }).await;
                }
            }
        }
        Err(CacheError::NotEnoughSpace)
    }

    pub fn settle(&mut self, state: &mut State) {
        state.reserved -= self.held;
        state.kind_reserved[self.kind.index()] -= self.held;
        self.held = 0;
        #[cfg(test)]
        crate::test_signal::fire();
    }
}

impl Drop for SpaceReservation {
    fn drop(&mut self) {
        if self.held > 0 {
            let mut state = self.inner.state();
            state.reserved -= self.held;
            state.kind_reserved[self.kind.index()] -= self.held;
            #[cfg(test)]
            crate::test_signal::fire();
        }
    }
}
