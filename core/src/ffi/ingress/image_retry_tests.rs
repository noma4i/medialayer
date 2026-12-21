use super::image_retry::{ImageOutcomes, ImageRetries, RetryEvent, State};
use crate::api::ImageRetryConfig;

const KEY: &str = "https://o.test/a.jpg";
const CONFIG: ImageRetryConfig = ImageRetryConfig { delays_ms: [2_000, 10_000, 30_000, 60_000], gap_ms: 30_000 };
const TRANSIENT: RetryEvent = RetryEvent::Failed { transient: true };
const NOW: u64 = 100_000;

fn waiting() -> ImageRetries {
    let mut retries = ImageRetries::new(CONFIG);
    assert!(!retries.feed(KEY, TRANSIENT, NOW));
    retries
}

fn loading() -> ImageRetries {
    let mut retries = waiting();
    assert!(retries.feed(KEY, RetryEvent::Due, NOW + 2_000));
    retries
}

/// 4 timed tries failed; the last one started at the returned time.
fn spent() -> (ImageRetries, u64) {
    let mut retries = waiting();
    let (mut now, mut started) = (NOW, 0);
    for delay in CONFIG.delays_ms {
        now += delay;
        started = now;
        assert!(!retries.feed(KEY, RetryEvent::Due, now - 1), "the delay has not passed");
        assert!(retries.feed(KEY, RetryEvent::Due, now));
        assert!(!retries.feed(KEY, TRANSIENT, now));
    }
    assert_eq!(retries.state(KEY), State::Spent { last: started });
    (retries, started)
}

#[test]
fn inv_image_122_every_state_and_event_has_the_result_of_the_table() {
    use RetryEvent::*;
    let permanent = Failed { transient: false };
    let at = NOW + 40_000;
    let quiet = State::Quiet {};
    let held = State::Waiting { tries: 0, due: NOW + 2_000, failed_at: NOW };
    let running = State::Loading { tries: 1, started: NOW + 2_000 };
    let done = State::Spent { last: spent().1 };
    let fresh = State::Loading { tries: 0, started: at };
    let late = 1_000_000;
    let parked = State::Parked {};
    let rows = [
        (TRANSIENT, State::Waiting { tries: 0, due: at + 2_000, failed_at: at }, held.clone(), false),
        (permanent, quiet.clone(), quiet.clone(), false),
        (Shown, quiet.clone(), quiet.clone(), false),
        (Hidden, quiet.clone(), parked.clone(), false),
        (Restarted, quiet.clone(), quiet.clone(), false),
        (Released, quiet.clone(), quiet.clone(), false),
        (Returned, quiet.clone(), held.clone(), false),
        (Due, quiet.clone(), State::Loading { tries: 1, started: at }, true),
        (OtherLoaded, quiet.clone(), State::Loading { tries: 0, started: at }, true),
        (NetworkBack, quiet.clone(), fresh.clone(), true),
        (Foreground, quiet.clone(), fresh.clone(), true),
        (Background, quiet.clone(), held.clone(), false),
    ];
    for (event, from_quiet, from_waiting, retries_waiting) in rows {
        let mut idle = ImageRetries::new(CONFIG);
        assert!(!idle.feed(KEY, event, at), "quiet {event:?}");
        assert_eq!(idle.state(KEY), from_quiet, "quiet {event:?}");
        if from_quiet == quiet {
            assert_eq!(idle.next_due(), None, "quiet {event:?} has a due");
        }

        let mut retries = waiting();
        assert_eq!(retries.feed(KEY, event, at), retries_waiting, "waiting {event:?}");
        assert_eq!(retries.state(KEY), from_waiting, "waiting {event:?}");

        let mut retries = loading();
        assert!(!retries.feed(KEY, event, at), "loading {event:?}");
        let expected = match event {
            Failed { transient: true } => State::Waiting { tries: 1, due: at + 10_000, failed_at: at },
            Failed { transient: false } | Shown | Restarted | Released => quiet.clone(),
            Hidden => parked.clone(),
            _ => running.clone(),
        };
        assert_eq!(retries.state(KEY), expected, "loading {event:?}");

        let (mut retries, _) = spent();
        let gives_back = matches!(event, NetworkBack | Foreground);
        assert_eq!(retries.feed(KEY, event, late), gives_back || event == OtherLoaded, "spent {event:?}");
        let expected = match event {
            NetworkBack | Foreground => State::Loading { tries: 0, started: late },
            OtherLoaded => State::Loading { tries: 4, started: late },
            Failed { transient: false } | Shown | Restarted | Released => quiet.clone(),
            Hidden => parked.clone(),
            _ => done.clone(),
        };
        assert_eq!(retries.state(KEY), expected, "spent {event:?}");

        let mut retries = waiting();
        assert!(!retries.feed(KEY, Hidden, NOW));
        assert_eq!(retries.feed(KEY, event, at), event == Returned, "parked {event:?}");
        let expected = match event {
            Failed { transient: false } | Shown | Restarted | Released => quiet.clone(),
            Returned => fresh.clone(),
            _ => parked.clone(),
        };
        assert_eq!(retries.state(KEY), expected, "parked {event:?}");
        if expected == parked {
            assert_eq!(retries.next_due(), None, "parked {event:?} has a due");
        }
    }

    let mut retries = ImageRetries::new(CONFIG);
    assert!(!retries.feed(KEY, permanent, NOW));
    retries.feeds = 0;
    assert!(retries.broadcast(NetworkBack, at).is_empty());
    assert_eq!((retries.machine_count(), retries.feeds), (0, 0), "a permanent failure is scanned");

    let mut retries = waiting();
    assert!(!retries.feed(KEY, permanent, NOW));
    assert_eq!(retries.machine_count(), 0, "a permanent failure keeps a machine");

    let mut retries = waiting();
    assert!(!retries.feed(KEY, Hidden, NOW));
    assert!(retries.broadcast(Background, NOW).is_empty());
    assert!(!retries.feed(KEY, Returned, at), "no load in the background");
    assert_eq!(retries.broadcast(Foreground, late), vec![KEY.to_string()]);
}

