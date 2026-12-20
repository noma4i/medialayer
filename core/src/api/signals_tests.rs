use super::test_support::{eventually, shared, unload, FakeDirectives, FakePool, FakePrefetch, FakeRelease, FakeTransport};
use super::*;
use crate::cache::SystemClock;
use crate::memory::{Ledger, Step};
use crate::pool::{Command, Directive};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::runtime::Handle;

struct Rig {
    pool: Arc<FakePool>,
    prefetch: Arc<FakePrefetch>,
    directives: Arc<FakeDirectives>,
    release: Arc<FakeRelease>,
    transport: Arc<FakeTransport>,
    signals: Signals,
    ledger: Ledger,
}

fn rig() -> Rig {
    let pool: Arc<FakePool> = shared();
    let prefetch: Arc<FakePrefetch> = shared();
    let directives: Arc<FakeDirectives> = shared();
    let release: Arc<FakeRelease> = shared();
    let transport: Arc<FakeTransport> = shared();
    let ledger = Ledger::new(1 << 30);
    let signals = Signals::new(
        &Handle::current(),
        SignalPorts {
            pool: pool.clone(),
            prefetch: prefetch.clone(),
            directives: directives.clone(),
            release: release.clone(),
            transport: transport.clone(),
            suspendable: Vec::new(),
            ledger: ledger.clone(),
            clock: Arc::new(SystemClock),
        },
    );
    Rig { pool, prefetch, directives, release, transport, signals, ledger }
}

#[tokio::test(start_paused = true)]
async fn inv_heal_10_the_memory_step_recovers_after_the_ledger_frees() {
    let rig = rig();
    let held = rig.ledger.reserve(crate::memory::Owner::ImageDecode, 950_000_000).unwrap();
    rig.signals.memory_warning(Pressure::Critical);
    eventually(|| !rig.pool.steps.lock().unwrap().is_empty()).await;
    let start = tokio::time::Instant::now();
    drop(held);
    eventually(|| rig.pool.steps.lock().unwrap().last() == Some(&Step::Normal)).await;
    assert_eq!(tokio::time::Instant::now(), start);
}

#[tokio::test(start_paused = true)]
async fn inv_heal_10_the_memory_step_recovers_after_warning_decay() {
    let rig = rig();
    let start = tokio::time::Instant::now();
    rig.signals.memory_warning(Pressure::Critical);
    eventually(|| rig.pool.steps.lock().unwrap().last() == Some(&Step::ShorterBuffer)).await;
    tokio::time::advance(std::time::Duration::from_secs(6)).await;
    rig.signals.memory_warning(Pressure::Critical);
    eventually(|| rig.pool.steps.lock().unwrap().len() == 2).await;
    tokio::time::advance(std::time::Duration::from_millis(9_999)).await;
    assert_eq!(*rig.pool.steps.lock().unwrap(), vec![Step::ShorterBuffer, Step::ShorterBuffer]);
    tokio::time::advance(std::time::Duration::from_millis(1)).await;
    eventually(|| rig.pool.steps.lock().unwrap().last() == Some(&Step::Normal)).await;
    assert_eq!(tokio::time::Instant::now() - start, std::time::Duration::from_secs(16));
}

#[tokio::test(start_paused = true)]
async fn inv_heal_10_releases_coalesce_unchanged_steps() {
    let rig = rig();
    let bytes = (1_u64 << 30) * 96 / 100;
    let held = rig.ledger.reserve(crate::memory::Owner::ImageDecode, bytes - 100).unwrap();
    let mut releases: Vec<_> = (0..100).map(|_| rig.ledger.reserve(crate::memory::Owner::ImageDecode, 1).unwrap()).collect();
    rig.signals.memory_warning(Pressure::Critical);
    eventually(|| rig.pool.steps.lock().unwrap().len() == 1).await;
    assert_eq!(*rig.pool.steps.lock().unwrap(), vec![Step::PlaceholdersOnly]);
    drop(releases.pop().unwrap());
    eventually(|| rig.pool.steps.lock().unwrap().len() == 2).await;
    for release in releases {
        drop(release);
        tokio::task::yield_now().await;
    }
    rig.signals.foreground();
    eventually(|| events(&rig).last() == Some(&"foreground".to_string())).await;
    assert_eq!(*rig.pool.steps.lock().unwrap(), vec![Step::PlaceholdersOnly, Step::PlayingSlotOnly]);
    drop(held);
}

