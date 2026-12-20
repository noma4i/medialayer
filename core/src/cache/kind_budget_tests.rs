use super::test_support::*;
use super::*;
use crate::limits::{EvictionStrategy, Limits, LimitsError};

fn capped(budget: u64, image: Option<u64>, video: Option<u64>, audio: Option<u64>) -> Limits {
    Limits {
        image_budget: image,
        video_budget: video,
        audio_budget: audio,
        ..limits(budget, 0.8, EvictionStrategy::Lru)
    }
}

async fn bytes(f: &Fixture, kind: Kind) -> u64 {
    f.cache.stats().await.per_kind[&kind].bytes
}

#[tokio::test]
async fn inv_cache_37_video_over_its_cap_keeps_images() {
    let f = fixture(capped(1000, None, Some(100), None), &[]).await;
    for key in ["i1", "i2", "i3"] {
        f.put(key, Kind::Image, 100).await;
    }
    f.put("v1", Kind::Stream, 60).await;
    f.put("v2", Kind::Stream, 60).await;
    f.cache.evict_now().await;

    assert_eq!(f.cache.get("v1").await, None);
    assert_eq!(f.cache.get("v2").await, Some(payload(60)));
    for key in ["i1", "i2", "i3"] {
        assert_eq!(f.cache.get(key).await, Some(payload(100)), "{key}");
    }
}

#[tokio::test]
async fn inv_cache_37_images_over_their_cap_keep_video() {
    let f = fixture(capped(1000, Some(100), None, None), &[]).await;
    f.put("v1", Kind::Stream, 100).await;
    f.put("v2", Kind::Stream, 100).await;
    f.put("i1", Kind::Image, 60).await;
    f.put("i2", Kind::Image, 60).await;
    f.cache.evict_now().await;

    assert_eq!(f.cache.get("i1").await, None);
    assert_eq!(f.cache.get("i2").await, Some(payload(60)));
    assert_eq!(f.cache.get("v1").await, Some(payload(100)));
    assert_eq!(f.cache.get("v2").await, Some(payload(100)));
}

#[tokio::test]
async fn inv_cache_37_mixed_caps() {
    let f = fixture(capped(500, Some(100), None, None), &[]).await;
    for key in ["a1", "a2"] {
        f.put(key, Kind::Audio, 100).await;
    }
    for key in ["v1", "v2"] {
        f.put(key, Kind::Stream, 100).await;
    }
    for key in ["i1", "i2", "i3"] {
        f.put(key, Kind::Image, 50).await;
    }
    f.cache.evict_now().await;

    assert!(bytes(&f, Kind::Image).await <= 100);
    assert_eq!(bytes(&f, Kind::Audio).await, 200);
    assert_eq!(bytes(&f, Kind::Stream).await, 200);
    assert!(f.cache.stats().await.total_bytes <= 500);
}

#[tokio::test]
async fn inv_cache_37_lowered_cap_evicts_to_shrink_to() {
    let f = fixture(limits(1000, 0.8, EvictionStrategy::Lru), &[]).await;
    for key in ["i1", "i2", "i3", "i4"] {
        f.put(key, Kind::Image, 25).await;
    }
    f.put("v1", Kind::Stream, 50).await;

    f.cache
        .set_limits(capped(1000, Some(60), None, None))
        .await
        .unwrap();

    assert_eq!(bytes(&f, Kind::Image).await, 25);
    assert_eq!(f.cache.get("i4").await, Some(payload(25)));
    assert_eq!(f.cache.get("v1").await, Some(payload(50)));
}

#[tokio::test]
async fn inv_cache_37_cap_above_budget_is_refused() {
    let above = capped(100, Some(200), None, None);
    assert_eq!(
        above.validate(),
        Err(LimitsError::KindBudgetAboveBudget {
            field: "image_budget",
            value: 200,
            budget: 100
        })
    );
    let zero = capped(100, None, Some(0), None);
    assert_eq!(
        zero.validate(),
        Err(LimitsError::Zero {
            field: "video_budget"
        })
    );

    let f = fixture(limits(100, 0.8, EvictionStrategy::Lru), &[]).await;
    assert!(f.cache.set_limits(above).await.is_err());
    assert!(f
        .cache
        .set_limits(capped(100, None, None, Some(100)))
        .await
        .is_ok());
}