#[test]
fn inv_image_122_the_delays_and_the_gap_are_exact_and_the_background_holds_every_retry() {
    let mut retries = waiting();
    assert_eq!(retries.next_due(), Some(NOW + 2_000));
    assert!(!retries.feed(KEY, RetryEvent::OtherLoaded, NOW + 29_999), "inside the gap");
    assert!(retries.feed(KEY, RetryEvent::OtherLoaded, NOW + 30_000));

    let (mut retries, started) = spent();
    assert_eq!(retries.next_due(), None);
    assert!(!retries.feed(KEY, RetryEvent::OtherLoaded, started + 29_999));
    assert!(retries.feed(KEY, RetryEvent::OtherLoaded, started + 30_000));
    assert!(!retries.feed(KEY, TRANSIENT, started + 30_001));
    assert!(!retries.feed(KEY, RetryEvent::OtherLoaded, started + 59_999), "within 30 s of the last retry");

    let mut retries = waiting();
    assert!(retries.broadcast(RetryEvent::Background, NOW).is_empty());
    assert_eq!(retries.next_due(), None);
    for event in [RetryEvent::Due, RetryEvent::NetworkBack, RetryEvent::OtherLoaded] {
        assert!(!retries.feed(KEY, event, NOW + 90_000), "{event:?} in the background");
    }
    assert_eq!(retries.broadcast(RetryEvent::Foreground, NOW + 90_000), vec![KEY.to_string()]);

    let mut retries = waiting();
    assert!(retries.other_loaded(&drain(&[KEY]), NOW + 30_000).is_empty(), "its own load is not another image");
    assert!(retries.due(NOW + 1_999).is_empty());
    assert_eq!(retries.due(NOW + 2_000), vec![KEY.to_string()]);
}

fn drain(urls: &[&str]) -> ImageOutcomes {
    let outcomes = ImageOutcomes::default();
    urls.iter().for_each(|url| outcomes.loaded(url, true));
    outcomes
}

