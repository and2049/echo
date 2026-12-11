//! The playback session that survives a restart: the playing track, its context and position,
//! the manually queued tracks and the shuffle/repeat modes, kept in `session.json` under the
//! config directory.
//!
//! The reducer hands it to a writer thread whenever the session changes enough to matter
//! ([`persist_if_changed`], at most every thirty seconds of progress), and the frontends write
//! it once more on every way out ([`persist`], [`flush`]). At launch [`restore`] puts the track back paused where it stopped and records a
//! [`PendingResume`]; play, next and previous then start it through the ordinary `PlayTrack`
//! path ([`resume_event`]), and [`complete_resume`] finishes the job once the worker confirms
//! the start: the position is kept instead of reset to zero, the saved seek is sent, and the
//! queue is re-added. Playing anything else, or a real playback report from another device,
//! drops the pending resume.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, Once, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::{
    app::AppState,
    config::{FlushDelays, Pending, echo_config_root},
    events::{AppEvent, WorkerEvent},
    image_tasks,
    models::{PlaybackItem, PlaybackTarget, PlayingContext, Track, TrackSource},
};

const PROGRESS_SAVE_STEP_MS: u32 = 30_000;
/// A track change arrives as several worker events in a row; waiting this long for them to
/// stop writes the session once.
const SESSION_FLUSH: FlushDelays = FlushDelays {
    quiet: Duration::from_millis(500),
    max: Duration::from_secs(2),
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaybackSession {
    pub item: PlaybackItem,
    #[serde(default)]
    pub context: Option<PlayingContext>,
    #[serde(default)]
    pub progress_ms: u32,
    #[serde(default)]
    pub is_shuffled: bool,
    #[serde(default)]
    pub repeat_mode: String,
    #[serde(default)]
    pub queue: Vec<Track>,
}

/// How a restored session starts again, kept on the playback state until it does.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingResume {
    pub track_id: String,
    pub target: PlaybackTarget,
    pub progress_ms: u32,
    pub queue: Vec<String>,
}

/// The parts of the session whose change is worth a save.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveMark {
    track_id: String,
    is_playing: bool,
    context: Option<PlayingContext>,
    queue_len: usize,
    progress_ms: u32,
}

impl SaveMark {
    fn of(state: &AppState) -> Option<Self> {
        Some(Self {
            track_id: state.playback.playing_track_id.clone()?,
            is_playing: state.playback.is_playing,
            context: state.playback.playing_context.clone(),
            queue_len: state.data.manual_queue.len(),
            progress_ms: state.playback.display_progress_ms(),
        })
    }

    fn needs_save(&self, last: Option<&Self>) -> bool {
        let Some(last) = last else { return true };
        self.track_id != last.track_id
            || self.is_playing != last.is_playing
            || self.context != last.context
            || self.queue_len != last.queue_len
            || self.progress_ms.abs_diff(last.progress_ms) >= PROGRESS_SAVE_STEP_MS
    }
}

pub fn path() -> PathBuf {
    echo_config_root().join("session.json")
}

pub fn load() -> Option<PlaybackSession> {
    load_from(&path())
}

pub fn load_from(path: &Path) -> Option<PlaybackSession> {
    crate::config::read_json(path)
}

pub fn save_to(path: &Path, session: &PlaybackSession) -> Result<()> {
    crate::config::write_atomically(path, &serde_json::to_vec(session)?)
}

/// What the running state would save, or `None` while nothing has played yet.
pub fn snapshot(state: &AppState) -> Option<PlaybackSession> {
    let playback = &state.playback;
    let item = playback.item()?;
    let queue = state
        .data
        .queue
        .iter()
        .take(state.data.manual_queue.len())
        .cloned()
        .collect();
    Some(PlaybackSession {
        item,
        context: playback.playing_context.clone(),
        progress_ms: playback.display_progress_ms(),
        is_shuffled: playback.is_shuffled,
        repeat_mode: playback.repeat_mode.clone(),
        queue,
    })
}

/// Writes the session before returning, for the way out of the app.
pub fn persist(state: &AppState) {
    if let Some(session) = snapshot(state) {
        let file = session_file();
        file.save_later(session);
        let _ = file.flush();
    }
}

/// Hands the session to the writer thread when it changed enough to be worth a save.
pub fn persist_if_changed(state: &mut AppState) {
    let Some(mark) = SaveMark::of(state) else {
        return;
    };
    if !mark.needs_save(state.playback.session_mark.as_ref()) {
        return;
    }
    let Some(session) = snapshot(state) else {
        return;
    };
    session_file().save_later(session);
    state.playback.session_mark = Some(mark);
}

