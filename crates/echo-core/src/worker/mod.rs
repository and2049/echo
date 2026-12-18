pub mod api;
pub mod artist_page;
pub mod audio;
pub mod browse;
mod debug_log;
pub mod errors;
mod liked_songs;
pub mod local_files;
pub mod local_playback;
mod lyrics;
pub mod media;
mod playlist_edit;
mod rootlist;
#[cfg(test)]
mod test_support;
pub mod tracks;
pub mod visualization;
pub mod volume;

use crate::config::AppConfig;
use crate::events::{
    AppEvent, AuthenticationFailure, PlaybackSnapshot, RequestFailure, WorkerEvent,
};
use crate::i18n::keys::{self, operations};
use crate::models::{
    LocalLibrary, LocalPlaylist, LocalPlaylistEntry, PlaybackItem, PlaybackTarget, Track,
    TrackSource, stable_local_playlist_id,
};
use api::SpotifyWorker;
use local_playback::{
    LocalPlaybackEngine, LocalPlaybackError, LocalPlaybackResult, LocalPlaybackSnapshot,
    LocalPlaybackTick, RepeatMode,
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use rspotify::clients::OAuthClient;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

type LocalScanResult = std::result::Result<(LocalLibrary, crate::models::LocalScanReport), String>;

const PLAY_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Clone, PartialEq)]
enum PlayDebounceKey {
    TogglePlayback,
    PlayTrack(String),
    PlayContext(String),
}

struct PlayGuard {
    flag: Arc<AtomicBool>,
}

impl PlayGuard {
    fn try_acquire(flag: &Arc<AtomicBool>) -> Option<Self> {
        if flag.swap(true, Ordering::SeqCst) {
            None
        } else {
            Some(Self {
                flag: Arc::clone(flag),
            })
        }
    }
}

impl Drop for PlayGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

pub struct Worker {
    rx: mpsc::UnboundedReceiver<AppEvent>,
    tx: mpsc::Sender<WorkerEvent>,
    media_tx: mpsc::Sender<media::MediaUpdate>,
    first_party: Option<api::first_party::SpotifyWebApi>,
    spotify_mixer: Arc<parking_lot::Mutex<Option<Arc<dyn librespot_playback::mixer::Mixer>>>>,
    spotify_spirc: Arc<parking_lot::Mutex<Option<librespot_connect::Spirc>>>,
    spotify_session: SessionHolder,
    lyrics_task: Option<tokio::task::JoinHandle<()>>,
    spotify_output_available: Arc<AtomicBool>,
    play_debounce: Option<(PlayDebounceKey, Instant)>,
    play_in_flight: Arc<AtomicBool>,
}

/// Refetches the whole playlist library, then caches and publishes it.
pub(crate) async fn publish_playlists(
    sp: &SpotifyWorker,
    tx: &mpsc::Sender<WorkerEvent>,
) -> anyhow::Result<()> {
    let playlists = sp.fetch_playlists().await?;
    AppConfig::update_cache(|cache| cache.set_playlists(playlists.clone()));
    let _ = tx.send(WorkerEvent::PlaylistsLoaded(playlists)).await;
    Ok(())
}

/// Refetches the saved albums, then caches and publishes them; a failure keeps those shown.
async fn publish_albums(sp: &SpotifyWorker, tx: &mpsc::Sender<WorkerEvent>) {
    if let Ok(albums) = sp.fetch_albums().await {
        AppConfig::update_cache(|cache| cache.set_saved_albums(albums.clone()));
        let _ = tx.send(WorkerEvent::AlbumsLoaded(albums)).await;
    }
}

fn save_rootlist_cache(rootlist: Vec<crate::models::RootlistEntry>) {
    AppConfig::update_cache(|cache| cache.spotify_rootlist = rootlist);
}

/// Shared handle to the playback session, which also answers the reads the Web API lacks.
pub(crate) type SessionHolder = Arc<parking_lot::Mutex<Option<librespot_core::session::Session>>>;

/// Reads the Spotify folders over `session` and publishes them. A failure keeps the folders
/// already shown.
pub(crate) async fn refresh_spotify_folders(
    session: librespot_core::session::Session,
    tx: mpsc::Sender<WorkerEvent>,
) {
    match rootlist::fetch(&session).await {
        Ok(entries) => {
            save_rootlist_cache(entries.clone());
            let _ = tx.send(WorkerEvent::SpotifyRootlistLoaded(entries)).await;
        }
        Err(err) => {
            let _ = std::fs::write(
                crate::config::debug_log_path("echo-debug-rootlist.log"),
                format!("Rootlist fetch error: {err:?}"),
            );
        }
    }
}

fn invalidate_playlist_context_cache(playlist_id: &str) {
    AppConfig::update_cache(|cache| cache.invalidate_playlist_context(playlist_id));
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActivePlaybackSource {
    Spotify,
    Local,
}

/// Which engine owns playback, shared with the Spotify sync tasks: a report that lands after
/// local playback took over must not replace what the local engine publishes, which after a
/// start is only its progress.
#[derive(Clone, Default)]
struct ActiveSource(Arc<parking_lot::Mutex<Option<ActivePlaybackSource>>>);

impl ActiveSource {
    fn set(&self, source: Option<ActivePlaybackSource>) {
        *self.0.lock() = source;
    }

    fn is_local(&self) -> bool {
        *self.0.lock() == Some(ActivePlaybackSource::Local)
    }
}

/// Runs `task` once every task chained before it has finished, so edits to the same list
/// apply in the order they were issued.
fn chain(
    slot: &mut Option<tokio::task::JoinHandle<()>>,
    task: impl std::future::Future<Output = ()> + Send + 'static,
) {
    let previous = slot.take();
    *slot = Some(tokio::spawn(async move {
        if let Some(previous) = previous {
            let _ = previous.await;
        }
        task.await;
    }));
}

/// Waits for every task chained in `slot`.
async fn settle(slot: &mut Option<tokio::task::JoinHandle<()>>) {
    if let Some(task) = slot.take() {
        let _ = task.await;
    }
}

/// Sign-in runs on its own task, up to minutes for a browser authorization. Meanwhile every
/// command waits in arrival order, as most need the client it produces, while ticks and local
/// playback carry on.
enum AuthState {
    Idle,
    Pending {
        result: tokio::sync::oneshot::Receiver<AuthResult>,
        deferred: VecDeque<AppEvent>,
    },
}

type AuthResult = (AppConfig, Result<SpotifyWorker, api::SpotifyAuthError>);

/// The pending sign-in's result, `None` if its task died; never resolves while idle.
async fn auth_finished(auth: &mut AuthState) -> Option<AuthResult> {
    match auth {
        AuthState::Pending { result, .. } => result.await.ok(),
        AuthState::Idle => std::future::pending().await,
    }
}

/// The next command: one deferred during sign-in, else a fresh one.
async fn next_event(
    replay: &mut VecDeque<AppEvent>,
    rx: &mut mpsc::UnboundedReceiver<AppEvent>,
) -> Option<AppEvent> {
    match replay.pop_front() {
        Some(event) => Some(event),
        None => rx.recv().await,
    }
}

/// How a local playback command ended; `Played` carries the now-current track's id.
enum LocalOutcome {
    Played(Option<String>),
    OutputUnavailable,
    TrackFailed,
}

async fn emit_local_snapshot(
    tx: &mpsc::Sender<WorkerEvent>,
    media_tx: &mpsc::Sender<media::MediaUpdate>,
    snapshot: LocalPlaybackSnapshot,
    playback_started: bool,
) {
    if playback_started && let Some(item) = snapshot.item.clone() {
        let _ = tx.send(WorkerEvent::PlaybackStarted { item }).await;
    }
    if let Some(item) = snapshot.item.clone() {
        let _ = media_tx
            .send(media::MediaUpdate::Metadata {
                title: item.title.clone(),
                artist: item.artist.clone(),
                album: crate::models::BuiltInList::LocalMusic.default_title(),
                duration_ms: item.duration_ms,
                cover_url: item.image_url.clone(),
            })
            .await;
    }
    let _ = media_tx
        .send(media::MediaUpdate::Playback(
            snapshot.is_playing,
            snapshot.progress_ms,
        ))
        .await;
    let _ = tx
        .send(WorkerEvent::SyncPlaybackState(PlaybackSnapshot {
            is_playing: snapshot.is_playing,
            is_shuffled: snapshot.is_shuffled,
            repeat_mode: snapshot.repeat_mode,
            device_name: "Local".to_string(),
            progress_ms: snapshot.progress_ms,
            item: snapshot.item,
            context: None,
        }))
        .await;
    let _ = tx.send(WorkerEvent::QueueLoaded(snapshot.queue)).await;
}

async fn emit_audio_output_unavailable(
    tx: &mpsc::Sender<WorkerEvent>,
    media_tx: &mpsc::Sender<media::MediaUpdate>,
    snapshot: LocalPlaybackSnapshot,
    message: String,
) {
    emit_local_snapshot(tx, media_tx, snapshot, false).await;
    let _ = tx
        .send(WorkerEvent::AudioOutputUnavailable { message })
        .await;
}

async fn emit_audio_output_recovered(tx: &mpsc::Sender<WorkerEvent>) {
    let _ = tx.send(WorkerEvent::AudioOutputRecovered).await;
}

const SYNC_RETRY_ATTEMPTS: u32 = 8;

/// Delay before retry `attempt` of the post-command playback sync. Attempt 0 fires immediately;
/// the total sleep budget is ≈7s — Spotify's /me/player usually converges within a couple of
/// seconds of a play command, but slow devices have been observed taking noticeably longer.
fn sync_retry_delay(attempt: u32) -> std::time::Duration {
    std::time::Duration::from_millis(250 * u64::from(attempt))
}

/// Appending (rather than overwriting per task) keeps failed syncs inspectable after later
/// successful ones.
fn write_sync_log(log: &str) {
    debug_log::append("echo-debug-sync.log", log);
}

/// Whether a post-command sync snapshot represents the new playback state, as opposed to
/// Spotify's eventually-consistent echo of the pre-command track (which must be retried, not
/// published — publishing it re-seeds the progress ticker and freezes the bar on the old song).
fn should_publish_sync_snapshot(
    previous_track_id: Option<&str>,
    item_id: Option<&str>,
    progress_ms: u32,
    allow_same_track_reset: bool,
) -> bool {
    let track_changed = previous_track_id != item_id;
    let same_track_reset = allow_same_track_reset && item_id.is_some() && progress_ms <= 3_000;
    item_id.is_some() && (track_changed || same_track_reset || previous_track_id.is_none())
}

async fn send_sync_snapshot(
    tx: &mpsc::Sender<WorkerEvent>,
    output_available: &Arc<AtomicBool>,
    active_source: &ActiveSource,
    mut snapshot: PlaybackSnapshot,
) {
    if active_source.is_local() {
        return;
    }
    snapshot.is_playing &= output_available.load(Ordering::SeqCst);
    let _ = tx.send(WorkerEvent::SyncPlaybackState(snapshot)).await;
}

/// After a playlist starts playing, pushes its remembered shuffle/repeat to the device. The
/// intents write the preference into config before dispatching the play event, so a fresh load
/// here always sees it; playlists without an entry (and albums/sentinels, which are never
/// written) are a no-op. Errors are swallowed like the interactive shuffle/repeat arms — the
/// next status poll shows the truth.
async fn apply_playlist_playback_pref(sp: &mut SpotifyWorker, context_id: &str) {
    let Some(pref) = AppConfig::load()
        .library
        .playlist_playback
        .remove(context_id)
    else {
        return;
    };
    let _ = sp.toggle_shuffle(pref.shuffle).await;
    let _ = sp.set_repeat_mode(repeat_state(&pref.repeat)).await;
}

fn repeat_state(label: &str) -> rspotify::model::RepeatState {
    match label {
        "Track" => rspotify::model::RepeatState::Track,
        "Context" => rspotify::model::RepeatState::Context,
        _ => rspotify::model::RepeatState::Off,
    }
}

fn resolve_local_queue_tracks(track_ids: &[String], library: &LocalLibrary) -> Vec<Track> {
    track_ids
        .iter()
        .filter_map(|track_id| {
            library
                .track_by_id(track_id)
                .map(crate::models::LocalTrack::to_track)
        })
        .collect()
}

fn merged_search_results(
    spotify: Option<crate::models::SearchResults>,
    local: crate::models::SearchResults,
) -> crate::models::SearchResults {
    let mut results = spotify.unwrap_or_default();
    results.tracks.extend(local.tracks);
    results.albums.extend(local.albums);
    results.artists.extend(local.artists);
    results.playlists.extend(local.playlists);
    results
}

fn current_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn schedule_local_scan(
    path: PathBuf,
    scan_tx: &mpsc::Sender<(PathBuf, LocalScanResult)>,
    scan_inflight: &mut bool,
    pending_scan: &mut Option<PathBuf>,
) {
    if *scan_inflight {
        *pending_scan = Some(path);
        return;
    }

    *scan_inflight = true;
    let tx = scan_tx.clone();
    tokio::task::spawn_blocking(move || {
        let result = run_local_scan(&path);
        let _ = tx.blocking_send((path, result));
    });
}

fn run_local_scan(path: &Path) -> LocalScanResult {
    let previous = AppConfig::load_local_library();
    let (library, report) =
        local_files::scan_local_library(path, &previous).map_err(|error| error.to_string())?;
    AppConfig::save_local_library(&library).map_err(|error| error.to_string())?;
    Ok((library, report))
}

fn start_local_watcher(
    root: PathBuf,
    watch_tx: mpsc::Sender<PathBuf>,
) -> anyhow::Result<RecommendedWatcher> {
    let callback_root = root.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return;
        };
        if event.paths.is_empty()
            || event
                .paths
                .iter()
                .any(|path| local_watch_path_relevant(path))
        {
            let _ = watch_tx.blocking_send(callback_root.clone());
        }
    })?;
    watcher.watch(&root, RecursiveMode::Recursive)?;
    Ok(watcher)
}

