use tokio::sync::mpsc;

use crate::events::WorkerEvent;
use crate::home::HomeFeed;
use crate::i18n::{Key, keys};
use crate::models::{Album, DiscographyFilter};

struct HomeRequest {
    tx: mpsc::Sender<WorkerEvent>,
    feed: HomeFeed,
}

impl Drop for HomeRequest {
    fn drop(&mut self) {
        let tx = self.tx.clone();
        let event = WorkerEvent::HomeFeedFinished(self.feed);
        tokio::spawn(async move {
            let _ = tx.send(event).await;
        });
    }
}

use super::{api::client::EchoSpotifyClient, errors::api_request_error_message};

/// How far back the What's New feed reaches, as an ISO date cutoff.
const WHATS_NEW_WINDOW_DAYS: i64 = 90;
const WHATS_NEW_MAX_ARTISTS: usize = 50;
const WHATS_NEW_MAX_ALBUMS: usize = 50;
/// Between artists that hit the network: the albums endpoint carries a per-endpoint quota
/// that a startup burst over every followed artist exhausted for hours at a time.
const WHATS_NEW_ARTIST_PAUSE: std::time::Duration = std::time::Duration::from_millis(750);

/// The client for a Home feed's task and the guard that reports the feed finished when the
/// task ends. `None`, and the feed finished at once, when signed out.
fn feed_request(
    api_client: Option<EchoSpotifyClient>,
    tx: &mpsc::Sender<WorkerEvent>,
    feed: HomeFeed,
) -> Option<(EchoSpotifyClient, HomeRequest)> {
    let request = HomeRequest {
        tx: tx.clone(),
        feed,
    };
    Some((api_client?.third_party_only(), request))
}

/// Publishes a fetch's result; `Ok(None)` means an identical fetch in flight will.
async fn send_loaded<T>(
    tx: mpsc::Sender<WorkerEvent>,
    result: anyhow::Result<Option<T>>,
    loaded: impl FnOnce(T) -> WorkerEvent,
    label: Key,
    log_name: &str,
) {
    match result {
        Ok(Some(value)) => {
            let _ = tx.send(loaded(value)).await;
        }
        Ok(None) => {}
        Err(e) => send_api_error(tx, label, log_name, e).await,
    }
}

pub fn spawn_top_tracks(
    api_client: Option<EchoSpotifyClient>,
    tx: mpsc::Sender<WorkerEvent>,
    range: crate::models::TopItemsRange,
) {
    let Some((api, request)) = feed_request(api_client, &tx, HomeFeed::TopTracks) else {
        return;
    };
    tokio::spawn(async move {
        let _request = request;
        let restored = range == crate::models::TopItemsRange::Medium
            && crate::config::AppConfig::with_cache(|cache| cache.top_tracks.is_some());
        let first_page_tx = tx.clone();
        let on_first_page = |page: &[crate::models::Track]| {
            if restored {
                return;
            }
            let tx = first_page_tx.clone();
            let page = page.to_vec();
            tokio::spawn(async move {
                let _ = tx.send(WorkerEvent::TopTracksLoaded(page)).await;
            });
        };
        let result = api.top_tracks(range, on_first_page).await;
        let loaded = WorkerEvent::TopTracksLoaded;
        send_loaded(tx, result, loaded, keys::library::TOP_TRACKS, "top_tracks").await;
    });
}

pub fn spawn_top_artists(
    api_client: Option<EchoSpotifyClient>,
    tx: mpsc::Sender<WorkerEvent>,
    range: crate::models::TopItemsRange,
) {
    let Some((api, request)) = feed_request(api_client, &tx, HomeFeed::TopArtists) else {
        return;
    };
    tokio::spawn(async move {
        let _request = request;
        let result = api.top_artists(range).await;
        let loaded = WorkerEvent::TopArtistsLoaded;
        send_loaded(
            tx,
            result,
            loaded,
            keys::library::TOP_ARTISTS,
            "top_artists",
        )
        .await;
    });
}

pub fn spawn_recently_played(api_client: Option<EchoSpotifyClient>, tx: mpsc::Sender<WorkerEvent>) {
    let Some((api, request)) = feed_request(api_client, &tx, HomeFeed::RecentlyPlayed) else {
        return;
    };
    tokio::spawn(async move {
        let _request = request;
        let result = api.recently_played().await;
        let loaded = WorkerEvent::RecentlyPlayedLoaded;
        send_loaded(
            tx,
            result,
            loaded,
            keys::library::RECENTLY_PLAYED,
            "recently_played",
        )
        .await;
    });
}