/// Writes a session the writer thread has not written yet. A no-op when there is none.
pub fn flush() {
    if let Some(file) = SESSION_FILE.get() {
        let _ = file.flush();
    }
}

static SESSION_FILE: OnceLock<SessionFile> = OnceLock::new();

fn session_file() -> &'static SessionFile {
    static FLUSHER: Once = Once::new();
    let file = SESSION_FILE.get_or_init(|| SessionFile::new(path()));
    FLUSHER.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("session-flush".into())
            .spawn(|| file.run_flusher());
    });
    file
}

struct SessionStore {
    session: Option<PlaybackSession>,
    pending: Pending,
}

struct SessionFile {
    path: PathBuf,
    store: Mutex<SessionStore>,
    /// Taken before `store` and held through the write, so writes land in the order their
    /// sessions were handed over.
    writing: Mutex<()>,
    changed: Condvar,
}

impl SessionFile {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            store: Mutex::new(SessionStore {
                session: None,
                pending: Pending::Clean,
            }),
            writing: Mutex::new(()),
            changed: Condvar::new(),
        }
    }

    fn store(&self) -> MutexGuard<'_, SessionStore> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save_later(&self, session: PlaybackSession) {
        let mut store = self.store();
        store.session = Some(session);
        store.pending.mark(Instant::now());
        self.changed.notify_one();
    }

    fn flush(&self) -> Result<()> {
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let session = {
            let mut store = self.store();
            if store.pending == Pending::Clean {
                return Ok(());
            }
            store.pending = Pending::Clean;
            store.session.clone()
        };
        let Some(session) = session else {
            return Ok(());
        };
        if let Err(error) = save_to(&self.path, &session) {
            self.store().pending.mark(Instant::now());
            self.changed.notify_one();
            return Err(error);
        }
        Ok(())
    }

    fn run_flusher(&self) {
        crate::config::run_flusher(
            &self.store,
            &self.changed,
            |store| store.pending.due_at(SESSION_FLUSH),
            || {
                let _ = self.flush();
            },
        );
    }
}

pub fn resume_target(item: &PlaybackItem, context: Option<&PlayingContext>) -> PlaybackTarget {
    match (item.source, item.local_path.as_ref()) {
        (TrackSource::Local, Some(path)) => PlaybackTarget::LocalTrack {
            track_id: item.id.clone(),
            path: path.clone(),
        },
        _ => match context {
            Some(context) => PlaybackTarget::SpotifyContextJump {
                context_id: context.context_id.clone(),
                is_album: context.is_album,
            },
            None => PlaybackTarget::SpotifyTrack {
                track_id: item.id.clone(),
            },
        },
    }
}

/// Puts a saved session back into a fresh state, paused, and remembers how to start it.
pub fn restore(
    state: &mut AppState,
    session: PlaybackSession,
    worker_tx: &mpsc::Sender<WorkerEvent>,
) {
    let PlaybackSession {
        item,
        context,
        progress_ms,
        is_shuffled,
        repeat_mode,
        queue,
    } = session;
    let progress_ms = progress_ms.min(item.duration_ms);
    let queue_ids: Vec<String> = queue.iter().map(|track| track.id.clone()).collect();
    let playback = &mut state.playback;
    playback.is_playing = false;
    playback.set_item(&item);
    playback.progress_ms = progress_ms;
    playback.playing_context = context.clone();
    playback.is_shuffled = is_shuffled;
    playback.repeat_mode = repeat_mode;
    playback.playback_last_updated_at = None;
    playback.pending_resume = Some(PendingResume {
        track_id: item.id.clone(),
        target: resume_target(&item, context.as_ref()),
        progress_ms,
        queue: queue_ids.clone(),
    });
    state.data.manual_queue = queue_ids;
    state.data.queue = queue;
    if let Some(url) = item.image_url {
        image_tasks::spawn_track_image_processing(
            item.id,
            url,
            worker_tx.clone(),
            state.ui.library_config.cover_img_pixels,
        );
    }
}

/// The play event that starts the pending session, or `None` when nothing is pending.
pub fn resume_event(state: &AppState) -> Option<AppEvent> {
    let pending = state.playback.pending_resume.as_ref()?;
    let playback = &state.playback;
    Some(AppEvent::PlayTrack {
        target: pending.target.clone(),
        track_id: playback.playing_track_id.clone()?,
        title: playback.playing_track_title.clone(),
        artist: playback.playing_track_artist.clone(),
        duration_ms: playback.duration_ms,
        image_url: playback.playing_track_image_url.clone(),
        album_id: playback.playing_track_album_id.clone(),
    })
}

