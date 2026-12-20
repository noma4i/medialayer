use super::*;

#[test]
fn inv_limits_01_budget_below_min_is_rejected() {
    let limits = Limits { budget: 10, min_budget: 20, ..Limits::default() };
    assert_eq!(limits.validate(), Err(LimitsError::BudgetBelowMin { budget: 10, min_budget: 20 }));
}

#[test]
fn inv_limits_01_shrink_to_outside_unit_interval_is_rejected() {
    for value in [0.0, -0.5, 1.01, f64::NAN, f64::INFINITY] {
        let limits = Limits { shrink_to: value, ..Limits::default() };
        assert_eq!(limits.validate(), Err(LimitsError::ShrinkToOutOfRange));
    }
}

#[test]
fn inv_limits_01_prefetch_window_from_above_to_is_rejected() {
    let limits = Limits { prefetch_from: 6, prefetch_to: 5, ..Limits::default() };
    assert_eq!(limits.validate(), Err(LimitsError::PrefetchWindowInverted { from: 6, to: 5 }));
}

#[test]
fn inv_limits_01_zero_in_forbidden_field_is_rejected() {
    let cases = [
        ("budget", Limits { budget: 0, min_budget: 0, ..Limits::default() }),
        ("memory_budget", Limits { memory_budget: 0, ..Limits::default() }),
        ("slots", Limits { slots: 0, ..Limits::default() }),
        ("prefetch_budget_mib", Limits { prefetch_budget_mib: 0, ..Limits::default() }),
        ("timeout_seconds", Limits { timeout_seconds: 0, ..Limits::default() }),
        ("max_concurrent", Limits { max_concurrent: 0, ..Limits::default() }),
        ("max_playlist_concurrent", Limits { max_playlist_concurrent: 0, ..Limits::default() }),
        ("dedupe_window_seconds", Limits { dedupe_window_seconds: 0, ..Limits::default() }),
        ("dedupe_max_entries", Limits { dedupe_max_entries: 0, ..Limits::default() }),
        ("strategy", Limits { strategy: EvictionStrategy::ExpireAfter(0), ..Limits::default() }),
    ];
    for (field, limits) in cases {
        assert_eq!(limits.validate(), Err(LimitsError::Zero { field }), "{field}");
    }
}

#[test]
fn inv_limits_02_encode_decode_round_trip_for_every_strategy() {
    let strategies = [
        EvictionStrategy::Lru,
        EvictionStrategy::Fifo,
        EvictionStrategy::Lfu,
        EvictionStrategy::LargestFirst,
        EvictionStrategy::ExpireAfter(86400),
    ];
    for strategy in strategies {
        let limits = Limits { strategy, shrink_to: 0.75, slots: 9, ..Limits::default() };
        assert_eq!(Limits::decode(Limits::default(), &limits.encode()), Ok(limits));
    }
}

#[test]
fn inv_proxy_45_playlist_limit_round_trips_and_a_text_without_the_key_decodes_to_eight() {
    let limits = Limits { max_playlist_concurrent: 5, ..Limits::default() };
    assert_eq!(Limits::decode(Limits::default(), &limits.encode()), Ok(limits));
    let saved_by_3_71_0: String = Limits::default().encode().lines().filter(|line| !line.starts_with("max_playlist_concurrent=")).map(|line| format!("{line}\n")).collect();
    assert!(!saved_by_3_71_0.contains("max_playlist_concurrent"));
    assert_eq!(Limits::decode(Limits::default(), &saved_by_3_71_0).map(|limits| limits.max_playlist_concurrent), Ok(8));
}

#[test]
fn inv_cache_40_disk_care_keys_round_trip_and_a_text_without_them_decodes_to_defaults() {
    let limits = Limits { disk_reserve: 123 * MIB, playlist_max_age_days: 3, ..Limits::default() };
    assert_eq!(Limits::decode(Limits::default(), &limits.encode()), Ok(limits));
    let off = Limits { disk_reserve: 0, playlist_max_age_days: 0, ..Limits::default() };
    assert_eq!(Limits::decode(Limits::default(), &off.encode()), Ok(off));
    let saved_by_3_71_0: String = Limits::default().encode().lines().filter(|line| !line.starts_with("disk_reserve=") && !line.starts_with("playlist_max_age_days=")).map(|line| format!("{line}\n")).collect();
    assert!(!saved_by_3_71_0.contains("disk_reserve") && !saved_by_3_71_0.contains("playlist_max_age_days"));
    let decoded = Limits::decode(Limits::default(), &saved_by_3_71_0).unwrap();
    assert_eq!((decoded.disk_reserve, decoded.playlist_max_age_days), (500 * MIB, 7));
}

