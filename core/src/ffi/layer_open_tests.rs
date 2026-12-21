use super::*;
use super::layer_harness::*;
use super::ingress::PlaceInput;
use crate::api::test_support::{assembly, eventually, eventually_async, shared, FakeSettings, MockFactory, MockSlot};
use crate::api::{MediaItem, MediaState, PlayerSlotFactory, SlotCall, LIMITS_KEY};
use crate::fetch::mock::MockFetcher;
use crate::proxy::test_client;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;
use url::Url;

#[test]
fn inv_spec_07_open_applies_the_first_video_forward_headers_to_origin() {
    let dir = tempfile::tempdir().unwrap();
    let origin = Arc::new(Origin::default());
    let parsed = spec_defaults(r#"{"videos":[{"name":"first","forward_headers":["X-Token"]},{"name":"second","forward_headers":["Authorization"]}]}"#.to_string()).unwrap();
    let mut open = config(dir.path(), origin.clone(), shared(), None);
    open.defaults = parsed.defaults;
    open.pool = parsed.pool;
    open.forward_headers = parsed.forward_headers;
    let layer = MediaLayer::open(open).unwrap();
    caller().block_on(async {
        let bytes = layer.fetch_image("https://o.test/p.jpg".to_string(), HashMap::from([
            ("X-Token".to_string(), "selected".to_string()),
            ("Authorization".to_string(), "excluded".to_string()),
        ])).await.unwrap();
        assert_eq!(bytes.bytes, b"origin bytes");
        assert_eq!(origin.seen.lock().unwrap()[0].headers, HashMap::from([("X-Token".to_string(), "selected".to_string()), ("Accept-Encoding".to_string(), "identity".to_string())]));
    });
}

#[tokio::test]
async fn inv_spec_07_assembly_applies_the_first_eviction_override_of_each_kind() {
    for (section, kind) in [("videos", crate::cache::Kind::Stream), ("images", crate::cache::Kind::Image), ("audios", crate::cache::Kind::Audio)] {
        let dir = tempfile::tempdir().unwrap();
        let parsed = spec_defaults(format!(r#"{{"cache":{{"budget":10,"min":1,"evict":"lru"}},"{section}":[{{"name":"first","evict":"largest_first"}},{{"name":"second","evict":"fifo"}}]}}"#)).unwrap();
        let mut config = assembly(dir.path(), Arc::new(MockFetcher::new()), shared());
        config.defaults = parsed.defaults.try_into().unwrap();
        config.pool = parsed.pool.into();
        config.eviction_overrides = [
            (crate::cache::Kind::Stream, parsed.evict_video),
            (crate::cache::Kind::Image, parsed.evict_image),
            (crate::cache::Kind::Audio, parsed.evict_audio),
        ].into_iter().filter_map(|(kind, evict)| evict.map(|evict| (kind, evict.into()))).collect();
        let parts = crate::api::assemble(config).await.unwrap();
        let cache = &parts.cache;
        cache.ready().await;
        cache.put("small", kind, &[1; 2]).await.unwrap();
        cache.put("large", kind, &[2; 7]).await.unwrap();
        cache.put("new", kind, &[3; 4]).await.unwrap();
        assert!(cache.contains("small").await, "{section} evicted the oldest small entry");
        assert!(!cache.contains("large").await);
        assert!(cache.contains("new").await);
    }
}

#[tokio::test]
async fn inv_ffi_02_saved_limits_are_read_once_by_the_assembly_and_never_again() {
    let settings: Arc<FakeSettings> = shared();
    let dir = tempfile::tempdir().unwrap();
    let mut assembled = assembly(dir.path(), Arc::new(MockFetcher::default()), shared::<MockFactory>());
    assembled.settings = settings.clone();
    let reads = || settings.reads.load(std::sync::atomic::Ordering::SeqCst);

    let parts = crate::api::assemble(assembled).await.unwrap();
    assert_eq!(reads(), 1);

    let layer = MediaLayer::from_parts(None, Handle::current(), parts, None, crate::identity::KeyRule::default());
    assert_eq!(reads(), 1);
    layer.limits().await.unwrap();
    layer.stats().await.unwrap();
    assert_eq!(reads(), 1);
}

#[test]
fn inv_ffi_02_open_wires_the_real_parts_so_limits_reach_the_store_and_stats_answer() {
    let dir = tempfile::tempdir().unwrap();
    let settings: Arc<FakeSettings> = shared();
    let caller = caller();

    let layer = MediaLayer::open(config(dir.path(), Arc::new(Offline), settings.clone(), None)).unwrap();
    let smaller = Limits { budget: 512 * 1024 * 1024, ..default_limits() };
    let (limits, stats) = caller.block_on(async {
        layer.set_limits(smaller.clone()).await.unwrap();
        (layer.limits().await.unwrap(), layer.stats().await.unwrap())
    });

    assert_eq!(limits, smaller);
    assert!(settings.writes.lock().unwrap().iter().any(|(key, value)| key == LIMITS_KEY && value.contains("budget=536870912")));
    assert_eq!((stats.total_bytes, stats.file_count), (0, 0));
}

#[test]
fn inv_ffi_02_a_play_url_routes_the_platform_fetcher_through_the_proxy_into_the_disk_cache_and_purge_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let origin = Arc::new(Origin::default());
    let layer = MediaLayer::open(config(dir.path(), origin.clone(), shared::<FakeSettings>(), None)).unwrap();
    let source = MediaItem {
        headers: HashMap::from([("Authorization".to_string(), "token".to_string())]),
        ..MediaItem::bare_video("https://o.test/clip.mp4")
    };
    let caller = caller();

    let route = caller.block_on(layer.read_route(source.clone())).unwrap();
    let parsed = Url::parse(&route.url).unwrap();
    let port = parsed.port().unwrap();
    let reply = caller.block_on(test_client::get(port, &format!("{}?{}", parsed.path(), parsed.query().unwrap_or_default())));
    let stored = caller.block_on(async {
        eventually_async(|| async { layer.stats().await.unwrap().file_count > 0 }).await;
        layer.stats().await.unwrap().file_count
    });
    caller.block_on(layer.purge(source.url.clone())).unwrap();

    assert_eq!(reply.body, b"origin bytes");
    assert_eq!(origin.seen.lock().unwrap()[0].headers.get("Authorization").map(String::as_str), Some("token"));
    assert_eq!(stored, 1);
    assert_eq!(caller.block_on(layer.stats()).unwrap().file_count, 0);
    assert_eq!(caller.block_on(layer.refresh_route(source, route.clone())).unwrap(), route);
}

#[test]
fn inv_ffi_02_declarations_reach_the_platform_slots_and_the_player_events_move_the_state() {
    let dir = tempfile::tempdir().unwrap();
    let factory: Arc<MockFactory> = Arc::default();
    let slots: Arc<dyn PlayerSlotFactory> = factory.clone();
    let layer = MediaLayer::open(config(dir.path(), Arc::new(Offline), shared::<FakeSettings>(), Some(slots))).unwrap();
    let url = "https://o.test/v1.mp4";
    let seen = Arc::new(Seen(Mutex::new(Vec::new())));
    let _subscription = layer.subscribe_state(url.to_string(), seen.clone()).unwrap();
    let caller = caller();

    let _ring = ring(&layer, 1, (0..3).map(|index| Some(MediaItem::bare_video(&format!("https://o.test/v{index}.mp4")))).collect());
    layer.set_muted_all(true).unwrap();
    let _place = place(&layer, url, PlaceInput { playing: true, visible: true, ..PlaceInput::default() });
    caller.block_on(eventually(|| factory.slot_holding(url).is_some_and(|(_, slot)| slot.calls().contains(&SlotCall::Play))));
    let (index, slot): (u32, Arc<MockSlot>) = factory.slot_holding(url).unwrap();
    layer.player_events().ready(index, slot.generation());

    caller.block_on(eventually(|| seen.0.lock().unwrap().last() == Some(&MediaState::Ready)));
    caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Mute)));
    layer.release_all().unwrap();
    caller.block_on(eventually(|| slot.calls().last() == Some(&SlotCall::Unload)));
}

