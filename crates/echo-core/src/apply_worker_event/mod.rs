use tokio::sync::mpsc;

use crate::{
    app::AppState,
    events::{AppEvent, WorkerEvent},
};

pub(crate) mod artist;
mod auth;
mod data;
mod images;
mod library;
mod misc;
mod playback;

pub fn apply_worker_event(
    worker_event: WorkerEvent,
    state: &mut AppState,
    app_tx: &mpsc::UnboundedSender<AppEvent>,
    worker_tx: &mpsc::Sender<WorkerEvent>,
) {
    use crate::home::HomeFeed;
    let completed = match &worker_event {
        WorkerEvent::PlaylistsLoaded(_) => Some(HomeFeed::MadeForYou),
        WorkerEvent::TopTracksLoaded(_) => Some(HomeFeed::TopTracks),
        WorkerEvent::TopArtistsLoaded(_) => Some(HomeFeed::TopArtists),
        WorkerEvent::RecentlyPlayedLoaded(_) => Some(HomeFeed::RecentlyPlayed),
        WorkerEvent::RecentContextsLoaded(_) => Some(HomeFeed::RecentContexts),
        WorkerEvent::WhatsNewLoaded { done, total, .. } if done == total => {
            Some(HomeFeed::NewReleases)
        }
        _ => None,
    };
    if let Some(feed) = completed {
        let range = matches!(feed, HomeFeed::TopTracks | HomeFeed::TopArtists)
            .then_some(state.ui.library_config.top_items_range);
        data::handle_home_feed_finished(state, feed, range, true);
    }
    match worker_event {
        WorkerEvent::PlaylistDetailsUpdated {
            id,
            name,
            description,
            public,
        } => {
            crate::intent::apply_playlist_details(state, &id, &name, &description, public);
        }
        WorkerEvent::PlaylistOperationCompleted { key, name } => {
            let message =
                crate::i18n::t(key, &state.ui.library_config.language).replace("{}", &name);
            misc::set_timed_status(state, message, 3);
        }
        WorkerEvent::RecentContextsLoaded(contexts) => state.data.recent_contexts = contexts,
        WorkerEvent::HomeFeedFinished(feed) => {
            data::handle_home_feed_finished(state, feed, None, false)
        }
        WorkerEvent::AuthenticationComplete => auth::handle(state),
        WorkerEvent::SpotifyReauthorizationRequired => {
            auth::handle_reauthorization_required(state, app_tx)
        }
        WorkerEvent::SpotifyAuthenticationFailed { message } => {
            auth::handle_failure(state, message)
        }
        WorkerEvent::UserIdentityLoaded(user_id) => auth::handle_user_identity(state, user_id),
        WorkerEvent::ForceContextRefresh => misc::handle_force_context_refresh(state, app_tx),
        WorkerEvent::ApiRequestFailed { label, message } => {
            misc::handle_api_request_failed(state, label, message)
        }
        WorkerEvent::AudioOutputUnavailable { message } => {
            misc::handle_audio_output_unavailable(state, message)
        }
        WorkerEvent::AudioOutputRecovered => misc::handle_audio_output_recovered(state),
        WorkerEvent::SleepTimerExpired => misc::handle_sleep_timer_expired(state),
        WorkerEvent::PlaylistsLoaded(playlists) => {
            library::handle_playlists_loaded(state, playlists)
        }
        WorkerEvent::SpotifyRootlistLoaded(entries) => {
            library::handle_spotify_rootlist_loaded(state, entries)
        }
        WorkerEvent::AlbumsLoaded(albums) => library::handle_albums_loaded(state, albums),
        WorkerEvent::LocalLibraryLoaded { library, report } => {
            library::handle_local_library_loaded(state, library, report)
        }
        WorkerEvent::LocalPlaylistsLoaded(playlists) => {
            library::handle_local_playlists_loaded(state, playlists)
        }
        WorkerEvent::LikedStatusUpdate(results) => {
            library::handle_liked_status_update(state, results)
        }
        WorkerEvent::LikedSongsUpdated { tracks, total } => {
            data::handle_liked_songs_updated(state, worker_tx, tracks, total)
        }
        WorkerEvent::Tick => playback::handle_tick(state, app_tx),
        WorkerEvent::PlaybackProgress(progress_ms) => {
            state.playback.progress_ms = progress_ms;
            state.playback.playback_last_updated_at = Some(std::time::Instant::now());
        }
        WorkerEvent::PlaybackStarted { item } => {
            playback::handle_playback_started(state, app_tx, worker_tx, item)
        }
        WorkerEvent::SyncPlaybackState(snapshot) => {
            playback::handle_sync_playback_state(state, app_tx, worker_tx, snapshot)
        }
        WorkerEvent::PlaybackControlState { is_playing } => {
            playback::handle_playback_control_state(state, is_playing)
        }
        WorkerEvent::TrackMetadataLoaded {
            track_id,
            title,
            artist,
            image_url,
        } => playback::handle_track_metadata_loaded(
            state, worker_tx, track_id, title, artist, image_url,
        ),
        WorkerEvent::TrackImageProcessed { track_id, artwork } => {
            playback::handle_track_image_processed(state, track_id, artwork)
        }
        WorkerEvent::LyricsLoaded { track_id, lyrics } => {
            playback::handle_lyrics_loaded(state, &track_id, lyrics)
        }
        WorkerEvent::AudioVisualizationReady(bands, flag) => {
            playback::handle_audio_visualization_ready(state, bands, flag)
        }
        WorkerEvent::HeaderImageProcessed(artwork) => images::handle(state, artwork),
        WorkerEvent::ThumbnailProcessed { url, tier, artwork } => {
            images::handle_thumbnail(state, url, tier, artwork)
        }
        WorkerEvent::TracksLoaded(tracks, context) => {
            data::handle_tracks_loaded(state, worker_tx, tracks, context)
        }
        WorkerEvent::ContextDetailsLoaded {
            context_id,
            details,
        } => data::handle_context_details_loaded(state, &context_id, details),
        WorkerEvent::TracksLoadFailed {
            context_id: _,
            message,
        } => data::handle_tracks_load_failed(state, message),
        WorkerEvent::SearchResultsLoaded(results) => {
            data::handle_search_results_loaded(state, results)
        }
        WorkerEvent::QueueLoaded(tracks) => data::handle_queue_loaded(state, tracks),
        WorkerEvent::DevicesLoaded(devices) => data::handle_devices_loaded(state, devices),
        WorkerEvent::TracksQueued(ids) => {
            data::handle_tracks_queued(state, ids);
            if state.queue_visible() {
                let _ = app_tx.send(AppEvent::FetchQueue);
            }
        }
        WorkerEvent::TopTracksLoaded(tracks) => data::handle_top_tracks_loaded(state, tracks),
        WorkerEvent::TopArtistsLoaded(artists) => data::handle_top_artists_loaded(state, artists),
        WorkerEvent::RecentlyPlayedLoaded(tracks) => {
            data::handle_recently_played_loaded(state, tracks)
        }
        WorkerEvent::FollowedArtistsLoaded(artists) => {
            data::handle_followed_artists_loaded(state, artists)
        }
        WorkerEvent::WhatsNewLoaded {
            albums,
            done,
            total,
        } => data::handle_whats_new_loaded(state, albums, done, total),
        WorkerEvent::ArtistPageOpened {
            artist_id,
            artist_name,
            artist_image_url,
        } => artist::handle_page_opened(state, worker_tx, artist_id, artist_name, artist_image_url),
        WorkerEvent::ArtistAlbumsLoaded {
            artist_id,
            filter,
            page,
        } => artist::handle_albums_loaded(state, artist_id, filter, page),
        WorkerEvent::ArtistAlbumsLoadFailed { artist_id, message } => {
            artist::handle_albums_load_failed(state, artist_id, message)
        }
        WorkerEvent::ArtistAlbumsRateLimited {
            artist_id,
            retry_after_secs,
        } => artist::handle_albums_rate_limited(state, artist_id, retry_after_secs),
        WorkerEvent::ArtistImageResolved {
            artist_id,
            image_url,
        } => artist::handle_image_resolved(state, worker_tx, artist_id, image_url),
        WorkerEvent::ArtistTopTracksLoaded { artist_id, tracks } => {
            artist::handle_top_tracks_loaded(state, artist_id, tracks)
        }
        WorkerEvent::ArtistTopTracksLoadFailed { artist_id, message } => {
            artist::handle_top_tracks_load_failed(state, artist_id, message)
        }
    }
    crate::history::observe(state, std::time::Instant::now());
    crate::session::persist_if_changed(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TrackListContext;
    use tokio::sync::mpsc;

    #[test]
    fn local_progress_moves_only_the_position() {
        let (app_tx, _app_rx) = mpsc::unbounded_channel();
        let (worker_tx, _) = mpsc::channel(1);
        let mut state = AppState::new();
        state.playback.playing_track_id = Some("local:a".to_string());
        state.playback.is_playing = true;
        state.data.queue = vec![crate::models::Track::default()];

        apply_worker_event(
            WorkerEvent::PlaybackProgress(5_000),
            &mut state,
            &app_tx,
            &worker_tx,
        );

        assert_eq!(state.playback.progress_ms, 5_000);
        assert!(state.playback.playback_last_updated_at.is_some());
        assert!(state.playback.is_playing);
        assert_eq!(state.playback.playing_track_id.as_deref(), Some("local:a"));
        assert_eq!(state.data.queue.len(), 1);
    }

    #[test]
    fn force_context_refresh_reuses_stored_context() {
        let (app_tx, mut app_rx) = mpsc::unbounded_channel();
        let (worker_tx, _) = mpsc::channel(1);
        let mut state = AppState::new();
        let context = TrackListContext::playlist(
            "playlist".to_string(),
            "Playlist".to_string(),
            "Owner".to_string(),
            "owner".to_string(),
            None,
        );
        state.ui.active_view = crate::app::ActiveView::TrackList;
        state.data.active_tracklist_context = Some(context.clone());

        apply_worker_event(
            WorkerEvent::ForceContextRefresh,
            &mut state,
            &app_tx,
            &worker_tx,
        );

        let AppEvent::RefreshContextTracks(sent) = app_rx.try_recv().unwrap() else {
            panic!("expected RefreshContextTracks");
        };
        assert_eq!(sent, context);
    }
}
