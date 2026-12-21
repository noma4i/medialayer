use super::ingress_harness::config;
use super::{Pause, PlaceInput};
use crate::api::test_support::{eventually, eventually_async};
use crate::api::{ImageRetryConfig, Kind, MediaError, MediaItem, MediaState, PlaybackState};
use crate::ffi::{BodyReader, FetchRequest, FetchResponse, Fetcher, MediaLayer, MediaPlace, PlaybackListener, StateListener};
use crate::prefetch::{CacheStrategy, Outcome};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

const SHORT: ImageRetryConfig = ImageRetryConfig { delays_ms: [80; 4], gap_ms: 150 };

#[derive(Clone, Copy)]
enum Network {
    Offline,
    Status(u16),
    Oversize,
    Serving,
}

struct Web(Mutex<Network>, AtomicUsize, Barrier);

/// Holds every `blocker` request until opened; such a request is not counted as an origin request of the test.
#[derive(Default)]
struct Barrier {
    held: AtomicUsize,
    open: AtomicBool,
    opened: Notify,
}

impl Barrier {
    async fn pass(&self) {
        let opened = self.opened.notified();
        tokio::pin!(opened);
        opened.as_mut().enable();
        self.held.fetch_add(1, Ordering::SeqCst);
        crate::test_signal::fire();
        if !self.open.load(Ordering::SeqCst) {
            opened.await;
        }
    }

    fn lift(&self) {
        self.open.store(true, Ordering::SeqCst);
        self.opened.notify_waiters();
    }
}

struct Chunks(Mutex<Vec<Vec<u8>>>);

#[async_trait::async_trait]
impl BodyReader for Chunks {
    async fn next_chunk(&self) -> Result<Option<Vec<u8>>, MediaError> {
        Ok(self.0.lock().unwrap().pop())
    }

    fn release(&self) {}
}

#[async_trait::async_trait]
impl Fetcher for Web {
    async fn fetch(&self, request: FetchRequest) -> Result<FetchResponse, MediaError> {
        if request.url.contains("blocker") {
            self.2.pass().await;
            return Ok(FetchResponse { status: 200, headers: HashMap::from([("Content-Type".to_string(), "image/jpeg".to_string())]), body: Arc::new(Chunks(Mutex::new(vec![b"image bytes".to_vec()]))) });
        }
        self.1.fetch_add(1, Ordering::SeqCst);
        let (status, chunks) = match *self.0.lock().unwrap() {
            Network::Offline => return Err(MediaError::Fetch { detail: "offline".to_string() }),
            Network::Status(status) => (status, Vec::new()),
            Network::Oversize => (200, vec![vec![0; 9 << 20], vec![0; 9 << 20]]),
            Network::Serving => (200, vec![b"image bytes".to_vec()]),
        };
        Ok(FetchResponse { status, headers: HashMap::from([("Content-Type".to_string(), "image/jpeg".to_string())]), body: Arc::new(Chunks(Mutex::new(chunks))) })
    }
}

#[derive(Default)]
struct States(Mutex<Vec<MediaState>>);

impl StateListener for States {
    fn changed(&self, state: MediaState) {
        self.0.lock().unwrap().push(state);
        crate::test_signal::fire();
    }
    fn failed(&self, _: MediaError) {}
}

#[derive(Default)]
struct Attempts(Mutex<Vec<u64>>);

impl PlaybackListener for Attempts {
    fn changed(&self, state: PlaybackState) {
        self.0.lock().unwrap().push(state.attempt);
        crate::test_signal::fire();
    }
    fn failed(&self, _: MediaError) {}
}

struct Screen {
    layer: Arc<MediaLayer>,
    web: Arc<Web>,
    caller: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

struct Tile {
    url: String,
    place: Arc<MediaPlace>,
    states: Arc<States>,
    attempts: Arc<Attempts>,
    _held: Vec<Arc<crate::api::Subscription>>,
}

fn visible() -> PlaceInput {
    PlaceInput { visible: true, ..PlaceInput::default() }
}

impl Screen {
    fn new(network: Network, retry: ImageRetryConfig) -> Screen {
        let dir = tempfile::tempdir().unwrap();
        let web = Arc::new(Web(Mutex::new(network), AtomicUsize::new(0), Barrier::default()));
        let mut open = config(dir.path(), None, None);
        open.fetcher = web.clone();
        let layer = MediaLayer::build_retrying(open, Pause::new(), retry).unwrap();
        let caller = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        caller.block_on(layer.limits()).unwrap();
        Screen { layer, web, caller, _dir: dir }
    }