fn local_watch_path_relevant(path: &Path) -> bool {
    local_files::is_supported_audio_file(path) || is_folder_artwork_candidate(path)
}

fn is_folder_artwork_candidate(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            local_files::FOLDER_ARTWORK_NAMES.contains(&name.to_ascii_lowercase().as_str())
        })
}

async fn hydrate_library_lists(sp: &SpotifyWorker, tx: mpsc::Sender<WorkerEvent>) {
    let (rootlist, playlists, albums) = AppConfig::with_cache(|cache| {
        (
            cache.spotify_rootlist.clone(),
            cache.get_playlists_entry(),
            cache.get_saved_albums_entry(),
        )
    });
    if !rootlist.is_empty() {
        let _ = tx.send(WorkerEvent::SpotifyRootlistLoaded(rootlist)).await;
    }
    let playlists_need_refresh = if let Some(entry) = playlists {
        let needs_refresh = crate::config::CacheData::library_list_needs_refresh(&entry);
        let _ = tx.send(WorkerEvent::PlaylistsLoaded(entry.value)).await;
        needs_refresh
    } else {
        true
    };

    let albums_need_refresh = if let Some(entry) = albums {
        let needs_refresh = crate::config::CacheData::library_list_needs_refresh(&entry);
        let _ = tx.send(WorkerEvent::AlbumsLoaded(entry.value)).await;
        needs_refresh
    } else {
        true
    };

    if playlists_need_refresh {
        let sp = sp.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let _ = publish_playlists(&sp, &tx).await;
            let _ = tx
                .send(WorkerEvent::HomeFeedFinished(
                    crate::home::HomeFeed::MadeForYou,
                ))
                .await;
        });
    }

    if albums_need_refresh {
        let sp = sp.clone();
        tokio::spawn(async move {
            publish_albums(&sp, &tx).await;
        });
    }
}

/// The startup handoff: loads the user identity, then polls playback with backoff
/// (1s, 2s, 4s) so the librespot daemon has time to register before echo gives up, pausing
/// a stream librespot resumed by itself. Runs as its own task: the worker loop must keep
/// serving events (the Home feeds queue up behind authentication) while this waits.
/// The current track id, when one is playing, goes back to the loop through `handoff_tx`.
async fn playback_handoff(
    mut sp: SpotifyWorker,
    tx: mpsc::Sender<WorkerEvent>,
    is_playing: Arc<AtomicBool>,
    handoff_tx: mpsc::Sender<String>,
    active_source: ActiveSource,
) {
    use rspotify::prelude::{Id, OAuthClient};

    if let Ok(user) = sp.client.current_user().await {
        let _ = tx
            .send(WorkerEvent::UserIdentityLoaded(user.id.id().to_string()))
            .await;
    }

    for attempt in 0..4u32 {
        if let Ok(Some(mut snapshot)) = sp.sync_playback_state().await {
            if active_source.is_local() {
                return;
            }
            if snapshot.is_playing && snapshot.device_name == audio::DEVICE_NAME {
                let _ = sp.toggle_playback(false).await;
                snapshot.is_playing = false;
            }
            is_playing.store(snapshot.is_playing, Ordering::SeqCst);
            if let Some(item) = snapshot.item.as_ref() {
                let _ = handoff_tx.send(item.id.clone()).await;
            }
            let _ = tx.send(WorkerEvent::SyncPlaybackState(snapshot)).await;
            if let Ok(queue) = sp.fetch_queue().await {
                let _ = tx.send(WorkerEvent::QueueLoaded(queue)).await;
            }
            return;
        }
        let _ = sp.wake_up_device().await;
        if attempt < 3 {
            tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
        }
    }
}

/// Maps a "move `from` → `to`" (post-move index) onto Spotify's `insert_before`, which is
/// measured against the list before the item is removed — moving down needs `to + 1`.
pub(crate) fn reorder_insert_before(from: usize, to: usize) -> usize {
    if to > from { to + 1 } else { to }
}

fn sync_interval_duration(is_playing: bool) -> std::time::Duration {
    if is_playing {
        std::time::Duration::from_secs(30)
    } else {
        std::time::Duration::from_secs(300)
    }
}

fn spawn_refresh_library_lists(
    sp: SpotifyWorker,
    session: Option<librespot_core::session::Session>,
    tx: mpsc::Sender<WorkerEvent>,
) {
    tokio::spawn(async move {
        if let Some(session) = session {
            refresh_spotify_folders(session, tx.clone()).await;
        }
        let _ = publish_playlists(&sp, &tx).await;
        let _ = tx
            .send(WorkerEvent::HomeFeedFinished(
                crate::home::HomeFeed::MadeForYou,
            ))
            .await;
        publish_albums(&sp, &tx).await;
    });
}

