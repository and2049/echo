use super::SpotifyWorker;
use crate::models::Track;

/// Keeps only tracks actually credited to the artist: a name search also surfaces
/// covers, tributes and same-named artists.
fn filter_tracks_by_artist(tracks: Vec<Track>, artist_id: &str) -> Vec<Track> {
    tracks
        .into_iter()
        .filter(|track| {
            track
                .artists
                .iter()
                .any(|artist| artist.id.as_deref() == Some(artist_id))
        })
        .collect()
}

impl SpotifyWorker {
    pub async fn search_catalog(
        &self,
        query: &str,
    ) -> anyhow::Result<crate::models::SearchResults> {
        use rspotify::model::{Id, SearchType};
        use rspotify::prelude::BaseClient;

        let mut results = crate::models::SearchResults::default();
        let mut url = reqwest::Url::parse("https://api.spotify.com/v1/search")?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("type", "playlist")
            .append_pair("limit", "10");
        // Dev-mode Spotify rejects limit > 10 with a 400 and defaults to 5 when omitted.
        let search = |kind| self.client.search(query, kind, None, None, Some(10), None);
        let (tracks, albums, artists, playlists) = tokio::join!(
            search(SearchType::Track),
            search(SearchType::Album),
            search(SearchType::Artist),
            super::client::third_party_json(&self.client, url.as_str()),
        );

        if let Ok(rspotify::model::SearchResult::Tracks(page)) = tracks {
            results.tracks = page
                .items
                .into_iter()
                .filter_map(|t| {
                    let id = t.id?.id().to_string();
                    let name = t.name;
                    let artist_id = t
                        .artists
                        .first()
                        .and_then(|a| a.id.as_ref())
                        .map(|id| id.id().to_string());
                    let artist = super::parse::simplified_artist_names(&t.artists);
                    let album = t.album.name;
                    let duration_ms = t.duration.num_milliseconds() as u32;
                    let image_url = t.album.images.first().map(|i| i.url.clone());
                    let album_id = t.album.id.map(|id| id.id().to_string());
                    Some(crate::models::SearchTrack {
                        explicit: t.explicit,
                        id,
                        source: crate::models::TrackSource::Spotify,
                        local_path: None,
                        name,
                        artist,
                        album,
                        duration_ms,
                        image_url,
                        album_id,
                        artist_id,
                    })
                })
                .collect();
        }

        if let Ok(rspotify::model::SearchResult::Albums(page)) = albums {
            results.albums = page
                .items
                .into_iter()
                .filter_map(|a| {
                    let id = a.id?.id().to_string();
                    let name = a.name;
                    let artist = super::parse::simplified_artist_names(&a.artists);
                    let image_url = a.images.first().map(|i| i.url.clone());
                    Some(crate::models::SearchAlbum {
                        id,
                        name,
                        artist,
                        image_url,
                    })
                })
                .collect();
        }

        if let Ok(rspotify::model::SearchResult::Artists(page)) = artists {
            results.artists = page
                .items
                .into_iter()
                .map(super::parse::artist_from_full)
                .collect();
        }

        match playlists {
            Ok(page) => {
                results.playlists = page
                    .pointer("/playlists/items")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(super::parse::playlist)
                    .collect()
            }
            Err(error) if super::rate_limit::is_probable_rate_limit(&error) => return Err(error),
            Err(_) => {}
        }

        Ok(results)
    }

    /// Approximates an artist's top tracks with a track search: results come back
    /// roughly popularity-ordered, and the dev-mode API no longer offers the real
    /// `/artists/{id}/top-tracks` endpoint.
    pub async fn search_artist_top_tracks(
        &self,
        artist_id: &str,
        artist_name: &str,
    ) -> anyhow::Result<Vec<Track>> {
        use rspotify::model::SearchType;
        use rspotify::prelude::BaseClient;

        let query = format!("artist:\"{artist_name}\"");
        let result = self
            .client
            .search(&query, SearchType::Track, None, None, Some(10), None)
            .await?;
        let rspotify::model::SearchResult::Tracks(page) = result else {
            anyhow::bail!("Unexpected search result shape for artist top tracks");
        };
        let tracks = page
            .items
            .into_iter()
            .filter_map(super::parse::track_from_full)
            .collect();
        Ok(filter_tracks_by_artist(tracks, artist_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TrackArtist;

    fn track_credited_to(ids: &[Option<&str>]) -> Track {
        Track {
            artists: ids
                .iter()
                .map(|id| TrackArtist {
                    id: id.map(str::to_string),
                    name: "A".to_string(),
                })
                .collect(),
            ..crate::worker::test_support::track("track")
        }
    }

    #[test]
    fn artist_filter_keeps_only_credited_tracks() {
        let tracks = vec![
            track_credited_to(&[Some("wanted")]),
            track_credited_to(&[Some("other"), Some("wanted")]),
            track_credited_to(&[Some("other")]),
            track_credited_to(&[None]),
            track_credited_to(&[]),
        ];

        let filtered = filter_tracks_by_artist(tracks, "wanted");

        assert_eq!(filtered.len(), 2);
    }
}
