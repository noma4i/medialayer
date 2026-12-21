use super::loader::{LoadError, Loader};
use super::plan::Plan;
use super::settled::Outcome;
use super::source::{Source, SourceKind};
use crate::hls::is_manifest_url;
use crate::proxy::Priority;
use std::future::Future;
use std::time::Duration;
use tokio::sync::Notify;

pub(super) fn is_hls(source: &Source) -> bool {
    source.kind == SourceKind::Video && is_manifest_url(&source.url)
}

/// How a load ended: the public outcome, and whether the same request would fail the same way again.
pub(super) struct Ended {
    pub(super) outcome: Outcome,
    pub(super) rejected: bool,
}

impl From<Outcome> for Ended {
    fn from(outcome: Outcome) -> Ended {
        Ended { outcome, rejected: false }
    }
}

pub(super) async fn load_unit(loader: &dyn Loader, source: &Source, timeout: Duration) -> Ended {
    let progress = Notify::new();
    let loaded = match source.kind {
        SourceKind::Image => bounded(timeout, &progress, loader.load(&source.url, &source.headers, Priority::ImagePrefetch, &progress)).await,
        SourceKind::Audio | SourceKind::Video => {
            bounded(timeout, &progress, loader.load_first_block(&source.url, &source.headers, Priority::Prefetch)).await
        }
    };
    loaded.map_or_else(|ended| ended, |_| Outcome::Loaded.into())
}

pub(super) async fn bounded(timeout: Duration, progress: &Notify, load: impl Future<Output = Result<u64, LoadError>>) -> Result<u64, Ended> {
    tokio::pin!(load);
    loop {
        tokio::select! {
            biased;
            result = &mut load => return result.map_err(|error| Ended { rejected: !error.transient, outcome: Outcome::Failed(error.reason) }),
            _ = progress.notified() => {},
            _ = tokio::time::sleep(timeout) => return Err(Outcome::TimedOut.into()),
        }
    }
}

async fn playlist_plan(loader: &dyn Loader, source: &Source, url: &str, timeout: Duration) -> Result<std::sync::Arc<crate::proxy::StoredPlaylist>, Ended> {
    let progress = Notify::new();
    bounded(timeout, &progress, loader.load(url, &source.headers, Priority::Prefetch, &progress)).await?;
    loader.playlist(url, &source.headers).await.ok_or_else(|| Outcome::Failed(format!("playlist {url} is not stored")).into())
}

pub(super) async fn read_plan(loader: &dyn Loader, source: &Source, timeout: Duration, max_chunks: usize) -> Result<Plan, Ended> {
    let mut playlist_url = source.url.clone();
    let mut playlists = vec![playlist_url.clone()];
    let mut stored = playlist_plan(loader, source, &playlist_url, timeout).await?;
    if stored.plan.is_master {
        let variant = stored.plan.variants.first()
            .ok_or_else(|| Ended::from(Outcome::Failed("master playlist lists no variants".to_string())))?;
        playlist_url = variant.clone();
        playlists.push(playlist_url.clone());
        stored = playlist_plan(loader, source, &playlist_url, timeout).await?;
    }
    let chunks = stored.plan.chunks.iter().take(max_chunks).cloned().collect();
    Ok(Plan { playlists, chunks, headers: source.headers.clone() })
}