    fn network(&self, network: Network) {
        *self.web.0.lock().unwrap() = network;
    }

    fn tile(&self, name: &str) -> Tile {
        self.place(MediaItem::bare(&format!("https://o.test/{name}.jpg"), Kind::Image))
    }

    fn place(&self, item: MediaItem) -> Tile {
        let url = item.url.clone();
        let states = Arc::new(States::default());
        let state = self.layer.subscribe_state(url.clone(), states.clone()).unwrap();
        let place = self.layer.open_place(item).unwrap();
        place.update(visible()).unwrap();
        let attempts = Arc::new(Attempts::default());
        let playback = place.subscribe_playback(attempts.clone()).unwrap();
        self.state_is(&states, MediaState::Loading);
        Tile { url, place, states, attempts, _held: vec![state, playback] }
    }

    /// A tile whose app never listens to the media state.
    fn unobserved(&self, name: &str) -> Tile {
        let url = format!("https://o.test/{name}.jpg");
        let place = self.layer.open_place(MediaItem::bare(&url, Kind::Image)).unwrap();
        place.update(visible()).unwrap();
        let attempts = Arc::new(Attempts::default());
        let playback = place.subscribe_playback(attempts.clone()).unwrap();
        self.settle();
        Tile { url, place, states: Arc::default(), attempts, _held: vec![playback] }
    }

    fn hide(&self, tile: &Tile) {
        tile.place.update(PlaceInput::default()).unwrap();
        self.settle();
    }

    fn show(&self, tile: &Tile) {
        tile.place.update(visible()).unwrap();
        self.settle();
    }

    fn signals(&self) {
        let events = self.layer.player_events();
        events.background();
        events.foreground();
        events.network_available();
        self.settle();
    }

    fn state_is(&self, states: &States, state: MediaState) {
        self.caller.block_on(eventually(|| states.0.lock().unwrap().last() == Some(&state)));
    }

    /// What a platform does for a mounted image: reports the load, fetches, reports the outcome.
    fn load(&self, tile: &Tile) {
        tile.place.item_state(MediaState::Loading).unwrap();
        let outcome = self.caller.block_on(self.layer.fetch_image(tile.url.clone(), HashMap::new()));
        let state = outcome.map_or_else(|error| MediaState::Failed { detail: error.to_string() }, |_| MediaState::Ready);
        tile.place.item_state(state).unwrap();
        self.settle();
    }

    /// Every declaration made before this call is applied when it returns.
    fn settle(&self) {
        self.caller.block_on(self.layer.stats()).unwrap();
    }

    fn attempt_is(&self, tile: &Tile, attempt: u64) {
        self.caller.block_on(eventually(|| tile.attempts.0.lock().unwrap().last() == Some(&attempt)));
    }

    fn state_is_failed(&self, tile: &Tile) {
        self.caller.block_on(eventually(|| matches!(tile.states.0.lock().unwrap().last(), Some(MediaState::Failed { .. }))));
    }

    fn due(&self) -> Option<u64> {
        self.settle();
        self.caller.block_on(self.layer.controlled(|assembled| async move { *assembled.retry_due.lock().unwrap() })).unwrap()
    }

    /// Fails the first load and the 4 timed tries that follow it.
    fn spend(&self, tile: &Tile, attempt: u64) {
        for tried in 0..5 {
            self.load(tile);
            if tried < 4 {
                self.attempt_is(tile, attempt + tried + 1);
            }
        }
        assert_eq!(self.due(), None, "the tries are spent");
    }

    fn attempt(tile: &Tile) -> u64 {
        tile.attempts.0.lock().unwrap().last().copied().unwrap_or(0)
    }
}

#[test]
fn inv_image_122_a_visible_image_that_failed_offline_loads_again_by_itself() {
    let screen = Screen::new(Network::Offline, SHORT);
    let tile = screen.tile("a");

    screen.load(&tile);
    screen.attempt_is(&tile, 1);
    screen.state_is(&tile.states, MediaState::Loading);
    screen.network(Network::Serving);
    screen.load(&tile);
    screen.state_is(&tile.states, MediaState::Ready);

    assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 1), "a shown image keeps a try");
}

