//! The local play history: what echo itself played, which Spotify never records for a librespot
//! device. Kept newest first in memory, capped at [`CAP`] records, and never uploaded.
//!
//! On disk it is `history.jsonl` under the config directory, one play per line, oldest first,
//! so a play costs one appended line (see [`HistoryLog`]). Builds before it kept the list as
//! one JSON array in `history.json`; that file is converted on first load and then left as it
//! was, so going back to such a build shows the history as it stood at the conversion.
//!
//! A play counts once the track has been heard for [`LISTEN_MS`] of wall-clock time, or half
//! its length when it is shorter than a minute; paused time and seeking add nothing
//! ([`observe`], run after every worker event, accrues at most a second per observation so a
//! stalled feed cannot inflate it). A track that starts over after its play was recorded is a
//! new play, so repeat-one and manual replays each get a row. The queue view's Recent tab shows
//! [`AppState::recent_plays`](crate::app::DataState::recent_plays): this list merged with
//! Spotify's recently-played feed by time ([`merged`]), the same play reported by both kept once.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    app::AppState,
    config::echo_config_root,
    models::{PlayingContext, Track},
};

pub const CAP: usize = 500;
/// The log is rewritten down to the newest [`CAP`] plays rather than grow past this many lines.
const COMPACT_AT: usize = 2 * CAP;
pub const LISTEN_MS: u32 = 30_000;
const MAX_STEP_MS: u64 = 1_000;
const REPLAY_WINDOW_MS: u32 = 5_000;
const SAME_PLAY_WINDOW_SECS: i64 = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayRecord {
    pub track: Track,
    pub played_at: String,
    #[serde(default)]
    pub context: Option<PlayingContext>,
}

/// Listening time on the playing track, on the playback state between observations.
#[derive(Clone, Debug, PartialEq)]
pub struct ListenTimer {
    track_id: String,
    listened_ms: u64,
    recorded: bool,
    last_seen: Instant,
    last_progress: u32,
}

impl ListenTimer {
    fn start(track_id: &str, now: Instant, progress: u32) -> Self {
        Self {
            track_id: track_id.to_string(),
            listened_ms: 0,
            recorded: false,
            last_seen: now,
            last_progress: progress,
        }
    }
}

pub fn threshold_ms(duration_ms: u32) -> u32 {
    if duration_ms == 0 {
        LISTEN_MS
    } else {
        LISTEN_MS.min(duration_ms / 2).max(1)
    }
}

pub fn path() -> PathBuf {
    echo_config_root().join("history.jsonl")
}

/// Where builds before `history.jsonl` kept the history, as one JSON array, newest first.
pub fn legacy_path() -> PathBuf {
    echo_config_root().join("history.json")
}

static LOG: Mutex<Option<HistoryLog>> = Mutex::new(None);

fn log() -> MutexGuard<'static, Option<HistoryLog>> {
    LOG.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The saved history, newest first, converting a `history.json` from an older build.
pub fn load() -> Vec<PlayRecord> {
    let (history, records) = HistoryLog::open(path(), legacy_path());
    *log() = Some(history);
    records
}

/// What this run knows about the log file, which decides how the next play is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogState {
    /// The file ends after this many whole lines: a play is appended to it.
    Lines(usize),
    /// The file ends in a line cut short, or the history in memory has not been written to it
    /// yet (a conversion from `history.json` that failed): the next play rewrites it whole.
    NeedsRewrite,
    /// The file could not be read, so what it holds is unknown: plays are appended after a line
    /// break, and it is never rewritten.
    Unreadable,
}

pub struct HistoryLog {
    path: PathBuf,
    legacy: PathBuf,
    state: LogState,
}

impl HistoryLog {
    /// Opens the log at `path`, or when there is none, converts the array at `legacy` into it.
    /// The log is only ever replaced whole by a rename, so a conversion cut short leaves either
    /// no log and the legacy file as it was, which is converted again next time, or both.
    pub fn open(path: PathBuf, legacy: PathBuf) -> (Self, Vec<PlayRecord>) {
        let mut log = Self {
            path,
            legacy,
            state: LogState::Lines(0),
        };
        let records = match std::fs::read(&log.path) {
            Ok(bytes) => {
                let (records, lines) = parse_lines(&bytes);
                log.state = match bytes.last() {
                    Some(&last) if last != b'\n' => LogState::NeedsRewrite,
                    _ => LogState::Lines(lines),
                };
                records
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match crate::config::read_json::<Vec<PlayRecord>>(&log.legacy) {
                    Some(legacy) => {
                        let _ = log.rewrite(&legacy);
                        legacy.into_iter().take(CAP).collect()
                    }
                    None => Vec::new(),
                }
            }
            Err(_) => {
                log.state = LogState::Unreadable;
                Vec::new()
            }
        };
        (log, records)
    }