/// Not a Home feed of its own, so no finished report.
pub fn spawn_followed_artists(
    api_client: Option<EchoSpotifyClient>,
    tx: mpsc::Sender<WorkerEvent>,
) {
    let Some(api) = api_client else {
        return;
    };
    tokio::spawn(async move {
        let result = api.third_party_only().followed_artists().await;
        let loaded = WorkerEvent::FollowedArtistsLoaded;
        send_loaded(
            tx,
            result,
            loaded,
            keys::operations::FOLLOWED_ARTISTS,
            "followed_artists",
        )
        .await;
    });
}

/// Writes the follow, then reloads the followed list whether or not it succeeded so a
/// failed optimistic flip in the app is undone by the reload.
pub fn spawn_set_artist_followed(
    api_client: Option<EchoSpotifyClient>,
    tx: mpsc::Sender<WorkerEvent>,
    artist_id: String,
    follow: bool,
) {
    let Some(api) = api_client else {
        return;
    };
    tokio::spawn(async move {
        let label = if follow {
            keys::operations::FOLLOW_ARTIST
        } else {
            keys::operations::UNFOLLOW_ARTIST
        };
        if let Err(e) = api.set_artist_followed(&artist_id, follow).await {
            send_api_error(tx.clone(), label, "set_artist_followed", e).await;
        }
        match api.refresh_followed_artists().await {
            Ok(artists) => {
                let _ = tx.send(WorkerEvent::FollowedArtistsLoaded(artists)).await;
            }
            Err(e) => {
                send_api_error(
                    tx,
                    keys::operations::FOLLOWED_ARTISTS,
                    "followed_artists",
                    e,
                )
                .await
            }
        }
    });
}

/// Scans followed artists' discographies for recent releases. Serves the 6h persistent
/// cache when fresh; otherwise walks artists sequentially through the shared artist-albums
/// cache (warming artist pages as a side effect), emitting cumulative snapshots as it goes.
/// The snapshots keep the stale persisted releases so a restored shelf never shrinks
/// mid-walk; only the final list is the walk alone.
pub fn spawn_whats_new(api_client: Option<EchoSpotifyClient>, tx: mpsc::Sender<WorkerEvent>) {
    let Some((api, request)) = feed_request(api_client, &tx, HomeFeed::NewReleases) else {
        return;
    };
    tokio::spawn(async move {
        let _request = request;
        if let Some(albums) =
            crate::config::AppConfig::with_cache(crate::config::CacheData::get_whats_new)
        {
            let _ = tx
                .send(WorkerEvent::WhatsNewLoaded {
                    albums,
                    done: 1,
                    total: 1,
                })
                .await;
            return;
        }

        let artists = match api.followed_artists().await {
            Ok(Some(artists)) => artists,
            Ok(None) => return,
            Err(e) => {
                send_api_error(tx, keys::desktop::WHATS_NEW, "whats_new", e).await;
                return;
            }
        };

        let cutoff = whats_new_cutoff();
        let stale = crate::config::AppConfig::with_cache(|cache| {
            crate::config::stale_value(&cache.whats_new)
        })
        .unwrap_or_default();
        let total = artists.len().min(WHATS_NEW_MAX_ARTISTS);
        let mut merged: Vec<Album> = Vec::new();
        for (index, artist) in artists.into_iter().take(WHATS_NEW_MAX_ARTISTS).enumerate() {
            let done = index + 1;
            let mut from_network = false;
            match api.own_releases(&artist.id).await {
                Ok(response) => {
                    from_network = response.refreshed.is_some();
                    if let Some(albums) = response.refreshed.or(response.cached) {
                        merged.extend(albums);
                    }
                }
                Err(error) if super::api::rate_limit::is_probable_rate_limit(&error) => {
                    send_api_error(tx, keys::desktop::WHATS_NEW, "whats_new", error).await;
                    return;
                }
                Err(_) => {}
            }
            if done % 3 == 0 && done < total {
                let _ = tx
                    .send(WorkerEvent::WhatsNewLoaded {
                        albums: recent_releases(&[merged.as_slice(), &stale].concat(), &cutoff),
                        done,
                        total,
                    })
                    .await;
            }
            if from_network && done < total {
                tokio::time::sleep(WHATS_NEW_ARTIST_PAUSE).await;
            }
        }

        let albums = recent_releases(&merged, &cutoff);
        crate::config::AppConfig::update_cache(|cache| cache.set_whats_new(albums.clone()));
        let _ = tx
            .send(WorkerEvent::WhatsNewLoaded {
                albums,
                done: total,
                total,
            })
            .await;
    });
}

