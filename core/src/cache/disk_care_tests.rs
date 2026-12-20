use super::test_support::*;
use super::*;
use crate::limits::{effective_limits, EvictionStrategy, Limits};
use std::path::Path;
use std::sync::{Arc, Mutex};

const DAY_MS: u64 = 86_400_000;

struct Disk {
    capacity: u64,
}

impl FreeSpace for Disk {
    fn free_bytes(&self, dir: &Path) -> Option<u64> {
        let used: u64 = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|item| item.file_name().to_string_lossy().ends_with(".bin"))
            .map(|item| item.metadata().unwrap().len())
            .sum();
        Some(self.capacity.saturating_sub(used))
    }
}

fn care(budget: u64, reserve: u64) -> Limits {
    Limits { disk_reserve: reserve, playlist_max_age_days: 0, ..limits(budget, 0.9, EvictionStrategy::Lru) }
}

async fn on_disk(limits: Limits, capacity: u64) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(1_000));
    let options = Options { free_space: Arc::new(Disk { capacity }), ..options(clock.clone(), &[]) };
    let cache = Cache::open_with(dir.path(), limits, options);
    cache.ready().await;
    Fixture { cache, clock, dir }
}

#[tokio::test]
async fn inv_cache_40_low_free_space_shrinks_the_budget() {
    let limits = care(1000, 500);
    assert_eq!(effective_limits(&limits, 300, Some(600)).budget, 400);

    let f = on_disk(limits, 900).await;
    for key in ["a", "b", "c"] {
        f.put(key, Kind::Image, 100).await;
    }
    f.put("d", Kind::Image, 150).await;

    assert_eq!(f.cache.get("a").await, None);
    assert_eq!(f.cache.get("d").await, Some(payload(150)));
    assert!(f.cache.stats().await.total_bytes <= 400);

    let f = on_disk(care(1000, 500), 900).await;
    f.put("old", Kind::Image, 300).await;
    let _pinned = f.cache.open_reader("old").await.unwrap();
    let refused = f.cache.put("new", Kind::Image, &payload(200)).await;
    assert_eq!(refused, Err(CacheError::NotEnoughSpace));
    assert_eq!(f.cache.get("old").await, Some(payload(300)));
}

#[tokio::test]
async fn inv_cache_40_plenty_of_space_keeps_the_budget() {
    let limits = care(1000, 500);
    assert_eq!(effective_limits(&limits, 300, Some(1_000_000)).budget, 1000);

    let f = on_disk(limits, 1_000_000).await;
    for key in ["a", "b", "c"] {
        f.put(key, Kind::Image, 200).await;
    }
    f.put("d", Kind::Image, 300).await;
    f.cache.evict_now().await;

    for (key, len) in [("a", 200), ("b", 200), ("c", 200), ("d", 300)] {
        assert_eq!(f.cache.get(key).await, Some(payload(len)), "{key}");
    }
}

#[tokio::test]
async fn inv_cache_40_reserve_zero_is_off() {
    let limits = care(1000, 0);
    assert_eq!(effective_limits(&limits, 300, Some(10)).budget, 1000);

    let f = on_disk(limits, 900).await;
    for key in ["a", "b", "c", "d", "e"] {
        f.put(key, Kind::Image, 150).await;
    }
    f.cache.evict_now().await;

    for key in ["a", "b", "c", "d", "e"] {
        assert_eq!(f.cache.get(key).await, Some(payload(150)), "{key}");
    }
}

#[tokio::test]
async fn inv_cache_40_kind_cap_clamps_to_effective_budget() {
    let limits = Limits { video_budget: Some(800), audio_budget: Some(100), ..care(1000, 500) };
    let effective = effective_limits(&limits, 300, Some(600));
    assert_eq!((effective.budget, effective.image_budget, effective.video_budget, effective.audio_budget), (400, None, Some(400), Some(100)));

    let f = on_disk(limits, 900).await;
    f.put("v1", Kind::Stream, 300).await;
    f.put("v2", Kind::Stream, 300).await;

    assert_eq!(f.cache.get("v1").await, None);
    assert_eq!(f.cache.get("v2").await, Some(payload(300)));
    assert!(f.cache.stats().await.per_kind[&Kind::Stream].bytes <= 400);
}

fn playlist_limits(days: u32) -> Limits {
    Limits { playlist_max_age_days: days, ..care(1_000_000, 0) }
}

#[tokio::test]
async fn inv_cache_41_old_playlist_removed_at_load_and_pass() {
    let f = fixture(playlist_limits(7), &[]).await;
    let evicted = Arc::new(Mutex::new(Vec::new()));
    let seen = evicted.clone();
    f.cache.on_evicted(Arc::new(move |key| seen.lock().unwrap().push(key.to_string())));
    for key in ["https://a.test/old.m3u8", "https://a.test/seg.ts", "https://a.test/kept.m3u8"] {
        f.put(key, Kind::Stream, 20).await;
    }
    f.cache.keep("https://a.test/kept.m3u8");
    f.clock.advance_ms(2 * DAY_MS);
    f.put("https://a.test/fresh.m3u8", Kind::Stream, 20).await;
    f.clock.advance_ms(6 * DAY_MS);

    f.cache.evict_now().await;

    assert!(!f.cache.contains("https://a.test/old.m3u8").await);
    assert_eq!(*evicted.lock().unwrap(), vec!["https://a.test/old.m3u8".to_string()]);
    for key in ["https://a.test/seg.ts", "https://a.test/kept.m3u8", "https://a.test/fresh.m3u8"] {
        assert!(f.cache.contains(key).await, "{key}");
    }

    f.put("https://a.test/late.m3u8", Kind::Stream, 20).await;
    f.cache.flush().await.unwrap();
    f.clock.advance_ms(8 * DAY_MS);
    let options = Options { free_space: Arc::new(Disk { capacity: u64::MAX }), ..options(f.clock.clone(), &[]) };
    let reopened = Cache::open_with(f.dir.path(), playlist_limits(7), options);
    reopened.ready().await;

    assert!(!reopened.contains("https://a.test/late.m3u8").await);
    assert!(!reopened.contains("https://a.test/fresh.m3u8").await);
    assert!(reopened.contains("https://a.test/seg.ts").await);
}

#[tokio::test]
async fn inv_cache_41_zero_is_off() {
    let f = fixture(playlist_limits(0), &[]).await;
    f.put("https://a.test/old.m3u8", Kind::Stream, 20).await;
    f.clock.advance_ms(100 * DAY_MS);

    f.cache.evict_now().await;

    assert!(f.cache.contains("https://a.test/old.m3u8").await);
}