#[test]
fn inv_image_122_only_a_transient_cause_is_loaded_again() {
    let screen = Screen::new(Network::Serving, SHORT);
    for (name, network) in [("missing", Network::Status(404)), ("oversize", Network::Oversize)] {
        screen.network(network);
        let tile = screen.tile(name);
        screen.load(&tile);
        screen.state_is_failed(&tile);
        assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 0), "{name}");
    }
    screen.network(Network::Serving);
    let refused = screen.tile("refused");
    screen.load(&refused);
    refused.place.item_state(MediaState::Failed { detail: "the decoder refused the bytes".to_string() }).unwrap();
    screen.settle();
    assert_eq!((screen.due(), Screen::attempt(&refused)), (None, 0), "a decode refusal");

    screen.network(Network::Status(503));
    let busy = screen.tile("busy");
    screen.load(&busy);
    screen.attempt_is(&busy, 1);
}

#[test]
fn inv_image_122_a_hidden_image_keeps_no_due_time() {
    let screen = Screen::new(Network::Offline, ImageRetryConfig { delays_ms: [60_000; 4], gap_ms: 60_000 });
    let tile = screen.tile("a");
    screen.load(&tile);
    assert!(screen.due().is_some());

    tile.place.update(PlaceInput::default()).unwrap();
    screen.settle();

    assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 0));
}

const SLOW: ImageRetryConfig = ImageRetryConfig { delays_ms: [60_000, 600_000, 600_000, 600_000], gap_ms: 600_000 };

#[test]
fn inv_image_122_another_loaded_image_inside_the_gap_leaves_spent_tries() {
    let screen = Screen::new(Network::Offline, ImageRetryConfig { delays_ms: [1; 4], gap_ms: 600_000 });
    let tile = screen.tile("a");
    screen.spend(&tile, 0);

    screen.network(Network::Serving);
    screen.load(&screen.tile("b"));

    assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 4));
}

#[test]
fn inv_image_122_spent_tries_come_back_with_the_network_and_with_another_loaded_image() {
    let screen = Screen::new(Network::Offline, ImageRetryConfig { delays_ms: [1; 4], gap_ms: 0 });
    let tile = screen.tile("a");
    screen.spend(&tile, 0);
    screen.layer.player_events().network_available();
    screen.attempt_is(&tile, 5);

    screen.spend(&tile, 5);
    screen.network(Network::Serving);
    screen.load(&screen.tile("b"));
    screen.attempt_is(&tile, 10);

    assert_eq!(screen.due(), None, "the try of another loaded image set a timer");
}

#[test]
fn inv_image_122_a_transient_failure_that_returns_on_screen_loads_once_and_starts_the_schedule_anew() {
    for network in [Network::Offline, Network::Status(503)] {
        let screen = Screen::new(network, SLOW);
        let tile = screen.tile("a");
        screen.load(&tile);
        screen.state_is_failed(&tile);
        let first = screen.due().expect("the failure is not scheduled");

        screen.hide(&tile);
        screen.state_is(&tile.states, MediaState::Idle);
        screen.signals();
        assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 0), "a hidden image asked for work");

        screen.show(&tile);
        screen.attempt_is(&tile, 1);
        screen.state_is(&tile.states, MediaState::Loading);
        screen.load(&tile);
        let again = screen.due().expect("the new failure is not scheduled");
        assert!(again >= first && again < 600_000, "not the first delay from the new failure: {first} then {again}");

        screen.hide(&tile);
        screen.show(&tile);
        screen.attempt_is(&tile, 2);
        screen.state_is(&tile.states, MediaState::Loading);
        assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 2));
    }
}

#[test]
fn inv_image_122_a_permanent_failure_returns_on_screen_as_failed_until_the_app_retries() {
    let screen = Screen::new(Network::Status(404), SLOW);
    let tile = screen.tile("a");
    screen.load(&tile);
    screen.state_is_failed(&tile);

    screen.hide(&tile);
    screen.state_is(&tile.states, MediaState::Idle);
    screen.show(&tile);
    screen.signals();
    screen.state_is_failed(&tile);
    assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 0));

    screen.caller.block_on(screen.layer.retry(MediaItem::bare(&tile.url, Kind::Image))).unwrap();
    screen.attempt_is(&tile, 1);
    screen.state_is(&tile.states, MediaState::Loading);
    screen.load(&tile);
    screen.hide(&tile);
    screen.show(&tile);
    screen.state_is_failed(&tile);
    assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 1));
}