    /// Writes the play at the front of `history`, which is the whole history newest first.
    pub fn record(&mut self, history: &[PlayRecord]) -> Result<()> {
        let Some(newest) = history.first() else {
            return Ok(());
        };
        match self.state {
            LogState::Lines(lines) if lines < COMPACT_AT => {
                let appended = append_line(&self.path, newest, false);
                self.state = match appended {
                    Ok(()) => LogState::Lines(lines + 1),
                    Err(_) => LogState::NeedsRewrite,
                };
                appended
            }
            LogState::Lines(_) | LogState::NeedsRewrite => self.rewrite(history),
            LogState::Unreadable => append_line(&self.path, newest, true),
        }
    }

    /// Replaces the log with `history`, newest first, leaving it as it was if that fails.
    fn rewrite(&mut self, history: &[PlayRecord]) -> Result<()> {
        let written = crate::config::write_atomically_with(&self.path, |file| {
            let mut out = std::io::BufWriter::new(file);
            for record in history.iter().rev() {
                serde_json::to_writer(&mut out, record)?;
                out.write_all(b"\n")?;
            }
            out.flush()
        });
        self.state = match written {
            Ok(()) => LogState::Lines(history.len()),
            Err(_) => LogState::NeedsRewrite,
        };
        written
    }

    /// Removes the history from disk, the legacy file first so it is never converted back.
    pub fn clear(&mut self) {
        let _ = std::fs::remove_file(&self.legacy);
        let _ = std::fs::remove_file(&self.path);
        self.state = LogState::Lines(0);
    }
}

/// The plays in a log, newest first and capped, and how many lines it holds. A line that does
/// not parse, such as one cut short by a crash, is skipped without losing the others.
fn parse_lines(bytes: &[u8]) -> (Vec<PlayRecord>, usize) {
    let lines: Vec<&[u8]> = bytes
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.trim_ascii().is_empty())
        .collect();
    let records = lines
        .iter()
        .rev()
        .filter_map(|line| serde_json::from_slice(line).ok())
        .take(CAP)
        .collect();
    (records, lines.len())
}

fn append_line(path: &Path, record: &PlayRecord, after_break: bool) -> Result<()> {
    let mut line = Vec::new();
    if after_break {
        line.push(b'\n');
    }
    serde_json::to_writer(&mut line, record)?;
    line.push(b'\n');
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(&line)?;
    Ok(())
}

pub fn now_stamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Accrues listening time on the playing track and records the play once it qualifies.
pub fn observe(state: &mut AppState, now: Instant) {
    let Some(track_id) = state.playback.playing_track_id.clone() else {
        state.playback.listen = None;
        return;
    };
    let progress = state.playback.display_progress_ms();
    let timer = match state.playback.listen.take() {
        Some(mut timer) if timer.track_id == track_id => {
            if state.playback.is_playing {
                let step = now.duration_since(timer.last_seen).as_millis() as u64;
                timer.listened_ms += step.min(MAX_STEP_MS);
            }
            let replayed = timer.recorded
                && progress < REPLAY_WINDOW_MS
                && timer.last_progress > progress + REPLAY_WINDOW_MS;
            if replayed {
                ListenTimer::start(&track_id, now, progress)
            } else {
                timer.last_seen = now;
                timer.last_progress = progress;
                timer
            }
        }
        _ => ListenTimer::start(&track_id, now, progress),
    };
    let qualifies =
        !timer.recorded && timer.listened_ms >= u64::from(threshold_ms(state.playback.duration_ms));
    state.playback.listen = Some(ListenTimer {
        recorded: timer.recorded || qualifies,
        ..timer
    });
    if qualifies && let Some(track) = playing_track(state) {
        record(
            state,
            PlayRecord {
                track,
                played_at: now_stamp(),
                context: state.playback.playing_context.clone(),
            },
        );
    }
}