#[test]
fn inv_cache_37_kind_budget_keys_round_trip_and_absent_is_none() {
    let limits = Limits { image_budget: Some(100 * MIB), video_budget: Some(200 * MIB), ..Limits::default() };
    let text = limits.encode();
    assert!(text.contains("image_budget=104857600\n") && text.contains("video_budget=209715200\n"));
    assert!(text.contains("audio_budget=\n"));
    assert_eq!(Limits::decode(Limits::default(), &text), Ok(limits));
    assert_eq!(Limits::decode(Limits::default(), &Limits::default().encode()).unwrap().image_budget, None);
}

#[test]
fn inv_cache_37_saved_none_clears_a_default_cap_and_an_absent_key_keeps_it() {
    let base = Limits { video_budget: Some(300 * MIB), ..Limits::default() };
    let saved = Limits { video_budget: None, ..base }.encode();
    assert_eq!(Limits::decode(base, &saved).unwrap().video_budget, None);
    assert_eq!(Limits::decode(base, "slots=4\n").unwrap().video_budget, Some(300 * MIB));
}

#[test]
fn inv_limits_02_decode_applies_only_present_keys_over_base() {
    let base = Limits { slots: 7, ..Limits::default() };
    let decoded = Limits::decode(base, "timeout_seconds=10\n").unwrap();
    assert_eq!(decoded.timeout_seconds, 10);
    assert_eq!(decoded.slots, 7);
}

#[test]
fn inv_limits_02_decode_ignores_blank_lines() {
    let decoded = Limits::decode(Limits::default(), "\nslots=4\n\n").unwrap();
    assert_eq!(decoded.slots, 4);
}

#[test]
fn inv_limits_01_boundary_values_are_accepted() {
    let cases = [
        ("budget equal to min", Limits { budget: 20, min_budget: 20, ..Limits::default() }),
        ("shrink_to one", Limits { shrink_to: 1.0, ..Limits::default() }),
        ("equal prefetch ends", Limits { prefetch_from: 3, prefetch_to: 3, ..Limits::default() }),
        ("zero min_budget and prefetch_from", Limits { min_budget: 0, prefetch_from: 0, ..Limits::default() }),
    ];
    for (name, limits) in cases {
        assert_eq!(limits.validate(), Ok(()), "{name}");
    }
}

#[test]
fn inv_limits_02_decode_rejects_bad_text() {
    let cases = [
        ("color=red", LimitsError::UnknownKey { key: "color".to_string() }),
        ("budget=100\nnonsense", LimitsError::MalformedLine { line: 2 }),
        ("slots=-1", LimitsError::InvalidValue { key: "slots" }),
        ("strategy=random", LimitsError::InvalidValue { key: "strategy" }),
        ("strategy=expire_after:soon", LimitsError::InvalidValue { key: "strategy" }),
        ("slots=0", LimitsError::Zero { field: "slots" }),
    ];
    for (text, error) in cases {
        assert_eq!(Limits::decode(Limits::default(), text), Err(error), "{text}");
    }
}

#[test]
fn inv_readahead_05_playback_chunks_ahead_defaults_to_2_and_accepts_only_1_to_8_with_an_error_naming_the_key() {
    assert_eq!(Limits::default().playback_chunks_ahead, 2);
    for (value, accepted) in [(0, false), (1, true), (8, true), (9, false)] {
        let result = Limits { playback_chunks_ahead: value, ..Limits::default() }.validate();
        assert_eq!(result.is_ok(), accepted, "value {value}");
        if let Err(error) = result {
            assert!(error.to_string().contains("playback_chunks_ahead"), "{error}");
        }
    }
    let text = Limits { playback_chunks_ahead: 6, ..Limits::default() }.encode();
    assert_eq!(Limits::decode(Limits::default(), &text).unwrap().playback_chunks_ahead, 6);
    let error = Limits::decode(Limits::default(), "playback_chunks_ahead=nine").unwrap_err();
    assert!(error.to_string().contains("playback_chunks_ahead"), "{error}");
}