#[test]
fn inv_image_122_same_whole_held_image_that_failed_for_good_is_not_requested_again_on_return() {
    let screen = Screen::new(Network::Status(404), SLOW);
    let item = MediaItem { strategy: CacheStrategy::Whole, ..MediaItem::bare("https://o.test/a.jpg", Kind::Image) };
    let mut settled = screen.caller.block_on(screen.layer.controlled(|assembled| async move { assembled.stage.settled() })).unwrap();
    let requested = || screen.caller.block_on(screen.layer.controlled(|assembled| async move { assembled.stage.prefetch_counters().requested })).unwrap();
    let tile = screen.place(item.clone());
    let whole = screen.caller.block_on(crate::test_signal::timeout(Duration::from_secs(10), settled.recv())).unwrap().unwrap();
    assert_eq!(whole.url, item.url);
    assert!(matches!(whole.outcome, Outcome::Failed(_)), "{:?}", whole.outcome);
    screen.load(&tile);
    screen.state_is_failed(&tile);

    let before = requested();
    screen.hide(&tile);
    screen.state_is(&tile.states, MediaState::Idle);
    screen.show(&tile);
    screen.state_is_failed(&tile);
    assert_eq!((requested() - before, screen.due(), Screen::attempt(&tile)), (0, None, 0), "the same image returned");

    let before = requested();
    let mut settled = screen.caller.block_on(screen.layer.controlled(|assembled| async move { assembled.stage.settled() })).unwrap();
    screen.caller.block_on(screen.layer.retry(item.clone())).unwrap();
    screen.attempt_is(&tile, 1);
    assert_eq!(requested() - before, 1, "a manual retry");
    let manual = screen.caller.block_on(crate::test_signal::timeout(Duration::from_secs(10), settled.recv())).unwrap().unwrap();
    assert_eq!(manual.url, item.url);

    screen.hide(&tile);
    tile.place.release();
    screen.settle();
    let before = requested();
    let fresh = screen.place(item);
    screen.settle();
    assert_eq!((requested() - before, Screen::attempt(&fresh)), (1, 0), "a new identity after the last release");
}

#[test]
fn inv_image_122_a_shown_whole_image_asks_the_origin_once_per_try() {
    let screen = Screen::new(Network::Status(503), SHORT);
    let counters = || screen.layer.controlled(|assembled| async move { (assembled.stage.prefetch_counters().failed, assembled.stage.prefetch_live_tasks()) });
    let gets = || screen.web.1.load(Ordering::SeqCst);
    let whole = |url: &str| screen.place(MediaItem { strategy: CacheStrategy::Whole, ..MediaItem::bare(url, Kind::Image) });
    // The order of the trace: the whole load settles before the platform asks.
    let settled = |failed: u64| screen.caller.block_on(eventually_async(|| async { counters().await.unwrap().0 == failed }));

    let tile = whole("https://o.test/a.jpg");
    for tried in 0..5 {
        settled(tried + 1);
        screen.load(&tile);
        assert_eq!(gets() as u64, tried + 1, "one origin request per try");
        if tried < 4 {
            screen.attempt_is(&tile, tried + 1);
        }
    }
    let live = screen.caller.block_on(counters()).unwrap().1;
    assert_eq!((screen.due(), live, gets()), (None, 0, 5), "spent tries leave no timed repeat");

    screen.layer.player_events().background();
    screen.layer.player_events().foreground();
    screen.attempt_is(&tile, 5);
    settled(6);
    assert_eq!(gets(), 6, "one foreground retry");
    screen.network(Network::Serving);
    screen.load(&tile);
    screen.attempt_is(&tile, 6);
    screen.load(&tile);
    screen.state_is(&tile.states, MediaState::Ready);
    assert_eq!(gets(), 7, "503 then 200");

    screen.network(Network::Status(404));
    let missing = whole("https://o.test/missing.jpg");
    settled(7);
    screen.load(&missing);
    screen.state_is_failed(&missing);
    assert_eq!((gets(), screen.due()), (8, None), "a fast 404 is not asked twice");
}

