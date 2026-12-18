use crate::i18n::{Key, keys};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum TrackSource {
    #[default]
    Spotify,
    Local,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlaybackTarget {
    SpotifyContext {
        context_id: String,
        is_album: bool,
    },
    /// Like [`PlaybackTarget::SpotifyContext`], but the track may not be part of the context
    /// (a manually queued item): the worker falls back to a standalone play when the context
    /// play is rejected, instead of surfacing an error.
    SpotifyContextJump {
        context_id: String,
        is_album: bool,
    },
    SpotifyTrack {
        track_id: String,
    },
    /// An ad-hoc list of Spotify tracks (artist top tracks): the whole list is sent as uris
    /// and playback starts at `selected_index`, so up-next is the rest of the list.
    SpotifyTracks {
        track_ids: Vec<String>,
        selected_index: usize,
    },
    LocalTrack {
        track_id: String,
        path: PathBuf,
    },
    LocalContext {
        tracks: Vec<Track>,
        selected_index: usize,
    },
}

/// The playlist or album the playing device reports as its context, from the status poll.
/// Artist, show and collection (Liked Songs) contexts can't be restarted through the API's
/// context-playback call, so they map to `None` and queue jumps fall back to standalone plays.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlayingContext {
    pub context_id: String,
    pub is_album: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Playlist {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub public: Option<bool>,
    #[serde(default)]
    pub collaborative: bool,
    #[serde(default)]
    pub track_count: Option<u32>,
    #[serde(default)]
    pub snapshot_id: Option<String>,
    pub id: String,
    pub name: String,
    pub owner: String,
    pub owner_id: String,
    pub image_url: Option<String>,
    #[serde(default)]
    pub thumb_url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artists: String,
    pub image_url: Option<String>,
    #[serde(default)]
    pub thumb_url: Option<String>,
    pub release_year: String,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub track_count: Option<u32>,
    /// Spotify's `album_group` (how the release relates to the artist it was listed under),
    /// falling back to `album_type` where a listing carries no group. `None` only on entries
    /// cached before the field existed; the artist-albums cache treats those as stale.
    #[serde(default)]
    pub group: Option<AlbumGroup>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumGroup {
    Album,
    Single,
    Compilation,
    AppearsOn,
}

impl AlbumGroup {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "album" => Some(Self::Album),
            "single" => Some(Self::Single),
            "compilation" => Some(Self::Compilation),
            "appears_on" => Some(Self::AppearsOn),
            _ => None,
        }
    }
}

/// The artist page's discography chips, each its own Spotify query. `All` is the artist's
/// own albums and singles; compilations sit with the features behind `AppearsOn`, since
/// nearly all of them are various-artists records and fetching them to sort locally cost
/// more pages than the artist's own releases.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscographyFilter {
    #[default]
    All,
    Albums,
    Singles,
    AppearsOn,
}

impl DiscographyFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Albums, Self::Singles, Self::AppearsOn];

    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Albums,
            Self::Albums => Self::Singles,
            Self::Singles => Self::AppearsOn,
            Self::AppearsOn => Self::All,
        }
    }

    pub fn label_key(self) -> Key {
        match self {
            Self::All => keys::ui::DISCOGRAPHY_ALL,
            Self::Albums => keys::ui::DISCOGRAPHY_ALBUMS,
            Self::Singles => keys::ui::DISCOGRAPHY_SINGLES,
            Self::AppearsOn => keys::ui::DISCOGRAPHY_APPEARS_ON,
        }
    }

    /// The `include_groups` the chip asks Spotify for.
    pub const fn groups(self) -> &'static str {
        match self {
            Self::All => "album,single",
            Self::Albums => "album",
            Self::Singles => "single",
            Self::AppearsOn => "compilation,appears_on",
        }
    }

    /// Whether a cached release belongs under the chip, mirroring [`Self::groups`].
    pub fn matches(self, album: &Album) -> bool {
        match self {
            Self::All => matches!(album.group, Some(AlbumGroup::Album | AlbumGroup::Single)),
            Self::Albums => album.group == Some(AlbumGroup::Album),
            Self::Singles => album.group == Some(AlbumGroup::Single),
            Self::AppearsOn => matches!(
                album.group,
                Some(AlbumGroup::Compilation | AlbumGroup::AppearsOn)
            ),
        }
    }
}

/// One discography chip's rows: the pages fetched so far, whether Spotify has more, and the
/// query's total for the header.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DiscographyPage {
    pub albums: Vec<Album>,
    pub has_more: bool,
    pub total: usize,
}

#[cfg(test)]
mod discography_tests {
    use super::*;

    fn release(group: AlbumGroup) -> Album {
        Album {
            release_year: "2026".to_string(),
            track_count: Some(10),
            group: Some(group),
            ..crate::fixtures::album("r", "Release")
        }
    }

