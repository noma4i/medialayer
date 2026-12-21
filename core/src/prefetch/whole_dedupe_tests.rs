use super::loader::ProxyLoader;
use super::runner_types::WINDOW_OWNER as WINDOW;
use super::runner_tests::{eventually, next, rig, rig_with, Rig};
use super::whole_tests::{stack, Stack};
use super::*;
use crate::cache::{Clock, ManualClock};
use crate::fetch::mock::Script;
use crate::limits::Limits;
use crate::proxy::Priority;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

const URL: &str = "https://o.test/a.jpg";

fn photo(strategy: CacheStrategy) -> Source {
    Source { url: URL.to_string(), headers: HashMap::new(), kind: SourceKind::Image, strategy }
}

fn fetches(rig: &Rig) -> usize {
    rig.loader.urls().iter().filter(|url| *url == URL).count()
}

pub(super) fn over_proxy(stack: &Stack) -> Prefetcher {
    let limits = Limits { prefetch_from: 0, prefetch_to: 0, ..Limits::default() };
    let ledger = PrefetchLedger::new(Duration::from_secs(limits.dedupe_window_seconds.into()), limits.dedupe_max_entries as usize);
    Prefetcher::new(Arc::new(ProxyLoader::new(stack.proxy.clone())), &limits, ledger, Arc::new(ManualClock::new(1_000)) as Arc<dyn Clock>)
}

#[tokio::test(start_paused = true)]
async fn inv_strategy_22_a_failing_whole_source_is_fetched_three_times_in_one_block_and_a_recovering_one_twice() {
    let failing = rig();
    let mut events = failing.prefetcher.settled();
    failing.loader.fail(URL, true);
    failing.prefetcher.keep_whole(photo(CacheStrategy::Whole));
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    tokio::time::advance(Duration::from_secs(120)).await;
    assert_eq!(failing.prefetcher.live_tasks(), 0);
    assert_eq!(fetches(&failing), 3);

    let recovering = rig();
    let mut events = recovering.prefetcher.settled();
    recovering.loader.fail(URL, true);
    recovering.loader.hang(URL);
    recovering.prefetcher.keep_whole(photo(CacheStrategy::Whole));
    eventually(|| fetches(&recovering) == 1).await;
    recovering.loader.fail(URL, false);
    recovering.loader.release(URL);
    assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
    assert_eq!(fetches(&recovering), 2);
}

#[tokio::test]
async fn inv_strategy_23_suspend_and_resume_restart_a_whole_load_once_and_resume_or_foreground_alone_add_none() {
    let rig = rig();
    rig.loader.hang(URL);
    rig.prefetcher.keep_whole(photo(CacheStrategy::Whole));
    eventually(|| rig.loader.alive() == [URL]).await;

    rig.prefetcher.set_foreground_busy(true);
    rig.prefetcher.set_foreground_busy(false);
    rig.prefetcher.resume();
    assert_eq!(rig.prefetcher.live_tasks(), 1);
    assert_eq!(fetches(&rig), 1);

    rig.prefetcher.suspend();
    eventually(|| rig.loader.alive().is_empty()).await;
    rig.prefetcher.resume();
    eventually(|| rig.loader.alive() == [URL]).await;
    assert_eq!(rig.prefetcher.live_tasks(), 1);
    assert_eq!((fetches(&rig), rig.loader.alive().len()), (2, 1));
}

#[tokio::test]
async fn inv_strategy_24_a_window_and_a_whole_declaration_of_one_url_share_the_running_load_in_both_orders() {
    for whole_first in [true, false] {
        let rig = rig_with(|limits| {
            limits.prefetch_from = 0;
            limits.prefetch_to = 0;
        });
        rig.loader.hang(URL);
        let window = |rig: &Rig| rig.prefetcher.set_window(0, vec![Some(photo(CacheStrategy::Window))]);
        let whole = |rig: &Rig| rig.prefetcher.keep_whole(photo(CacheStrategy::Whole));
        if whole_first { whole(&rig) } else { window(&rig) }
        eventually(|| rig.loader.alive() == [URL]).await;
        if whole_first { window(&rig) } else { whole(&rig) }
        assert_eq!(rig.prefetcher.live_tasks(), 1);
        assert_eq!((fetches(&rig), rig.loader.alive().len()), (1, 1), "whole first: {whole_first}");
    }
}

