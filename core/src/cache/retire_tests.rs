use super::test_support::*;
use super::*;
use crate::limits::Limits;
use std::time::Duration;

fn slow(dir: &std::path::Path) -> Cache {
    Cache::open_with(dir, Limits::default(), Options { persist_delay: Duration::from_secs(3600), ..Options::default() })
}

async fn retire(cache: &Cache) {
    let guard = cache.begin_retire();
    cache.finish_retire().await;
    drop(guard);
}

#[tokio::test]
async fn inv_cache_43_a_a_retired_store_keeps_what_it_stored() {
    let f = fixture_with_slow_index(Limits::default()).await;
    f.cache.put("clip", Kind::Image, b"bytes").await.unwrap();
    retire(&f.cache).await;
    let reopened = slow(f.dir.path());
    reopened.ready().await;
    assert_eq!(reopened.get("clip").await.as_deref(), Some(b"bytes".as_slice()));
}

#[tokio::test]
async fn inv_cache_43_b_a_retired_store_never_changes_the_index_again() {
    let f = fixture_with_slow_index(Limits::default()).await;
    f.cache.put("first", Kind::Image, b"a").await.unwrap();
    retire(&f.cache).await;
    let index = f.dir.path().join(super::naming::INDEX_FILE);
    let saved = std::fs::read(&index).unwrap_or_default();
    f.cache.put("second", Kind::Image, b"b").await.unwrap();
    f.cache.flush().await.unwrap();
    assert_eq!(std::fs::read(&index).unwrap_or_default(), saved);
}

#[tokio::test]
async fn inv_cache_43_c_a_new_store_loads_only_after_the_retiring_index_is_written() {
    let f = fixture_with_slow_index(Limits::default()).await;
    let other = tempfile::tempdir().unwrap();
    f.cache.put("clip", Kind::Image, b"bytes").await.unwrap();
    let (resume, receiver) = tokio::sync::oneshot::channel();
    let (entered, paused) = tokio::sync::oneshot::channel();
    *f.cache.inner.save_pause.lock().unwrap() = Some((entered, receiver));
    let guard = f.cache.begin_retire();
    let closing = f.cache.clone();
    let retiring = tokio::spawn(async move {
        closing.finish_retire().await;
        drop(guard);
    });
    paused.await.unwrap();
    let next = slow(f.dir.path());
    let elsewhere = slow(other.path());
    wait_until(|| elsewhere.is_ready() && (next.is_ready() || next.inner.load_waiting.load(std::sync::atomic::Ordering::SeqCst))).await;
    assert!(!next.is_ready(), "the directory was read before the retiring index was written");
    resume.send(()).unwrap();
    retiring.await.unwrap();
    next.ready().await;
    assert_eq!(next.get("clip").await.as_deref(), Some(b"bytes".as_slice()));
}

#[tokio::test]
async fn inv_cache_43_d_a_dropped_retirement_releases_the_directory() {
    let f = fixture_with_slow_index(Limits::default()).await;
    let first = f.cache.begin_retire();
    let second = f.cache.begin_retire();
    let next = slow(f.dir.path());
    wait_until(|| next.inner.load_waiting.load(std::sync::atomic::Ordering::SeqCst)).await;
    drop(first);
    assert!(!next.is_ready(), "one of two retirements released the directory");
    drop(second);
    wait_until(|| next.is_ready()).await;
}

#[tokio::test]
async fn inv_cache_43_g_retiring_a_store_that_still_waits_to_load_does_not_hang() {
    let f = fixture_with_slow_index(Limits::default()).await;
    let older = f.cache.begin_retire();
    let next = slow(f.dir.path());
    wait_until(|| next.inner.load_waiting.load(std::sync::atomic::Ordering::SeqCst)).await;
    let guard = next.begin_retire();
    assert!(crate::test_signal::timeout(Duration::from_secs(10), next.finish_retire()).await.is_ok());
    drop((older, guard));
    wait_until(|| next.is_ready()).await;
}