/// The playing track as a [`Track`], for history records and drags out of the playback bar.
pub fn playing_track(state: &AppState) -> Option<Track> {
    let playback = &state.playback;
    Some(Track {
        id: playback.playing_track_id.clone()?,
        source: playback.playing_track_source.unwrap_or_default(),
        local_path: playback.playing_track_local_path.clone(),
        name: playback.playing_track_title.clone(),
        artist: playback.playing_track_artist.clone(),
        duration_ms: playback.duration_ms,
        image_url: playback.playing_track_image_url.clone(),
        album_id: playback.playing_track_album_id.clone(),
        artist_id: playback.playing_track_artist_id.clone(),
        ..Default::default()
    })
}

pub fn record(state: &mut AppState, record: PlayRecord) {
    state.data.play_history.insert(0, record);
    state.data.play_history.truncate(CAP);
    let _ = log()
        .get_or_insert_with(|| HistoryLog::open(path(), legacy_path()).0)
        .record(&state.data.play_history);
    rebuild_recent(state);
}

pub fn clear(state: &mut AppState) {
    state.data.play_history.clear();
    log()
        .get_or_insert_with(|| HistoryLog {
            path: path(),
            legacy: legacy_path(),
            state: LogState::Lines(0),
        })
        .clear();
    rebuild_recent(state);
}

/// Spotify's recently-played feed as records; the parser keeps each play's time in `added_at`.
pub fn spotify_records(tracks: &[Track]) -> Vec<PlayRecord> {
    tracks
        .iter()
        .filter_map(|track| {
            let played_at = track.added_at.clone()?;
            Some(PlayRecord {
                track: Track {
                    added_at: None,
                    ..track.clone()
                },
                played_at,
                context: None,
            })
        })
        .collect()
}

fn stamp(record: &PlayRecord) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(&record.played_at)
        .ok()
        .map(|date| date.with_timezone(&Utc))
}

/// Both lists by time, newest first; a play both sides report within a minute appears once.
pub fn merged(local: &[PlayRecord], spotify: &[PlayRecord]) -> Vec<PlayRecord> {
    let mut all: Vec<(DateTime<Utc>, &PlayRecord)> = local
        .iter()
        .chain(spotify)
        .filter_map(|record| Some((stamp(record)?, record)))
        .collect();
    all.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let mut out: Vec<(DateTime<Utc>, PlayRecord)> = Vec::with_capacity(all.len());
    for (at, record) in all {
        let duplicate = out
            .iter()
            .rev()
            .take_while(|(seen_at, _)| (*seen_at - at).num_seconds() <= SAME_PLAY_WINDOW_SECS)
            .any(|(_, seen)| seen.track.id == record.track.id);
        if duplicate {
            continue;
        }
        out.push((at, record.clone()));
    }
    out.into_iter().map(|(_, record)| record).collect()
}