#[tokio::test]
async fn inv_strategy_25_a_window_load_then_a_whole_declaration_reach_the_network_once_in_both_orders() {
    for whole_first in [true, false] {
        let stack = stack().await;
        stack.fetcher.route(URL, Script::ok(vec![7; 2048]));
        let prefetcher = over_proxy(&stack);
        let mut events = prefetcher.settled();
        let window = || prefetcher.set_window(0, vec![Some(photo(CacheStrategy::Window))]);
        let whole = || prefetcher.keep_whole(photo(CacheStrategy::Whole));
        if whole_first { whole() } else { window() }
        assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
        if whole_first { window() } else { whole() }
        if prefetcher.live_tasks() > 0 {
            assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
        }
        assert_eq!(stack.fetcher.calls_for(URL), 1, "whole first: {whole_first}");
    }
}

#[tokio::test]
async fn inv_image_122_whole_image_rejected_for_good_is_asked_once_until_a_retry_or_a_new_declaration() {
    let stack = stack().await;
    stack.fetcher.route(URL, Script::ok(Vec::new()).status(404));
    let prefetcher = over_proxy(&stack);
    let mut events = prefetcher.settled();

    prefetcher.keep_whole(photo(CacheStrategy::Whole));
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!(stack.fetcher.calls_for(URL), 1);

    prefetcher.set_foreground_busy(true);
    prefetcher.set_foreground_busy(false);
    prefetcher.resume();
    let counters = prefetcher.counters();
    assert_eq!((prefetcher.live_tasks(), counters.requested, counters.failed), (0, 1, 1));
    assert_eq!(stack.fetcher.calls_for(URL), 1);

    prefetcher.retry(&photo(CacheStrategy::Whole));
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!(stack.fetcher.calls_for(URL), 2);

    prefetcher.hold_whole(1, photo(CacheStrategy::Whole));
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!(stack.fetcher.calls_for(URL), 3);
}

#[tokio::test]
async fn inv_image_122_window_rejection_is_asked_once_until_a_retry_or_a_new_declaration() {
    let stack = stack().await;
    stack.fetcher.route(URL, Script::ok(Vec::new()).status(404));
    let prefetcher = over_proxy(&stack);
    let mut events = prefetcher.settled();
    let declare = || prefetcher.set_image_window("chat", 0, vec![vec![photo(CacheStrategy::Window)]]);

    declare();
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!(stack.fetcher.calls_for(URL), 1);

    for _ in 0..3 {
        prefetcher.set_foreground_busy(true);
        prefetcher.set_foreground_busy(false);
        prefetcher.resume();
        let (requested, live) = (prefetcher.counters().requested, prefetcher.live_tasks());
        if live > 0 {
            next(&mut events).await;
        }
        assert_eq!((requested, live, stack.fetcher.calls_for(URL)), (1, 0, 1), "(requested, live_tasks, origin)");
    }

    prefetcher.retry(&photo(CacheStrategy::Window));
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!(stack.fetcher.calls_for(URL), 2);
    prefetcher.resume();
    assert_eq!((prefetcher.counters().requested, prefetcher.live_tasks()), (2, 0), "a retry refused for good");

    declare();
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!(stack.fetcher.calls_for(URL), 3);
    prefetcher.resume();
    assert_eq!((prefetcher.counters().requested, prefetcher.live_tasks()), (3, 0), "a declaration refused for good");
}