/// Called when the worker confirms a track started. Returns whether that start was the pending
/// resume, in which case the saved position is kept and the seek and queue are sent; any other
/// track starting drops the pending resume.
pub fn complete_resume(
    state: &mut AppState,
    app_tx: &mpsc::UnboundedSender<AppEvent>,
    started_id: &str,
) -> bool {
    let Some(pending) = state.playback.pending_resume.take() else {
        return false;
    };
    if pending.track_id != started_id {
        return false;
    }
    state.playback.progress_ms = pending.progress_ms;
    if pending.progress_ms > 0 {
        let _ = app_tx.send(AppEvent::SeekTo(pending.progress_ms));
    }
    if !pending.queue.is_empty() {
        state.data.manual_queue.clear();
        let _ = app_tx.send(AppEvent::AddToQueue(pending.queue));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::track_by;

    fn item(id: &str) -> PlaybackItem {
        PlaybackItem {
            id: id.to_string(),
            source: TrackSource::Spotify,
            local_path: None,
            title: format!("title {id}"),
            artist: "artist".to_string(),
            duration_ms: 240_000,
            image_url: Some("https://i.scdn.co/image/x".to_string()),
            album_id: Some("album".to_string()),
            artist_id: None,
        }
    }

    fn session() -> PlaybackSession {
        PlaybackSession {
            item: item("a"),
            context: Some(PlayingContext {
                context_id: "pl".to_string(),
                is_album: false,
            }),
            progress_ms: 65_000,
            is_shuffled: true,
            repeat_mode: "Context".to_string(),
            queue: vec![track_by("q1", "artist"), track_by("q2", "artist")],
        }
    }

    fn channels() -> (
        mpsc::UnboundedSender<AppEvent>,
        mpsc::UnboundedReceiver<AppEvent>,
        mpsc::Sender<WorkerEvent>,
    ) {
        let (app_tx, app_rx) = mpsc::unbounded_channel();
        let (worker_tx, _worker_rx) = mpsc::channel(8);
        (app_tx, app_rx, worker_tx)
    }

    #[test]
    fn a_session_round_trips_through_its_file() {
        let dir = std::env::temp_dir().join(format!("echo-session-{}", std::process::id()));
        let path = dir.join("nested").join("session.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load_from(&path).is_none());
        save_to(&path, &session()).unwrap();
        assert_eq!(load_from(&path), Some(session()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_file_from_the_current_release_loads() {
        let dir = crate::config::test_files::TempDir::new("session-release");
        let path = dir.0.join("session.json");
        std::fs::write(
            &path,
            r#"{"item":{"id":"a","source":"Spotify","local_path":null,"title":"T","artist":"A",
            "duration_ms":240000,"image_url":null,"album_id":"al","artist_id":null},
            "context":{"context_id":"pl","is_album":false},"progress_ms":65000,
            "is_shuffled":true,"repeat_mode":"Context","queue":[{"id":"q1","name":"Q",
            "artist":"A","duration_ms":1000,"image_url":null,"album_id":null}]}"#,
        )
        .unwrap();
        let session = load_from(&path).unwrap();
        assert_eq!(session.item.id, "a");
        assert_eq!(session.progress_ms, 65_000);
        assert_eq!(session.queue[0].id, "q1");
        assert_eq!(session.context.unwrap().context_id, "pl");
    }

    #[test]
    fn handed_over_sessions_are_written_once_with_the_latest() {
        let dir = crate::config::test_files::TempDir::new("session-handover");
        let path = dir.0.join("session.json");
        let file = SessionFile::new(path.clone());
        file.flush().unwrap();
        assert!(!path.exists());
        for progress_ms in [1_000, 2_000, 3_000] {
            file.save_later(PlaybackSession {
                progress_ms,
                ..session()
            });
        }
        assert!(!path.exists());
        file.flush().unwrap();
        assert_eq!(load_from(&path).unwrap().progress_ms, 3_000);
        std::fs::write(&path, "marker").unwrap();
        file.flush().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "marker");
    }

    #[test]
    fn the_writer_thread_writes_a_handed_over_session_without_a_flush() {
        let dir = crate::config::test_files::TempDir::new("session-thread");
        let path = dir.0.join("session.json");
        let file: &'static SessionFile = Box::leak(Box::new(SessionFile::new(path.clone())));
        std::thread::spawn(|| file.run_flusher());
        file.save_later(session());
        let start = Instant::now();
        while load_from(&path).is_none() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(load_from(&path), Some(session()));
    }

    #[test]
    fn a_failed_write_is_tried_again() {
        let dir = crate::config::test_files::TempDir::new("session-retry");
        let path = dir.0.join("session.json");
        let file = SessionFile::new(path.clone());
        let blocked = crate::config::temporary_path(&path);
        std::fs::create_dir(&blocked).unwrap();
        file.save_later(session());
        assert!(file.flush().is_err());
        std::fs::remove_dir(&blocked).unwrap();
        assert!(file.store().pending.due_at(SESSION_FLUSH).is_some());
        file.flush().unwrap();
        assert_eq!(load_from(&path), Some(session()));
    }

    #[test]
    fn a_failed_save_keeps_the_previous_session() {
        let dir = crate::config::test_files::TempDir::new("session-interrupted");
        let path = dir.0.join("session.json");
        save_to(&path, &session()).unwrap();
        let mut next = session();
        next.progress_ms = 90_000;
        crate::config::test_files::assert_failed_write_keeps_previous(&path, || {
            assert!(save_to(&path, &next).is_err());
        });
        assert_eq!(load_from(&path), Some(session()));
    }

    #[tokio::test]
    async fn restore_pauses_the_track_where_it_stopped_and_shows_the_queue() {
        let (_app_tx, _app_rx, worker_tx) = channels();
        let mut state = AppState::new();
        restore(&mut state, session(), &worker_tx);

        assert!(!state.playback.is_playing);
        assert_eq!(state.playback.playing_track_id.as_deref(), Some("a"));
        assert_eq!(state.playback.progress_ms, 65_000);
        assert!(state.playback.is_shuffled);
        assert_eq!(state.data.manual_queue, vec!["q1", "q2"]);
        assert_eq!(state.data.queue.len(), 2);
        let pending = state.playback.pending_resume.as_ref().unwrap();
        assert_eq!(
            pending.target,
            PlaybackTarget::SpotifyContextJump {
                context_id: "pl".to_string(),
                is_album: false,
            }
        );
        assert_eq!(snapshot(&state), Some(session()));
    }

    #[test]
    fn a_local_track_resumes_from_its_file_and_a_bare_track_stands_alone() {
        let mut local = item("local:1");
        local.source = TrackSource::Local;
        local.local_path = Some(PathBuf::from("song.flac"));
        assert_eq!(
            resume_target(&local, None),
            PlaybackTarget::LocalTrack {
                track_id: "local:1".to_string(),
                path: PathBuf::from("song.flac"),
            }
        );
        assert_eq!(
            resume_target(&item("a"), None),
            PlaybackTarget::SpotifyTrack {
                track_id: "a".to_string()
            }
        );
    }

    #[tokio::test]
    async fn completing_the_resume_keeps_the_position_and_sends_seek_and_queue() {
        let (app_tx, mut app_rx, worker_tx) = channels();
        let mut state = AppState::new();
        restore(&mut state, session(), &worker_tx);
        let event = resume_event(&state).unwrap();
        assert!(matches!(event, AppEvent::PlayTrack { ref track_id, .. } if track_id == "a"));

        assert!(complete_resume(&mut state, &app_tx, "a"));
        assert!(state.playback.pending_resume.is_none());
        assert_eq!(state.playback.progress_ms, 65_000);
        assert!(state.data.manual_queue.is_empty());
        assert!(matches!(app_rx.try_recv(), Ok(AppEvent::SeekTo(65_000))));
        assert!(
            matches!(app_rx.try_recv(), Ok(AppEvent::AddToQueue(ids)) if ids == vec!["q1", "q2"])
        );
        assert!(resume_event(&state).is_none());
    }

    #[tokio::test]
    async fn starting_another_track_drops_the_pending_resume() {
        let (app_tx, mut app_rx, worker_tx) = channels();
        let mut state = AppState::new();
        restore(&mut state, session(), &worker_tx);
        assert!(!complete_resume(&mut state, &app_tx, "b"));
        assert!(state.playback.pending_resume.is_none());
        assert!(app_rx.try_recv().is_err());
    }

    #[test]
    fn the_save_mark_ignores_small_progress_but_not_state_changes() {
        let mut state = AppState::new();
        assert!(SaveMark::of(&state).is_none());
        state.playback.playing_track_id = Some("a".to_string());
        let first = SaveMark::of(&state).unwrap();
        assert!(first.needs_save(None));

        state.playback.progress_ms = 29_000;
        assert!(!SaveMark::of(&state).unwrap().needs_save(Some(&first)));
        state.playback.progress_ms = 30_000;
        assert!(SaveMark::of(&state).unwrap().needs_save(Some(&first)));

        state.playback.progress_ms = 0;
        state.data.manual_queue.push("q".to_string());
        assert!(SaveMark::of(&state).unwrap().needs_save(Some(&first)));
    }
}