pub fn rebuild_recent(state: &mut AppState) {
    let spotify = spotify_records(&state.data.recently_played);
    state.data.recent_plays = merged(&state.data.play_history, &spotify);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn track(id: &str) -> Track {
        Track {
            duration_ms: 200_000,
            ..crate::fixtures::track_by(id, "artist")
        }
    }

    fn record_at(id: &str, played_at: &str) -> PlayRecord {
        PlayRecord {
            track: track(id),
            played_at: played_at.to_string(),
            context: None,
        }
    }

    fn playing(id: &str, duration_ms: u32) -> AppState {
        let mut state = AppState::new();
        state.playback.playing_track_id = Some(id.to_string());
        state.playback.playing_track_title = id.to_string();
        state.playback.duration_ms = duration_ms;
        state.playback.is_playing = true;
        state
    }

    fn observe_for(state: &mut AppState, start: Instant, ticks: u32) -> Instant {
        let mut now = start;
        for _ in 0..ticks {
            now += Duration::from_millis(100);
            state.playback.progress_ms += 100;
            observe(state, now);
        }
        now
    }

    #[test]
    fn playing_track_mirrors_the_playback_fields() {
        assert!(playing_track(&AppState::new()).is_none());
        let mut state = playing("a", 200_000);
        state.playback.playing_track_artist = "artist".to_string();
        state.playback.playing_track_image_url = Some("img".to_string());
        let track = playing_track(&state).unwrap();
        assert_eq!(
            (
                track.id.as_str(),
                track.name.as_str(),
                track.artist.as_str(),
                track.duration_ms,
                track.image_url.as_deref(),
            ),
            ("a", "a", "artist", 200_000, Some("img"))
        );
    }

    #[test]
    fn a_play_is_recorded_after_thirty_seconds_of_listening() {
        let mut state = playing("a", 200_000);
        let start = Instant::now();
        observe(&mut state, start);
        let now = observe_for(&mut state, start, 299);
        assert!(state.data.play_history.is_empty());
        observe_for(&mut state, now, 1);
        assert_eq!(state.data.play_history.len(), 1);
        assert_eq!(state.data.play_history[0].track.id, "a");
        assert_eq!(state.data.recent_plays.len(), 1);
        observe_for(&mut state, now, 100);
        assert_eq!(state.data.play_history.len(), 1);
    }

    #[test]
    fn short_tracks_count_at_half_their_length() {
        assert_eq!(threshold_ms(40_000), 20_000);
        assert_eq!(threshold_ms(0), LISTEN_MS);
        assert_eq!(threshold_ms(600_000), LISTEN_MS);
    }

    #[test]
    fn paused_time_and_stalled_feeds_do_not_count() {
        let mut state = playing("a", 200_000);
        let start = Instant::now();
        observe(&mut state, start);
        state.playback.is_playing = false;
        observe(&mut state, start + Duration::from_secs(120));
        state.playback.is_playing = true;
        observe(&mut state, start + Duration::from_secs(121));
        observe(&mut state, start + Duration::from_secs(600));
        assert!(state.data.play_history.is_empty());
        assert_eq!(state.playback.listen.as_ref().unwrap().listened_ms, 2_000);
    }

    #[test]
    fn a_track_starting_over_after_its_play_is_a_new_play() {
        let mut state = playing("a", 200_000);
        let start = Instant::now();
        observe(&mut state, start);
        let now = observe_for(&mut state, start, 300);
        assert_eq!(state.data.play_history.len(), 1);
        state.playback.progress_ms = 199_000;
        let now = observe_for(&mut state, now, 1);
        state.playback.progress_ms = 0;
        let now = observe_for(&mut state, now, 1);
        assert!(!state.playback.listen.as_ref().unwrap().recorded);
        observe_for(&mut state, now, 300);
        assert_eq!(state.data.play_history.len(), 2);
    }

    #[test]
    fn seeking_back_within_a_play_is_not_a_replay() {
        let mut state = playing("a", 200_000);
        let start = Instant::now();
        observe(&mut state, start);
        let now = observe_for(&mut state, start, 300);
        state.playback.progress_ms = 20_000;
        observe_for(&mut state, now, 1);
        assert!(state.playback.listen.as_ref().unwrap().recorded);
    }

    #[test]
    fn merged_orders_by_time_and_keeps_a_shared_play_once() {
        let local = vec![
            record_at("a", "2026-09-16T10:00:00.000Z"),
            record_at("b", "2026-09-16T09:00:00.000Z"),
        ];
        let spotify = vec![
            record_at("c", "2026-09-16T09:30:00Z"),
            record_at("a", "2026-09-16T10:00:20Z"),
            record_at("a", "2026-09-15T10:00:00Z"),
        ];
        let ids: Vec<_> = merged(&local, &spotify)
            .iter()
            .map(|record| record.track.id.clone())
            .collect();
        assert_eq!(ids, vec!["a", "c", "b", "a"]);
    }

    #[test]
    fn spotify_records_take_their_time_from_added_at_and_skip_undated_rows() {
        let mut dated = track("a");
        dated.added_at = Some("2026-09-16T10:00:00Z".to_string());
        let records = spotify_records(&[dated, track("b")]);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].played_at, "2026-09-16T10:00:00Z");
        assert!(records[0].track.added_at.is_none());
    }

    struct Files {
        dir: crate::config::test_files::TempDir,
    }

    impl Files {
        fn new(name: &str) -> Self {
            Self {
                dir: crate::config::test_files::TempDir::new(name),
            }
        }

        fn log(&self) -> PathBuf {
            self.dir.0.join("history.jsonl")
        }

        fn legacy(&self) -> PathBuf {
            self.dir.0.join("history.json")
        }

        fn open(&self) -> (HistoryLog, Vec<PlayRecord>) {
            HistoryLog::open(self.log(), self.legacy())
        }

        fn log_lines(&self) -> Vec<String> {
            std::fs::read_to_string(self.log())
                .unwrap()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    /// Plays recorded the way [`record`] does: newest first in memory, capped.
    fn play(log: &mut HistoryLog, history: &mut Vec<PlayRecord>, record: PlayRecord) {
        history.insert(0, record);
        history.truncate(CAP);
        log.record(history).unwrap();
    }

    fn numbered(n: usize) -> PlayRecord {
        record_at(
            &format!("t{n}"),
            &format!("2026-09-16T10:00:{:02}.000Z", n % 60),
        )
    }

    fn ids(records: &[PlayRecord]) -> Vec<String> {
        records
            .iter()
            .map(|record| record.track.id.clone())
            .collect()
    }

    #[test]
    fn a_missing_history_is_empty_and_the_first_play_starts_the_log() {
        let files = Files::new("history-missing");
        let (mut log, mut history) = files.open();
        assert!(history.is_empty());
        assert!(!files.log().exists());
        play(&mut log, &mut history, numbered(1));
        assert_eq!(files.log_lines().len(), 1);
        assert_eq!(files.open().1, history);
    }

    #[test]
    fn plays_are_appended_and_reload_newest_first_like_the_list_in_memory() {
        let files = Files::new("history-append");
        let (mut log, mut history) = files.open();
        for n in 0..CAP + 10 {
            play(&mut log, &mut history, numbered(n));
        }
        assert_eq!(files.log_lines().len(), CAP + 10);
        let (_, reloaded) = files.open();
        assert_eq!(reloaded.len(), CAP);
        assert_eq!(reloaded, history);
        assert_eq!(reloaded[0].track.id, format!("t{}", CAP + 9));
    }

    #[test]
    fn a_repeat_of_the_same_track_keeps_a_row_per_play() {
        let files = Files::new("history-repeat");
        let (mut log, mut history) = files.open();
        let first = record_at("a", "2026-09-16T10:00:00.000Z");
        let again = record_at("a", "2026-09-16T10:03:20.000Z");
        play(&mut log, &mut history, first.clone());
        play(&mut log, &mut history, again.clone());
        assert_eq!(files.open().1, vec![again, first]);
    }

    #[test]
    fn the_log_is_compacted_to_the_newest_plays_instead_of_growing_past_the_threshold() {
        let files = Files::new("history-compact");
        let (mut log, mut history) = files.open();
        for n in 0..COMPACT_AT {
            play(&mut log, &mut history, numbered(n));
        }
        assert_eq!(files.log_lines().len(), COMPACT_AT);
        play(&mut log, &mut history, numbered(COMPACT_AT));
        assert_eq!(files.log_lines().len(), CAP);
        assert_eq!(files.open().1, history);
        play(&mut log, &mut history, numbered(COMPACT_AT + 1));
        assert_eq!(files.log_lines().len(), CAP + 1);
        assert!(crate::config::test_files::stray_temporaries(&files.dir.0).is_empty());
    }

    #[test]
    fn a_line_cut_short_is_skipped_and_the_next_play_rewrites_the_log() {
        let files = Files::new("history-truncated");
        let (mut log, mut history) = files.open();
        for n in 0..3 {
            play(&mut log, &mut history, numbered(n));
        }
        let mut bytes = std::fs::read(files.log()).unwrap();
        let line = serde_json::to_vec(&numbered(3)).unwrap();
        bytes.extend_from_slice(&line[..line.len() / 2]);
        std::fs::write(files.log(), bytes).unwrap();

        let (mut log, mut reloaded) = files.open();
        assert_eq!(reloaded, history);
        play(&mut log, &mut reloaded, numbered(4));
        assert_eq!(files.log_lines().len(), 4);
        assert_eq!(ids(&files.open().1), ["t4", "t2", "t1", "t0"]);
    }

    #[test]
    fn a_malformed_line_anywhere_loses_only_itself() {
        let files = Files::new("history-malformed");
        let line = |n| serde_json::to_string(&numbered(n)).unwrap();
        let text = format!(
            "{}\nnot json\n\n{}\n{{\"track\":1}}\n{}\n",
            line(0),
            line(1),
            line(2)
        );
        std::fs::write(files.log(), text).unwrap();
        let (mut log, mut history) = files.open();
        assert_eq!(ids(&history), ["t2", "t1", "t0"]);
        play(&mut log, &mut history, numbered(3));
        assert_eq!(ids(&files.open().1), ["t3", "t2", "t1", "t0"]);
    }

    fn write_legacy(files: &Files, records: &[PlayRecord]) -> Vec<u8> {
        let bytes = serde_json::to_vec(records).unwrap();
        std::fs::write(files.legacy(), &bytes).unwrap();
        bytes
    }

    #[test]
    fn a_full_history_json_from_an_older_build_is_converted_whole() {
        let files = Files::new("history-migrate");
        let legacy: Vec<PlayRecord> = (0..CAP).rev().map(numbered).collect();
        let legacy_bytes = write_legacy(&files, &legacy);

        let (mut log, mut history) = files.open();
        assert_eq!(history, legacy);
        assert_eq!(files.log_lines().len(), CAP);
        assert_eq!(std::fs::read(files.legacy()).unwrap(), legacy_bytes);
        assert_eq!(files.open().1, legacy);

        play(&mut log, &mut history, numbered(CAP));
        let (_, reloaded) = files.open();
        assert_eq!(reloaded, history);
        assert_eq!(reloaded[0].track.id, format!("t{CAP}"));
        assert_eq!(reloaded[CAP - 1].track.id, "t1");
    }

    #[test]
    fn an_empty_history_json_converts_to_an_empty_log() {
        let files = Files::new("history-migrate-empty");
        write_legacy(&files, &[]);
        let (_, history) = files.open();
        assert!(history.is_empty());
        assert_eq!(std::fs::read(files.log()).unwrap(), b"");
        assert!(files.legacy().exists());
    }

    #[test]
    fn an_interrupted_conversion_keeps_the_old_file_and_is_finished_later() {
        let files = Files::new("history-migrate-interrupted");
        let legacy: Vec<PlayRecord> = (0..3).rev().map(numbered).collect();
        let legacy_bytes = write_legacy(&files, &legacy);
        let blocked = crate::config::temporary_path(&files.log());
        std::fs::create_dir(&blocked).unwrap();
        let (mut log, mut history) = files.open();
        assert_eq!(history, legacy);
        assert!(!files.log().exists());
        assert_eq!(std::fs::read(files.legacy()).unwrap(), legacy_bytes);
        std::fs::remove_dir(&blocked).unwrap();

        play(&mut log, &mut history, numbered(3));
        assert_eq!(ids(&files.open().1), ["t3", "t2", "t1", "t0"]);

        let files = Files::new("history-migrate-crashed");
        write_legacy(&files, &legacy);
        std::fs::write(crate::config::temporary_path(&files.log()), b"[{\"half").unwrap();
        assert_eq!(files.open().1, legacy);
        assert_eq!(files.log_lines().len(), 3);
        assert!(crate::config::test_files::stray_temporaries(&files.dir.0).is_empty());
    }

    #[test]
    fn once_converted_the_log_wins_over_an_old_file_an_older_build_kept_writing() {
        let files = Files::new("history-both");
        write_legacy(&files, &[numbered(0)]);
        let (mut log, mut history) = files.open();
        play(&mut log, &mut history, numbered(1));
        write_legacy(&files, &[numbered(9), numbered(0)]);
        assert_eq!(ids(&files.open().1), ["t1", "t0"]);
    }

    #[test]
    fn clearing_removes_the_old_file_too_so_nothing_comes_back() {
        let files = Files::new("history-clear");
        write_legacy(&files, &[numbered(0)]);
        let (mut log, mut history) = files.open();
        play(&mut log, &mut history, numbered(1));
        log.clear();
        assert!(!files.log().exists());
        assert!(!files.legacy().exists());
        let (mut log, mut history) = files.open();
        assert!(history.is_empty());
        play(&mut log, &mut history, numbered(2));
        assert_eq!(ids(&files.open().1), ["t2"]);
    }
}