#[test]
fn inv_image_122_queued_whole_demand_first() {
    let screen = Screen::new(Network::Status(503), SLOW);
    let limits = screen.caller.block_on(screen.layer.limits()).unwrap();
    screen.caller.block_on(screen.layer.set_limits(crate::ffi::Limits { max_concurrent: 8, ..limits })).unwrap();
    let whole = |name: &str| screen.place(MediaItem { strategy: CacheStrategy::Whole, ..MediaItem::bare(&format!("https://o.test/{name}.jpg"), Kind::Image) });
    let live = || screen.layer.controlled(|assembled| async move { assembled.stage.prefetch_live_tasks() });
    let gets = || screen.web.1.load(Ordering::SeqCst);
    // Both whole image permits are taken before the poster is declared.
    let _blockers = [whole("blocker-a"), whole("blocker-b")];
    screen.caller.block_on(eventually(|| screen.web.2.held.load(Ordering::SeqCst) == 2));

    let poster = whole("poster");
    screen.settle();
    assert_eq!(gets(), 0, "the poster waits in the whole queue");
    screen.load(&poster);
    screen.state_is_failed(&poster);
    assert_eq!(gets(), 1, "the demand does not wait for the queue");

    screen.web.2.lift();
    screen.caller.block_on(eventually_async(|| async { live().await.unwrap() == 0 }));
    assert_eq!((gets(), Screen::attempt(&poster)), (1, 0), "one origin request for this try");
}

#[test]
fn inv_image_122_a_failure_that_arrives_while_hidden_loads_once_in_the_foreground() {
    let screen = Screen::new(Network::Offline, SLOW);
    let tile = screen.tile("a");
    tile.place.item_state(MediaState::Loading).unwrap();
    screen.hide(&tile);
    let error = screen.caller.block_on(screen.layer.fetch_image(tile.url.clone(), HashMap::new())).unwrap_err().to_string();
    tile.place.item_state(MediaState::Failed { detail: error }).unwrap();
    assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 0));

    screen.layer.player_events().background();
    screen.show(&tile);
    assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 0), "a load in the background");

    screen.layer.player_events().foreground();
    screen.attempt_is(&tile, 1);
    screen.settle();
    assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 1));
}

#[test]
fn inv_image_122_the_attempt_lives_while_a_place_owns_the_image_and_ends_with_the_last_one() {
    let screen = Screen::new(Network::Offline, SLOW);
    let tile = screen.unobserved("a");
    screen.load(&tile);
    screen.hide(&tile);
    screen.show(&tile);
    screen.attempt_is(&tile, 1);
    screen.load(&tile);
    screen.hide(&tile);
    screen.show(&tile);
    screen.attempt_is(&tile, 2);

    screen.load(&tile);
    screen.hide(&tile);
    tile.place.release();
    let fresh = screen.tile("a");

    screen.state_is(&fresh.states, MediaState::Loading);
    screen.settle();
    assert_eq!((screen.due(), Screen::attempt(&fresh)), (None, 0));
}

#[test]
fn inv_image_122_2_places_of_one_key_share_1_retry() {
    let screen = Screen::new(Network::Offline, SHORT);
    let first = screen.tile("a");
    let second = screen.tile("a");
    for place in [&first.place, &second.place] {
        place.item_state(MediaState::Loading).unwrap();
    }
    let errors = [&first, &second].map(|tile| screen.caller.block_on(screen.layer.fetch_image(tile.url.clone(), HashMap::new())).unwrap_err().to_string());
    for (tile, detail) in [&first, &second].into_iter().zip(errors) {
        tile.place.item_state(MediaState::Failed { detail }).unwrap();
    }
    screen.attempt_is(&first, 1);
    screen.attempt_is(&second, 1);
    screen.settle();

    assert_eq!((screen.due(), Screen::attempt(&first), Screen::attempt(&second)), (None, 1, 1));
}

#[test]
fn inv_image_122_a_failed_video_or_audio_place_is_not_retried() {
    let screen = Screen::new(Network::Offline, SHORT);
    for (kind, url) in [(Kind::Video, "https://o.test/v.mp4"), (Kind::Audio, "https://o.test/s.m4a")] {
        let tile = screen.place(MediaItem::bare(url, kind));
        tile.place.item_state(MediaState::Failed { detail: "the network dropped".to_string() }).unwrap();
        screen.settle();
        assert_eq!((screen.due(), Screen::attempt(&tile)), (None, 0), "{url}");
    }
}
