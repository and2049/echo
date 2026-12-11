//! Spotify's own transcription of a track, read over the playback session from the private
//! `color-lyrics` endpoint its clients use. The Web API has no lyrics.

use crate::models::{LyricLine, Lyrics, LyricsRequest};
use anyhow::{Context, Result, anyhow, bail};
use librespot_core::{Session, SpotifyId, error::ErrorKind};
use std::{path::Path, time::Duration};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

/// `Ok(None)` when Spotify has no lyrics for the track or the id is not a Spotify track's;
/// an error when it could not be asked, which says nothing about whether lyrics exist.
pub(super) async fn fetch(
    session: Option<&Session>,
    cache_dir: &Path,
    request: &LyricsRequest,
) -> Result<Option<Lyrics>> {
    let Some(track) = track_id(&request.track_id) else {
        return Ok(None);
    };
    let path = cache_dir.join(format!("spotify-{}.json", track.to_base62()));
    super::cache::through(&path, ask(session, &track, request)).await
}

async fn ask(
    session: Option<&Session>,
    track: &SpotifyId,
    request: &LyricsRequest,
) -> Result<Option<Lyrics>> {
    let Some(session) = session.filter(|session| !session.is_invalid()) else {
        bail!("no playback session");
    };
    let endpoint = endpoint(track, cover_id(request.image_url.as_deref()));
    let answer = tokio::time::timeout(
        REQUEST_TIMEOUT,
        session
            .spclient()
            .request_as_json(&reqwest::Method::GET, &endpoint, None, None),
    )
    .await
    .context("Spotify did not answer in time")?;
    let bytes = match answer {
        Ok(bytes) => bytes,
        Err(err) if err.kind == ErrorKind::NotFound => {
            super::log(&format!("spotify track={} none", request.track_id));
            return Ok(None);
        }
        Err(err) => return Err(anyhow!("{err}")),
    };
    let json: serde_json::Value =
        serde_json::from_slice(&bytes).context("Spotify's answer was not JSON")?;
    let lyrics = parse(&json);
    super::log(&format!(
        "spotify track={} lines={} kind={:?}",
        request.track_id,
        lyrics.as_ref().map_or(0, |lyrics| lyrics.lines.len()),
        lyrics.as_ref().map(|lyrics| lyrics.kind),
    ));
    Ok(lyrics)
}

fn track_id(id: &str) -> Option<SpotifyId> {
    SpotifyId::from_base62(id.strip_prefix("spotify:track:").unwrap_or(id)).ok()
}