#[tokio::test(start_paused = true)]
async fn inv_heal_16_signals_resume_after_pool_panics() {
    struct PanicPool { inner: FakePool, first: std::sync::atomic::AtomicBool }
    impl PoolControl for PanicPool {
        fn stats(&self) -> crate::pool::PoolStats { self.inner.stats() }
        fn set_step(&self, step: Step) {
            if self.first.swap(false, Ordering::SeqCst) { panic!("first step"); }
            self.inner.set_step(step);
        }
        fn release_under(&self, now: u64, pressure: crate::pool::Pressure) -> Vec<Directive> { self.inner.release_under(now, pressure) }
        fn background(&self) -> Vec<Directive> { self.inner.background() }
        fn foreground(&self) { self.inner.foreground(); }
        fn set_slots(&self, slots: usize) { self.inner.set_slots(slots); }
    }
    let pool = Arc::new(PanicPool { inner: FakePool::default(), first: std::sync::atomic::AtomicBool::new(true) });
    let signals = Signals::new(&Handle::current(), SignalPorts {
        pool: pool.clone(), prefetch: shared::<FakePrefetch>(), directives: shared::<FakeDirectives>(),
        release: shared::<FakeRelease>(), transport: shared::<FakeTransport>(), suspendable: Vec::new(), ledger: Ledger::new(1000), clock: Arc::new(SystemClock),
    });
    signals.memory_warning(Pressure::Critical);
    eventually(|| !pool.first.load(Ordering::SeqCst)).await;
    signals.foreground();
    eventually(|| pool.inner.events.lock().unwrap().last() == Some(&"foreground".to_string())).await;
    assert_eq!(*pool.inner.steps.lock().unwrap(), vec![Step::Normal]);
}

fn events(rig: &Rig) -> Vec<String> {
    rig.pool.events.lock().unwrap().clone()
}

#[tokio::test]
async fn inv_api_05_memory_warning_lowers_the_step_and_releases_slots_by_level() {
    for (level, step, event) in [
        (Pressure::Moderate, Step::LowerQuality, "release_under Moderate"),
        (Pressure::Critical, Step::ShorterBuffer, "release_under Critical"),
    ] {
        let rig = rig();
        rig.signals.memory_warning(level);
        eventually(|| !events(&rig).is_empty()).await;
        assert_eq!(events(&rig), vec![event.to_string()]);
        assert_eq!(*rig.pool.steps.lock().unwrap(), vec![step]);
    }
}

#[tokio::test]
async fn inv_proxy_48_critical_pressure_and_background_shed() {
    for (trigger, sheds) in [
        (Box::new(|signals: &Signals| signals.memory_warning(Pressure::Critical)) as Box<dyn Fn(&Signals)>, 1),
        (Box::new(|signals: &Signals| signals.memory_warning(Pressure::Moderate)), 0),
        (Box::new(|signals: &Signals| signals.background()), 1),
    ] {
        let rig = rig();
        trigger(&rig.signals);
        eventually(|| !events(&rig).is_empty() && rig.transport.sheds.load(Ordering::SeqCst) == sheds).await;
        assert_eq!(rig.transport.sheds.load(Ordering::SeqCst), sheds);
    }
}

#[tokio::test]
async fn inv_api_05_pressure_and_background_stop_prefetch_drop_the_platform_memory_caches_and_forward_the_slot_directives() {
    for trigger in [|signals: &Signals| signals.memory_warning(Pressure::Critical), |signals: &Signals| signals.background()] {
        let rig = rig();
        *rig.pool.to_return.lock().unwrap() = vec![Directive::StopPrefetch, unload(1), Directive::DropMemoryCache];

        trigger(&rig.signals);

        eventually(|| !rig.directives.applied.lock().unwrap().is_empty() && rig.release.drops.load(Ordering::SeqCst) == 1).await;
        assert_eq!(rig.prefetch.stops.load(Ordering::SeqCst), 1);
        let applied = rig.directives.applied.lock().unwrap();
        assert!(matches!(applied.as_slice(), [batch] if matches!(batch.as_slice(), [Directive::Slot(Command::Unload { slot: 1 })])));
    }
}

#[tokio::test]
async fn inv_api_05_foreground_after_pressure_returns_the_step_to_normal() {
    let rig = rig();

    rig.signals.memory_warning(Pressure::Critical);
    rig.signals.foreground();

    eventually(|| events(&rig).contains(&"foreground".to_string())).await;
    assert_eq!(rig.pool.steps.lock().unwrap().last(), Some(&Step::Normal));
}

#[tokio::test]
async fn inv_api_05_signals_apply_in_the_order_they_arrive() {
    let rig = rig();

    rig.signals.background();
    rig.signals.foreground();
    rig.signals.memory_warning(Pressure::Moderate);

    eventually(|| events(&rig).len() == 3).await;
    assert_eq!(events(&rig), vec!["background", "foreground", "release_under Moderate"]);
}

#[tokio::test]
async fn inv_api_05_an_overflowing_queue_keeps_the_worst_pressure_and_the_last_lifecycle_signal() {
    let rig = rig();

    rig.signals.memory_warning(Pressure::Critical);
    for _ in 0..100 {
        rig.signals.memory_warning(Pressure::Moderate);
    }
    rig.signals.background();
    rig.signals.foreground();

    eventually(|| events(&rig).last() == Some(&"foreground".to_string())).await;
    let seen = events(&rig);
    assert!(seen.contains(&"release_under Critical".to_string()), "{seen:?}");
    assert!(seen.len() < 70, "{seen:?}");
}