#[test]
fn inv_ffi_02_a_cache_write_reaches_a_stats_subscriber_without_any_controls_call() {
    let dir = tempfile::tempdir().unwrap();
    let caller = caller();
    let (layer, cache) = caller.block_on(async {
        let assembled = assembly(dir.path(), Arc::new(MockFetcher::default()), shared::<MockFactory>());
        let parts = crate::api::assemble(assembled).await.unwrap();
        let cache = parts.cache.clone();
        (MediaLayer::from_parts(None, Handle::current(), parts, None, crate::identity::KeyRule::default()), cache)
    });
    let totals = Arc::new(Totals(Mutex::new(Vec::new())));
    let _subscription = layer.subscribe_stats(totals.clone()).unwrap();

    caller.block_on(async {
        cache.put("https://o.test/a.jpg", crate::cache::Kind::Image, &[1; 500]).await.unwrap();
        eventually_async(|| async { totals.0.lock().unwrap().last() == Some(&500) }).await;
    });
}

#[derive(Default)]
struct CountingReleaser(std::sync::atomic::AtomicUsize);

#[async_trait]
impl MemoryReleaser for CountingReleaser {
    async fn shutdown(&self) {}

    fn drop_memory_caches(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        crate::test_signal::fire();
    }
}

#[test]
fn inv_ffi_02_a_critical_memory_warning_reaches_the_platform_memory_releaser() {
    let dir = tempfile::tempdir().unwrap();
    let releaser: Arc<CountingReleaser> = shared();
    let mut open = config(dir.path(), Arc::new(Offline), shared::<FakeSettings>(), None);
    open.memory_releaser = Some(releaser.clone());
    let layer = MediaLayer::open(open).unwrap();

    layer.player_events().memory_warning(crate::api::Pressure::Critical);

    caller().block_on(eventually(|| releaser.0.load(std::sync::atomic::Ordering::SeqCst) == 1));
    assert_eq!(releaser.0.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn inv_pool_09_background_unloads_every_platform_slot_including_the_playing_one_and_drops_the_image_memory_cache() {
    let dir = tempfile::tempdir().unwrap();
    let factory: Arc<MockFactory> = Arc::default();
    let slots: Arc<dyn PlayerSlotFactory> = factory.clone();
    let releaser: Arc<CountingReleaser> = shared();
    let mut open = config(dir.path(), Arc::new(Offline), shared::<FakeSettings>(), Some(slots));
    open.memory_releaser = Some(releaser.clone());
    let layer = MediaLayer::open(open).unwrap();
    let urls: Vec<String> = (0..3).map(|index| format!("https://o.test/v{index}.mp4")).collect();
    let caller = caller();
    let _ring = ring(&layer, 1, urls.iter().map(|url| Some(MediaItem::bare_video(url))).collect());
    let _place = place(&layer, &urls[1], PlaceInput { playing: true, visible: true, ..PlaceInput::default() });
    caller.block_on(eventually(|| factory.slot_holding(&urls[1]).is_some_and(|(_, slot)| slot.calls().contains(&SlotCall::Play))));

    layer.player_events().background();

    let drops = || releaser.0.load(std::sync::atomic::Ordering::SeqCst);
    caller.block_on(eventually(|| drops() == 1 && urls.iter().all(|url| factory.slot_holding(url).is_none())));
}

struct RangedOrigin {
    length: std::sync::atomic::AtomicUsize,
    gate: Mutex<Option<Arc<tokio::sync::Notify>>>,
    seen: Mutex<Vec<String>>,
}

impl RangedOrigin {
    fn with_length(length: usize) -> Arc<RangedOrigin> {
        Arc::new(RangedOrigin { length: length.into(), gate: Mutex::new(None), seen: Mutex::new(Vec::new()) })
    }
}

#[async_trait]
impl Fetcher for RangedOrigin {
    async fn fetch(&self, request: super::FetchRequest) -> Result<super::FetchResponse, crate::api::MediaError> {
        use std::sync::atomic::Ordering;
        self.seen.lock().unwrap().push(request.url.clone());
        let held = self.gate.lock().unwrap().clone();
        let length = self.length.load(Ordering::SeqCst);
        if let Some(gate) = held {
            gate.notified().await;
        }
        let whole: Vec<u8> = (0..length).map(|index| (index % 251) as u8).collect();
        let mut headers = HashMap::from([("Content-Type".to_string(), "video/mp4".to_string())]);
        let (status, body) = match request.range_start {
            None => (200, whole),
            Some(start) if start as usize >= length => {
                headers.insert("Content-Range".to_string(), format!("bytes */{length}"));
                (416, Vec::new())
            }
            Some(start) => {
                let end = request.range_end.map_or(length - 1, |end| (end as usize).min(length - 1));
                headers.insert("Content-Range".to_string(), format!("bytes {start}-{end}/{length}"));
                (206, whole[start as usize..=end].to_vec())
            }
        };
        headers.insert("Content-Length".to_string(), body.len().to_string());
        Ok(super::FetchResponse { status, headers, body: Arc::new(Served(Mutex::new(Some(body)))) })
    }
}

fn range_of(caller: &tokio::runtime::Runtime, route: &crate::api::PlaybackRoute, range: &'static str) -> test_client::Reply {
    let parsed = Url::parse(&route.url).unwrap();
    let target = format!("{}?{}", parsed.path(), parsed.query().unwrap_or_default());
    caller.block_on(test_client::request(parsed.port().unwrap(), "GET", &target, &[("Range", range)]))
}

fn assert_new_tail(reply: &test_client::Reply, label: &str) {
    assert_eq!(reply.status, 206, "{label}");
    assert_eq!(reply.header("Content-Range"), Some("bytes 3000-3499/4000"), "{label}");
    assert_eq!(reply.body, (3000..3500).map(|index| (index % 251) as u8).collect::<Vec<u8>>(), "{label}");
}

#[test]
fn inv_ffi_02_reset_controls_drop_the_cached_length_and_the_old_tone() {
    const VIDEO: &str = "https://o.test/clip.mp4";
    const IMAGE: &str = "https://o.test/p.jpg";
    const HASH: &str = "LEHV6nWB2yk8pyo0adR*.7kCMdnj";
    for arm in ["purge", "clear_none", "reset_user_data"] {
        let dir = tempfile::tempdir().unwrap();
        let origin = RangedOrigin::with_length(2000);
        let layer = MediaLayer::open(config(dir.path(), origin.clone(), shared::<FakeSettings>(), None)).unwrap();
        let caller = caller();
        let hashed = MediaItem { blur_hash: Some(HASH.to_string()), ..MediaItem::bare(IMAGE, crate::api::Kind::Image) };
        let plain = MediaItem::bare(IMAGE, crate::api::Kind::Image);

        let route = caller.block_on(layer.read_route(MediaItem::bare_video(VIDEO))).unwrap();
        let first = range_of(&caller, &route, "bytes=1000-1999");
        assert_eq!((first.status, first.body.len()), (206, 1000), "{arm} initial");
        caller.block_on(eventually_async(|| async { layer.stats().await.unwrap().file_count > 0 }));
        assert!(caller.block_on(layer.tone(hashed, 0.15)).unwrap().is_some(), "{arm} primed tone");

        match arm {
            "purge" => caller.block_on(async {
                layer.purge(VIDEO.to_string()).await.unwrap();
                layer.purge(IMAGE.to_string()).await.unwrap();
            }),
            "clear_none" => caller.block_on(layer.clear(None)).unwrap(),
            _ => caller.block_on(layer.reset_user_data()).unwrap(),
        }
        origin.length.store(4000, std::sync::atomic::Ordering::SeqCst);

        let route = caller.block_on(layer.refresh_route(MediaItem::bare_video(VIDEO), route)).unwrap();
        assert_new_tail(&range_of(&caller, &route, "bytes=3000-3499"), arm);
        let fresh = caller.block_on(layer.read_route(MediaItem::bare_video("https://o.test/fresh.mp4"))).unwrap();
        assert_new_tail(&range_of(&caller, &fresh, "bytes=3000-3499"), "fresh url");
        assert!(caller.block_on(layer.tone(plain, 0.15)).unwrap().is_none(), "{arm} old tone");
    }
}

#[test]
fn inv_cache_38_open_refuses_an_invalid_rewrite_pattern_and_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut open = config(dir.path(), RangedOrigin::with_length(10), shared::<FakeSettings>(), None);
    open.cache_key_rewrites = vec![super::KeyRewrite { pattern: "(unclosed".to_string(), replacement: String::new() }];

    let error = MediaLayer::open(open).err().expect("open must refuse");

    assert!(matches!(&error, crate::api::MediaError::InvalidSpec { detail } if detail.contains("(unclosed")), "{error:?}");
}

struct Ladder;

#[async_trait]
impl Fetcher for Ladder {
    async fn fetch(&self, _request: super::FetchRequest) -> Result<super::FetchResponse, crate::api::MediaError> {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2000\nhd.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nsd.m3u8\n";
        let body = Arc::new(Served(Mutex::new(Some(master.as_bytes().to_vec()))));
        Ok(super::FetchResponse { status: 200, headers: HashMap::new(), body })
    }
}

#[test]
fn inv_proxy_51_the_open_option_reaches_the_proxy() {
    for (adaptive_bitrate, served) in [(false, 1), (true, 2)] {
        let dir = tempfile::tempdir().unwrap();
        let mut open = config(dir.path(), Arc::new(Ladder), shared::<FakeSettings>(), None);
        open.adaptive_bitrate = adaptive_bitrate;
        let layer = MediaLayer::open(open).unwrap();
        let caller = caller();

        let route = caller.block_on(layer.read_route(MediaItem::bare_video("https://o.test/master.m3u8"))).unwrap();
        let master = range_of(&caller, &route, "bytes=0-").text();

        assert_eq!(master.matches("#EXT-X-STREAM-INF").count(), served, "{master}");
    }
}

#[test]
fn inv_ffi_02_reset_purge_drops_the_url_and_its_namespace_variants_but_not_a_neighbor() {
    const VIDEO: &str = "https://o.test/clip.mp4";
    const NEIGHBOR: &str = "https://o.test/clip.mp42";
    let dir = tempfile::tempdir().unwrap();
    let origin = RangedOrigin::with_length(2000);
    let mut open = config(dir.path(), origin.clone(), shared::<FakeSettings>(), None);
    open.namespace_headers = vec!["X-Tenant".to_string()];
    let layer = MediaLayer::open(open).unwrap();
    let caller = caller();
    let tenant = |name: &str| MediaItem { headers: HashMap::from([("X-Tenant".to_string(), name.to_string())]), ..MediaItem::bare_video(VIDEO) };
    let items = [tenant("a"), tenant("b"), MediaItem::bare_video(NEIGHBOR)];

    let mut routes = Vec::new();
    for item in &items {
        let route = caller.block_on(layer.read_route(item.clone())).unwrap();
        assert_eq!(range_of(&caller, &route, "bytes=1000-1999").status, 206);
        routes.push(route);
    }
    caller.block_on(layer.purge(VIDEO.to_string())).unwrap();
    origin.length.store(4000, std::sync::atomic::Ordering::SeqCst);

    for index in 0..2 {
        let route = caller.block_on(layer.refresh_route(items[index].clone(), routes[index].clone())).unwrap();
        assert_new_tail(&range_of(&caller, &route, "bytes=3000-3499"), &format!("variant {index}"));
    }
    let neighbor = caller.block_on(layer.refresh_route(items[2].clone(), routes[2].clone())).unwrap();
    assert_eq!(range_of(&caller, &neighbor, "bytes=3000-3499").status, 416, "the neighbor keeps its own length");
}

#[test]
fn inv_ffi_02_reset_a_load_that_began_before_a_purge_does_not_restore_the_old_length() {
    const VIDEO: &str = "https://o.test/clip.mp4";
    let dir = tempfile::tempdir().unwrap();
    let origin = RangedOrigin::with_length(2000);
    let layer = MediaLayer::open(config(dir.path(), origin.clone(), shared::<FakeSettings>(), None)).unwrap();
    let caller = caller();
    let route = caller.block_on(layer.read_route(MediaItem::bare_video(VIDEO))).unwrap();
    let gate = Arc::new(tokio::sync::Notify::new());
    *origin.gate.lock().unwrap() = Some(gate.clone());

    let started = route.clone();
    let late = std::thread::spawn(move || {
        let parsed = Url::parse(&started.url).unwrap();
        let target = format!("{}?{}", parsed.path(), parsed.query().unwrap_or_default());
        tokio::runtime::Runtime::new().unwrap().block_on(test_client::request(parsed.port().unwrap(), "GET", &target, &[("Range", "bytes=1000-1999")]))
    });
    caller.block_on(eventually(|| !origin.seen.lock().unwrap().is_empty()));
    caller.block_on(layer.purge(VIDEO.to_string())).unwrap();
    origin.length.store(4000, std::sync::atomic::Ordering::SeqCst);
    *origin.gate.lock().unwrap() = None;
    gate.notify_waiters();
    gate.notify_one();
    late.join().unwrap();

    let route = caller.block_on(layer.refresh_route(MediaItem::bare_video(VIDEO), route)).unwrap();
    assert_new_tail(&range_of(&caller, &route, "bytes=3000-3499"), "after the late load");
}