#[test]
fn inv_image_122_one_drain_of_loads_feeds_only_the_keys_it_can_retry() {
    let mut retries = ImageRetries::new(CONFIG);
    let failed: Vec<String> = (0..32).map(|index| format!("https://o.test/failed{index:02}.jpg")).collect();
    failed.iter().for_each(|key| assert!(!retries.feed(key, TRANSIENT, NOW)));
    let others: Vec<String> = (0..32).map(|index| format!("https://o.test/loaded{index:02}.jpg")).collect();
    let others: Vec<&str> = others.iter().map(String::as_str).collect();

    retries.feeds = 0;
    assert!(retries.other_loaded(&drain(&others), NOW + 1).is_empty(), "inside the gap");
    assert_eq!(retries.feeds, 0, "keys inside the gap");

    assert_eq!(retries.other_loaded(&drain(&others), NOW + 30_000), failed);
    assert_eq!(retries.feeds, 32, "1 feed for each key that can retry");

    let mut retries = waiting();
    retries.feeds = 0;
    assert!(retries.other_loaded(&drain(&[KEY, KEY]), NOW + 30_000).is_empty(), "its own load is not another image");
    assert_eq!(retries.feeds, 0, "the only source");
    assert_eq!(retries.other_loaded(&drain(&[KEY, others[0]]), NOW + 30_000), vec![KEY.to_string()], "another image in the same drain");

    for pair in [[KEY, others[0]], [others[0], KEY]] {
        let mut retries = waiting();
        assert!(!retries.feed(others[0], TRANSIENT, NOW));
        assert_eq!(retries.other_loaded(&drain(&pair), NOW + 30_000), vec![KEY.to_string(), others[0].to_string()], "{pair:?}");
    }
}

#[derive(Default)]
struct Model {
    failed: bool,
    pending: bool,
    hidden: bool,
    timed: u32,
}

#[test]
fn inv_image_122_any_sequence_keeps_the_retries_bounded() {
    use RetryEvent::*;
    let mut dice = crate::seeded::Dice::new("inv_image_122_any_sequence_keeps_the_retries_bounded");
    let keys = ["a", "b", "c"];
    // Failures and due times are common; an event that gives the tries back or drops a key is rare, so a key can spend them.
    let rare = [Failed { transient: false }, Shown, Hidden, NetworkBack, Foreground, Background, Restarted, Returned, Released];
    let (mut total, mut spent_seen) = (0, false);
    for round in 0..200 {
        let mut retries = ImageRetries::new(CONFIG);
        let mut models: [Model; 3] = Default::default();
        let (mut now, mut background) = (0, false);
        for step in 0..200 {
            now += dice.below(25_000);
            let event = match dice.below(100) {
                0..=39 => TRANSIENT,
                40..=84 => Due,
                85..=91 => OtherLoaded,
                _ => rare[dice.index(rare.len())],
            };
            let index = dice.index(keys.len());
            let at = format!("round {round} step {step}: {event:?} on {}", keys[index]);
            let retried: Vec<usize> = match event {
                Background | Foreground | NetworkBack | OtherLoaded => {
                    if matches!(event, Background) { background = true; }
                    if matches!(event, Foreground) { background = false; }
                    if matches!(event, Foreground | NetworkBack) && !background {
                        models.iter_mut().for_each(|model| model.timed = 0);
                    }
                    let due = match event {
                        OtherLoaded => retries.other_loaded(&drain(&[keys[index]]), now),
                        _ => retries.broadcast(event, now),
                    };
                    due.iter().map(|key| keys.iter().position(|held| held == key).unwrap()).collect()
                }
                Due => retries.due(now).iter().map(|key| keys.iter().position(|held| held == key).unwrap()).collect(),
                _ => {
                    let retried = retries.feed(keys[index], event, now);
                    let model = &mut models[index];
                    match event {
                        Failed { transient: true } => {
                            model.failed = true;
                            model.pending = false;
                        }
                        Hidden => model.hidden = model.failed,
                        Returned => {
                            // 1 new load for a parked key; in the background it waits as spent.
                            if model.hidden {
                                (model.hidden, model.timed, model.pending) = (false, 0, false);
                            }
                        }
                        _ => *model = Model::default(),
                    }
                    if matches!(event, Shown | Released) {
                        assert_eq!(retries.state(keys[index]), State::Quiet {}, "{at}");
                    }
                    if retried { vec![index] } else { Vec::new() }
                }
            };
            for held in retried {
                let model = &mut models[held];
                total += 1;
                assert!(!background, "{at}: a retry in the background");
                assert!(model.failed && !model.hidden, "{at}: a retry of a quiet or hidden key");
                assert!(!model.pending, "{at}: 2 retries without a failure between them");
                model.pending = true;
                if matches!(event, Due) {
                    model.timed += 1;
                    assert!(model.timed <= 4, "{at}: more than 4 timed retries");
                }
            }
            spent_seen |= keys.iter().any(|key| matches!(retries.state(key), State::Spent { .. }));
            for (key, model) in keys.iter().zip(&models) {
                assert!(model.failed || retries.state(key) == State::Quiet {}, "{at}: {key} is not quiet");
            }
        }
    }
    assert!(total > 100 && spent_seen, "the sequences reached {total} retries, spent {spent_seen}");
}
