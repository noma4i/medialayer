use super::settings::Limits;

pub fn effective_limits(limits: &Limits, held: u64, free: Option<u64>) -> Limits {
    let Some(free) = free.filter(|_| limits.disk_reserve > 0) else {
        return *limits;
    };
    let budget = limits.budget.min(held.saturating_add(free).saturating_sub(limits.disk_reserve));
    let clamp = |cap: Option<u64>| cap.map(|cap| cap.min(budget));
    Limits { budget, image_budget: clamp(limits.image_budget), video_budget: clamp(limits.video_budget), audio_budget: clamp(limits.audio_budget), ..*limits }
}

pub fn kind_budget(limits: &Limits, kind_index: usize) -> Option<u64> {
    [limits.image_budget, limits.video_budget, limits.audio_budget][kind_index]
}

pub fn kind_eviction_target(limits: &Limits, kind_index: usize, used: u64) -> Option<u64> {
    let cap = kind_budget(limits, kind_index)?;
    if used < cap {
        return None;
    }
    Some((limits.shrink_to * cap as f64) as u64)
}

pub fn eviction_target(limits: &Limits, used: u64) -> Option<u64> {
    if used < limits.budget {
        return None;
    }
    Some((limits.shrink_to * limits.budget as f64) as u64)
}
