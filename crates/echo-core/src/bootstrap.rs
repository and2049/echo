//! Shared startup: channels, worker, config and initial state.
//!
//! Desktop startup spawns the [`Worker`](crate::worker::Worker) on the current tokio runtime,
//! loads config and caches into an [`AppState`], and picks the starting mode. Everything before
//! rendering begins lives here.

use tokio::sync::mpsc;

use crate::app::{AppMode, AppState};
use crate::config::{AppConfig, stale_value};
use crate::events::{AppEvent, WorkerEvent};
use crate::worker::Worker;

const CONFIG_DAMAGE_NOTICE_SECS: u64 = 30;

pub struct Bootstrap {
    pub state: AppState,
    pub config: AppConfig,
    /// Frontend → worker. Unbounded so sends need no async context.
    pub app_tx: mpsc::UnboundedSender<AppEvent>,
    /// Worker → frontend. The frontend owns the receiving end of its own redraw source.
    pub app_rx: mpsc::Receiver<WorkerEvent>,
    /// Cloneable sender for the worker→frontend channel, used by image tasks and
    /// `apply_worker_event`.
    pub worker_tx: mpsc::Sender<WorkerEvent>,
}

/// Must be called from within a tokio runtime — the worker is spawned onto it.
pub fn init() -> Bootstrap {
    let (app_tx, worker_rx) = mpsc::unbounded_channel::<AppEvent>();
    let (worker_tx, app_rx) = mpsc::channel::<WorkerEvent>(32);

    let worker = Worker::new(worker_rx, worker_tx.clone(), app_tx.clone());
    tokio::spawn(async move {
        worker.run().await;
    });

    let config = AppConfig::load();
    let mut state = initial_state(&config, &worker_tx);
    if let Some(damage) = AppConfig::damage() {
        state.set_status(damage.to_string(), CONFIG_DAMAGE_NOTICE_SECS);
    }

    if config.spotify_credentials.is_some() {
        state.ui.mode = AppMode::Authenticating;
        let _ = app_tx.send(AppEvent::StartAuth);
    } else if config.library.local_music_dir.is_some() {
        state.ui.mode = AppMode::Normal;
    } else {
        state.ui.mode = AppMode::Setup;
    }
    if let Some(path) = config.library.local_music_dir.clone() {
        let _ = app_tx.send(AppEvent::StartLocalLibraryAutoRefresh(path));
    }

    Bootstrap {
        state,
        config,
        app_tx,
        app_rx,
        worker_tx,
    }
}

fn initial_state(config: &AppConfig, worker_tx: &mpsc::Sender<WorkerEvent>) -> AppState {
    let mut state = AppState::from_config(config);
    AppConfig::with_cache(|cache| {
        state.data.liked_tracks = cache.liked_tracks.clone();
        if let Some(playlists) = cache.get_playlists() {
            state.data.playlists = playlists;
            state.compute_library_view();
        }
        if let Some(albums) = cache.get_saved_albums() {
            state.data.saved_albums = albums;
        }
        if config.library.top_items_range == crate::models::TopItemsRange::Medium {
            state.data.top_tracks = stale_value(&cache.top_tracks).unwrap_or_default();
            state.data.top_artists = stale_value(&cache.top_artists).unwrap_or_default();
        }
        state.data.recently_played = stale_value(&cache.recently_played).unwrap_or_default();
        state.data.followed_artists = stale_value(&cache.followed_artists).unwrap_or_default();
        state.data.whats_new = stale_value(&cache.whats_new).unwrap_or_default();
        state.data.recent_contexts = crate::home::stale_recent_contexts(cache);
    });
    state.data.play_history = crate::history::load();
    crate::history::rebuild_recent(&mut state);
    if let Some(session) = crate::session::load() {
        crate::session::restore(&mut state, session, worker_tx);
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Scheme, ThemeMode};

    #[tokio::test]
    async fn a_theme_picked_before_appearance_modes_keeps_its_look_after_startup() {
        let mut config = AppConfig::default();
        config.library.active_theme = Some("chime".to_string());
        let (worker_tx, _worker_rx) = mpsc::channel(8);
        let state = initial_state(&config, &worker_tx);
        let library = &state.ui.library_config;
        assert_eq!(library.theme_mode, Some(ThemeMode::Light));
        assert_eq!(library.light_theme.as_deref(), Some("chime"));
        assert_eq!(
            crate::theme::active_scheme(library, Scheme::Dark),
            Scheme::Light
        );
        assert_eq!(library.active_theme.as_deref(), Some("chime"));
    }
}