#[tokio::test]
async fn inv_image_122_window_refused_for_now_is_asked_again_on_foreground() {
    let stack = stack().await;
    stack.fetcher.route(URL, Script::ok(Vec::new()).status(503));
    let prefetcher = over_proxy(&stack);
    let mut events = prefetcher.settled();

    prefetcher.set_image_window("chat", 0, vec![vec![photo(CacheStrategy::Window)]]);
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!(stack.fetcher.calls_for(URL), 1);

    prefetcher.set_foreground_busy(true);
    prefetcher.set_foreground_busy(false);
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!((prefetcher.counters().requested, stack.fetcher.calls_for(URL)), (2, 2));
}

#[tokio::test]
async fn inv_image_122_whole_image_refused_for_now_is_still_asked_three_times() {
    let stack = stack().await;
    stack.fetcher.route(URL, Script::ok(Vec::new()).status(503));
    let prefetcher = over_proxy(&stack);
    let mut events = prefetcher.settled();

    prefetcher.keep_whole(photo(CacheStrategy::Whole));
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    assert_eq!(stack.fetcher.calls_for(URL), 3);
}

#[tokio::test]
async fn inv_strategy_26_a_declaration_made_right_after_a_release_leaves_exactly_one_live_fetch() {
    let rig = rig();
    rig.loader.hang(URL);
    rig.prefetcher.hold_whole(1, photo(CacheStrategy::Whole));
    eventually(|| rig.loader.alive() == [URL]).await;

    rig.prefetcher.release_owner(1);
    rig.prefetcher.hold_whole(2, photo(CacheStrategy::Whole));
    eventually(|| fetches(&rig) == 2 && rig.loader.alive().len() == 1).await;
    assert_eq!(rig.prefetcher.live_tasks(), 1);
    assert_eq!((fetches(&rig), rig.loader.alive().len(), rig.prefetcher.counters().cancelled), (2, 1, 1));
}

#[tokio::test]
async fn inv_strategy_27_an_image_load_of_a_place_and_a_whole_load_of_the_same_url_share_one_upstream_fetch() {
    let stack = stack().await;
    stack.fetcher.route(URL, Script::ok(vec![7; 2048]).head_delay(Duration::from_millis(150)));
    let loader = ProxyLoader::new(stack.proxy.clone());
    let headers = HashMap::new();
    let progress = tokio::sync::Notify::new();

    let (place, whole) = tokio::join!(
        stack.proxy.fetch_bytes(URL, &headers, u64::MAX),
        super::loader::Loader::load(&loader, URL, &headers, Priority::ImagePrefetch, &progress),
    );

    assert!(place.is_ok() && whole.is_ok());
    assert_eq!(stack.fetcher.calls_for(URL), 1);
}

#[tokio::test]
async fn inv_strategy_28_forgetting_a_loaded_source_allows_exactly_one_new_load_and_nothing_else_does() {
    let rig = rig();
    let mut events = rig.prefetcher.settled();
    rig.prefetcher.keep_whole(photo(CacheStrategy::Whole));
    assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
    rig.prefetcher.keep_whole(photo(CacheStrategy::Whole));
    assert_eq!(rig.prefetcher.live_tasks(), 0);
    assert_eq!(fetches(&rig), 1);

    rig.prefetcher.forget_loaded(Some(URL));
    rig.prefetcher.keep_whole(photo(CacheStrategy::Whole));
    assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
    assert_eq!(rig.prefetcher.live_tasks(), 0);
    assert_eq!(fetches(&rig), 2);
}

fn item(index: usize) -> Source {
    Source { url: format!("https://o.test/w{index}.jpg"), headers: HashMap::new(), kind: SourceKind::Image, strategy: CacheStrategy::Whole }
}

