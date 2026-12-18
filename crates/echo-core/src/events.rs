use crate::models::{
    PlaybackItem, PlaybackTarget, Playlist, SearchResults, Track, TrackListContext,
};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum RequestLabel {
    Operation(crate::i18n::Key),
    Title(String),
}

impl From<crate::i18n::Key> for RequestLabel {
    fn from(key: crate::i18n::Key) -> Self {
        Self::Operation(key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestFailure {
    RateLimited(std::time::Duration),
    Localized(crate::i18n::Message),
    Detail(String),
}

impl From<crate::i18n::Key> for RequestFailure {
    fn from(key: crate::i18n::Key) -> Self {
        Self::Localized(key.into())
    }
}

pub enum AuthenticationFailure {
    MissingCredentials,
    Interrupted,
    Detail(String),
}

pub enum AppEvent {
    LoadContextTracks(TrackListContext),
    RefreshContextTracks(TrackListContext),
    RefreshLibraryLists,
    ScanLocalLibrary(PathBuf),
    RescanLocalLibrary,
    StartLocalLibraryAutoRefresh(PathBuf),
    PlayTrack {
        target: PlaybackTarget,
        track_id: String,
        title: String,
        artist: String,
        duration_ms: u32,
        image_url: Option<String>,
        album_id: Option<String>,
    },
    /// Start a whole Spotify playlist/album from the top — context playback with no track
    /// offset, so it works before the context's tracks are loaded.
    PlayContext {
        context_id: String,
        is_album: bool,
        /// The UI's playing track id at dispatch time — the post-play sync's reference for
        /// telling a real track change apart from Spotify's eventually-consistent echo of the
        /// pre-command track.
        current_track_id: Option<String>,
    },
    StartAuth,
    PlayArtist {
        artist_id: String,
        current_track_id: Option<String>,
    },
    TogglePlayback(bool),
    NextTrack {
        current_track_id: Option<String>,
    },
    PreviousTrack {
        current_track_id: Option<String>,
    },
    ToggleShuffle(bool),
    SetRepeatMode(String),
    SetVolume(u8),
    SeekTo(u32),
    LoadTrackMetadata(String),
    GlobalSearch(String),
    AddToQueue(Vec<String>),
    FetchQueue,
    ClearQueue,
    AddTracksToPlaylist(String, Vec<Track>),
    InsertTracksInPlaylist {
        playlist_id: String,
        tracks: Vec<Track>,
        position: usize,
    },
    RemoveTracksFromPlaylist(String, Vec<String>),
    /// Arm (or with `None`, clear) the sleep timer that pauses playback when it fires.
    SetSleepTimer {
        duration: Option<std::time::Duration>,
    },
    /// Reorder one track of an owned playlist. `from`/`to` are positions in the original
    /// (unsorted) track order; `track_id` locates local-playlist entries robustly.
    MoveTrack {
        playlist_id: String,
        track_id: String,
        from: usize,
        to: usize,
    },
    CreatePlaylist(String),
    CreatePlaylistWithTracks {
        name: String,
        tracks: Vec<Track>,
    },
    UpdatePlaylistDetails {
        id: String,
        name: String,
        description: String,
        public: bool,
    },
    FollowArtist(String),
    UnfollowArtist(String),
    FollowPlaylist(String),
    UnfollowPlaylist(String),
    CreateLocalPlaylist(String),
    RenamePlaylist(String, String),
    DeletePlaylists(Vec<String>),
    SaveAlbums(Vec<String>),
    RemoveAlbums(Vec<String>),
    ToggleTrackLike(String, bool),
    ReloadHeaderImage,
    FetchDevices,
    TransferPlayback(String),
    FetchLyrics(crate::models::LyricsRequest),
    ForcePlaybackSync,
    FetchTopTracks {
        range: crate::models::TopItemsRange,
    },
    FetchTopArtists {
        range: crate::models::TopItemsRange,
    },
    FetchRecentlyPlayed,
    FetchRecentContexts,
    FetchFollowedArtists,
    FetchWhatsNew,
    LoadArtistPage {
        artist_id: String,
        artist_name: Option<String>,
        artist_image_url: Option<String>,
    },
    /// One discography chip's rows: the first page, or with `more` the next one.
    LoadArtistAlbums {
        artist_id: String,
        filter: crate::models::DiscographyFilter,
        more: bool,
    },
    RefreshArtistAlbums {
        artist_id: String,
        filter: crate::models::DiscographyFilter,
    },
}

/// One report of the playing device's state and what it plays.
#[derive(Clone, Debug)]
pub struct PlaybackSnapshot {
    pub is_playing: bool,
    pub is_shuffled: bool,
    pub repeat_mode: String,
    pub device_name: String,
    pub progress_ms: u32,
    pub item: Option<PlaybackItem>,
    pub context: Option<crate::models::PlayingContext>,
}

pub enum WorkerEvent {
    Tick,
    /// The playing local track's position, sent while nothing else about playback changes.
    PlaybackProgress(u32),
    AuthenticationComplete,
    SpotifyReauthorizationRequired,
    SpotifyAuthenticationFailed(AuthenticationFailure),
    UserIdentityLoaded(String),
    PlaylistsLoaded(Vec<Playlist>),
    /// The Spotify rootlist, which carries the library's playlist folders.
    SpotifyRootlistLoaded(Vec<crate::models::RootlistEntry>),
    PlaylistDetailsUpdated {
        id: String,
        name: String,
        description: String,
        public: bool,
    },
    PlaylistOperationCompleted(crate::i18n::Message),
    AlbumsLoaded(Vec<crate::models::Album>),
    LocalLibraryLoaded {
        library: crate::models::LocalLibrary,
        report: crate::models::LocalScanReport,
    },
    LocalPlaylistsLoaded(crate::models::LocalPlaylists),
    TracksLoaded(Vec<Track>, TrackListContext),
    ContextDetailsLoaded {
        context_id: String,
        details: crate::context_details::ContextDetails,
    },
    TracksLoadFailed {
        context_id: String,
        message: String,
    },
    ApiRequestFailed {
        label: RequestLabel,
        message: RequestFailure,
    },
    AudioOutputUnavailable {
        message: String,
    },
    AudioOutputRecovered,
    /// The sleep timer fired and playback was paused worker-side.
    SleepTimerExpired,
    AudioVisualizationReady(
        std::sync::Arc<parking_lot::Mutex<[f32; crate::worker::visualization::BANDS]>>,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    ),
    PlaybackStarted {
        item: PlaybackItem,
    },
    PlaybackControlState {
        is_playing: bool,
    },
    SyncPlaybackState(PlaybackSnapshot),
    ForceContextRefresh,
    TrackMetadataLoaded {
        track_id: String,
        title: String,
        artist: String,
        image_url: Option<String>,
    },
    TrackImageProcessed {
        track_id: String,
        artwork: crate::artwork::SharedArtwork,
    },
    SearchResultsLoaded(SearchResults),
    QueueLoaded(Vec<Track>),
    TracksQueued(Vec<String>),
    HeaderImageProcessed(crate::artwork::SharedArtwork),
    ThumbnailProcessed {
        url: String,
        tier: crate::thumbnails::ThumbTier,
        artwork: Option<crate::artwork::SharedArtwork>,
    },
    LikedStatusUpdate(std::collections::HashMap<String, bool>),
    /// The stored Liked Songs list changed: a sync step or an unlike. `total` is Spotify's
    /// count, which can run ahead of `tracks` while the first walk is still going.
    LikedSongsUpdated {
        tracks: Vec<Track>,
        total: Option<u32>,
    },
    DevicesLoaded(Vec<crate::models::Device>),
    LyricsLoaded {
        track_id: String,
        lyrics: Option<crate::models::Lyrics>,
    },
    TopTracksLoaded(Vec<Track>),
    TopArtistsLoaded(Vec<crate::models::Artist>),
    RecentlyPlayedLoaded(Vec<Track>),
    RecentContextsLoaded(Vec<crate::home::ResolvedRecentContext>),
    /// A Home feed's request ended without loading anything.
    HomeFeedFinished(crate::home::HomeFeed),
    FollowedArtistsLoaded(Vec<crate::models::Artist>),
    /// Cumulative snapshot of the What's New scan: the full merged album list so far,
    /// plus scan progress. `done == total` marks the final emission.
    WhatsNewLoaded {
        albums: Vec<crate::models::Album>,
        done: usize,
        total: usize,
    },
    ArtistPageOpened {
        artist_id: String,
        artist_name: String,
        artist_image_url: Option<String>,
    },
    ArtistAlbumsLoaded {
        artist_id: String,
        filter: crate::models::DiscographyFilter,
        page: crate::models::DiscographyPage,
    },
    ArtistAlbumsLoadFailed {
        artist_id: String,
        message: String,
    },
    ArtistAlbumsRateLimited {
        artist_id: String,
        retry_after_secs: u64,
    },
    /// Fired when an artist's profile image has been resolved (e.g. from a
    /// secondary API call when the image URL wasn't known at page-open time).
    ArtistImageResolved {
        artist_id: String,
        image_url: String,
    },
    ArtistTopTracksLoaded {
        artist_id: String,
        tracks: Vec<Track>,
    },
    ArtistTopTracksLoadFailed {
        artist_id: String,
        message: String,
    },
}
