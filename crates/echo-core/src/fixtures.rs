//! Model values for tests. Each builder fills in what tests leave alone; tests that assert on
//! another field set it with struct update syntax.

use crate::models::{Album, Artist, Playlist, Track, TrackSource};

/// A one-second Spotify track named after its id, with no artist.
pub fn track(id: &str) -> Track {
    track_by(id, "")
}

pub fn track_by(id: &str, artist: &str) -> Track {
    Track {
        id: id.to_string(),
        name: id.to_string(),
        artist: artist.to_string(),
        duration_ms: 1000,
        ..Default::default()
    }
}

pub fn local_track(id: &str, path: &str) -> Track {
    Track {
        source: TrackSource::Local,
        local_path: Some(path.into()),
        ..track_by(id, "Artist")
    }
}

/// A playlist named after its id.
pub fn playlist(id: &str, owner_id: &str) -> Playlist {
    Playlist {
        id: id.to_string(),
        name: id.to_string(),
        owner_id: owner_id.to_string(),
        ..Default::default()
    }
}

/// A 2024 album by "Artist".
pub fn album(id: &str, name: &str) -> Album {
    Album {
        id: id.to_string(),
        name: name.to_string(),
        artists: "Artist".to_string(),
        release_year: "2024".to_string(),
        ..Default::default()
    }
}

pub fn artist(id: &str, name: &str) -> Artist {
    Artist {
        id: id.to_string(),
        name: name.to_string(),
        image_url: None,
    }
}
