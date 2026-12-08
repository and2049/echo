//! Lyrics for the playing track. A Spotify track's come from Spotify when the playback
//! session can ask for them, a local file's from the file itself, and LRCLIB's stand in for
//! whatever those lack.

mod cache;
mod local;
mod lrclib;
mod spotify;

use crate::models::{LyricLine, Lyrics, LyricsRequest, TrackSource};
use librespot_core::Session;

pub async fn fetch(session: Option<Session>, request: &LyricsRequest) -> Option<Lyrics> {
    let cache_dir = cache::dir();
    let own = match request.source {
        TrackSource::Spotify => spotify::fetch(session.as_ref(), &cache_dir, request)
            .await
            .unwrap_or_else(|err| {
                log(&format!(
                    "spotify track={} failed: {err:#}",
                    request.track_id
                ));
                None
            }),
        TrackSource::Local => match request.local_path.clone() {
            Some(path) => tokio::task::spawn_blocking(move || local::lyrics(&path))
                .await
                .ok()
                .flatten(),
            None => None,
        },
    };
    if is_synced(&own) {
        return own;
    }
    let lrclib = lrclib::fetch(&cache_dir, request)
        .await
        .unwrap_or_else(|err| {
            log(&format!(
                "lrclib track={} failed: {err:#}",
                request.track_id
            ));
            None
        });
    prefer(own, lrclib)
}

fn is_synced(lyrics: &Option<Lyrics>) -> bool {
    lyrics.as_ref().is_some_and(Lyrics::is_synced)
}

/// The track's own words, Spotify's or its file's, follow the recording exactly, so they win,
/// except that the views are built around timing: LRCLIB's synced lyrics beat untimed ones.
fn prefer(own: Option<Lyrics>, lrclib: Option<Lyrics>) -> Option<Lyrics> {
    if own.is_none() || (!is_synced(&own) && is_synced(&lrclib)) {
        lrclib
    } else {
        own
    }
}

/// Lyrics from a text: synced when its lines carry LRC stamps, plain lines otherwise. `None`
/// for a text without words.
fn from_text(text: &str) -> Option<Lyrics> {
    if text.trim().is_empty() {
        return None;
    }
    let timed = parse_lrc(text);
    if !timed.is_empty() {
        return Some(Lyrics::synced(timed));
    }
    Some(Lyrics::unsynced(text.trim().lines()))
}

/// Parses `[mm:ss.xx]` lines. A line may open with several stamps when the same words repeat;
/// tags such as `[ar:...]` carry no time and are skipped, as are lines without a stamp.
fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim_start();
        let mut starts = Vec::new();
        while let Some((start_ms, len)) = leading_stamp(rest) {
            starts.push(start_ms);
            rest = &rest[len..];
        }
        let text = rest.trim();
        lines.extend(starts.into_iter().map(|start_ms| LyricLine {
            start_ms,
            text: text.to_string(),
        }));
    }
    lines
}

/// A timestamp at the head of `text`: its milliseconds and its length in bytes.
fn leading_stamp(text: &str) -> Option<(u32, usize)> {
    let inner = text.strip_prefix('[')?;
    let close = inner.find(']')?;
    let stamp = &inner[..close];
    let (minutes, seconds) = stamp.split_once(':')?;
    let (seconds, fraction) = match seconds.find(['.', ':']) {
        Some(dot) => (&seconds[..dot], Some(&seconds[dot + 1..])),
        None => (seconds, None),
    };
    let minutes: u32 = minutes.parse().ok()?;
    let seconds: u32 = seconds.parse().ok()?;
    let fraction_ms = match fraction {
        Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            let shown = &digits[..digits.len().min(3)];
            shown.parse::<u32>().ok()? * 10u32.pow(3 - shown.len() as u32)
        }
        Some(_) => return None,
        None => 0,
    };
    let start_ms = minutes
        .checked_mul(60_000)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(fraction_ms)?;
    Some((start_ms, close + 2))
}

/// Outcomes only: which source, which track, how many lines. Never the words.
fn log(message: &str) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(crate::config::debug_log_path("echo-debug-lyrics.log"))
    {
        let _ = writeln!(file, "{} {message}", chrono::Utc::now().to_rfc3339());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LyricLine;

    fn synced(text: &str) -> Option<Lyrics> {
        Some(Lyrics::synced(vec![LyricLine {
            start_ms: 1_000,
            text: text.to_string(),
        }]))
    }

    fn unsynced(text: &str) -> Option<Lyrics> {
        Some(Lyrics::unsynced(text.lines()))
    }

    fn text(lyrics: Option<Lyrics>) -> Option<String> {
        lyrics.map(|lyrics| lyrics.lines[0].text.clone())
    }

    #[test]
    fn lrc_lines_parse_sort_and_repeat() {
        let lyrics = from_text(
            "[ar:Someone]\n[00:12.50]First\n[00:05]Early\n[01:00.1][02:00.123] Twice \n\nNo stamp\n",
        )
        .unwrap();
        assert!(lyrics.is_synced());
        let lines: Vec<(u32, &str)> = lyrics
            .lines
            .iter()
            .map(|line| (line.start_ms, line.text.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                (5_000, "Early"),
                (12_500, "First"),
                (60_100, "Twice"),
                (120_123, "Twice")
            ]
        );
    }

    #[test]
    fn stamps_that_are_not_times_are_not_read_as_times() {
        assert_eq!(leading_stamp("[00:01.5]x"), Some((1_500, 9)));
        assert_eq!(leading_stamp("[00:01.1234]x"), Some((1_123, 12)));
        assert_eq!(leading_stamp("[00:01:50]x"), Some((1_500, 10)));
        for not_a_time in [
            "[ar:Someone]",
            "[00:01.x]",
            "[00:01.]",
            "[00:01",
            "00:01]",
            "",
        ] {
            assert_eq!(leading_stamp(not_a_time), None, "{not_a_time}");
        }
        assert_eq!(leading_stamp("[99999999:00]"), None, "overflow");
    }

    #[test]
    fn text_without_stamps_is_untimed_and_text_without_words_is_nothing() {
        let plain = from_text("\nFirst\n\nSecond  \n").unwrap();
        assert!(!plain.is_synced());
        let texts: Vec<&str> = plain.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["First", "", "Second"]);
        assert_eq!(from_text(" \n "), None);
    }

    #[test]
    fn the_tracks_own_lyrics_win_unless_only_lrclib_has_timing() {
        let pick = |spotify, lrclib| text(prefer(spotify, lrclib));
        assert_eq!(pick(synced("s"), synced("l")).as_deref(), Some("s"));
        assert_eq!(pick(unsynced("s"), unsynced("l")).as_deref(), Some("s"));
        assert_eq!(pick(unsynced("s"), None).as_deref(), Some("s"));
        assert_eq!(pick(unsynced("s"), synced("l")).as_deref(), Some("l"));
        assert_eq!(pick(None, unsynced("l")).as_deref(), Some("l"));
        assert_eq!(pick(None, None), None);
    }
}