#[tokio::test]
async fn inv_strategy_32_a_shown_place_is_never_refused_by_the_whole_entry_limit() {
    let rig = rig_with(|limits| limits.dedupe_max_entries = 2);
    for index in (0..6).chain(std::iter::once(9)) {
        rig.loader.hang(&item(index).url);
    }
    let mut events = rig.prefetcher.settled();
    for index in 0..6 {
        rig.prefetcher.keep_shown_whole(item(index));
    }
    assert_eq!(rig.prefetcher.counters().failed, 0);
    assert!(events.try_recv().is_err(), "a shown place got a settled outcome while its load is pending");
    rig.prefetcher.hold_whole(1, item(9));
    assert_eq!(rig.prefetcher.counters().failed, 1, "a preload hold past the limit is still one refusal");
    assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    for index in 0..6 {
        rig.loader.release(&item(index).url);
    }
    for _ in 0..6 {
        assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
    }
}

#[tokio::test]
async fn inv_strategy_32_random_holds_refuse_only_preload_past_the_limit() {
    let mut dice = crate::seeded::Dice::new("inv_strategy_32_random_holds_refuse_only_preload_past_the_limit");
    for _ in 0..20 {
        let limit = dice.between(1, 4) as usize;
        let rig = rig_with(|limits| limits.dedupe_max_entries = limit as u32);
        rig.loader.hang_all();
        let mut held: HashMap<usize, std::collections::HashSet<u64>> = HashMap::new();
        let mut refused = 0u64;
        for _ in 0..60 {
            let index = dice.index(8);
            match dice.below(3) {
                0 => {
                    rig.prefetcher.keep_shown_whole(item(index));
                    held.entry(index).or_default().insert(0);
                }
                1 => {
                    let owner = dice.between(1, 3);
                    rig.prefetcher.hold_whole(owner, item(index));
                    if !held.contains_key(&index) && held.len() >= limit {
                        refused += 1;
                    } else {
                        held.entry(index).or_default().insert(owner);
                    }
                }
                _ => {
                    let owner = dice.between(1, 3);
                    rig.prefetcher.release_owner(owner);
                    held.retain(|_, owners| {
                        owners.remove(&owner);
                        !owners.is_empty()
                    });
                }
            }
        }
        assert_eq!(rig.prefetcher.counters().failed, refused, "limit {limit}");
    }
}

fn clip(name: &str) -> Source {
    Source { url: format!("https://o.test/{name}.mp4"), headers: HashMap::new(), kind: SourceKind::Video, strategy: CacheStrategy::Whole }
}

#[tokio::test]
async fn inv_strategy_33_a_shown_whole_video_loads_before_the_preload_wholes_queued_ahead_of_it() {
    let rig = rig();
    let busy = clip("busy");
    rig.loader.hang(&busy.url);
    rig.prefetcher.keep_whole(busy.clone());
    eventually(|| rig.loader.alive() == [busy.url.clone()]).await;
    for name in ["p1", "p2", "p3"] {
        rig.prefetcher.keep_whole(clip(name));
    }
    rig.prefetcher.wait_whole_queued(false, 3).await;
    let shown = clip("shown");
    rig.prefetcher.keep_shown_whole(shown.clone());
    rig.prefetcher.wait_whole_queued(false, 4).await;

    rig.loader.release(&busy.url);
    eventually(|| rig.loader.urls().len() >= 2).await;
    assert_eq!(rig.loader.urls()[1], shown.url, "the place the user sees waits for its whole behind preload");
}

struct Lines(std::sync::Mutex<Vec<String>>);

impl crate::trace::TraceSink for Lines {
    fn line(&self, text: String) {
        self.0.lock().unwrap().push(text);
    }
}

#[tokio::test]
async fn inv_strategy_35_one_url_shown_with_another_strategy_than_its_whole_hold_traces_one_line() {
    let _owner = crate::trace::sink_test_guard();
    let lines = std::sync::Arc::new(Lines(Default::default()));
    crate::trace::set_trace_sink(Some(lines.clone()));
    let rig = rig();
    rig.loader.hang_all();
    let held = clip("mixed-poster");
    rig.prefetcher.keep_whole(held.clone());
    let shown = Source { strategy: CacheStrategy::Window, ..held.clone() };
    rig.prefetcher.note_shown_strategy(&shown);
    rig.prefetcher.note_shown_strategy(&shown);
    rig.prefetcher.note_shown_strategy(&held);
    crate::trace::set_trace_sink(None);
    let seen = lines.0.lock().unwrap().iter().filter(|line| line.contains("mixed-poster")).count();
    assert_eq!(seen, 1, "one trace line per url");
}