impl Worker {
    pub fn new(
        rx: mpsc::UnboundedReceiver<AppEvent>,
        tx: mpsc::Sender<WorkerEvent>,
        app_tx: mpsc::UnboundedSender<AppEvent>,
    ) -> Self {
        let (media_tx, media_rx) = mpsc::channel(32);
        media::spawn_media_thread(media_rx, app_tx);
        let first_party = api::first_party::SpotifySessionManager::new()
            .map(api::first_party::SpotifyWebApi::new)
            .ok();
        Self {
            rx,
            tx,
            media_tx,
            first_party,
            spotify_mixer: Arc::new(parking_lot::Mutex::new(None)),
            spotify_spirc: Arc::new(parking_lot::Mutex::new(None)),
            spotify_session: Arc::new(parking_lot::Mutex::new(None)),
            lyrics_task: None,
            spotify_output_available: Arc::new(AtomicBool::new(true)),
            play_debounce: None,
            play_in_flight: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Whether `key` repeats the last play command within [`PLAY_DEBOUNCE`]; otherwise it
    /// becomes the last one.
    fn play_debounced(&mut self, key: PlayDebounceKey) -> bool {
        let now = Instant::now();
        if self
            .play_debounce
            .as_ref()
            .is_some_and(|(last_key, last_time)| {
                *last_key == key && now.duration_since(*last_time) < PLAY_DEBOUNCE
            })
        {
            return true;
        }
        self.play_debounce = Some((key, now));
        false
    }

    fn spawn_playback_sync(
        client: rspotify::AuthCodeSpotify,
        tx: mpsc::Sender<WorkerEvent>,
        sync_inflight: Arc<AtomicBool>,
        previous_track_id: Option<String>,
        allow_same_track_reset: bool,
        output_available: Arc<AtomicBool>,
        active_source: ActiveSource,
    ) {
        tokio::spawn(async move {
            // Wait for the flag instead of dropping the sync: a periodic-poll task in flight at
            // play time would otherwise swallow the one sync that can show the new track. The
            // bound covers a concurrent post-command sync's full retry budget.
            let mut acquired = false;
            for _ in 0..40 {
                if !sync_inflight.swap(true, Ordering::SeqCst) {
                    acquired = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            if !acquired {
                write_sync_log(&format!(
                    "=== spawn_playback_sync at epoch {}s: DROPPED — inflight flag held >10s ===",
                    crate::config::now_epoch_secs()
                ));
                return;
            }

            let mut log = format!(
                "=== spawn_playback_sync at epoch {}s (previous_track_id={:?}, allow_same_track_reset={}) ===\n",
                crate::config::now_epoch_secs(),
                previous_track_id,
                allow_same_track_reset
            );
            let mut last_snapshot = None;

            for attempt in 0..SYNC_RETRY_ATTEMPTS {
                if attempt > 0 {
                    let delay = sync_retry_delay(attempt);
                    log.push_str(&format!("Attempt {}: waiting {:?}...\n", attempt, delay));
                    tokio::time::sleep(delay).await;
                }

                let result = SpotifyWorker::playback_snapshot_from_client(&client).await;

                match result {
                    Ok(Some(snapshot)) => {
                        let item_id = snapshot.item.as_ref().map(|item| item.id.clone());
                        if let Some(item) = snapshot.item.as_ref() {
                            log.push_str(&format!(
                                "  → Item: '{}', duration_ms={}, progress_ms={}, is_playing={}\n",
                                item.title,
                                item.duration_ms,
                                snapshot.progress_ms,
                                snapshot.is_playing
                            ));
                        } else {
                            log.push_str("  → playback.item is missing or unparseable\n");
                        }

                        let publish = should_publish_sync_snapshot(
                            previous_track_id.as_deref(),
                            item_id.as_deref(),
                            snapshot.progress_ms,
                            allow_same_track_reset,
                        );
                        last_snapshot = Some(snapshot);
                        if publish {
                            log.push_str(&format!(
                                "  → Sending SyncPlaybackState (track_id={:?})\n",
                                item_id
                            ));
                            write_sync_log(&log);
                            sync_inflight.store(false, Ordering::SeqCst);
                            send_sync_snapshot(
                                &tx,
                                &output_available,
                                &active_source,
                                last_snapshot.take().expect("snapshot just stored"),
                            )
                            .await;
                            return;
                        }
                        // Spotify still reported the previous track - retry
                    }
                    Ok(None) => {
                        log.push_str(
                            "  → current_playback returned Ok(None) — no active playback\n",
                        );
                    }
                    Err(e) => {
                        log.push_str(&format!("  → current_playback returned Err: {:?}\n", e));
                    }
                }
            }

            // Exhausted: if we ever got a snapshot, publish it anyway. At this point the API's
            // report is the best truth available — a frozen pre-command bar for the next 30s
            // (until the periodic poll) would be strictly worse.
            if let Some(snapshot) = last_snapshot {
                log.push_str("All attempts exhausted; publishing the last snapshot as fallback.\n");
                write_sync_log(&log);
                sync_inflight.store(false, Ordering::SeqCst);
                send_sync_snapshot(&tx, &output_available, &active_source, snapshot).await;
                return;
            }
            log.push_str("All attempts exhausted without any playback snapshot. Giving up.\n");
            write_sync_log(&log);
            sync_inflight.store(false, Ordering::SeqCst);
        });
    }

    /// Publishes a local playback command's result and mirrors it into `is_playing`. A
    /// `started` command announces its track; any success that leaves sound playing, or
    /// started a track, clears the audio-output error.
    async fn report_local(
        &self,
        engine: &mut LocalPlaybackEngine,
        is_playing: &AtomicBool,
        result: LocalPlaybackResult<LocalPlaybackSnapshot>,
        started: bool,
    ) -> LocalOutcome {
        match result {
            Ok(snapshot) => {
                is_playing.store(snapshot.is_playing, Ordering::SeqCst);
                let recovered = started || snapshot.is_playing;
                let item_id = snapshot.item.as_ref().map(|item| item.id.clone());
                emit_local_snapshot(&self.tx, &self.media_tx, snapshot, started).await;
                if recovered {
                    emit_audio_output_recovered(&self.tx).await;
                }
                LocalOutcome::Played(item_id)
            }
            Err(LocalPlaybackError::OutputUnavailable(message)) => {
                is_playing.store(false, Ordering::SeqCst);
                emit_audio_output_unavailable(&self.tx, &self.media_tx, engine.snapshot(), message)
                    .await;
                LocalOutcome::OutputUnavailable
            }
            Err(LocalPlaybackError::Track(error)) => {
                let _ = self
                    .tx
                    .send(WorkerEvent::ApiRequestFailed {
                        label: operations::LOCAL_PLAYBACK.into(),
                        message: RequestFailure::Detail(error.to_string()),
                    })
                    .await;
                LocalOutcome::TrackFailed
            }
        }
    }

    pub async fn run(mut self) {
        let mut spotify_opt: Option<SpotifyWorker> = None;
        let mut api_client: Option<api::client::EchoSpotifyClient> = None;
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(100));
        let mut sync_dur = sync_interval_duration(false);
        let mut sync_interval = tokio::time::interval(sync_dur);
        let is_playing = Arc::new(AtomicBool::new(false));
        let sync_inflight = Arc::new(AtomicBool::new(false));
        let mut current_track_id: Option<String> = None;
        let active_source = ActiveSource::default();
        let mut sleep_deadline: Option<tokio::time::Instant> = None;
        let mut local_playback = LocalPlaybackEngine::default();
        let (local_scan_tx, mut local_scan_rx) = mpsc::channel::<(PathBuf, LocalScanResult)>(4);
        let (local_watch_tx, mut local_watch_rx) = mpsc::channel::<PathBuf>(32);
        let (handoff_tx, mut handoff_rx) = mpsc::channel::<String>(1);
        let mut local_scan_inflight = false;
        let mut pending_local_scan: Option<PathBuf> = None;
        let mut pending_watch_scan: Option<PathBuf> = None;
        let mut _local_watcher: Option<RecommendedWatcher> = None;
        let mut local_watch_debounce = tokio::time::interval(std::time::Duration::from_secs(2));
        let mut auth = AuthState::Idle;
        let mut replay: VecDeque<AppEvent> = VecDeque::new();
        let mut search_task: Option<tokio::task::JoinHandle<()>> = None;
        let mut queue_fetch_task: Option<tokio::task::JoinHandle<()>> = None;
        let mut queue_task: Option<tokio::task::JoinHandle<()>> = None;
        let mut library_task: Option<tokio::task::JoinHandle<()>> = None;

        loop {
            tokio::select! {
                scan_result = local_scan_rx.recv() => {
                    if let Some((path, result)) = scan_result {
                        local_scan_inflight = false;
                        match result {
                            Ok((library, report)) => {
                                let _ = self.tx.send(WorkerEvent::LocalLibraryLoaded {
                                    library,
                                    report,
                                }).await;
                            }
                            Err(message) => {
                                let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                    label: operations::LOCAL_SCAN.into(),
                                    message: RequestFailure::Detail(message),
                                }).await;
                            }
                        }

                        if let Some(path) = pending_local_scan.take() {
                            schedule_local_scan(path, &local_scan_tx, &mut local_scan_inflight, &mut pending_local_scan);
                        } else {
                            let _ = path;
                        }
                    }
                }
                track_id = handoff_rx.recv() => {
                    if let Some(track_id) = track_id
                        && current_track_id.is_none()
                    {
                        current_track_id = Some(track_id);
                    }
                }
                watch_path = local_watch_rx.recv() => {
                    if let Some(path) = watch_path {
                        pending_watch_scan = Some(path);
                    }
                }
                _ = local_watch_debounce.tick() => {
                    if let Some(path) = pending_watch_scan.take() {
                        schedule_local_scan(path, &local_scan_tx, &mut local_scan_inflight, &mut pending_local_scan);
                    }
                }
                _ = sync_interval.tick() => {
                    let auth_check = if let Some(ref sp) = spotify_opt {
                        Some(sp.validate_session().await)
                    } else {
                        None
                    };
                    match auth_check {
                        Some(Err(api::SpotifyAuthError::ReauthorizationRequired)) => {
                            spotify_opt = None;
                            api_client = None;
                            let _ = self.tx.send(WorkerEvent::SpotifyReauthorizationRequired).await;
                        }
                        Some(Err(api::SpotifyAuthError::TemporaryFailure(message))) => {
                            let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                label: operations::SPOTIFY_AUTHENTICATION.into(),
                                message: RequestFailure::Detail(message),
                            }).await;
                        }
                        _ => {}
                    }
                    if let Some(ref sp) = spotify_opt
                        && !active_source.is_local()
                        && !sync_inflight.swap(true, Ordering::SeqCst) {
                        let client = sp.client.clone();
                        let tx = self.tx.clone();
                        let media_tx = self.media_tx.clone();
                        let is_playing_clone = is_playing.clone();
                        let sync_inflight_clone = sync_inflight.clone();
                        let output_available = self.spotify_output_available.clone();
                        let active_source = active_source.clone();
                        tokio::spawn(async move {
                            if let Ok(Some(mut snapshot)) = SpotifyWorker::playback_snapshot_from_client(&client).await
                                && !active_source.is_local()
                            {
                                snapshot.is_playing &= output_available.load(Ordering::SeqCst);
                                is_playing_clone.store(snapshot.is_playing, std::sync::atomic::Ordering::SeqCst);
                                let _ = media_tx.send(media::MediaUpdate::Playback(snapshot.is_playing, snapshot.progress_ms)).await;
                                if let Some(ref track) = snapshot.item {
                                    let _ = media_tx.send(media::MediaUpdate::Metadata {
                                        title: track.title.clone(),
                                        artist: track.artist.clone(),
                                        album: "Unknown Album".to_string(),
                                        duration_ms: track.duration_ms,
                                        cover_url: track.image_url.clone(),
                                    }).await;
                                }
                                let _ = tx.send(WorkerEvent::SyncPlaybackState(snapshot)).await;
                            }
                            sync_inflight_clone.store(false, Ordering::SeqCst);
                        });
                    }
                    sync_dur = sync_interval_duration(is_playing.load(Ordering::Relaxed));
                    sync_interval.reset_after(sync_dur);
                }
                _ = interval.tick() => {
                    if let Some(deadline) = sleep_deadline
                        && tokio::time::Instant::now() >= deadline
                    {
                        sleep_deadline = None;
                        if active_source.is_local() {
                            if let Ok(snapshot) = local_playback.toggle_playback(false) {
                                is_playing.store(false, std::sync::atomic::Ordering::SeqCst);
                                emit_local_snapshot(&self.tx, &self.media_tx, snapshot, false).await;
                            }
                        } else if let Some(ref mut sp) = spotify_opt
                            && sp.toggle_playback(false).await.is_ok()
                        {
                            is_playing.store(false, std::sync::atomic::Ordering::SeqCst);
                            let _ = self.media_tx.send(media::MediaUpdate::Playback(false, 0)).await;
                            let _ = self.tx.send(WorkerEvent::PlaybackControlState { is_playing: false }).await;
                        }
                        let _ = self.tx.send(WorkerEvent::SleepTimerExpired).await;
                    }
                    if active_source.is_local() {
                        match local_playback.tick() {
                            Ok(Some(LocalPlaybackTick::Progress(progress_ms))) => {
                                let _ = self.tx.send(WorkerEvent::PlaybackProgress(progress_ms)).await;
                            }
                            Ok(Some(LocalPlaybackTick::Snapshot(snapshot))) => {
                                is_playing.store(snapshot.is_playing, std::sync::atomic::Ordering::SeqCst);
                                if let Some(item) = snapshot.item.as_ref() {
                                    current_track_id = Some(item.id.clone());
                                }
                                emit_local_snapshot(&self.tx, &self.media_tx, snapshot, false).await;
                            }
                            Ok(Some(LocalPlaybackTick::OutputUnavailable { snapshot, message })) => {
                                is_playing.store(false, std::sync::atomic::Ordering::SeqCst);
                                emit_audio_output_unavailable(
                                    &self.tx,
                                    &self.media_tx,
                                    snapshot,
                                    message,
                                ).await;
                            }
                            Ok(None) => {}
                            Err(error) => {
                                if let LocalOutcome::TrackFailed = self.report_local(&mut local_playback, &is_playing, Err(error), false).await {
                                    active_source.set(None);
                                    is_playing.store(false, Ordering::SeqCst);
                                }
                            }
                        }
                    } else if is_playing.load(std::sync::atomic::Ordering::SeqCst) {
                        let _ = self.tx.send(WorkerEvent::Tick).await;
                    }
                }
                finished = auth_finished(&mut auth) => {
                    if let AuthState::Pending { deferred, .. } = std::mem::replace(&mut auth, AuthState::Idle) {
                        replay.extend(deferred);
                    }
                    match finished {
                        Some((config, Ok(client))) => {
                            api_client = Some(api::client::EchoSpotifyClient::new(
                                client.client.clone(),
                                self.first_party.clone(),
                            ));
                            spotify_opt = Some(client);
                            let _ = self.tx.send(WorkerEvent::AuthenticationComplete).await;

                            liked_songs::spawn_sync(api_client.clone(), self.tx.clone(), false, false);

                            audio::spawn_librespot_daemon(
                                self.tx.clone(),
                                self.spotify_mixer.clone(),
                                self.spotify_spirc.clone(),
                                self.spotify_session.clone(),
                                self.spotify_output_available.clone(),
                                is_playing.clone(),
                                config.library.bitrate,
                                config.library.normalisation,
                                config.library.normalisation_pregain,
                                config.library.volume,
                            ).await;

                            if let Some(sp) = spotify_opt.as_ref() {
                                hydrate_library_lists(sp, self.tx.clone()).await;
                                tokio::spawn(playback_handoff(sp.clone(), self.tx.clone(), is_playing.clone(), handoff_tx.clone(), active_source.clone()));
                            }
                        }
                        failed => {
                            let message = match failed {
                                Some((_, Err(error))) => AuthenticationFailure::Detail(error.to_string()),
                                _ => AuthenticationFailure::Interrupted,
                            };
                            spotify_opt = None;
                            api_client = None;
                            let _ = self.tx.send(WorkerEvent::SpotifyAuthenticationFailed(message)).await;
                        }
                    }
                }
                event_opt = next_event(&mut replay, &mut self.rx) => {
                    if let Some(event) = event_opt {
                        if let AuthState::Pending { deferred, .. } = &mut auth {
                            deferred.push_back(event);
                            continue;
                        }
                        match event {
                            AppEvent::StartAuth => {
                                let config = AppConfig::load();
                                if config.spotify_credentials.is_some() {
                                    let (auth_tx, result) = tokio::sync::oneshot::channel();
                                    auth = AuthState::Pending { result, deferred: VecDeque::new() };
                                    tokio::spawn(async move {
                                        let result = SpotifyWorker::new(&config).await;
                                        let _ = auth_tx.send((config, result));
                                    });
                                } else {
                                    let _ = self.tx.send(WorkerEvent::SpotifyAuthenticationFailed(
                                        AuthenticationFailure::MissingCredentials,
                                    )).await;
                                }
                            }
                            AppEvent::LoadContextTracks(context) => {
                                if let Some(sp) = spotify_opt.clone() {
                                    tracks::spawn_load(sp, api_client.clone(), context, self.tx.clone(), tracks::ContextTrackCachePolicy::UseCache);
                                }
                            }
                            AppEvent::RefreshContextTracks(context) => {
                                if let Some(sp) = spotify_opt.clone() {
                                    tracks::spawn_load(sp, api_client.clone(), context, self.tx.clone(), tracks::ContextTrackCachePolicy::Refresh);
                                }
                            }
                            AppEvent::RefreshLibraryLists => {
                                if let Some(sp) = spotify_opt.as_ref() {
                                    let session = self.spotify_session.lock().clone();
                                    spawn_refresh_library_lists(sp.clone(), session, self.tx.clone());
                                } else {
                                    let _ = self.tx.send(WorkerEvent::HomeFeedFinished(crate::home::HomeFeed::MadeForYou)).await;
                                }
                            }
                            AppEvent::ScanLocalLibrary(path) | AppEvent::StartLocalLibraryAutoRefresh(path) => {
                                match start_local_watcher(path.clone(), local_watch_tx.clone()) {
                                    Ok(watcher) => {
                                        _local_watcher = Some(watcher);
                                    }
                                    Err(e) => {
                                        _local_watcher = None;
                                        let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                            label: operations::LOCAL_WATCHER.into(),
                                            message: RequestFailure::Detail(e.to_string()),
                                        }).await;
                                    }
                                }
                                schedule_local_scan(path, &local_scan_tx, &mut local_scan_inflight, &mut pending_local_scan);
                            }
                            AppEvent::RescanLocalLibrary => {
                                let config = AppConfig::load();
                                if let Some(path) = config.library.local_music_dir {
                                    schedule_local_scan(path, &local_scan_tx, &mut local_scan_inflight, &mut pending_local_scan);
                                } else {
                                    let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                        label: operations::LOCAL_SCAN.into(),
                                        message: keys::errors::NO_MUSIC_PATH.into(),
                                    }).await;
                                }
                            }
                            AppEvent::PlayTrack { target, track_id, title, artist, duration_ms, image_url, album_id } => {
                                let local = match target.clone() {
                                    PlaybackTarget::LocalTrack { track_id: _, path } => Some((vec![Track {
                                        id: track_id.clone(),
                                        source: TrackSource::Local,
                                        local_path: Some(path),
                                        name: title.clone(),
                                        artist: artist.clone(),
                                        duration_ms,
                                        image_url: image_url.clone(),
                                        album_id: album_id.clone(),
                                        ..Default::default()
                                    }], 0)),
                                    PlaybackTarget::LocalContext { tracks, selected_index } => Some((tracks, selected_index)),
                                    _ => None,
                                };
                                if let Some((tracks, selected_index)) = local {
                                    if let Some(ref mut sp) = spotify_opt {
                                        let _ = sp.toggle_playback(false).await;
                                    }
                                    local_playback.stop();
                                    let result = local_playback.play_context(tracks, selected_index);
                                    match self.report_local(&mut local_playback, &is_playing, result, true).await {
                                        LocalOutcome::Played(_) | LocalOutcome::OutputUnavailable => {
                                            active_source.set(Some(ActivePlaybackSource::Local));
                                            current_track_id = Some(track_id);
                                        }
                                        LocalOutcome::TrackFailed => active_source.set(None),
                                    }
                                    continue;
                                }

                                if let Some(ref mut sp) = spotify_opt {
                                    if self.play_debounced(PlayDebounceKey::PlayTrack(track_id.clone())) {
                                        continue;
                                    }

                                    let _guard = PlayGuard::try_acquire(&self.play_in_flight);
                                    if _guard.is_none() {
                                        continue;
                                    }

                                    if active_source.is_local() {
                                        local_playback.stop();
                                    }
                                    active_source.set(Some(ActivePlaybackSource::Spotify));
                                    let play_result = match &target {
                                        PlaybackTarget::SpotifyContext { context_id, is_album } => {
                                            sp.play_track(context_id, &track_id, *is_album).await
                                        }
                                        // A queue jump: the track may be a manual queue addition
                                        // that isn't part of the playing context, which the API
                                        // rejects — fall back to playing it standalone.
                                        PlaybackTarget::SpotifyContextJump { context_id, is_album } => {
                                            match sp.play_track(context_id, &track_id, *is_album).await {
                                                Err(_) => sp.play_track(crate::models::BuiltInList::LikedSongs.id(), &track_id, false).await,
                                                ok => ok,
                                            }
                                        }
                                        PlaybackTarget::SpotifyTrack { track_id } => {
                                            sp.play_track(crate::models::BuiltInList::LikedSongs.id(), track_id, false).await
                                        }
                                        PlaybackTarget::SpotifyTracks { track_ids, selected_index } => {
                                            sp.play_uris(track_ids, *selected_index).await
                                        }
                                        PlaybackTarget::LocalTrack { .. } | PlaybackTarget::LocalContext { .. } => unreachable!(),
                                    };
                                    match play_result {
                                        Ok(_) => {
                                            is_playing.store(true, std::sync::atomic::Ordering::SeqCst);
                                            current_track_id = Some(track_id.clone());
                                            if self.spotify_output_available.load(Ordering::SeqCst) {
                                                emit_audio_output_recovered(&self.tx).await;
                                            }
                                            let item = PlaybackItem {
                                                id: track_id,
                                                source: TrackSource::Spotify,
                                                local_path: None,
                                                title: title.clone(),
                                                artist: artist.clone(),
                                                duration_ms,
                                                image_url: image_url.clone(),
                                                album_id: album_id.clone(),
                                                artist_id: None,
                                            };
                                            let _ = self.tx.send(WorkerEvent::PlaybackStarted {
                                                item: item.clone(),
                                            }).await;
                                            let _ = self.media_tx.send(media::MediaUpdate::Metadata {
                                                title: title.clone(),
                                                artist: artist.clone(),
                                                album: "Unknown Album".to_string(),
                                                duration_ms,
                                                cover_url: image_url.clone(),
                                            }).await;
                                            if let PlaybackTarget::SpotifyContext { context_id, is_album: false } = &target {
                                                apply_playlist_playback_pref(sp, context_id).await;
                                            }
                                        }
                                        Err(e) => {
                                            let _ = std::fs::write(crate::config::debug_log_path("echo-debug-worker.log"), format!("Worker PlayTrack failed: {:?}", e));
                                            let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                                label: operations::PLAYBACK.into(),
                                                message: crate::worker::errors::playback_error_message(&e),
                                            }).await;
                                        }
                                    }
                                }
                            }
                            AppEvent::PlayContext { context_id, is_album, current_track_id: ui_current_track_id } => {
                                if let Some(ref mut sp) = spotify_opt {
                                    if self.play_debounced(PlayDebounceKey::PlayContext(context_id.clone())) {
                                        continue;
                                    }

                                    let _guard = PlayGuard::try_acquire(&self.play_in_flight);
                                    if _guard.is_none() {
                                        continue;
                                    }

                                    if active_source.is_local() {
                                        local_playback.stop();
                                    }
                                    active_source.set(Some(ActivePlaybackSource::Spotify));
                                    match sp.play_context(&context_id, is_album).await {
                                        Ok(_) => {
                                            is_playing.store(true, std::sync::atomic::Ordering::SeqCst);
                                            if self.spotify_output_available.load(Ordering::SeqCst) {
                                                emit_audio_output_recovered(&self.tx).await;
                                            }
                                            if !is_album {
                                                apply_playlist_playback_pref(sp, &context_id).await;
                                            }
                                            // No track metadata here — the status sync fills in
                                            // the now-playing item. The UI's track id is the
                                            // sync's reference for spotting the real change; the
                                            // worker-local id can be stale after context plays.
                                            Self::spawn_playback_sync(sp.client.clone(), self.tx.clone(), sync_inflight.clone(), ui_current_track_id.or_else(|| current_track_id.clone()), true, self.spotify_output_available.clone(), active_source.clone());
                                            // Backstop: pull the next periodic poll forward so
                                            // that even if the sync above exhausts its budget on
                                            // a slow /me/player, the bar is corrected in ~12s
                                            // instead of the normal 30s cadence.
                                            sync_interval.reset_after(std::time::Duration::from_secs(12));
                                        }
                                        Err(e) => {
                                            let _ = std::fs::write(crate::config::debug_log_path("echo-debug-worker.log"), format!("Worker PlayContext failed: {:?}", e));
                                            let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                                label: operations::PLAYBACK.into(),
                                                message: crate::worker::errors::playback_error_message(&e),
                                            }).await;
                                        }
                                    }
                                }
                            }
                            AppEvent::PlayArtist { artist_id, current_track_id: ui_current_track_id } => {
                                if let Some(sp) = spotify_opt.as_mut() {
                                    let Some(_guard) = PlayGuard::try_acquire(&self.play_in_flight) else { continue; };
                                    if active_source.is_local() { local_playback.stop(); }
                                    active_source.set(Some(ActivePlaybackSource::Spotify));
                                    match sp.play_artist_context(&artist_id).await {
                                        Ok(()) => {
                                            is_playing.store(true, Ordering::SeqCst);
                                            if self.spotify_output_available.load(Ordering::SeqCst) { emit_audio_output_recovered(&self.tx).await; }
                                            Self::spawn_playback_sync(sp.client.clone(), self.tx.clone(), sync_inflight.clone(), ui_current_track_id.or_else(|| current_track_id.clone()), true, self.spotify_output_available.clone(), active_source.clone());
                                            sync_interval.reset_after(std::time::Duration::from_secs(12));
                                        }
                                        Err(error) => {
                                            let _ = self.tx.send(WorkerEvent::ApiRequestFailed { label: operations::PLAYBACK.into(), message: crate::worker::errors::playback_error_message(&error) }).await;
                                        }
                                    }
                                }
                            }
                            AppEvent::TogglePlayback(playing) => {
                                if active_source.is_local() {
                                    let result = local_playback.toggle_playback(playing);
                                    if let LocalOutcome::TrackFailed = self.report_local(&mut local_playback, &is_playing, result, false).await {
                                        is_playing.store(false, Ordering::SeqCst);
                                    }
                                } else if let Some(ref mut sp) = spotify_opt {
                                    if self.play_debounced(PlayDebounceKey::TogglePlayback) {
                                        let _ = self.tx.send(WorkerEvent::PlaybackControlState {
                                            is_playing: !playing,
                                        }).await;
                                        continue;
                                    }

                                    let _guard = if playing {
                                        let g = PlayGuard::try_acquire(&self.play_in_flight);
                                        if g.is_none() {
                                            let _ = self.tx.send(WorkerEvent::PlaybackControlState {
                                                is_playing: !playing,
                                            }).await;
                                            continue;
                                        }
                                        g
                                    } else {
                                        None
                                    };

                                    if sp.toggle_playback(playing).await.is_ok() {
                                        is_playing.store(playing, std::sync::atomic::Ordering::SeqCst);
                                        let _ = self.media_tx.send(media::MediaUpdate::Playback(playing, 0)).await;
                                        let _ = self.tx.send(WorkerEvent::PlaybackControlState { is_playing: playing }).await;
                                    }
                                }
                            }
                            AppEvent::SetSleepTimer { duration } => {
                                sleep_deadline = duration.map(|d| tokio::time::Instant::now() + d);
                            }
                            AppEvent::ToggleShuffle(is_shuffled) => {
                                if active_source.is_local() {
                                    emit_local_snapshot(&self.tx, &self.media_tx, local_playback.set_shuffle(is_shuffled), false).await;
                                } else if let Some(ref mut sp) = spotify_opt {
                                    let _ = sp.toggle_shuffle(is_shuffled).await;
                                }
                            }
                            AppEvent::SetRepeatMode(mode) => {
                                if active_source.is_local() {
                                    let snapshot = local_playback.set_repeat_mode(RepeatMode::from_label(&mode));
                                    emit_local_snapshot(&self.tx, &self.media_tx, snapshot, false).await;
                                } else if let Some(ref mut sp) = spotify_opt {
                                    let _ = sp.set_repeat_mode(repeat_state(&mode)).await;
                                }
                            }
                            AppEvent::SetVolume(vol) => {
                                if active_source.is_local() {
                                    let snapshot = local_playback.set_volume(u32::from(vol));
                                    emit_local_snapshot(&self.tx, &self.media_tx, snapshot, false).await;
                                } else {
                                    let mixer_used = self.spotify_mixer.lock().as_ref().is_some_and(|mixer| {
                                        mixer.set_volume(volume::volume_to_mixer(u32::from(vol)));
                                        true
                                    });
                                    if !mixer_used
                                        && let Some(ref mut sp) = spotify_opt {
                                            let _ = sp.set_volume(vol).await;
                                        }
                                }
                            }
                            AppEvent::SeekTo(progress_ms) => {
                                if active_source.is_local() {
                                    match local_playback.seek_to(progress_ms) {
                                        Ok(snapshot) => {
                                            emit_local_snapshot(&self.tx, &self.media_tx, snapshot, false).await;
                                        }
                                        Err(error) => {
                                            let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                                label: operations::SEEK.into(),
                                                message: RequestFailure::Detail(error.to_string()),
                                            }).await;
                                        }
                                    }
                                } else if let Some(ref mut sp) = spotify_opt
                                    && let Err(error) = sp.seek_to(progress_ms).await
                                {
                                    let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                        label: operations::SEEK.into(),
                                        message: RequestFailure::Detail(error.to_string()),
                                    }).await;
                                }
                            }
                            AppEvent::NextTrack { current_track_id: ui_current_track_id } => {
                                if active_source.is_local() {
                                    let result = local_playback.next_track();
                                    if let LocalOutcome::Played(Some(id)) = self.report_local(&mut local_playback, &is_playing, result, true).await {
                                        current_track_id = Some(id);
                                    }
                                } else if let Some(ref mut sp) = spotify_opt {
                                    settle(&mut queue_task).await;
                                    let _ = sp.next_track().await;
                                    is_playing.store(true, std::sync::atomic::Ordering::SeqCst);
                                    let previous_track_id = ui_current_track_id.or_else(|| current_track_id.clone());
                                    Self::spawn_playback_sync(sp.client.clone(), self.tx.clone(), sync_inflight.clone(), previous_track_id, false, self.spotify_output_available.clone(), active_source.clone());
                                }
                            }
                            AppEvent::PreviousTrack { current_track_id: ui_current_track_id } => {
                                if active_source.is_local() {
                                    let result = local_playback.previous();
                                    if let LocalOutcome::Played(Some(id)) = self.report_local(&mut local_playback, &is_playing, result, true).await {
                                        current_track_id = Some(id);
                                    }
                                } else if let Some(ref mut sp) = spotify_opt {
                                    settle(&mut queue_task).await;
                                    let _ = sp.previous_track().await;
                                    is_playing.store(true, std::sync::atomic::Ordering::SeqCst);
                                    let previous_track_id = ui_current_track_id.or_else(|| current_track_id.clone());
                                    Self::spawn_playback_sync(sp.client.clone(), self.tx.clone(), sync_inflight.clone(), previous_track_id, true, self.spotify_output_available.clone(), active_source.clone());
                                }
                            }
                            AppEvent::LoadTrackMetadata(tid) => {
                                if let Some(sp) = spotify_opt.clone() {
                                    let tx = self.tx.clone();
                                    tokio::spawn(async move {
                                        if let Ok((title, artist, image_url)) = sp.get_track_metadata(&tid).await {
                                            let _ = tx.send(WorkerEvent::TrackMetadataLoaded { track_id: tid, title, artist, image_url }).await;
                                        }
                                    });
                                }
                            }
                            AppEvent::GlobalSearch(query) => {
                                // Latest wins: a slow earlier search must not land over a newer
                                // one's results.
                                if let Some(task) = search_task.take() {
                                    task.abort();
                                }
                                let sp = spotify_opt.clone();
                                let tx = self.tx.clone();
                                search_task = Some(tokio::spawn(async move {
                                    let local_results = AppConfig::load_local_library().search(&query);
                                    let results = match sp {
                                        Some(sp) => match sp.search_catalog(&query).await {
                                            Ok(results) => merged_search_results(Some(results), local_results),
                                            Err(e) => {
                                                let _ = std::fs::write(crate::config::debug_log_path("echo-debug-search.log"), format!("Search error: {:?}", e));
                                                local_results
                                            }
                                        },
                                        None => local_results,
                                    };
                                    let _ = tx.send(WorkerEvent::SearchResultsLoaded(results)).await;
                                }));
                            }
                            AppEvent::AddToQueue(track_ids) => {
                                if active_source.is_local() {
                                    if track_ids.iter().any(|id| !id.starts_with("local:")) {
                                        let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                            label: operations::LOCAL_QUEUE.into(),
                                            message: keys::errors::MIXED_QUEUE.into(),
                                        }).await;
                                        continue;
                                    }
                                    let library = AppConfig::load_local_library();
                                    let tracks = resolve_local_queue_tracks(&track_ids, &library);
                                    if tracks.is_empty() {
                                        let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                            label: operations::LOCAL_QUEUE.into(),
                                            message: keys::errors::MISSING_TRACKS.into(),
                                        }).await;
                                        continue;
                                    }
                                    let ids = tracks.iter().map(|track| track.id.clone()).collect();
                                    let snapshot = local_playback.add_to_queue(tracks);
                                    emit_local_snapshot(&self.tx, &self.media_tx, snapshot, false).await;
                                    let _ = self.tx.send(WorkerEvent::TracksQueued(ids)).await;
                                } else if track_ids.iter().any(|id| id.starts_with("local:")) {
                                    let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                        label: operations::SPOTIFY_QUEUE.into(),
                                        message: keys::errors::LOCAL_PLAYBACK_REQUIRED.into(),
                                    }).await;
                                } else if let Some(sp) = spotify_opt.clone() {
                                    let tx = self.tx.clone();
                                    chain(&mut queue_task, async move {
                                        let _ = sp.add_to_queue(track_ids.clone()).await;
                                        let _ = tx.send(WorkerEvent::TracksQueued(track_ids)).await;
                                    });
                                }
                            }
                            AppEvent::AddTracksToPlaylist(..) | AppEvent::InsertTracksInPlaylist { .. } => {
                                let (playlist_id, track_ids, position) = match event {
                                    AppEvent::AddTracksToPlaylist(playlist_id, tracks) => (playlist_id, tracks, None),
                                    AppEvent::InsertTracksInPlaylist { playlist_id, tracks, position } => (playlist_id, tracks, Some(position)),
                                    _ => unreachable!(),
                                };
                                if playlist_id.starts_with("local-playlist:") {
                                    let mut local_playlists = AppConfig::load_local_playlists();
                                    if let Some(playlist) = local_playlists.playlists.iter_mut().find(|playlist| playlist.id == playlist_id) {
                                        let entries: Vec<_> = track_ids
                                            .iter()
                                            .filter_map(LocalPlaylistEntry::from_track)
                                            .collect();
                                        let at = position.unwrap_or(playlist.entries.len()).min(playlist.entries.len());
                                        playlist.entries.splice(at..at, entries);
                                        playlist.updated_unix_secs = current_unix_secs();
                                        let _ = AppConfig::save_local_playlists(&local_playlists);
                                        let _ = self.tx.send(WorkerEvent::LocalPlaylistsLoaded(local_playlists)).await;
                                    } else {
                                        let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                            label: operations::LOCAL_PLAYLIST.into(),
                                            message: keys::errors::MISSING_PLAYLIST.into(),
                                        }).await;
                                    }
                                } else if track_ids.iter().any(|track| track.source == TrackSource::Local) {
                                    let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                        label: operations::SPOTIFY_PLAYLIST.into(),
                                        message: keys::errors::LOCAL_TRACKS.into(),
                                    }).await;
                                } else if let Some(sp) = spotify_opt.clone() {
                                    use rspotify::prelude::OAuthClient;
                                    use rspotify::model::{PlaylistId, PlayableId, TrackId};

                                    let tx = self.tx.clone();
                                    chain(&mut library_task, async move {
                                        let Ok(pid) = PlaylistId::from_id(&playlist_id) else {
                                            return;
                                        };
                                        let mut items = Vec::new();
                                        for track in &track_ids {
                                            if let Ok(id) = TrackId::from_id(&track.id) {
                                                items.push(PlayableId::Track(id));
                                            }
                                        }
                                        if !items.is_empty() {
                                            let res = sp.client.playlist_add_items(pid.clone(), items, position.map(|at| at as u32)).await;
                                            if let Err(e) = res {
                                                let _ = std::fs::write(crate::config::debug_log_path("echo-debug-add.log"), format!("Add error: {:?}", e));
                                            } else {
                                                invalidate_playlist_context_cache(&playlist_id);
                                                // Trigger a refresh of the playlists to show the new tracks count
                                                let _ = publish_playlists(&sp, &tx).await;
                                                let _ = tx.send(WorkerEvent::ForceContextRefresh).await;
                                            }
                                        }
                                    });
                                }
                            }
                            AppEvent::RemoveTracksFromPlaylist(playlist_id, track_ids) => {
                                if playlist_id.starts_with("local-playlist:") {
                                    let mut local_playlists = AppConfig::load_local_playlists();
                                    if let Some(playlist) = local_playlists.playlists.iter_mut().find(|playlist| playlist.id == playlist_id) {
                                        for track_id in &track_ids {
                                            if let Some(pos) = playlist.entries.iter().position(|entry| entry.track_id() == track_id) {
                                                playlist.entries.remove(pos);
                                            }
                                        }
                                        playlist.updated_unix_secs = current_unix_secs();
                                        let _ = AppConfig::save_local_playlists(&local_playlists);
                                        let _ = self.tx.send(WorkerEvent::LocalPlaylistsLoaded(local_playlists)).await;
                                    }
                                } else if let Some(sp) = spotify_opt.clone() {
                                    use rspotify::prelude::OAuthClient;
                                    use rspotify::model::{PlaylistId, PlayableId, TrackId};

                                    let tx = self.tx.clone();
                                    chain(&mut library_task, async move {
                                        let Ok(pid) = PlaylistId::from_id(&playlist_id) else {
                                            return;
                                        };
                                        let mut items = Vec::new();
                                        for t_id in &track_ids {
                                            if let Ok(id) = TrackId::from_id(t_id) {
                                                items.push(PlayableId::Track(id));
                                            }
                                        }
                                        let _ = std::fs::write(crate::config::debug_log_path("echo-debug-remove.log"), format!("Attempting remove on {} with {} items (raw ids: {:?})", playlist_id, items.len(), track_ids));
                                        if !items.is_empty() {
                                            let res = sp.client.playlist_remove_all_occurrences_of_items(pid.clone(), items, None).await;

                                            if res.is_ok() {
                                                let _ = std::fs::write(crate::config::debug_log_path("echo-debug-remove-success.log"), "Remove succeeded API call");
                                                invalidate_playlist_context_cache(&playlist_id);
                                                let _ = publish_playlists(&sp, &tx).await;
                                                let _ = tx.send(WorkerEvent::ForceContextRefresh).await;
                                            } else if let Err(e) = res {
                                                let _ = std::fs::write(crate::config::debug_log_path("echo-debug-remove-err.log"), format!("Remove error API: {:?}", e));
                                            }
                                        } else {
                                            let _ = std::fs::write(crate::config::debug_log_path("echo-debug-remove.log"), format!("No items parsed! track_ids: {:?}", track_ids));
                                        }
                                    });
                                }
                            }
                            AppEvent::MoveTrack { playlist_id, track_id, from, to } => {
                                if playlist_id.starts_with("local-playlist:") {
                                    let mut local_playlists = AppConfig::load_local_playlists();
                                    if let Some(playlist) = local_playlists.playlists.iter_mut().find(|playlist| playlist.id == playlist_id) {
                                        // Entries whose local file vanished are filtered out of the
                                        // view, so the entry is located by id rather than by `from`.
                                        if let Some(pos) = playlist.entries.iter().position(|entry| entry.track_id() == track_id) {
                                            let entry = playlist.entries.remove(pos);
                                            let insert_at = to.min(playlist.entries.len());
                                            playlist.entries.insert(insert_at, entry);
                                            playlist.updated_unix_secs = current_unix_secs();
                                            let _ = AppConfig::save_local_playlists(&local_playlists);
                                            let _ = self.tx.send(WorkerEvent::LocalPlaylistsLoaded(local_playlists)).await;
                                        }
                                    }
                                } else if let Some(sp) = spotify_opt.clone() {
                                    use rspotify::prelude::OAuthClient;
                                    use rspotify::model::PlaylistId;

                                    let tx = self.tx.clone();
                                    chain(&mut library_task, async move {
                                        let Ok(pid) = PlaylistId::from_id(&playlist_id) else {
                                            return;
                                        };
                                        let res = sp.client.playlist_reorder_items(
                                            pid,
                                            Some(from as i32),
                                            Some(reorder_insert_before(from, to) as i32),
                                            Some(1),
                                            None,
                                        ).await;
                                        match res {
                                            Ok(_) => {
                                                // The optimistic reorder already matches the server;
                                                // just drop the stale cached snapshot.
                                                invalidate_playlist_context_cache(&playlist_id);
                                            }
                                            Err(e) => {
                                                let _ = std::fs::write(crate::config::debug_log_path("echo-debug-reorder-err.log"), format!("Reorder error: {:?}", e));
                                                let _ = tx.send(WorkerEvent::ApiRequestFailed {
                                                    label: operations::REORDER.into(),
                                                    message: errors::api_request_error_message(&e.into()),
                                                }).await;
                                                invalidate_playlist_context_cache(&playlist_id);
                                                let _ = tx.send(WorkerEvent::ForceContextRefresh).await;
                                            }
                                        }
                                    });
                                }
                            }
                            AppEvent::CreatePlaylist(name) => {
                                if let Some(ref sp) = spotify_opt {
                                    let client = sp.client.clone();
                                    let tx = self.tx.clone();
                                    tokio::spawn(async move {
                                        let mut created = false;

                                        // 1. Try standard current_user approach first
                                        if let Ok(me) = client.current_user().await
                                            && client.user_playlist_create(
                                                me.id.clone(),
                                                &name,
                                                Some(false),
                                                Some(false),
                                                Some("Created by echo-rs"),
                                            ).await.is_ok() {
                                                created = true;
                                            }

                                        // 2. Workaround: If current_user failed (e.g. 429 rate limit on /me),
                                        // fetch playlists and try creating with the owner ID of existing playlists.
                                        // current_user_playlists_manual is on /me/playlists which often escapes the /me block.
                                        if !created
                                            && let Ok(page) = client.current_user_playlists_manual(None, None).await {
                                                // Collect unique owner IDs from playlists
                                                let mut owner_ids = std::collections::HashSet::new();
                                                for p in &page.items {
                                                    owner_ids.insert(p.owner.id.clone());
                                                }

                                                // Try creating the playlist with each unique owner ID.
                                                // Only the actual user's ID will succeed (others will 403 Forbidden).
                                                for uid in owner_ids {
                                                    if client.user_playlist_create(
                                                        uid,
                                                        &name,
                                                        Some(false),
                                                        Some(false),
                                                        Some("Created by echo-rs"),
                                                    ).await.is_ok() {
                                                        created = true;
                                                        break;
                                                    }
                                                }
                                            }

                                        if created {
                                            let _ = publish_playlists(&SpotifyWorker::from_client(client), &tx).await;
                                        }
                                    });
                                }
                            }
                            event @ (AppEvent::UpdatePlaylistDetails { .. } | AppEvent::FollowPlaylist(_) | AppEvent::UnfollowPlaylist(_) | AppEvent::CreatePlaylistWithTracks { .. }) => {
                                if let Some(sp) = spotify_opt.as_ref() {
                                    playlist_edit::spawn(sp.clone(), self.tx.clone(), event);
                                }
                            }
                            AppEvent::CreateLocalPlaylist(name) => {
                                let mut local_playlists = AppConfig::load_local_playlists();
                                let now = current_unix_secs();
                                let id = stable_local_playlist_id(&name, now);
                                local_playlists.playlists.push(LocalPlaylist {
                                    id,
                                    name,
                                    created_unix_secs: now,
                                    updated_unix_secs: now,
                                    entries: Vec::new(),
                                });
                                let _ = AppConfig::save_local_playlists(&local_playlists);
                                let _ = self.tx.send(WorkerEvent::LocalPlaylistsLoaded(local_playlists)).await;
                            }
                            AppEvent::RenamePlaylist(playlist_id, new_name) => {
                                if playlist_id.starts_with("local-playlist:") {
                                    let mut local_playlists = AppConfig::load_local_playlists();
                                    if let Some(playlist) = local_playlists.playlists.iter_mut().find(|playlist| playlist.id == playlist_id) {
                                        playlist.name = new_name;
                                        playlist.updated_unix_secs = current_unix_secs();
                                        let _ = AppConfig::save_local_playlists(&local_playlists);
                                        let _ = self.tx.send(WorkerEvent::LocalPlaylistsLoaded(local_playlists)).await;
                                    }
                                } else if let Some(sp) = spotify_opt.clone() {
                                        let tx = self.tx.clone();
                                        chain(&mut library_task, async move {
                                            let Ok(pid) = rspotify::model::PlaylistId::from_id(&playlist_id) else {
                                                return;
                                            };
                                            let res = sp.client.playlist_change_detail(
                                                pid,
                                                Some(&new_name),
                                                None,
                                                None,
                                                None,
                                            ).await;
                                            if res.is_ok() {
                                                let _ = publish_playlists(&sp, &tx).await;
                                            }
                                        });
                                    }
                            }
                            AppEvent::DeletePlaylists(playlist_ids) => {
                                let has_local = playlist_ids.iter().any(|id| id.starts_with("local-playlist:"));
                                if has_local {
                                    let mut local_playlists = AppConfig::load_local_playlists();
                                    local_playlists.playlists.retain(|playlist| !playlist_ids.contains(&playlist.id));
                                    let _ = AppConfig::save_local_playlists(&local_playlists);
                                    let _ = self.tx.send(WorkerEvent::LocalPlaylistsLoaded(local_playlists)).await;
                                }
                                if let Some(sp) = spotify_opt.clone() {
                                    let tx = self.tx.clone();
                                    chain(&mut library_task, async move {
                                        for id_str in playlist_ids.iter().filter(|id| !id.starts_with("local-playlist:")) {
                                            if let Ok(pid) = rspotify::model::PlaylistId::from_id(id_str) {
                                                let _ = sp.client.library_remove([rspotify::model::LibraryId::Playlist(pid)]).await;
                                                invalidate_playlist_context_cache(id_str);
                                            }
                                        }
                                        let _ = publish_playlists(&sp, &tx).await;
                                    });
                                }
                            }
                            AppEvent::SaveAlbums(album_ids) => {
                                if let Some(sp) = spotify_opt.clone() {
                                    let tx = self.tx.clone();
                                    chain(&mut library_task, async move {
                                        let ids: Vec<_> = album_ids.iter().filter_map(|id_str| rspotify::model::AlbumId::from_id(id_str).ok().map(rspotify::model::LibraryId::Album)).collect();
                                        if !ids.is_empty() {
                                            let _ = sp.client.library_add(ids).await;
                                            publish_albums(&sp, &tx).await;
                                        }
                                    });
                                }
                            }
                            AppEvent::RemoveAlbums(album_ids) => {
                                if let Some(sp) = spotify_opt.clone() {
                                    let tx = self.tx.clone();
                                    chain(&mut library_task, async move {
                                        let ids: Vec<_> = album_ids.iter().filter_map(|id_str| rspotify::model::AlbumId::from_id(id_str).ok().map(rspotify::model::LibraryId::Album)).collect();
                                        if !ids.is_empty() {
                                            let _ = sp.client.library_remove(ids).await;
                                            publish_albums(&sp, &tx).await;
                                        }
                                    });
                                }
                            }
                            AppEvent::ClearQueue => {
                                settle(&mut queue_task).await;
                                let cleared = self
                                    .spotify_spirc
                                    .lock()
                                    .as_ref()
                                    .is_some_and(|spirc| spirc.clear_queue().is_ok());
                                if !cleared {
                                    let _ = self.tx.send(WorkerEvent::ApiRequestFailed {
                                        label: keys::actions::CLEAR_QUEUE.into(),
                                        message: keys::errors::DEVICE_OFFLINE.into(),
                                    }).await;
                                }
                            }
                            AppEvent::FetchQueue => {
                                if active_source.is_local() {
                                    let _ = self.tx.send(WorkerEvent::QueueLoaded(local_playback.snapshot().queue)).await;
                                } else if let Some(sp) = spotify_opt.clone() {
                                    // Latest wins, and a Spotify queue never replaces the local one.
                                    if let Some(task) = queue_fetch_task.take() {
                                        task.abort();
                                    }
                                    let tx = self.tx.clone();
                                    let active_source = active_source.clone();
                                    queue_fetch_task = Some(tokio::spawn(async move {
                                        if let Ok(tracks) = sp.fetch_queue().await
                                            && !active_source.is_local()
                                        {
                                            let _ = tx.send(WorkerEvent::QueueLoaded(tracks)).await;
                                        }
                                    }));
                                }
                            }
                            AppEvent::FetchLyrics(request) => {
                                // Only the playing track's lyrics are wanted, so skipping
                                // through tracks leaves one lookup running, not one per skip.
                                if let Some(task) = self.lyrics_task.take() {
                                    task.abort();
                                }
                                let tx = self.tx.clone();
                                let session = self.spotify_session.lock().clone();
                                self.lyrics_task = Some(tokio::spawn(async move {
                                    let lyrics = lyrics::fetch(session, &request).await;
                                    let _ = tx
                                        .send(WorkerEvent::LyricsLoaded {
                                            track_id: request.track_id,
                                            lyrics,
                                        })
                                        .await;
                                }));
                            }
                            AppEvent::FetchDevices => {
                                if let Some(ref sp) = spotify_opt
                                    && let Ok(devices) = sp.fetch_devices().await {
                                        let _ = self.tx.send(WorkerEvent::DevicesLoaded(devices)).await;
                                    }
                            }
                            AppEvent::TransferPlayback(device_id) => {
                                if let Some(ref sp) = spotify_opt {
                                    let _ = sp.transfer_playback(&device_id).await;
                                    // Trigger a full context sync so UI updates its active device quickly
                                    Self::spawn_playback_sync(sp.client.clone(), self.tx.clone(), sync_inflight.clone(), current_track_id.clone(), true, self.spotify_output_available.clone(), active_source.clone());
                                }
                            }
                            AppEvent::ToggleTrackLike(track_id, like) => {
                                if track_id.starts_with("local:") {
                                    AppConfig::update_cache_now(|cache| {
                                        if like {
                                            cache.liked_tracks.insert(track_id.clone());
                                        } else {
                                            cache.liked_tracks.remove(&track_id);
                                        }
                                    });
                                    let mut update = std::collections::HashMap::new();
                                    update.insert(track_id, like);
                                    let _ = self.tx.send(WorkerEvent::LikedStatusUpdate(update)).await;
                                } else if let Some(ref sp) = spotify_opt {
                                    use rspotify::model::{TrackId, LibraryId};
                                    if let Ok(tid) = TrackId::from_id(&track_id) {
                                        let lib_id = LibraryId::Track(tid);
                                        let written = if like {
                                            sp.client.library_add([lib_id]).await
                                        } else {
                                            sp.client.library_remove([lib_id]).await
                                        };
                                        if written.is_ok() {
                                            let removed = crate::liked_songs::LikedSongs::update(|liked| {
                                                if like {
                                                    liked.liked(&track_id);
                                                    false
                                                } else {
                                                    liked.unliked(&track_id)
                                                }
                                            });
                                            if removed {
                                                liked_songs::publish_list(&self.tx).await;
                                            }
                                        }
                                        AppConfig::update_cache(|cache| {
                                            if like {
                                                cache.liked_tracks.insert(track_id.clone());
                                            } else {
                                                cache.liked_tracks.remove(&track_id);
                                            }
                                        });
                                    }
                                }
                            }
                            AppEvent::ForcePlaybackSync => {
                                if let Some(ref sp) = spotify_opt {
                                    Self::spawn_playback_sync(sp.client.clone(), self.tx.clone(), sync_inflight.clone(), current_track_id.clone(), true, self.spotify_output_available.clone(), active_source.clone());
                                }
                            }
                            AppEvent::FetchTopTracks { range } => {
                                browse::spawn_top_tracks(api_client.clone(), self.tx.clone(), range);
                            }
                            AppEvent::FetchTopArtists { range } => {
                                browse::spawn_top_artists(api_client.clone(), self.tx.clone(), range);
                            }
                            AppEvent::FetchRecentlyPlayed => {
                                browse::spawn_recently_played(api_client.clone(), self.tx.clone());
                            }
                            AppEvent::FetchRecentContexts => {
                                browse::spawn_recent_contexts(api_client.clone(), self.tx.clone());
                            }
                            AppEvent::FetchFollowedArtists => {
                                browse::spawn_followed_artists(api_client.clone(), self.tx.clone());
                            }
                            AppEvent::FollowArtist(artist_id) => {
                                browse::spawn_set_artist_followed(api_client.clone(), self.tx.clone(), artist_id, true);
                            }
                            AppEvent::UnfollowArtist(artist_id) => {
                                browse::spawn_set_artist_followed(api_client.clone(), self.tx.clone(), artist_id, false);
                            }
                            AppEvent::FetchWhatsNew => {
                                browse::spawn_whats_new(api_client.clone(), self.tx.clone());
                            }
                            AppEvent::LoadArtistPage {
                                artist_id,
                                artist_name,
                                artist_image_url,
                            } => {
                                // Warm the followed-artists list so the header's "Following"
                                // badge can resolve; 24h-cached, so usually a no-op.
                                browse::spawn_followed_artists(api_client.clone(), self.tx.clone());
                                artist_page::spawn_load_artist_page(
                                    api_client.as_ref(),
                                    self.tx.clone(),
                                    artist_id,
                                    artist_name,
                                    artist_image_url,
                                );
                            }
                            AppEvent::LoadArtistAlbums {
                                artist_id,
                                filter,
                                more,
                            } => {
                                artist_page::spawn_load_artist_albums(
                                    api_client.as_ref(),
                                    self.tx.clone(),
                                    artist_id,
                                    filter,
                                    api::client::ArtistAlbumsCachePolicy::UseCache,
                                    more,
                                );
                            }
                            AppEvent::RefreshArtistAlbums { artist_id, filter } => {
                                artist_page::spawn_load_artist_albums(
                                    api_client.as_ref(),
                                    self.tx.clone(),
                                    artist_id,
                                    filter,
                                    api::client::ArtistAlbumsCachePolicy::Refresh,
                                    false,
                                );
                            }
                            _ => {}
                        }
                    } else {
                        break; // Channel closed
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_snapshot_publish_gate_rejects_the_stale_pre_command_track() {
        // Track actually changed → publish.
        assert!(should_publish_sync_snapshot(
            Some("old"),
            Some("new"),
            60_000,
            true
        ));
        // Same track restarted from the top → publish only when the caller allows it.
        assert!(should_publish_sync_snapshot(
            Some("old"),
            Some("old"),
            1_000,
            true
        ));
        assert!(!should_publish_sync_snapshot(
            Some("old"),
            Some("old"),
            1_000,
            false
        ));
        // Same track mid-song: Spotify's eventually-consistent echo → retry, never publish.
        assert!(!should_publish_sync_snapshot(
            Some("old"),
            Some("old"),
            60_000,
            true
        ));
        // Nothing was playing before → the first snapshot is truth.
        assert!(should_publish_sync_snapshot(
            None,
            Some("new"),
            60_000,
            false
        ));
        // No item in the snapshot → nothing to show yet.
        assert!(!should_publish_sync_snapshot(Some("old"), None, 0, true));
    }

    #[test]
    fn sync_retry_budget_covers_spotify_propagation() {
        assert_eq!(sync_retry_delay(0), std::time::Duration::ZERO);
        for attempt in 1..SYNC_RETRY_ATTEMPTS {
            assert!(sync_retry_delay(attempt) > sync_retry_delay(attempt - 1));
        }
        let total: std::time::Duration = (0..SYNC_RETRY_ATTEMPTS).map(sync_retry_delay).sum();
        // A shorter budget than Spotify's /me/player propagation window re-introduces the
        // stale now-playing bar; keep at least ~5s of total retry sleep.
        assert!(total >= std::time::Duration::from_secs(5));
    }

    #[tokio::test]
    async fn chained_tasks_run_in_the_order_issued_whatever_each_takes() {
        let order = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let mut slot = None;
        for (index, delay_ms) in [(0, 30), (1, 0), (2, 10)] {
            let order = order.clone();
            chain(&mut slot, async move {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                order.lock().push(index);
            });
        }
        settle(&mut slot).await;
        assert!(slot.is_none());
        assert_eq!(*order.lock(), [0, 1, 2]);
    }

    #[tokio::test]
    async fn commands_deferred_during_sign_in_run_before_newer_ones() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        tx.send(AppEvent::FetchQueue).unwrap();
        let mut replay = VecDeque::from([AppEvent::RescanLocalLibrary, AppEvent::ClearQueue]);
        assert!(matches!(
            next_event(&mut replay, &mut rx).await,
            Some(AppEvent::RescanLocalLibrary)
        ));
        assert!(matches!(
            next_event(&mut replay, &mut rx).await,
            Some(AppEvent::ClearQueue)
        ));
        assert!(matches!(
            next_event(&mut replay, &mut rx).await,
            Some(AppEvent::FetchQueue)
        ));
    }

    #[tokio::test]
    async fn a_sign_in_whose_task_died_still_finishes_and_idle_never_does() {
        let (auth_tx, result) = tokio::sync::oneshot::channel();
        let mut auth = AuthState::Pending {
            result,
            deferred: VecDeque::new(),
        };
        drop(auth_tx);
        assert!(auth_finished(&mut auth).await.is_none());

        let mut idle = AuthState::Idle;
        let waited = tokio::time::timeout(Duration::from_millis(10), auth_finished(&mut idle));
        assert!(waited.await.is_err());
    }

    #[test]
    fn reorder_insert_before_maps_post_move_indices() {
        assert_eq!(reorder_insert_before(0, 2), 3);
        assert_eq!(reorder_insert_before(2, 0), 0);
        assert_eq!(reorder_insert_before(3, 4), 5);
        assert_eq!(reorder_insert_before(4, 3), 3);
    }

    #[test]
    fn resolves_local_queue_tracks_from_library_ids() {
        let library = crate::models::LocalLibrary {
            tracks: vec![
                crate::models::LocalTrack {
                    id: "local:a".to_string(),
                    path: PathBuf::from("/music/a.wav"),
                    title: "A".to_string(),
                    artist: "Artist A".to_string(),
                    album: "Album A".to_string(),
                    duration_ms: 1_000,
                    artwork_path: None,
                    file_size: 10,
                    modified_unix_secs: 20,
                },
                crate::models::LocalTrack {
                    id: "local:b".to_string(),
                    path: PathBuf::from("/music/b.wav"),
                    title: "B".to_string(),
                    artist: "Artist B".to_string(),
                    album: "Album B".to_string(),
                    duration_ms: 2_000,
                    artwork_path: None,
                    file_size: 11,
                    modified_unix_secs: 21,
                },
            ],
        };

        let tracks = resolve_local_queue_tracks(
            &["local:b".to_string(), "local:missing".to_string()],
            &library,
        );

        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "local:b");
        assert_eq!(tracks[0].source, TrackSource::Local);
        assert_eq!(
            tracks[0].local_path.as_deref(),
            Some(Path::new("/music/b.wav"))
        );
    }

    #[test]
    fn merged_search_results_keep_spotify_and_local_tracks() {
        let spotify = crate::models::SearchResults {
            tracks: vec![crate::models::SearchTrack {
                explicit: false,
                id: "spotify".to_string(),
                source: TrackSource::Spotify,
                local_path: None,
                name: "Spotify".to_string(),
                artist: "Artist".to_string(),
                album: "Album".to_string(),
                duration_ms: 1,
                image_url: None,
                album_id: None,
                artist_id: None,
            }],
            albums: Vec::new(),
            artists: Vec::new(),
            playlists: Vec::new(),
        };
        let local = crate::models::SearchResults {
            tracks: vec![crate::models::SearchTrack {
                explicit: false,
                id: "local:a".to_string(),
                source: TrackSource::Local,
                local_path: Some(PathBuf::from("/music/a.wav")),
                name: "Local".to_string(),
                artist: "Artist".to_string(),
                album: "Album".to_string(),
                duration_ms: 1,
                image_url: None,
                album_id: None,
                artist_id: None,
            }],
            albums: Vec::new(),
            artists: Vec::new(),
            playlists: Vec::new(),
        };

        let merged = merged_search_results(Some(spotify), local);

        assert_eq!(merged.tracks.len(), 2);
        assert_eq!(merged.tracks[1].source, TrackSource::Local);
    }

    #[test]
    fn local_watch_filter_accepts_audio_and_folder_artwork() {
        assert!(local_watch_path_relevant(Path::new("/music/song.FLAC")));
        assert!(local_watch_path_relevant(Path::new(
            "/music/Album/cover.jpg"
        )));
        assert!(local_watch_path_relevant(Path::new(
            "/music/Album/FOLDER.PNG"
        )));
    }

    #[test]
    fn local_watch_filter_ignores_unrelated_files() {
        assert!(!local_watch_path_relevant(Path::new("/music/notes.txt")));
        assert!(!local_watch_path_relevant(Path::new("/music/cover.gif")));
    }

    #[test]
    fn sync_interval_is_30_seconds_playing_and_5_minutes_paused() {
        assert_eq!(sync_interval_duration(true), Duration::from_secs(30));
        assert_eq!(sync_interval_duration(false), Duration::from_secs(300));
    }
}