    #[test]
    fn chips_match_the_groups_they_query() {
        for filter in DiscographyFilter::ALL {
            for group in [
                AlbumGroup::Album,
                AlbumGroup::Single,
                AlbumGroup::Compilation,
                AlbumGroup::AppearsOn,
            ] {
                let name = match group {
                    AlbumGroup::Album => "album",
                    AlbumGroup::Single => "single",
                    AlbumGroup::Compilation => "compilation",
                    AlbumGroup::AppearsOn => "appears_on",
                };
                assert_eq!(
                    filter.matches(&release(group)),
                    filter.groups().split(',').any(|g| g == name),
                    "{filter:?} vs {name}"
                );
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum LibraryNode {
    Playlist {
        playlist: Playlist,
        indent: usize,
    },
    /// A folder kept in echo's own config. It holds local playlists and Spotify playlists
    /// that are not in a Spotify folder.
    Folder(crate::config::Folder),
    /// A folder from the user's Spotify library. Read-only here: its contents and name come
    /// from Spotify, and only whether it is expanded is echo's to keep.
    SpotifyFolder {
        id: String,
        name: String,
        is_open: bool,
        indent: usize,
    },
}

/// One entry of the user's Spotify rootlist, in library order. Folders bracket their contents
/// and can nest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RootlistEntry {
    FolderStart { id: String, name: String },
    FolderEnd,
    Playlist(String),
}

/// The rootlist as a tree: what each Spotify folder holds, in Spotify's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootlistNode {
    Folder {
        id: String,
        name: String,
        children: Vec<RootlistNode>,
    },
    Playlist(String),
}

/// Key of a Spotify folder in `LibraryConfig::library_order`.
pub fn spotify_folder_key(id: &str) -> String {
    format!("spotify-folder:{id}")
}

/// Key of one of echo's own folders in `LibraryConfig::library_order`.
pub fn echo_folder_key(name: &str) -> String {
    format!("folder:{name}")
}

impl RootlistNode {
    /// The key this row is ordered by; a playlist's is its id.
    pub fn key(&self) -> String {
        match self {
            Self::Folder { id, .. } => spotify_folder_key(id),
            Self::Playlist(id) => id.clone(),
        }
    }
}

impl RootlistEntry {
    pub fn tree(entries: &[Self]) -> Vec<RootlistNode> {
        // The innermost open folder is last; the root list sits at the bottom.
        type Open = (Option<(String, String)>, Vec<RootlistNode>);
        let mut stack: Vec<Open> = vec![(None, vec![])];
        let close = |stack: &mut Vec<Open>| {
            if stack.len() > 1
                && let Some((Some((id, name)), children)) = stack.pop()
                && let Some((_, parent)) = stack.last_mut()
            {
                parent.push(RootlistNode::Folder { id, name, children });
            }
        };
        for entry in entries {
            match entry {
                Self::FolderStart { id, name } => {
                    stack.push((Some((id.clone(), name.clone())), vec![]));
                }
                Self::FolderEnd => close(&mut stack),
                Self::Playlist(id) => {
                    if let Some((_, children)) = stack.last_mut() {
                        children.push(RootlistNode::Playlist(id.clone()));
                    }
                }
            }
        }
        while stack.len() > 1 {
            close(&mut stack);
        }
        stack.pop().map(|(_, nodes)| nodes).unwrap_or_default()
    }

    /// Reads a rootlist item URI: `spotify:playlist:<id>`, `spotify:start-group:<id>:<name>`
    /// (the name form-encoded) or `spotify:end-group:<id>`. Anything else is skipped.
    pub fn from_uri(uri: &str) -> Option<Self> {
        let rest = uri.strip_prefix("spotify:")?;
        if let Some(group) = rest.strip_prefix("start-group:") {
            let (id, name) = group.split_once(':').unwrap_or((group, ""));
            let name = urlencoding::decode(&name.replace('+', " "))
                .map(|name| name.into_owned())
                .unwrap_or_else(|_| name.to_string());
            return Some(Self::FolderStart {
                id: id.to_string(),
                name,
            });
        }
        if rest.starts_with("end-group:") {
            return Some(Self::FolderEnd);
        }
        // Older rootlists also carry `spotify:user:<name>:playlist:<id>`.
        let (kind, id) = rest.rsplit_once(':')?;
        (kind == "playlist" || kind.ends_with(":playlist")).then(|| Self::Playlist(id.to_string()))
    }

    /// Ids of the playlists that sit inside a folder, at any depth.
    pub fn foldered_playlists(entries: &[Self]) -> std::collections::HashSet<String> {
        let mut depth = 0usize;
        let mut ids = std::collections::HashSet::new();
        for entry in entries {
            match entry {
                Self::FolderStart { .. } => depth += 1,
                Self::FolderEnd => depth = depth.saturating_sub(1),
                Self::Playlist(id) if depth > 0 => {
                    ids.insert(id.clone());
                }
                Self::Playlist(_) => {}
            }
        }
        ids
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum BrowseNode {
    TopTracks,
    RecentlyPlayed,
}

/// The lists echo provides itself rather than the service or the user naming them. Their ids
/// are stored in sessions and config, so they stay fixed while the shown title follows the
/// configured language.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum BuiltInList {
    LikedSongs,
    TopTracks,
    TopArtists,
    RecentlyPlayed,
    LocalMusic,
}

impl BuiltInList {
    pub const ALL: [Self; 5] = [
        Self::LikedSongs,
        Self::TopTracks,
        Self::TopArtists,
        Self::RecentlyPlayed,
        Self::LocalMusic,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::LikedSongs => "LIKED_SONGS",
            Self::TopTracks => "TOP_TRACKS",
            Self::TopArtists => "TOP_ARTISTS",
            Self::RecentlyPlayed => "RECENTLY_PLAYED",
            Self::LocalMusic => "local-library",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|list| list.id() == id)
    }

    /// True for the library rows echo synthesizes, Liked Songs and the local library. They
    /// cannot be pinned, dragged, deleted or followed like playlists.
    pub fn is_fixed_library_row(id: &str) -> bool {
        id == Self::LikedSongs.id() || id == Self::LocalMusic.id()
    }

    pub fn title_key(self) -> Key {
        match self {
            Self::LikedSongs => keys::library::LIKED_SONGS,
            Self::TopTracks => keys::library::TOP_TRACKS,
            Self::TopArtists => keys::library::TOP_ARTISTS,
            Self::RecentlyPlayed => keys::library::RECENTLY_PLAYED,
            Self::LocalMusic => keys::library::LOCAL_MUSIC,
        }
    }

    /// The title stored with a context built without a language at hand. Frontends show
    /// [`Self::title_key`] instead, so this only reaches persisted metadata.
    pub fn default_title(self) -> String {
        crate::i18n::Locale::English.t(self.title_key())
    }
}

/// The `time_range` window for the `/me/top/*` endpoints.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopItemsRange {
    /// Last ~4 weeks.
    Short,
    /// Last ~6 months (Spotify's default).
    #[default]
    Medium,
    /// All time.
    Long,
}

/// One credited artist on a track. `artist` on [`Track`] keeps the joined display string;
/// this carries the per-artist ids needed to navigate to an individual artist's page.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct TrackArtist {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Track {
    #[serde(default)]
    pub explicit: bool,
    #[serde(default)]
    pub added_by: Option<String>,
    pub id: String,
    #[serde(default)]
    pub source: TrackSource,
    #[serde(default)]
    pub local_path: Option<PathBuf>,
    pub name: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub added_at: Option<String>,
    pub duration_ms: u32,
    pub image_url: Option<String>,
    pub album_id: Option<String>,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub artists: Vec<TrackArtist>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum TrackListContextKind {
    Playlist,
    Album,
    Generated,
    LocalLibrary,
    LocalPlaylist,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TrackListContext {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub owner_id: Option<String>,
    pub image_url: Option<String>,
    pub kind: TrackListContextKind,
}

impl From<&Album> for TrackListContext {
    fn from(album: &Album) -> Self {
        Self::album(
            album.id.clone(),
            album.name.clone(),
            album.artists.clone(),
            album.image_url.clone(),
        )
    }
}

impl From<&Playlist> for TrackListContext {
    fn from(playlist: &Playlist) -> Self {
        Self::playlist(
            playlist.id.clone(),
            playlist.name.clone(),
            playlist.owner.clone(),
            playlist.owner_id.clone(),
            playlist.image_url.clone(),
        )
    }
}

impl TrackListContext {
    pub fn playlist(
        id: String,
        title: String,
        owner: String,
        owner_id: String,
        image_url: Option<String>,
    ) -> Self {
        Self {
            id,
            title,
            subtitle: owner,
            owner_id: Some(owner_id),
            image_url,
            kind: TrackListContextKind::Playlist,
        }
    }

    pub fn album(id: String, title: String, artists: String, image_url: Option<String>) -> Self {
        Self {
            id,
            title,
            subtitle: artists,
            owner_id: None,
            image_url,
            kind: TrackListContextKind::Album,
        }
    }

    pub fn generated(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: String::new(),
            owner_id: None,
            image_url: None,
            kind: TrackListContextKind::Generated,
        }
    }

    pub fn local_library() -> Self {
        Self {
            id: BuiltInList::LocalMusic.id().to_string(),
            title: BuiltInList::LocalMusic.default_title(),
            subtitle: String::new(),
            owner_id: None,
            image_url: None,
            kind: TrackListContextKind::LocalLibrary,
        }
    }

    pub fn local_playlist(id: String, title: String) -> Self {
        Self {
            id,
            title,
            subtitle: "Local playlist".to_string(),
            owner_id: None,
            image_url: None,
            kind: TrackListContextKind::LocalPlaylist,
        }
    }

    pub fn is_album(&self) -> bool {
        self.kind == TrackListContextKind::Album
    }

    pub fn can_modify_playlist(&self, user_id: Option<&String>) -> bool {
        match self.kind {
            TrackListContextKind::Playlist => self.owner_id.as_ref() == user_id,
            TrackListContextKind::LocalPlaylist => true,
            _ => false,
        }
    }

    pub fn requires_worker_load(&self) -> bool {
        matches!(
            self.kind,
            TrackListContextKind::Playlist | TrackListContextKind::Album
        )
    }

    pub fn playback_target_for_track(&self, track: &Track) -> Option<PlaybackTarget> {
        match track.source {
            TrackSource::Spotify => match self.kind {
                TrackListContextKind::Playlist | TrackListContextKind::Album => {
                    Some(PlaybackTarget::SpotifyContext {
                        context_id: self.id.clone(),
                        is_album: self.is_album(),
                    })
                }
                TrackListContextKind::Generated => Some(PlaybackTarget::SpotifyTrack {
                    track_id: track.id.clone(),
                }),
                TrackListContextKind::LocalLibrary | TrackListContextKind::LocalPlaylist => {
                    Some(PlaybackTarget::SpotifyTrack {
                        track_id: track.id.clone(),
                    })
                }
            },
            TrackSource::Local => track
                .local_path
                .clone()
                .map(|path| PlaybackTarget::LocalTrack {
                    track_id: track.id.clone(),
                    path,
                }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaybackItem {
    pub id: String,
    #[serde(default)]
    pub source: TrackSource,
    #[serde(default)]
    pub local_path: Option<PathBuf>,
    pub title: String,
    pub artist: String,
    pub duration_ms: u32,
    pub image_url: Option<String>,
    pub album_id: Option<String>,
    pub artist_id: Option<String>,
}

/// Context used by the action menu popup.
#[derive(Clone, Debug)]
pub struct ActionMenuContext {
    pub track_id: String,
    pub source: TrackSource,
    pub track_name: String,
    pub local_path: Option<PathBuf>,
    pub album_id: Option<String>,
    pub album_name: String,
    pub artist_id: Option<String>,
    pub artist_name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionMenuAction {
    GoToAlbum,
    GoToArtist,
    AddToPlaylist,
    AddToQueue,
    ToggleLike,
    ToggleSavedAlbum,
    CopyLink,
    CopyPath,
    OpenFolder,
}

impl ActionMenuContext {
    pub fn actions(&self) -> Vec<ActionMenuAction> {
        let mut actions = Vec::new();
        if self.album_id.is_some() || !self.album_name.is_empty() {
            actions.push(ActionMenuAction::GoToAlbum);
        }
        if self.artist_id.is_some() || !self.artist_name.is_empty() {
            actions.push(ActionMenuAction::GoToArtist);
        }
        actions.extend([
            ActionMenuAction::AddToPlaylist,
            ActionMenuAction::AddToQueue,
        ]);
        match self.source {
            TrackSource::Spotify => {
                actions.push(ActionMenuAction::ToggleLike);
                if self.album_id.is_some() {
                    actions.push(ActionMenuAction::ToggleSavedAlbum);
                }
                actions.push(ActionMenuAction::CopyLink);
            }
            TrackSource::Local => {
                if self.local_path.is_some() {
                    actions.extend([ActionMenuAction::CopyPath, ActionMenuAction::OpenFolder]);
                }
            }
        }
        actions
    }
}

impl From<&Track> for ActionMenuContext {
    fn from(track: &Track) -> Self {
        // "Go to artist" targets the first credited artist, so carry that artist's own name
        // rather than the joined "A, B, C" display string. Tracks without structured artist
        // data (local files, old caches) keep the joined string — local go-to-artist filters
        // the library by exactly that value.
        let (artist_id, artist_name) = match track.artists.first() {
            Some(first) => (first.id.clone(), first.name.clone()),
            None => (track.artist_id.clone(), track.artist.clone()),
        };
        Self {
            track_id: track.id.clone(),
            source: track.source,
            track_name: track.name.clone(),
            local_path: track.local_path.clone(),
            album_id: track.album_id.clone(),
            album_name: track.album.clone(),
            artist_id,
            artist_name,
        }
    }
}

impl From<&SearchTrack> for ActionMenuContext {
    fn from(track: &SearchTrack) -> Self {
        Self::from(&Track::from(track))
    }
}

impl From<&SearchTrack> for Track {
    fn from(track: &SearchTrack) -> Self {
        Self {
            explicit: track.explicit,
            id: track.id.clone(),
            source: track.source,
            local_path: track.local_path.clone(),
            name: track.name.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            duration_ms: track.duration_ms,
            image_url: track.image_url.clone(),
            album_id: track.album_id.clone(),
            artist_id: track.artist_id.clone(),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchTrack {
    #[serde(default)]
    pub explicit: bool,
    pub id: String,
    #[serde(default)]
    pub source: TrackSource,
    #[serde(default)]
    pub local_path: Option<PathBuf>,
    pub name: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
    pub image_url: Option<String>,
    pub album_id: Option<String>,
    #[serde(default)]
    pub artist_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchAlbum {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub image_url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub tracks: Vec<SearchTrack>,
    pub albums: Vec<SearchAlbum>,
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub playlists: Vec<Playlist>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LocalLibrary {
    #[serde(default)]
    pub tracks: Vec<LocalTrack>,
}

impl LocalLibrary {
    pub fn to_tracks(&self) -> Vec<Track> {
        self.tracks.iter().map(LocalTrack::to_track).collect()
    }

    pub fn track_by_id(&self, track_id: &str) -> Option<&LocalTrack> {
        self.tracks.iter().find(|track| track.id == track_id)
    }

    pub fn search(&self, query: &str) -> SearchResults {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|term| term.to_lowercase())
            .filter(|term| !term.is_empty())
            .collect();
        if terms.is_empty() {
            return SearchResults::default();
        }

        let mut results = SearchResults::default();
        let mut album_keys = std::collections::BTreeSet::new();
        let mut artist_keys = std::collections::BTreeSet::new();

        for track in &self.tracks {
            let title = track.title.to_lowercase();
            let artist = track.artist.to_lowercase();
            let album = track.album.to_lowercase();
            let path = track.path.to_string_lossy().to_lowercase();
            let matches_all_terms = terms.iter().all(|term| {
                title.contains(term)
                    || artist.contains(term)
                    || album.contains(term)
                    || path.contains(term)
            });

            if matches_all_terms {
                results.tracks.push(SearchTrack {
                    explicit: false,
                    id: track.id.clone(),
                    source: TrackSource::Local,
                    local_path: Some(track.path.clone()),
                    name: track.title.clone(),
                    artist: track.artist.clone(),
                    album: track.album.clone(),
                    duration_ms: track.duration_ms,
                    image_url: track.artwork_url(),
                    album_id: None,
                    artist_id: None,
                });
            }

            if !track.album.is_empty()
                && terms
                    .iter()
                    .all(|term| album.contains(term) || artist.contains(term))
            {
                let key = format!("{}|{}", track.album, track.artist);
                if album_keys.insert(key.clone()) {
                    results.albums.push(SearchAlbum {
                        id: stable_local_group_id("local-album", &key),
                        name: track.album.clone(),
                        artist: track.artist.clone(),
                        image_url: track.artwork_url(),
                    });
                }
            }

            if !track.artist.is_empty() && terms.iter().all(|term| artist.contains(term)) {
                let key = track.artist.clone();
                if artist_keys.insert(key.clone()) {
                    results.artists.push(Artist {
                        id: stable_local_group_id("local-artist", &key),
                        name: key,
                        image_url: track.artwork_url(),
                    });
                }
            }
        }

        results
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocalTrack {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u32,
    pub artwork_path: Option<PathBuf>,
    pub file_size: u64,
    pub modified_unix_secs: u64,
}

impl LocalTrack {
    pub fn to_track(&self) -> Track {
        Track {
            id: self.id.clone(),
            source: TrackSource::Local,
            local_path: Some(self.path.clone()),
            name: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            added_at: Some(self.modified_unix_secs.to_string()),
            duration_ms: self.duration_ms,
            image_url: self.artwork_url(),
            ..Default::default()
        }
    }

    pub fn artwork_url(&self) -> Option<String> {
        self.artwork_path
            .as_ref()
            .map(|path| path.to_string_lossy().to_string())
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct LocalScanReport {
    pub files_found: usize,
    pub tracks_added: usize,
    pub tracks_updated: usize,
    pub tracks_removed: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LocalPlaylists {
    #[serde(default)]
    pub playlists: Vec<LocalPlaylist>,
}

impl LocalPlaylists {
    pub fn to_library_playlists(&self, library: &LocalLibrary) -> Vec<Playlist> {
        self.playlists
            .iter()
            .map(|playlist| {
                let thumb_url = playlist.entries.iter().find_map(|entry| match entry {
                    LocalPlaylistEntry::LocalTrack { track_id } => library
                        .track_by_id(track_id)
                        .and_then(|track| track.artwork_url()),
                    LocalPlaylistEntry::SpotifyTrack { image_url, .. } => image_url.clone(),
                });
                Playlist {
                    id: playlist.id.clone(),
                    name: playlist.name.clone(),
                    owner: "Local".to_string(),
                    owner_id: "local".to_string(),
                    thumb_url,
                    ..Default::default()
                }
            })
            .collect()
    }

    pub fn tracks_for_playlist(&self, playlist_id: &str, library: &LocalLibrary) -> Vec<Track> {
        let Some(playlist) = self.playlists.iter().find(|p| p.id == playlist_id) else {
            return Vec::new();
        };

        playlist
            .entries
            .iter()
            .filter_map(|entry| match entry {
                LocalPlaylistEntry::LocalTrack { track_id } => {
                    library.track_by_id(track_id).map(LocalTrack::to_track)
                }
                LocalPlaylistEntry::SpotifyTrack {
                    track_id,
                    title,
                    artist,
                    duration_ms,
                    image_url,
                    album_id,
                    artist_id,
                    ..
                } => Some(Track {
                    id: track_id.clone(),
                    source: TrackSource::Spotify,
                    name: title.clone(),
                    artist: artist.clone(),
                    duration_ms: *duration_ms,
                    image_url: image_url.clone(),
                    album_id: album_id.clone(),
                    artist_id: artist_id.clone(),
                    ..Default::default()
                }),
            })
            .collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocalPlaylist {
    pub id: String,
    pub name: String,
    pub created_unix_secs: u64,
    pub updated_unix_secs: u64,
    #[serde(default)]
    pub entries: Vec<LocalPlaylistEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum LocalPlaylistEntry {
    LocalTrack {
        track_id: String,
    },
    SpotifyTrack {
        track_id: String,
        title: String,
        artist: String,
        album: String,
        duration_ms: u32,
        image_url: Option<String>,
        album_id: Option<String>,
        artist_id: Option<String>,
    },
}

impl LocalPlaylistEntry {
    pub fn from_track(track: &Track) -> Option<Self> {
        match track.source {
            TrackSource::Local => Some(Self::LocalTrack {
                track_id: track.id.clone(),
            }),
            TrackSource::Spotify => Some(Self::SpotifyTrack {
                track_id: track.id.clone(),
                title: track.name.clone(),
                artist: track.artist.clone(),
                album: String::new(),
                duration_ms: track.duration_ms,
                image_url: track.image_url.clone(),
                album_id: track.album_id.clone(),
                artist_id: track.artist_id.clone(),
            }),
        }
    }

    pub fn track_id(&self) -> &str {
        match self {
            Self::LocalTrack { track_id } | Self::SpotifyTrack { track_id, .. } => track_id,
        }
    }
}

pub fn stable_local_playlist_id(name: &str, created_unix_secs: u64) -> String {
    format!(
        "local-playlist:{:016x}",
        fnv1a_64(format!("{name}:{created_unix_secs}").as_bytes())
    )
}

pub fn stable_local_group_id(prefix: &str, key: &str) -> String {
    format!("{prefix}:{:016x}", fnv1a_64(key.as_bytes()))
}

pub fn stable_local_track_id(path: &Path) -> String {
    let normalized = normalize_local_path(path);
    format!("local:{:016x}", fnv1a_64(normalized.as_bytes()))
}

fn normalize_local_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

pub(crate) fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf29ce484222325;
    const PRIME: u64 = 0x100000001b3;
    let mut hash = OFFSET_BASIS;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn built_in_lists_round_trip_their_ids_and_translate_their_titles() {
        for list in BuiltInList::ALL {
            assert_eq!(BuiltInList::from_id(list.id()), Some(list));
            assert_eq!(list.default_title(), crate::i18n::t(list.title_key(), "en"));
            assert_ne!(
                crate::i18n::t(list.title_key(), "zh-CN"),
                list.default_title()
            );
        }
        assert_eq!(BuiltInList::from_id("liked_songs"), None);
        assert_eq!(BuiltInList::from_id(""), None);
        assert_eq!(
            TrackListContext::local_library().title,
            BuiltInList::LocalMusic.default_title()
        );
    }

    fn timed(starts: &[u32]) -> Lyrics {
        Lyrics::synced(
            starts
                .iter()
                .map(|&start_ms| LyricLine {
                    start_ms,
                    text: String::new(),
                })
                .collect(),
        )
    }

    #[test]
    fn the_current_lyric_line_is_the_last_one_started() {
        let lyrics = timed(&[2_000, 0, 1_000]);
        assert_eq!(lyrics.current_line(0), Some(0));
        assert_eq!(lyrics.current_line(1_500), Some(1));
        assert_eq!(lyrics.current_line(9_000), Some(2));
    }

    #[test]
    fn before_the_first_lyric_line_the_first_is_current() {
        assert_eq!(timed(&[500, 1_000]).current_line(100), Some(0));
    }

    #[test]
    fn lyrics_without_timing_or_lines_have_no_current_line() {
        assert_eq!(timed(&[]).current_line(100), None);
        let plain = Lyrics::unsynced("one  \n\ntwo".lines());
        assert_eq!(plain.current_line(100), None);
        let texts: Vec<&str> = plain.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["one", "", "two"]);
    }

    #[test]
    fn lyrics_stored_before_kinds_existed_load_as_synced() {
        let lyrics: Lyrics =
            serde_json::from_str(r#"{"lines":[{"start_ms":5,"text":"a"}]}"#).unwrap();
        assert_eq!(lyrics.kind, LyricKind::Synced);
    }

    #[test]
    fn stable_local_track_ids_are_deterministic() {
        let path = PathBuf::from("/music/Artist/Track.flac");

        assert_eq!(stable_local_track_id(&path), stable_local_track_id(&path));
    }

    #[test]
    fn stable_local_track_ids_use_local_namespace() {
        let id = stable_local_track_id(Path::new("/music/track.mp3"));

        assert!(id.starts_with("local:"));
        assert_ne!(id, "spotify-track-id");
    }

    #[test]
    fn action_menu_is_source_aware() {
        let spotify = ActionMenuContext {
            track_id: "spotify".to_string(),
            source: TrackSource::Spotify,
            track_name: "Track".to_string(),
            local_path: None,
            album_id: Some("album".to_string()),
            album_name: "Album".to_string(),
            artist_id: Some("artist".to_string()),
            artist_name: "Artist".to_string(),
        };
        assert!(spotify.actions().contains(&ActionMenuAction::CopyLink));
        assert!(spotify.actions().contains(&ActionMenuAction::ToggleLike));
        assert!(!spotify.actions().contains(&ActionMenuAction::CopyPath));

        let local = ActionMenuContext {
            track_id: "local:track".to_string(),
            source: TrackSource::Local,
            track_name: "Track".to_string(),
            local_path: Some(PathBuf::from("/music/track.mp3")),
            album_id: None,
            album_name: "Album".to_string(),
            artist_id: None,
            artist_name: "Artist".to_string(),
        };
        assert!(local.actions().contains(&ActionMenuAction::CopyPath));
        assert!(local.actions().contains(&ActionMenuAction::OpenFolder));
        assert!(!local.actions().contains(&ActionMenuAction::ToggleLike));
    }

    #[test]
    fn local_track_playback_target_keeps_file_path_separate_from_id() {
        let path = PathBuf::from("/music/track.mp3");
        let track = Track {
            name: "Track".to_string(),
            ..crate::fixtures::local_track(&stable_local_track_id(&path), "/music/track.mp3")
        };
        let context = TrackListContext::local_library();

        assert_eq!(
            context.playback_target_for_track(&track),
            Some(PlaybackTarget::LocalTrack {
                track_id: track.id.clone(),
                path
            })
        );
        assert_ne!(track.id, track.local_path.unwrap().to_string_lossy());
    }

    #[test]
    fn local_storage_json_round_trips() {
        let track_id = "local:abc".to_string();
        let library = LocalLibrary {
            tracks: vec![LocalTrack {
                id: track_id.clone(),
                path: PathBuf::from("/music/track.flac"),
                title: "Track".to_string(),
                artist: "Artist".to_string(),
                album: "Album".to_string(),
                duration_ms: 42_000,
                artwork_path: Some(PathBuf::from("/cache/artwork.png")),
                file_size: 123,
                modified_unix_secs: 456,
            }],
        };
        let playlists = LocalPlaylists {
            playlists: vec![LocalPlaylist {
                id: "local-playlist:one".to_string(),
                name: "Mixed".to_string(),
                created_unix_secs: 1,
                updated_unix_secs: 2,
                entries: vec![
                    LocalPlaylistEntry::LocalTrack {
                        track_id: track_id.clone(),
                    },
                    LocalPlaylistEntry::SpotifyTrack {
                        track_id: "spotify-track".to_string(),
                        title: "Spotify Track".to_string(),
                        artist: "Spotify Artist".to_string(),
                        album: "Spotify Album".to_string(),
                        duration_ms: 1000,
                        image_url: Some("https://example.com/cover.jpg".to_string()),
                        album_id: Some("album".to_string()),
                        artist_id: Some("artist".to_string()),
                    },
                ],
            }],
        };

        let library_json = serde_json::to_string(&library).unwrap();
        let playlists_json = serde_json::to_string(&playlists).unwrap();

        let decoded_library: LocalLibrary = serde_json::from_str(&library_json).unwrap();
        let decoded_playlists: LocalPlaylists = serde_json::from_str(&playlists_json).unwrap();

        assert_eq!(decoded_library.tracks[0].id, track_id);
        assert_eq!(decoded_playlists.playlists[0].entries.len(), 2);
    }

    #[test]
    fn local_playlists_render_mixed_entries_as_tracks() {
        let local_id = "local:one".to_string();
        let library = LocalLibrary {
            tracks: vec![LocalTrack {
                id: local_id.clone(),
                path: PathBuf::from("/music/local.wav"),
                title: "Local Track".to_string(),
                artist: "Local Artist".to_string(),
                album: "Local Album".to_string(),
                duration_ms: 1_000,
                artwork_path: None,
                file_size: 1,
                modified_unix_secs: 2,
            }],
        };
        let playlists = LocalPlaylists {
            playlists: vec![LocalPlaylist {
                id: "local-playlist:mixed".to_string(),
                name: "Mixed".to_string(),
                created_unix_secs: 1,
                updated_unix_secs: 1,
                entries: vec![
                    LocalPlaylistEntry::LocalTrack {
                        track_id: local_id.clone(),
                    },
                    LocalPlaylistEntry::SpotifyTrack {
                        track_id: "spotify".to_string(),
                        title: "Spotify Track".to_string(),
                        artist: "Spotify Artist".to_string(),
                        album: "Spotify Album".to_string(),
                        duration_ms: 2_000,
                        image_url: None,
                        album_id: Some("album".to_string()),
                        artist_id: Some("artist".to_string()),
                    },
                ],
            }],
        };

        let tracks = playlists.tracks_for_playlist("local-playlist:mixed", &library);

        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].source, TrackSource::Local);
        assert_eq!(tracks[1].source, TrackSource::Spotify);
        assert_eq!(tracks[1].name, "Spotify Track");
    }

    #[test]
    fn local_playlist_context_can_be_modified_without_spotify_owner() {
        let context =
            TrackListContext::local_playlist("local-playlist:one".to_string(), "Local".to_string());

        assert!(context.can_modify_playlist(None));
    }

    #[test]
    fn local_search_matches_title_artist_and_album() {
        let library = LocalLibrary {
            tracks: vec![LocalTrack {
                id: "local:one".to_string(),
                path: PathBuf::from("/music/Artist/Album/Song.wav"),
                title: "Song".to_string(),
                artist: "Artist".to_string(),
                album: "Album".to_string(),
                duration_ms: 1_000,
                artwork_path: Some(PathBuf::from("/cache/cover.jpg")),
                file_size: 1,
                modified_unix_secs: 2,
            }],
        };

        let title = library.search("song");
        let artist = library.search("artist");
        let album = library.search("album");

        assert_eq!(title.tracks[0].source, TrackSource::Local);
        assert_eq!(artist.tracks[0].id, "local:one");
        assert_eq!(album.albums[0].name, "Album");
        assert_eq!(artist.artists[0].name, "Artist");
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub is_active: bool,
    pub device_type: String,
    pub volume_percent: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    /// When the line starts. Meaningful only in [`LyricKind::Synced`] lyrics.
    pub start_ms: u32,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum LyricKind {
    /// Every line has a start time, so the views can follow the song.
    #[default]
    Synced,
    /// The words without timing: shown as a plain text the listener scrolls.
    Unsynced,
    /// The track is known to have no words, which is not the same as none being found.
    Instrumental,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    #[serde(default)]
    pub kind: LyricKind,
}

impl Lyrics {
    pub fn synced(mut lines: Vec<LyricLine>) -> Self {
        lines.sort_by_key(|line| line.start_ms);
        Self {
            lines,
            kind: LyricKind::Synced,
        }
    }

    pub fn unsynced<'a>(lines: impl Iterator<Item = &'a str>) -> Self {
        Self {
            lines: lines
                .map(|line| LyricLine {
                    start_ms: 0,
                    text: line.trim_end().to_string(),
                })
                .collect(),
            kind: LyricKind::Unsynced,
        }
    }

    pub fn instrumental() -> Self {
        Self {
            lines: Vec::new(),
            kind: LyricKind::Instrumental,
        }
    }

    pub fn is_synced(&self) -> bool {
        self.kind == LyricKind::Synced
    }

    /// Index of the line playing at `progress_ms`: the last one that has started, or the first
    /// before any has. `None` when the lyrics carry no timing or no lines.
    pub fn current_line(&self, progress_ms: u32) -> Option<usize> {
        if !self.is_synced() || self.lines.is_empty() {
            return None;
        }
        Some(
            self.lines
                .partition_point(|line| line.start_ms <= progress_ms)
                .saturating_sub(1),
        )
    }
}

/// What the worker needs to find lyrics for a track.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LyricsRequest {
    pub track_id: String,
    pub source: TrackSource,
    pub local_path: Option<PathBuf>,
    pub title: String,
    pub artist: String,
    pub duration_ms: u32,
    pub image_url: Option<String>,
}

impl From<&PlaybackItem> for LyricsRequest {
    fn from(item: &PlaybackItem) -> Self {
        Self {
            track_id: item.id.clone(),
            source: item.source,
            local_path: item.local_path.clone(),
            title: item.title.clone(),
            artist: item.artist.clone(),
            duration_ms: item.duration_ms,
            image_url: item.image_url.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtistPageData {
    pub artist_id: String,
    pub artist_name: String,
    #[serde(default)]
    pub image_url: Option<String>,
    /// In the persistent cache: the artist's own albums and singles, walked in full by the
    /// What's New feed. In app state: the rows of the active [`DiscographyFilter`], which
    /// every cursor and row index addresses; each chip's pages live in `chips`.
    pub albums: Vec<Album>,
    /// Session-only: never written to the persistent artist-page cache (whose single
    /// `fetched_at` tracks album freshness), so persisted entries deserialize it empty.
    #[serde(default, skip_serializing)]
    pub top_tracks: Vec<Track>,
    #[serde(default, skip_serializing)]
    pub chips: std::collections::HashMap<DiscographyFilter, DiscographyPage>,
}

impl ArtistPageData {
    pub fn has_more(&self, filter: DiscographyFilter) -> bool {
        self.chips.get(&filter).is_some_and(|page| page.has_more)
    }

    /// The album rows on screen plus the Load more row while the chip has pages left.
    pub fn album_row_count(&self, filter: DiscographyFilter) -> usize {
        self.albums.len() + usize::from(self.has_more(filter))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub image_url: Option<String>,
}