#[tokio::test(start_paused = true)]
async fn inv_prefetch_25_a_whole_that_failed_does_not_hold_a_place_in_the_whole_queue() {
    let rig = rig_with(|limits| limits.dedupe_max_entries = 3);
    let mut events = rig.prefetcher.settled();
    for index in 0..3 {
        rig.loader.fail(&item(index).url, true);
        rig.prefetcher.keep_whole(item(index));
    }
    for _ in 0..3 {
        assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
    }
    rig.prefetcher.keep_whole(item(3));
    let settled = next(&mut events).await;
    assert_eq!(settled.url, item(3).url);
    assert_ne!(settled.outcome, Outcome::Failed("whole queue is full".to_string()), "settled failures still hold the whole queue");
}

#[tokio::test]
async fn inv_strategy_32_preload_holds_made_in_the_background_stop_at_the_entry_limit() {
    let rig = rig_with(|limits| limits.dedupe_max_entries = 4);
    rig.loader.hang_all();
    let mut events = rig.prefetcher.settled();
    rig.prefetcher.suspend();
    for index in 0..100 {
        rig.prefetcher.hold_whole(1, item(index));
    }
    for index in 0..4 {
        rig.prefetcher.hold_whole(1, item(index));
        rig.prefetcher.hold_whole(2, item(index));
    }
    for index in 4..100 {
        let refused = next(&mut events).await;
        assert_eq!((refused.url, refused.outcome), (item(index).url, Outcome::Failed("whole queue is full".to_string())));
    }
    assert!(events.try_recv().is_err());
    assert_eq!((rig.prefetcher.counters().failed, rig.prefetcher.live_tasks(), rig.loader.urls().len()), (96, 0, 0));

    rig.prefetcher.resume();
    assert_eq!(rig.prefetcher.live_tasks(), 4);
    rig.prefetcher.suspend();
    rig.prefetcher.keep_shown_whole(item(100));
    rig.prefetcher.hold_whole(3, item(101));
    assert_eq!(rig.prefetcher.counters().failed, 97, "admitted and shown holds keep their places while suspended");
    rig.prefetcher.release_owner(1);
    rig.prefetcher.release_owner(2);
    rig.prefetcher.release_owner(WINDOW);
    for index in 200..205 {
        rig.prefetcher.hold_whole(3, item(index));
    }
    assert_eq!(rig.prefetcher.counters().failed, 98, "released places are free again, exactly four of them");
}