/// The album cover's file id, which is the last segment of its image URL.
fn cover_id(image_url: Option<&str>) -> Option<&str> {
    let id = image_url?.rsplit('/').next()?;
    (id.len() == 40 && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(id)
}

/// The request Spotify's own client makes, which names the album cover (the answer carries
/// colors derived from it). The cover-less form is for a track whose cover is unknown.
fn endpoint(track: &SpotifyId, cover: Option<&str>) -> String {
    let track = track.to_base62();
    let query = "format=json&vocalRemoval=false&market=from_token";
    match cover {
        Some(cover) => {
            format!("/color-lyrics/v2/track/{track}/image/spotify:image:{cover}?{query}")
        }
        None => format!("/color-lyrics/v2/track/{track}?{query}"),
    }
}

/// Reads a `color-lyrics` answer. The lyrics count as synced only when Spotify says so and
/// every line kept has a start time.
fn parse(json: &serde_json::Value) -> Option<Lyrics> {
    let lyrics = json.get("lyrics")?;
    let line_synced = lyrics.get("syncType").and_then(|kind| kind.as_str()) == Some("LINE_SYNCED");
    let lines: Vec<(Option<u32>, &str)> = lyrics
        .get("lines")?
        .as_array()?
        .iter()
        .filter_map(|line| {
            let text = line.get("words")?.as_str()?.trim();
            let start_ms = line.get("startTimeMs").and_then(|start| {
                start
                    .as_str()
                    .and_then(|text| text.parse().ok())
                    .or_else(|| start.as_u64().and_then(|ms| u32::try_from(ms).ok()))
            });
            Some((start_ms, text))
        })
        .collect();
    let has_words = |text: &str| !text.is_empty() && text != "\u{266a}";
    if !lines.iter().any(|(_, text)| has_words(text)) {
        return None;
    }
    if line_synced && lines.iter().all(|(start_ms, _)| start_ms.is_some()) {
        // A `♪` line marks an instrumental stretch; kept as a blank line so the line before
        // it stops being the current one.
        return Some(Lyrics::synced(
            lines
                .into_iter()
                .filter_map(|(start_ms, text)| {
                    Some(LyricLine {
                        start_ms: start_ms?,
                        text: if has_words(text) {
                            text.to_string()
                        } else {
                            String::new()
                        },
                    })
                })
                .collect(),
        ));
    }
    Some(Lyrics::unsynced(
        lines
            .into_iter()
            .map(|(_, text)| text)
            .filter(|text| *text != "\u{266a}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LyricKind;
    use serde_json::json;

    const TRACK: &str = "4uLU6hMCjMI75M1A2tKUQC";

    #[test]
    fn the_request_names_the_album_cover_when_it_is_known() {
        let track = track_id(TRACK).unwrap();
        let cover = "ab67616d0000b273255e131abc1410833be95673";
        let url = format!("https://i.scdn.co/image/{cover}");
        assert_eq!(
            endpoint(&track, cover_id(Some(&url))),
            format!(
                "/color-lyrics/v2/track/{TRACK}/image/spotify:image:{cover}\
                 ?format=json&vocalRemoval=false&market=from_token"
            )
        );
        for unknown in [None, Some("https://example.com/cover.jpg"), Some("")] {
            assert_eq!(
                endpoint(&track, cover_id(unknown)),
                format!(
                    "/color-lyrics/v2/track/{TRACK}?format=json&vocalRemoval=false&market=from_token"
                )
            );
        }
    }

    #[test]
    fn track_ids_are_read_bare_or_as_uris_and_nothing_else() {
        assert!(track_id(TRACK).is_some());
        assert!(track_id(&format!("spotify:track:{TRACK}")).is_some());
        assert!(track_id("local:/music/song.mp3").is_none());
        assert!(track_id("").is_none());
    }

    fn request(track_id: &str) -> LyricsRequest {
        LyricsRequest {
            track_id: track_id.to_string(),
            source: crate::models::TrackSource::Spotify,
            local_path: None,
            title: String::new(),
            artist: String::new(),
            duration_ms: 0,
            image_url: None,
        }
    }

    #[tokio::test]
    async fn without_a_session_only_lyrics_found_earlier_are_answered() {
        let dir = crate::worker::test_support::TempDir::new("spotify-offline");
        let other = request("local:/music/song.mp3");
        assert_eq!(fetch(None, &dir.0, &other).await.unwrap(), None);

        assert!(fetch(None, &dir.0, &request(TRACK)).await.is_err());
        assert!(!dir.0.exists(), "a failure must not be stored as none");

        let found = Some(Lyrics::unsynced("words".lines()));
        super::super::cache::write(&dir.0.join(format!("spotify-{TRACK}.json")), &found);
        let uri = request(&format!("spotify:track:{TRACK}"));
        assert_eq!(fetch(None, &dir.0, &uri).await.unwrap(), found);
    }

    #[test]
    fn line_synced_lyrics_keep_their_times_as_text_or_number() {
        let lyrics = parse(&json!({"lyrics": {"syncType": "LINE_SYNCED", "lines": [
            {"startTimeMs": "1200", "words": " First "},
            {"startTimeMs": 3400, "words": "\u{266a}"},
            {"startTimeMs": "5600", "words": "Second"},
        ]}}))
        .unwrap();
        assert_eq!(lyrics.kind, LyricKind::Synced);
        let lines: Vec<(u32, &str)> = lyrics
            .lines
            .iter()
            .map(|line| (line.start_ms, line.text.as_str()))
            .collect();
        assert_eq!(lines, [(1200, "First"), (3400, ""), (5600, "Second")]);
    }

    #[test]
    fn lyrics_without_usable_timing_are_unsynced() {
        let untimed = parse(&json!({"lyrics": {"syncType": "UNSYNCED", "lines": [
            {"startTimeMs": "0", "words": "First"},
            {"startTimeMs": "0", "words": ""},
            {"startTimeMs": "0", "words": "\u{266a}"},
            {"startTimeMs": "0", "words": "Second"},
        ]}}))
        .unwrap();
        assert_eq!(untimed.kind, LyricKind::Unsynced);
        let texts: Vec<&str> = untimed
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(texts, ["First", "", "Second"]);

        let broken = parse(&json!({"lyrics": {"syncType": "LINE_SYNCED", "lines": [
            {"startTimeMs": "1200", "words": "First"},
            {"words": "Second"},
        ]}}))
        .unwrap();
        assert_eq!(broken.kind, LyricKind::Unsynced);
        assert_eq!(broken.lines.len(), 2);
    }

    #[test]
    fn answers_without_words_are_no_lyrics() {
        for answer in [
            json!({}),
            json!({"message": "not found"}),
            json!({"lyrics": {"syncType": "LINE_SYNCED"}}),
            json!({"lyrics": {"syncType": "LINE_SYNCED", "lines": []}}),
            json!({"lyrics": {"syncType": "LINE_SYNCED", "lines": [
                {"startTimeMs": "0", "words": "\u{266a}"},
                {"startTimeMs": "9", "words": ""},
            ]}}),
        ] {
            assert_eq!(parse(&answer), None, "{answer}");
        }
    }
}