fn whats_new_cutoff() -> String {
    (chrono::Utc::now() - chrono::Duration::days(WHATS_NEW_WINDOW_DAYS))
        .format("%Y-%m-%d")
        .to_string()
}

pub fn spawn_recent_contexts(api_client: Option<EchoSpotifyClient>, tx: mpsc::Sender<WorkerEvent>) {
    let Some((api, request)) = feed_request(api_client, &tx, HomeFeed::RecentContexts) else {
        return;
    };
    tokio::spawn(async move {
        let _request = request;
        let result = api.recent_contexts().await.map(Some);
        let loaded = WorkerEvent::RecentContextsLoaded;
        send_loaded(
            tx,
            result,
            loaded,
            keys::library::RECENTLY_PLAYED,
            "recent_contexts",
        )
        .await;
    });
}

/// Filters to the artist's own releases dated on or after `cutoff` (ISO string compare, so
/// year-only precision entries drop out), dedupes by id, newest first, capped. Features on
/// other artists' records are fetched for the artist page but are not news here.
fn recent_releases(albums: &[Album], cutoff: &str) -> Vec<Album> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Album> = albums
        .iter()
        .filter(|album| DiscographyFilter::All.matches(album))
        .filter(|album| {
            album
                .release_date
                .as_deref()
                .is_some_and(|date| date >= cutoff)
        })
        .filter(|album| seen.insert(album.id.clone()))
        .cloned()
        .collect();
    out.sort_by(|a, b| b.release_date.cmp(&a.release_date));
    out.truncate(WHATS_NEW_MAX_ALBUMS);
    out
}

async fn send_api_error(
    tx: mpsc::Sender<WorkerEvent>,
    label: Key,
    log_name: &str,
    err: anyhow::Error,
) {
    let message = api_request_error_message(&err);
    super::api::client::log_api(&format!("{log_name} err: {err:?}"));
    let _ = tx
        .send(WorkerEvent::ApiRequestFailed {
            label: label.into(),
            message,
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, release_date: Option<&str>) -> Album {
        Album {
            id: id.to_string(),
            name: id.to_string(),
            artists: String::new(),
            image_url: None,
            thumb_url: None,
            release_year: release_date
                .map(|d| d.chars().take(4).collect())
                .unwrap_or_default(),
            release_date: release_date.map(str::to_string),
            track_count: None,
            group: Some(crate::models::AlbumGroup::Album),
        }
    }

    #[test]
    fn recent_releases_filters_dedupes_and_sorts_newest_first() {
        let albums = vec![
            album("old", Some("2025-01-01")),
            album("new", Some("2026-08-01")),
            album("newer", Some("2026-08-05")),
            album("new", Some("2026-08-01")),
            album("year-only", Some("2026")),
            album("undated", None),
            Album {
                group: Some(crate::models::AlbumGroup::AppearsOn),
                ..album("feature", Some("2026-08-06"))
            },
        ];
        let out = recent_releases(&albums, "2026-05-10");
        let ids: Vec<&str> = out.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["newer", "new"]);
    }

    #[tokio::test]
    async fn an_api_error_is_appended_to_the_api_log_without_truncating_it() {
        let marker = format!("earlier line {}", std::process::id());
        super::super::api::client::log_api(&marker);
        let (tx, mut rx) = mpsc::channel(1);
        send_api_error(
            tx,
            keys::library::TOP_TRACKS,
            "top_tracks",
            anyhow::anyhow!("boom"),
        )
        .await;

        let log =
            std::fs::read_to_string(crate::config::debug_log_path("echo-debug-api.log")).unwrap();
        assert!(log.contains(&marker));
        assert!(log.contains("top_tracks err: boom"));
        assert!(matches!(
            rx.recv().await,
            Some(WorkerEvent::ApiRequestFailed { .. })
        ));
    }

    #[test]
    fn recent_releases_month_precision_survives_the_cutoff() {
        let albums = vec![album("month", Some("2026-08"))];
        assert_eq!(recent_releases(&albums, "2026-05-10").len(), 1);
        assert_eq!(recent_releases(&albums, "2026-09-01").len(), 0);
    }
}