#[tokio::test(start_paused = true)]
async fn inv_prefetch_25_a_failed_hold_takes_a_free_place_again_before_it_restarts() {
    for (shown, first_owner_leaves) in [(false, false), (false, true), (true, false)] {
        let rig = rig_with(|limits| limits.dedupe_max_entries = 1);
        let mut events = rig.prefetcher.settled();
        let failed = item(0);
        let next_one = item(1);
        rig.loader.fail(&failed.url, true);
        if shown { rig.prefetcher.keep_shown_whole(failed.clone()) } else { rig.prefetcher.hold_whole(1, failed.clone()) }
        assert!(matches!(next(&mut events).await.outcome, Outcome::Failed(_)));
        rig.loader.fail(&failed.url, false);
        rig.loader.hang(&failed.url);
        rig.loader.hang(&next_one.url);
        rig.prefetcher.hold_whole(2, next_one.clone());
        eventually(|| rig.loader.alive() == [next_one.url.clone()]).await;

        rig.prefetcher.retry(&failed);
        assert_eq!(rig.prefetcher.live_tasks(), if shown { 2 } else { 1 }, "shown: {shown}");
        if shown {
            continue;
        }
        let full = Outcome::Failed("whole queue is full".to_string());
        let retried = next(&mut events).await;
        assert_eq!((retried.url, retried.outcome), (failed.url.clone(), full.clone()), "an explicit retry is answered");
        rig.prefetcher.hold_whole(3, failed.clone());
        assert_eq!(next(&mut events).await.outcome, full);
        rig.prefetcher.resume();
        assert!(events.try_recv().is_err(), "an automatic restart refuses nothing");
        let counters = rig.prefetcher.counters();
        assert_eq!((counters.requested, counters.failed, rig.prefetcher.live_tasks()), (4, 3, 1));
        if first_owner_leaves {
            rig.prefetcher.release_owner(1);
        }

        rig.loader.release(&next_one.url);
        assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
        rig.loader.release(&failed.url);
        if first_owner_leaves {
            let calls = rig.loader.urls().len();
            rig.prefetcher.retry(&failed);
            assert_eq!((rig.prefetcher.live_tasks(), rig.loader.urls().len()), (0, calls), "the refused owner holds nothing");
            continue;
        }
        rig.prefetcher.retry(&failed);
        let restarted = next(&mut events).await;
        assert_eq!((restarted.url, restarted.outcome), (failed.url.clone(), Outcome::Loaded), "the hold keeps its retry");
    }
}

#[tokio::test]
async fn inv_prefetch_25_forget_releases_capacity() {
    let rig = rig_with(|limits| limits.dedupe_max_entries = 1);
    let mut events = rig.prefetcher.settled();
    let (first, second) = (item(0), item(1));
    rig.loader.hang(&first.url);
    rig.loader.hang(&second.url);
    rig.prefetcher.hold_whole(1, first.clone());
    eventually(|| rig.loader.alive() == [first.url.clone()]).await;

    rig.prefetcher.forget_loaded(Some(&first.url));
    let forgotten = next(&mut events).await;
    assert_eq!((forgotten.url, forgotten.outcome), (first.url.clone(), Outcome::Cancelled));
    rig.prefetcher.hold_whole(2, second.clone());
    eventually(|| rig.loader.alive() == [second.url.clone()]).await;
    assert_eq!(rig.prefetcher.counters().failed, 0);

    rig.loader.release(&second.url);
    assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
    rig.prefetcher.resume();
    eventually(|| rig.loader.alive() == [first.url.clone()]).await;
}

#[tokio::test]
async fn inv_strategy_35_the_mixed_strategy_mark_ends_with_its_hold() {
    let _owner = crate::trace::sink_test_guard();
    let lines = std::sync::Arc::new(Lines(Default::default()));
    crate::trace::set_trace_sink(Some(lines.clone()));
    let rig = rig();
    let mut events = rig.prefetcher.settled();
    let held = clip("mixed-ends");
    let shown = Source { strategy: CacheStrategy::Window, ..held.clone() };
    let seen = || lines.0.lock().unwrap().iter().filter(|line| line.contains("mixed strategy") && line.contains("mixed-ends")).count();
    rig.loader.hang(&held.url);

    rig.prefetcher.keep_whole(held.clone());
    rig.prefetcher.note_shown_strategy(&shown);
    rig.prefetcher.release_owner(WINDOW);
    rig.prefetcher.keep_whole(held.clone());
    rig.prefetcher.note_shown_strategy(&shown);
    assert_eq!(seen(), 2, "released hold");
    assert_eq!(next(&mut events).await.outcome, Outcome::Cancelled);

    rig.loader.release(&held.url);
    assert_eq!(next(&mut events).await.outcome, Outcome::Loaded);
    rig.prefetcher.note_shown_strategy(&shown);
    rig.prefetcher.forget_loaded(Some(&held.url));
    rig.loader.hang(&held.url);
    rig.prefetcher.keep_whole(held.clone());
    rig.prefetcher.note_shown_strategy(&shown);
    crate::trace::set_trace_sink(None);
    assert_eq!(seen(), 3, "completed hold");
}
