use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, Once, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::models::{
    Album, Artist, ArtistPageData, LocalLibrary, LocalPlaylists, Playlist, Track, TrackListContext,
    TrackListContextKind,
};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AuthTokens {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct SpotifyCredentials {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct AppConfig {
    pub spotify_credentials: Option<SpotifyCredentials>,
    pub auth_tokens: Option<AuthTokens>,
    #[serde(default)]
    pub library: LibraryConfig,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct CacheData {
    #[serde(default, serialize_with = "sorted_set")]
    /// Liked-state hearts: Spotify ids, kept in step by the Liked Songs sync, plus `local:`
    /// ids, which only echo knows about.
    pub liked_tracks: HashSet<String>,
    #[serde(default)]
    pub playlists: Option<CachedEntry<Vec<Playlist>>>,
    /// The Spotify rootlist (playlist folders), so the sidebar opens with its folders in place.
    #[serde(default)]
    pub spotify_rootlist: Vec<crate::models::RootlistEntry>,
    #[serde(default)]
    pub saved_albums: Option<CachedEntry<Vec<Album>>>,
    #[serde(default)]
    pub followed_artists: Option<CachedEntry<Vec<Artist>>>,
    #[serde(default)]
    pub top_tracks: Option<CachedEntry<Vec<Track>>>,
    /// Only the default (medium) time range is persisted; other ranges live in the
    /// session cache alone.
    #[serde(default)]
    pub top_artists: Option<CachedEntry<Vec<Artist>>>,
    #[serde(default)]
    pub recently_played: Option<CachedEntry<Vec<Track>>>,
    #[serde(default)]
    pub recent_history: Option<CachedEntry<crate::home::RecentHistory>>,
    #[serde(default, serialize_with = "sorted_map")]
    pub recent_playlists: HashMap<String, CachedEntry<Playlist>>,
    #[serde(default)]
    pub whats_new: Option<CachedEntry<Vec<Album>>>,
    #[serde(default, serialize_with = "sorted_map")]
    pub context_tracks: HashMap<String, CachedEntry<ContextTracksCacheEntry>>,
    #[serde(default, serialize_with = "sorted_map")]
    pub artist_pages: HashMap<String, CachedEntry<ArtistPageData>>,
    #[serde(default, serialize_with = "sorted_map")]
    pub cooldowns: HashMap<String, u64>,
    #[serde(default, serialize_with = "sorted_map")]
    pub cooldown_failures: HashMap<String, u32>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct CachedEntry<T> {
    pub fetched_at: u64,
    pub value: T,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ContextTracksCacheEntry {
    pub context: TrackListContext,
    pub tracks: Vec<Track>,
}

pub const FOLLOWED_ARTISTS_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
pub const TOP_TRACKS_CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);
pub const TOP_ARTISTS_CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);
pub const RECENTLY_PLAYED_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
pub const WHATS_NEW_CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);
pub const ARTIST_PAGE_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
pub const ARTIST_ALBUMS_REFRESH_TTL: Duration = Duration::from_secs(6 * 60 * 60);
pub const ALBUM_TRACKS_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
pub const PLAYLIST_TRACKS_CACHE_TTL: Duration = Duration::from_secs(60 * 60);
pub const LIBRARY_LIST_CACHE_TTL: Duration = Duration::from_secs(60 * 60);
pub const LIBRARY_LIST_REFRESH_TTL: Duration = Duration::from_secs(15 * 60);
pub const PLAYLIST_TRACKS_REFRESH_TTL: Duration = Duration::from_secs(15 * 60);
pub const ALBUM_TRACKS_REFRESH_TTL: Duration = Duration::from_secs(6 * 60 * 60);

impl<T> CachedEntry<T> {
    pub fn new(value: T) -> Self {
        Self {
            fetched_at: now_epoch_secs(),
            value,
        }
    }
}

impl<T: Clone> CachedEntry<T> {
    pub fn fresh_value(&self, ttl: Duration) -> Option<T> {
        is_fresh(self.fetched_at, ttl).then(|| self.value.clone())
    }
}

impl CacheData {
    pub fn get_recent_playlist(&self, id: &str) -> Option<Playlist> {
        self.recent_playlists
            .get(id)
            .and_then(|entry| entry.fresh_value(ARTIST_PAGE_CACHE_TTL))
    }

    pub fn set_recent_playlist(&mut self, playlist: Playlist) {
        self.recent_playlists
            .retain(|_, entry| is_fresh(entry.fetched_at, ARTIST_PAGE_CACHE_TTL));
        self.recent_playlists
            .insert(playlist.id.clone(), CachedEntry::new(playlist));
    }

    pub fn get_playlists(&self) -> Option<Vec<Playlist>> {
        self.playlists
            .as_ref()
            .and_then(|entry| entry.fresh_value(LIBRARY_LIST_CACHE_TTL))
    }

    pub fn get_playlists_entry(&self) -> Option<CachedEntry<Vec<Playlist>>> {
        self.playlists.clone()
    }

    pub fn library_list_needs_refresh<T>(entry: &CachedEntry<T>) -> bool {
        !is_fresh(entry.fetched_at, LIBRARY_LIST_REFRESH_TTL)
    }

    pub fn set_playlists(&mut self, playlists: Vec<Playlist>) {
        self.playlists = Some(CachedEntry::new(playlists));
    }

    pub fn get_saved_albums(&self) -> Option<Vec<Album>> {
        self.saved_albums
            .as_ref()
            .and_then(|entry| entry.fresh_value(LIBRARY_LIST_CACHE_TTL))
    }

    pub fn get_saved_albums_entry(&self) -> Option<CachedEntry<Vec<Album>>> {
        self.saved_albums.clone()
    }

    pub fn set_saved_albums(&mut self, albums: Vec<Album>) {
        self.saved_albums = Some(CachedEntry::new(albums));
    }

    pub fn get_followed_artists(&self) -> Option<Vec<Artist>> {
        self.followed_artists
            .as_ref()
            .and_then(|entry| entry.fresh_value(FOLLOWED_ARTISTS_CACHE_TTL))
    }

    pub fn set_followed_artists(&mut self, artists: Vec<Artist>) {
        self.clear_cooldown("followed_artists");
        self.followed_artists = Some(CachedEntry::new(artists));
    }

    pub fn get_top_tracks(&self) -> Option<Vec<Track>> {
        self.top_tracks
            .as_ref()
            .and_then(|entry| entry.fresh_value(TOP_TRACKS_CACHE_TTL))
    }

    pub fn set_top_tracks(&mut self, tracks: Vec<Track>) {
        self.clear_cooldown("top_tracks");
        self.top_tracks = Some(CachedEntry::new(tracks));
    }

    pub fn get_top_artists(&self) -> Option<Vec<Artist>> {
        self.top_artists
            .as_ref()
            .and_then(|entry| entry.fresh_value(TOP_ARTISTS_CACHE_TTL))
    }

    pub fn set_top_artists(&mut self, artists: Vec<Artist>) {
        self.clear_cooldown("top_artists");
        self.top_artists = Some(CachedEntry::new(artists));
    }

    pub fn get_recently_played(&self) -> Option<Vec<Track>> {
        self.recently_played
            .as_ref()
            .and_then(|entry| entry.fresh_value(RECENTLY_PLAYED_CACHE_TTL))
    }

    pub fn set_recently_played(&mut self, tracks: Vec<Track>) {
        self.clear_cooldown("recently_played");
        self.recently_played = Some(CachedEntry::new(tracks));
    }

    pub fn get_whats_new(&self) -> Option<Vec<Album>> {
        self.whats_new
            .as_ref()
            .and_then(|entry| entry.fresh_value(WHATS_NEW_CACHE_TTL))
    }

    pub fn set_whats_new(&mut self, albums: Vec<Album>) {
        self.clear_cooldown("whats_new");
        self.whats_new = Some(CachedEntry::new(albums));
    }

    pub fn get_context_tracks(
        &self,
        context: &TrackListContext,
    ) -> Option<ContextTracksCacheEntry> {
        let ttl = context_cache_ttl(context)?;
        self.context_tracks
            .get(&context_cache_key(context)?)
            .and_then(|entry| entry.fresh_value(ttl))
    }

    pub fn get_context_tracks_entry(
        &self,
        context: &TrackListContext,
    ) -> Option<CachedEntry<ContextTracksCacheEntry>> {
        self.context_tracks
            .get(&context_cache_key(context)?)
            .cloned()
    }

    pub fn context_tracks_need_refresh(entry: &CachedEntry<ContextTracksCacheEntry>) -> bool {
        let ttl = context_refresh_ttl(&entry.value.context);
        !is_fresh(entry.fetched_at, ttl)
    }

    pub fn set_context_tracks(&mut self, context: TrackListContext, tracks: Vec<Track>) {
        let Some(key) = context_cache_key(&context) else {
            return;
        };
        self.context_tracks.insert(
            key,
            CachedEntry::new(ContextTracksCacheEntry { context, tracks }),
        );
    }

    pub fn invalidate_playlist_context(&mut self, playlist_id: &str) {
        self.context_tracks
            .remove(&format!("playlist:{playlist_id}"));
    }

    pub fn get_artist_page(&self, artist_id: &str) -> Option<ArtistPageData> {
        self.artist_pages
            .get(artist_id)
            .and_then(|entry| entry.fresh_value(ARTIST_PAGE_CACHE_TTL))
    }

    pub fn get_artist_page_entry(&self, artist_id: &str) -> Option<CachedEntry<ArtistPageData>> {
        self.artist_pages.get(artist_id).cloned()
    }

    pub fn artist_page_needs_album_refresh(entry: &CachedEntry<ArtistPageData>) -> bool {
        !is_fresh(entry.fetched_at, ARTIST_ALBUMS_REFRESH_TTL)
            || !artist_album_metadata_complete(&entry.value.albums)
    }

    pub fn set_artist_page(&mut self, artist_id: String, page: ArtistPageData) {
        self.clear_cooldown(&format!("artist_page:{artist_id}"));
        self.artist_pages.insert(artist_id, CachedEntry::new(page));
    }

    pub fn set_cooldown(&mut self, key: impl Into<String>, retry_after: Duration) {
        self.cooldowns.insert(
            key.into(),
            now_epoch_secs().saturating_add(retry_after.as_secs().max(1)),
        );
    }

    pub fn record_rate_limit_cooldown(
        &mut self,
        key: impl Into<String>,
        retry_after: Duration,
    ) -> Duration {
        let key = key.into();
        let failures = self
            .cooldown_failures
            .entry(key.clone())
            .and_modify(|count| *count = count.saturating_add(1))
            .or_insert(1);
        let safety_secs = 5u64
            .saturating_mul(2u64.saturating_pow(failures.saturating_sub(1).min(6)))
            .min(5 * 60);
        let cooldown = retry_after.saturating_add(Duration::from_secs(safety_secs));
        self.cooldowns.insert(
            key,
            now_epoch_secs().saturating_add(cooldown.as_secs().max(1)),
        );
        cooldown
    }

    pub fn cooldown_remaining(&mut self, key: &str) -> Option<Duration> {
        let until = *self.cooldowns.get(key)?;
        let now = now_epoch_secs();
        if until > now {
            Some(Duration::from_secs(until - now))
        } else {
            self.cooldowns.remove(key);
            None
        }
    }

    /// Whether there was anything to clear.
    pub fn clear_cooldown(&mut self, key: &str) -> bool {
        let cooldown = self.cooldowns.remove(key).is_some();
        let failures = self.cooldown_failures.remove(key).is_some();
        cooldown || failures
    }
}

pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The persisted value whatever its age: what a view shows while the fresh one loads.
pub fn stale_value<T: Clone>(entry: &Option<CachedEntry<T>>) -> Option<T> {
    entry.as_ref().map(|entry| entry.value.clone())
}

fn is_fresh(fetched_at: u64, ttl: Duration) -> bool {
    now_epoch_secs().saturating_sub(fetched_at) <= ttl.as_secs()
}

pub fn artist_album_metadata_complete(albums: &[Album]) -> bool {
    albums
        .iter()
        .all(|album| album.track_count.is_some() && album.group.is_some())
}

pub fn context_cache_key(context: &TrackListContext) -> Option<String> {
    match context.kind {
        TrackListContextKind::Playlist => Some(format!("playlist:{}", context.id)),
        TrackListContextKind::Album => Some(format!("album:{}", context.id)),
        TrackListContextKind::Generated
        | TrackListContextKind::LocalLibrary
        | TrackListContextKind::LocalPlaylist => None,
    }
}

fn context_cache_ttl(context: &TrackListContext) -> Option<Duration> {
    match context.kind {
        TrackListContextKind::Playlist => Some(PLAYLIST_TRACKS_CACHE_TTL),
        TrackListContextKind::Album => Some(ALBUM_TRACKS_CACHE_TTL),
        TrackListContextKind::Generated
        | TrackListContextKind::LocalLibrary
        | TrackListContextKind::LocalPlaylist => None,
    }
}

fn context_refresh_ttl(context: &TrackListContext) -> Duration {
    match context.kind {
        TrackListContextKind::Playlist => PLAYLIST_TRACKS_REFRESH_TTL,
        TrackListContextKind::Album => ALBUM_TRACKS_REFRESH_TTL,
        TrackListContextKind::Generated
        | TrackListContextKind::LocalLibrary
        | TrackListContextKind::LocalPlaylist => Duration::MAX,
    }
}

fn default_language() -> String {
    "en".to_string()
}

#[derive(Serialize, Deserialize, Clone)]
pub struct LibraryConfig {
    #[serde(default = "default_auto_update")]
    pub auto_update: bool,
    #[serde(default)]
    pub recent_searches: Vec<String>,
    #[serde(default)]
    pub pinned: Vec<String>,
    #[serde(default)]
    pub folders: Vec<Folder>,
    /// Ids of the Spotify folders left expanded in the sidebar. The folders themselves come
    /// from Spotify; this is the only part of them echo stores.
    #[serde(default)]
    pub open_spotify_folders: Vec<String>,
    /// Order the user dragged folders, and the rows inside Spotify folders, into. Rows are
    /// compared with the rows beside them only; ones not listed follow in their usual order.
    /// Purely echo's: nothing here is sent to Spotify.
    #[serde(default)]
    pub library_order: Vec<String>,
    #[serde(default)]
    pub sort_mode: SortMode,
    /// Explicit ordering of the loose (unpinned, unfoldered) playlists, written by drag
    /// reordering in the desktop app. Applies under `SortMode::Default`; playlists not listed
    /// keep their API order after the listed ones.
    #[serde(default)]
    pub playlist_order: Vec<String>,
    /// The theme in effect when the config was last saved. Since themes are chosen per
    /// appearance (`dark_theme` / `light_theme`), this is only read to migrate configs written
    /// before those existed; it is still written so an older echo opens with the same look.
    #[serde(default)]
    pub active_theme: Option<String>,
    /// Dark, light, or follow the system. `None` until the first run with this setting, when
    /// it is filled in from `active_theme` (see `theme::migrate_selection`).
    #[serde(default)]
    pub theme_mode: Option<ThemeMode>,
    /// The theme used while the appearance is dark.
    #[serde(default)]
    pub dark_theme: Option<String>,
    /// The theme used while the appearance is light.
    #[serde(default)]
    pub light_theme: Option<String>,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub cover_img_pixels: u32,
    #[serde(default)]
    pub condensed_lyrics_enabled: bool,
    #[serde(default = "default_vis_bins")]
    pub vis_bins: usize,
    #[serde(default = "default_enable_visualizer")]
    pub enable_visualizer: bool,
    #[serde(default)]
    pub local_music_dir: Option<PathBuf>,
    #[serde(default = "default_volume")]
    pub volume: u32,
    #[serde(default)]
    pub relative_line_numbers: bool,
    #[serde(default = "default_bitrate")]
    pub bitrate: u32,
    #[serde(default = "default_normalisation")]
    pub normalisation: bool,
    #[serde(default = "default_normalisation_pregain")]
    pub normalisation_pregain: f64,
    /// The picture behind the desktop app's immersive view.
    #[serde(default)]
    pub immersive_backdrop: BackdropMode,
    /// Desktop window geometry, so a resized window comes back the same size. `None` until the
    /// desktop app has been run and closed at least once.
    #[serde(default)]
    pub sidebar_width: Option<f32>,
    #[serde(default)]
    pub sidebar_collapsed: Option<bool>,
    /// The desktop app's docked right-hand panel, if one was open when it last closed.
    #[serde(default)]
    pub right_panel: Option<RightPanel>,
    /// One desktop dock width, shared by queue and lyrics.
    #[serde(default)]
    pub right_panel_width: Option<f32>,
    #[serde(default)]
    pub window_bounds: Option<WindowBoundsConfig>,
    /// The desktop close button hides the window to the tray and keeps playing.
    #[serde(default = "default_close_to_tray")]
    pub close_to_tray: bool,
    /// The `time_range` window used by the Top Tracks / Top Artists browse lists.
    #[serde(default)]
    pub top_items_range: crate::models::TopItemsRange,
    /// Remembered shuffle/repeat per Spotify playlist id, restored when that playlist starts
    /// playing. Kept last so the TOML tables serialize after the scalar fields.
    #[serde(default)]
    pub playlist_playback: std::collections::HashMap<String, PlaylistPlaybackPref>,
}

/// One playlist's remembered shuffle/repeat, applied to the device when it starts playing.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PlaylistPlaybackPref {
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default = "default_repeat_off")]
    pub repeat: String, // "Off" | "Context" | "Track"
}

fn default_repeat_off() -> String {
    "Off".to_string()
}

/// A saved desktop window rectangle, in logical pixels.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct WindowBoundsConfig {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

fn default_volume() -> u32 {
    100
}

fn default_bitrate() -> u32 {
    320
}

fn default_normalisation() -> bool {
    true
}

fn default_normalisation_pregain() -> f64 {
    3.0
}

fn default_enable_visualizer() -> bool {
    false
}

fn default_vis_bins() -> usize {
    9
}

fn default_close_to_tray() -> bool {
    true
}

fn default_auto_update() -> bool {
    true
}

impl Default for LibraryConfig {
    fn default() -> Self {
        Self {
            auto_update: default_auto_update(),
            recent_searches: Vec::new(),
            pinned: vec![],
            folders: vec![],
            open_spotify_folders: vec![],
            library_order: vec![],
            sort_mode: SortMode::default(),
            playlist_order: vec![],
            active_theme: None,
            theme_mode: None,
            dark_theme: None,
            light_theme: None,
            language: "en".to_string(),
            cover_img_pixels: 0,
            condensed_lyrics_enabled: false,
            vis_bins: 7,
            enable_visualizer: false,
            local_music_dir: None,
            volume: 100,
            relative_line_numbers: false,
            bitrate: 320,
            normalisation: true,
            normalisation_pregain: default_normalisation_pregain(),
            immersive_backdrop: BackdropMode::default(),
            sidebar_width: None,
            sidebar_collapsed: None,
            right_panel: None,
            right_panel_width: None,
            window_bounds: None,
            close_to_tray: true,
            top_items_range: crate::models::TopItemsRange::default(),
            playlist_playback: Default::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Folder {
    pub name: String,
    pub is_open: bool,
    pub playlists: Vec<String>,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub enum SortMode {
    #[default]
    Default,
    Alphabetical,
    Creator,
}

/// What the desktop app docks to the right of the main area.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RightPanel {
    Queue,
    Lyrics,
}

/// Whether a theme is a dark or a light one, and which of the two the app is showing.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Scheme {
    Dark,
    Light,
}

impl Scheme {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

/// The appearance setting: pinned to one scheme, or following the system's.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Auto,
    Dark,
    Light,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [Self::Auto, Self::Dark, Self::Light];

    /// The name saved in the config and typed after `:mode`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }

    /// The scheme this mode shows when the system is in `system`.
    pub fn scheme(self, system: Scheme) -> Scheme {
        match self {
            Self::Auto => system,
            Self::Dark => Scheme::Dark,
            Self::Light => Scheme::Light,
        }
    }
}

/// The backdrop modes the desktop app's immersive view can paint; the desktop crate owns the
/// painting, this is only the name that is saved and typed after `:backdrop`.
#[derive(Serialize, Deserialize, Default, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackdropMode {
    #[default]
    Lights,
    Mesh,
    Aurora,
    Vinyl,
    Nebula,
}

impl BackdropMode {
    pub const ALL: [BackdropMode; 5] = [
        Self::Lights,
        Self::Mesh,
        Self::Aurora,
        Self::Vinyl,
        Self::Nebula,
    ];

    /// The name saved in the config and typed after `:backdrop`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lights => "lights",
            Self::Mesh => "mesh",
            Self::Aurora => "aurora",
            Self::Vinyl => "vinyl",
            Self::Nebula => "nebula",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }
}

/// Root directory for echo's config, caches and local-library data.
///
/// Honors `ECHO_CONFIG_DIR` when set. Under `cfg(test)` — echo-core's own unit tests — it
/// falls back to a per-process temp directory: tests exercise intents and commands that
/// save, and must never touch the real `~/.config/echo`.
pub fn echo_config_root() -> PathBuf {
    if let Ok(dir) = env::var("ECHO_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("echo-test-config-{}", std::process::id()))
    }
    #[cfg(not(test))]
    {
        let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        path.push("echo");
        path
    }
}

/// Path for a debug log file, inside `logs/` under [`echo_config_root`].
///
/// Creates the directory so callers can write directly. Log writes must not use relative
/// paths: a GUI launch has no useful working directory (a Start Menu shortcut lands in the
/// install dir), so those writes would scatter into the install tree or vanish entirely.
pub fn debug_log_path(name: impl AsRef<Path>) -> PathBuf {
    let dir = echo_config_root().join("logs");
    let _ = fs::create_dir_all(&dir);
    dir.join(name)
}

impl AppConfig {
    pub fn clear_auth_tokens() -> Result<()> {
        let mut config = Self::load();
        config.auth_tokens = None;
        config.save()
    }

    pub fn config_path() -> PathBuf {
        echo_config_root().join("config.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(contents) = fs::read_to_string(&path) {
            toml::from_str(&contents).unwrap_or_default()
        } else {
            Self::default()
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let toml_str = toml::to_string_pretty(self)?;
        fs::write(path, toml_str)?;
        Ok(())
    }

    pub fn cache_path() -> PathBuf {
        echo_config_root().join("cache.json")
    }

    /// Reads the process-wide cache in place, under its lock: clone out only what is needed,
    /// and never call back into the cache or await inside `read`. Reads never touch the disk
    /// after the first load.
    pub fn with_cache<R>(read: impl FnOnce(&CacheData) -> R) -> R {
        cache_file().read(read)
    }

    /// One cached tracklist, whatever its age, marked as used so it is the last to be evicted.
    pub fn context_tracks_entry(
        context: &TrackListContext,
    ) -> Option<CachedEntry<ContextTracksCacheEntry>> {
        let key = context_cache_key(context)?;
        cache_file().read_and_touch(CacheSection::ContextTracks, &key, |cache| {
            cache.context_tracks.get(&key).cloned()
        })
    }

    /// One cached artist page, whatever its age, marked as used so it is the last to be
    /// evicted.
    pub fn artist_page_entry(artist_id: &str) -> Option<CachedEntry<ArtistPageData>> {
        cache_file().read_and_touch(CacheSection::ArtistPages, artist_id, |cache| {
            cache.get_artist_page_entry(artist_id)
        })
    }

    /// What is left of `key`'s persisted cooldown. An expired one is dropped from the shared
    /// cache, not just from a copy, so it is not checked again.
    pub fn cooldown_remaining(key: &str) -> Option<Duration> {
        cache_file().update_if_changed(|cache| {
            let had_cooldown = cache.cooldowns.contains_key(key);
            let remaining = cache.cooldown_remaining(key);
            (remaining, had_cooldown && remaining.is_none())
        })
    }

    /// Clears `key`'s cooldown and failure count, scheduling a write only if there was one.
    pub fn clear_cooldown(key: &str) {
        cache_file().update_if_changed(|cache| ((), cache.clear_cooldown(key)));
    }

    /// The only way to change the cache: `update` runs under the lock on the single
    /// in-process copy, which is written out a few seconds after changes stop (see
    /// [`CACHE_FLUSH_QUIET`]). Callers must never keep a copy of a value across an await and
    /// write it back, or they revert every other writer.
    pub fn update_cache<R>(update: impl FnOnce(&mut CacheData) -> R) -> R {
        cache_file().update_if_changed(|cache| (update(cache), true))
    }

    /// [`Self::update_cache`] for changes that cannot be fetched again, such as likes on local
    /// files: written before returning rather than after the quiet period.
    pub fn update_cache_now<R>(update: impl FnOnce(&mut CacheData) -> R) -> R {
        let file = cache_file();
        let result = file.update_if_changed(|cache| (update(cache), true));
        let _ = file.flush();
        result
    }

    /// Writes any change still waiting for the quiet period. Called on the way out of the
    /// app; a no-op when the cache was never loaded or nothing changed.
    pub fn flush_cache() {
        if let Some(file) = CACHE_FILE.get() {
            let _ = file.flush();
        }
    }

    pub fn local_library_path() -> PathBuf {
        echo_config_root().join("local_library.json")
    }

    pub fn load_local_library() -> LocalLibrary {
        let path = Self::local_library_path();
        if let Ok(contents) = fs::read_to_string(&path) {
            serde_json::from_str(&contents).unwrap_or_default()
        } else {
            LocalLibrary::default()
        }
    }

    pub fn save_local_library(library: &LocalLibrary) -> Result<()> {
        let path = Self::local_library_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let contents = serde_json::to_string_pretty(library)?;
        fs::write(path, contents)?;
        Ok(())
    }

    pub fn local_playlists_path() -> PathBuf {
        echo_config_root().join("local_playlists.json")
    }

    pub fn load_local_playlists() -> LocalPlaylists {
        let path = Self::local_playlists_path();
        if let Ok(contents) = fs::read_to_string(&path) {
            serde_json::from_str(&contents).unwrap_or_default()
        } else {
            LocalPlaylists::default()
        }
    }

    pub fn save_local_playlists(playlists: &LocalPlaylists) -> Result<()> {
        let path = Self::local_playlists_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let contents = serde_json::to_string_pretty(playlists)?;
        fs::write(path, contents)?;
        Ok(())
    }

    pub fn local_artwork_dir() -> PathBuf {
        echo_config_root().join("local_artwork")
    }
}

/// How long `cache.json` waits for changes to stop before it is written, so a burst (a What's
/// New walk, a Liked Songs walk, a page of rate-limit bookkeeping) costs one write.
const CACHE_FLUSH_QUIET: Duration = Duration::from_secs(5);
/// The longest any change waits, so a steady trickle of changes is still written. This is
/// what a crash can lose; all of it can be fetched from Spotify again, and the one thing that
/// cannot goes through [`AppConfig::update_cache_now`].
const CACHE_FLUSH_MAX_DELAY: Duration = Duration::from_secs(30);

static CACHE_FILE: OnceLock<CacheFile> = OnceLock::new();

fn cache_file() -> &'static CacheFile {
    static FLUSHER: Once = Once::new();
    let file = CACHE_FILE.get_or_init(|| CacheFile::open(AppConfig::cache_path()));
    FLUSHER.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("cache-flush".into())
            .spawn(|| file.run_flusher());
    });
    file
}

/// Whether the in-memory cache holds changes `cache.json` does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    Clean,
    Dirty { first: Instant, last: Instant },
}

impl Pending {
    fn mark(&mut self, now: Instant) {
        *self = match *self {
            Self::Clean => Self::Dirty {
                first: now,
                last: now,
            },
            Self::Dirty { first, .. } => Self::Dirty { first, last: now },
        };
    }

    fn due_at(self) -> Option<Instant> {
        match self {
            Self::Clean => None,
            Self::Dirty { first, last } => {
                Some((last + CACHE_FLUSH_QUIET).min(first + CACHE_FLUSH_MAX_DELAY))
            }
        }
    }
}

/// The most tracklists and artist pages `cache.json` keeps. Every entry, however old, is
/// shown while its refresh loads (or when the refresh fails), so none is dropped for age;
/// past these counts the least recently used go. What's New alone fills up to 50 artist
/// pages, so that cap leaves room for as many again browsed by hand.
const CONTEXT_TRACKS_CAP: usize = 100;
const ARTIST_PAGES_CAP: usize = 150;

#[derive(Clone, Copy)]
enum CacheSection {
    ContextTracks,
    ArtistPages,
}

/// When each tracklist and artist page was last read this run. Not persisted: an entry
/// not read since launch counts as used when it was fetched.
#[derive(Default)]
struct LastUsed {
    context_tracks: HashMap<String, u64>,
    artist_pages: HashMap<String, u64>,
}

impl LastUsed {
    fn section(&mut self, section: CacheSection) -> &mut HashMap<String, u64> {
        match section {
            CacheSection::ContextTracks => &mut self.context_tracks,
            CacheSection::ArtistPages => &mut self.artist_pages,
        }
    }
}

struct CacheStore {
    data: CacheData,
    last_used: LastUsed,
    pending: Pending,
}

impl CacheStore {
    fn evict_least_recently_used(&mut self) {
        evict_beyond(
            &mut self.data.context_tracks,
            &mut self.last_used.context_tracks,
            CONTEXT_TRACKS_CAP,
        );
        evict_beyond(
            &mut self.data.artist_pages,
            &mut self.last_used.artist_pages,
            ARTIST_PAGES_CAP,
        );
    }
}

fn evict_beyond<V>(
    entries: &mut HashMap<String, CachedEntry<V>>,
    last_used: &mut HashMap<String, u64>,
    cap: usize,
) {
    let excess = entries.len().saturating_sub(cap);
    if excess == 0 {
        return;
    }
    let mut by_use: Vec<(u64, String)> = entries
        .iter()
        .map(|(key, entry)| {
            let used = last_used.get(key).copied().unwrap_or_default();
            (entry.fetched_at.max(used), key.clone())
        })
        .collect();
    by_use.sort_unstable();
    for (_, key) in by_use.into_iter().take(excess) {
        entries.remove(&key);
        last_used.remove(&key);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum FlushOutcome {
    Clean,
    Unchanged,
    Written,
}

struct CacheFile {
    path: PathBuf,
    store: Mutex<CacheStore>,
    /// A hash of what the file holds. Taken before `store` and held through the write, so
    /// writes land in the order their contents were taken.
    on_disk: Mutex<Option<u64>>,
    changed: Condvar,
}

impl CacheFile {
    fn open(path: PathBuf) -> Self {
        let bytes = fs::read(&path).ok();
        let data = bytes
            .as_deref()
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            store: Mutex::new(CacheStore {
                data,
                last_used: LastUsed::default(),
                pending: Pending::Clean,
            }),
            on_disk: Mutex::new(bytes.as_deref().map(content_hash)),
            changed: Condvar::new(),
        }
    }

    fn store(&self) -> MutexGuard<'_, CacheStore> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read<R>(&self, read: impl FnOnce(&CacheData) -> R) -> R {
        read(&self.store().data)
    }

    fn read_and_touch<R>(
        &self,
        section: CacheSection,
        key: &str,
        read: impl FnOnce(&CacheData) -> R,
    ) -> R {
        let mut store = self.store();
        let cached = match section {
            CacheSection::ContextTracks => store.data.context_tracks.contains_key(key),
            CacheSection::ArtistPages => store.data.artist_pages.contains_key(key),
        };
        if cached {
            store
                .last_used
                .section(section)
                .insert(key.to_string(), now_epoch_secs());
        }
        read(&store.data)
    }

    /// Runs `update`, which also says whether it changed anything worth writing.
    fn update_if_changed<R>(&self, update: impl FnOnce(&mut CacheData) -> (R, bool)) -> R {
        let mut store = self.store();
        let (result, changed) = update(&mut store.data);
        if changed {
            store.evict_least_recently_used();
            store.pending.mark(Instant::now());
            self.changed.notify_one();
        }
        result
    }

    fn flush(&self) -> Result<FlushOutcome> {
        let mut on_disk = self.on_disk.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = {
            let mut store = self.store();
            if store.pending == Pending::Clean {
                return Ok(FlushOutcome::Clean);
            }
            store.pending = Pending::Clean;
            serde_json::to_vec(&store.data)?
        };
        let hash = content_hash(&bytes);
        if *on_disk == Some(hash) {
            return Ok(FlushOutcome::Unchanged);
        }
        if let Err(error) = write_atomically(&self.path, &bytes) {
            self.store().pending.mark(Instant::now());
            self.changed.notify_one();
            return Err(error);
        }
        *on_disk = Some(hash);
        Ok(FlushOutcome::Written)
    }

    fn run_flusher(&self) {
        let mut store = self.store();
        loop {
            let Some(due) = store.pending.due_at() else {
                store = self
                    .changed
                    .wait(store)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let now = Instant::now();
            if now < due {
                store = self
                    .changed
                    .wait_timeout(store, due - now)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
                continue;
            }
            drop(store);
            let _ = self.flush();
            store = self.store();
        }
    }
}

fn content_hash(bytes: &[u8]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Writes beside `path` first, so an interrupted write leaves the previous file intact.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, path)?;
    Ok(())
}

/// Maps and sets are written in key order so an unchanged cache serialises to the same bytes,
/// which is what lets [`CacheFile::flush`] skip the write.
fn sorted_map<V: Serialize, S: serde::Serializer>(
    map: &HashMap<String, V>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    map.iter().collect::<BTreeMap<_, _>>().serialize(serializer)
}

fn sorted_set<S: serde::Serializer>(
    set: &HashSet<String>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    set.iter().collect::<BTreeSet<_>>().serialize(serializer)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Theme {
    /// `"dark"` or `"light"`: which appearance the theme belongs to. Themes without it are
    /// sorted by a `-dark` / `-light` file-name suffix, then by how bright the background is
    /// (see `theme::scheme_of`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub primary: String,
    pub secondary: String,
    pub background: String,
    /// Elevated panels: menus, modals, popovers. Themes without one get `Reset`, which the
    /// desktop maps to a fixed near-window panel color.
    #[serde(default = "default_surface")]
    pub surface: String,
    pub text: String,
    pub text_muted: String,
    pub highlight_bg: String,
    pub highlight_fg: String,
    pub error: String,
    /// Desktop-only derived colors (`[desktop]` table): washes, borders and hover tints the
    /// GPUI frontend paints. Every key is optional — a missing key is computed from the base
    /// slots with the same blend math the bundled themes were generated with, so hand-written
    /// themes without this table look identical. See `echo-desktop/src/theme.rs` for the keys.
    #[serde(default)]
    pub desktop: std::collections::HashMap<String, String>,
    /// The same derived colors written as top-level keys — the bundled themes' flat layout.
    /// Merged into the overrides beneath any `[desktop]` entries.
    #[serde(default, flatten)]
    pub extra: std::collections::HashMap<String, String>,
}

fn default_surface() -> String {
    "Reset".to_string()
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            mode: None,
            primary: "Cyan".to_string(),
            secondary: "Yellow".to_string(),
            background: "Reset".to_string(),
            surface: default_surface(),
            text: "White".to_string(),
            text_muted: "DarkGray".to_string(),
            highlight_bg: "White".to_string(),
            highlight_fg: "Black".to_string(),
            error: "Red".to_string(),
            desktop: std::collections::HashMap::new(),
            extra: std::collections::HashMap::new(),
        }
    }
}

pub fn user_theme_dir() -> PathBuf {
    echo_config_root().join("themes")
}

pub fn workspace_theme_dir() -> PathBuf {
    // The manifest dir is crates/echo-core; themes/ lives at the workspace root.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../themes")
}

const BUNDLED_DEFAULT_THEME: &str = include_str!("../../../themes/echo.toml");

pub fn bundled_default_theme() -> Theme {
    toml::from_str::<Theme>(BUNDLED_DEFAULT_THEME).unwrap_or_else(|_| Theme::default())
}

fn app_theme_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Ok(exe_path) = env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        dirs.push(exe_dir.join("themes"));

        if exe_dir.file_name().and_then(|name| name.to_str()) == Some("MacOS")
            && let Some(contents_dir) = exe_dir.parent()
        {
            dirs.push(contents_dir.join("Resources").join("themes"));
        }
    }

    dirs.push(workspace_theme_dir());
    dedupe_paths(dirs)
}

fn dedupe_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut deduped = Vec::new();
    for path in paths {
        if !deduped.iter().any(|existing| existing == &path) {
            deduped.push(path);
        }
    }
    deduped
}

pub fn load_themes() -> Result<HashMap<String, Theme>> {
    load_themes_from_paths(app_theme_dirs(), user_theme_dir())
}

fn load_themes_from_paths(
    app_theme_dirs: Vec<PathBuf>,
    user_theme_dir: PathBuf,
) -> Result<HashMap<String, Theme>> {
    let mut themes = HashMap::new();

    // Packaged/dev themes are read-only app themes. User themes are loaded after
    // them, but duplicate names are exposed as `user/<name>` instead of shadowing
    // the app theme. The bundled echo theme pre-seeds the map (and is the default),
    // so a working theme always exists even with no theme dirs on disk.
    themes.insert("echo".to_string(), bundled_default_theme());
    for dir in app_theme_dirs {
        load_themes_from_dir(&mut themes, dir, DuplicateTheme::Replace)?;
    }

    fs::create_dir_all(&user_theme_dir)?;
    load_themes_from_dir(&mut themes, user_theme_dir, DuplicateTheme::NamespaceUser)?;

    if themes.is_empty() {
        themes.insert("echo".to_string(), bundled_default_theme());
    }

    Ok(themes)
}

#[derive(Clone, Copy)]
enum DuplicateTheme {
    Replace,
    NamespaceUser,
}

fn load_themes_from_dir(
    themes: &mut HashMap<String, Theme>,
    path: PathBuf,
    duplicate_theme: DuplicateTheme,
) -> Result<()> {
    if path.exists() {
        for entry in fs::read_dir(&path)?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("toml")
                && let Some(file_stem) = path.file_stem().and_then(|s| s.to_str())
                && let Ok(contents) = fs::read_to_string(&path)
                && let Ok(theme) = toml::from_str::<Theme>(&contents)
            {
                let theme_name = match duplicate_theme {
                    DuplicateTheme::Replace => file_stem.to_string(),
                    DuplicateTheme::NamespaceUser if themes.contains_key(file_stem) => {
                        format!("user/{}", file_stem)
                    }
                    DuplicateTheme::NamespaceUser => file_stem.to_string(),
                };
                themes.insert(theme_name, theme);
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn right_panel_width_defaults_and_survives_panel_switches() {
        let mut config: LibraryConfig = toml::from_str("sidebar_width = 250.0").unwrap();
        assert_eq!(config.right_panel_width, None);
        config.right_panel_width = Some(235.0);
        for panel in [Some(RightPanel::Queue), Some(RightPanel::Lyrics), None] {
            config.right_panel = panel;
            let decoded: LibraryConfig =
                toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
            assert_eq!(decoded.right_panel_width, Some(235.0));
            assert_eq!(decoded.sidebar_width, Some(250.0));
            assert_eq!(decoded.right_panel, panel);
        }
    }

    #[test]
    fn update_cache_keeps_every_writers_fields() {
        AppConfig::update_cache(|cache| cache.cooldown_failures.insert("first".into(), 1));
        AppConfig::update_cache(|cache| cache.cooldown_failures.insert("second".into(), 2));
        AppConfig::with_cache(|cache| {
            assert_eq!(cache.cooldown_failures.get("first"), Some(&1));
            assert_eq!(cache.cooldown_failures.get("second"), Some(&2));
        });
        AppConfig::flush_cache();
        let on_disk = CacheFile::open(AppConfig::cache_path())
            .store()
            .data
            .clone();
        assert_eq!(on_disk.cooldown_failures.get("first"), Some(&1));
        assert_eq!(on_disk.cooldown_failures.get("second"), Some(&2));
    }

    fn temp_cache_file(name: &str) -> CacheFile {
        let dir = unique_temp_dir(name);
        fs::create_dir_all(&dir).unwrap();
        CacheFile::open(dir.join("cache.json"))
    }

    fn insert_cooldown(file: &CacheFile, key: &str) {
        file.update_if_changed(|cache| (cache.cooldowns.insert(key.into(), 1), true));
    }

    #[test]
    fn pending_writes_wait_for_quiet_but_never_past_the_max_delay() {
        let start = Instant::now();
        let mut pending = Pending::Clean;
        assert_eq!(pending.due_at(), None);
        pending.mark(start);
        assert_eq!(pending.due_at(), Some(start + CACHE_FLUSH_QUIET));
        let later = start + Duration::from_secs(3);
        pending.mark(later);
        assert_eq!(pending.due_at(), Some(later + CACHE_FLUSH_QUIET));
        let mut at = later;
        while at < start + CACHE_FLUSH_MAX_DELAY {
            at += Duration::from_secs(1);
            pending.mark(at);
        }
        assert_eq!(pending.due_at(), Some(start + CACHE_FLUSH_MAX_DELAY));
    }

    #[test]
    fn a_burst_of_changes_is_written_once() {
        let file = temp_cache_file("cache-burst");
        for n in 0..20 {
            insert_cooldown(&file, &format!("key-{n}"));
        }
        assert!(!file.path.exists());
        assert_eq!(file.flush().unwrap(), FlushOutcome::Written);
        assert_eq!(file.flush().unwrap(), FlushOutcome::Clean);
        let on_disk = CacheFile::open(file.path.clone());
        assert_eq!(on_disk.read(|cache| cache.cooldowns.len()), 20);
    }

    #[test]
    fn nothing_is_written_when_nothing_changed() {
        let file = temp_cache_file("cache-unchanged");
        insert_cooldown(&file, "key");
        assert_eq!(file.flush().unwrap(), FlushOutcome::Written);
        fs::write(&file.path, "untouched").unwrap();

        file.update_if_changed(|cache| ((), cache.clear_cooldown("absent")));
        assert_eq!(file.flush().unwrap(), FlushOutcome::Clean);
        insert_cooldown(&file, "key");
        assert_eq!(file.flush().unwrap(), FlushOutcome::Unchanged);
        assert_eq!(fs::read_to_string(&file.path).unwrap(), "untouched");
    }

    #[test]
    fn an_unchanged_cache_file_is_not_rewritten_after_a_restart() {
        let file = temp_cache_file("cache-restart");
        for n in 0..16 {
            insert_cooldown(&file, &format!("key-{n}"));
            file.update_if_changed(|cache| (cache.liked_tracks.insert(format!("track-{n}")), true));
        }
        file.flush().unwrap();

        let reopened = CacheFile::open(file.path.clone());
        reopened.update_if_changed(|_| ((), true));
        assert_eq!(reopened.flush().unwrap(), FlushOutcome::Unchanged);
    }

    #[test]
    fn a_failed_write_keeps_the_previous_file_and_is_retried() {
        let file = temp_cache_file("cache-interrupted");
        insert_cooldown(&file, "first");
        file.flush().unwrap();
        let previous = fs::read(&file.path).unwrap();

        let temporary = file.path.with_extension("json.tmp");
        fs::create_dir(&temporary).unwrap();
        insert_cooldown(&file, "second");
        assert!(file.flush().is_err());
        assert_eq!(fs::read(&file.path).unwrap(), previous);
        assert!(file.store().pending.due_at().is_some());

        fs::remove_dir(&temporary).unwrap();
        assert_eq!(file.flush().unwrap(), FlushOutcome::Written);
        let on_disk = CacheFile::open(file.path.clone());
        assert!(on_disk.read(|cache| cache.cooldowns.contains_key("second")));
    }

    #[test]
    fn flush_cache_writes_pending_changes_without_waiting() {
        let key = "flush_cache_writes_pending_changes";
        AppConfig::update_cache(|cache| cache.cooldown_failures.insert(key.into(), 7));
        AppConfig::flush_cache();
        let on_disk = CacheFile::open(AppConfig::cache_path());
        assert_eq!(
            on_disk.read(|cache| cache.cooldown_failures.get(key).copied()),
            Some(7)
        );
    }

    #[test]
    fn a_cache_file_from_an_older_echo_still_loads() {
        let dir = unique_temp_dir("cache-old-format");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cache.json");
        fs::write(
            &path,
            r#"{"cooldowns":{"z":5,"a":6},"liked_tracks":["local:b","spotify-a"],
            "context_tracks":{"album:x":{"fetched_at":10,"value":{
                "context":{"kind":"Album","id":"x","title":"X","subtitle":"Y"},"tracks":[]}}},
            "whats_new":{"fetched_at":3,"value":[]}}"#,
        )
        .unwrap();
        let file = CacheFile::open(path);
        file.read(|cache| {
            assert_eq!(cache.cooldowns.get("a"), Some(&6));
            assert!(cache.liked_tracks.contains("local:b"));
            assert_eq!(cache.context_tracks["album:x"].fetched_at, 10);
            assert!(cache.whats_new.is_some());
            assert!(cache.artist_pages.is_empty());
        });
        file.update_if_changed(|_| ((), true));
        assert_eq!(file.flush().unwrap(), FlushOutcome::Written);
        let reopened = CacheFile::open(file.path.clone());
        reopened.read(|cache| assert_eq!(cache.context_tracks.len(), 1));
    }

    fn album_entry(id: &str, fetched_at: u64) -> CachedEntry<ContextTracksCacheEntry> {
        CachedEntry {
            fetched_at,
            value: ContextTracksCacheEntry {
                context: TrackListContext {
                    id: id.to_string(),
                    title: id.to_string(),
                    subtitle: String::new(),
                    owner_id: None,
                    image_url: None,
                    kind: TrackListContextKind::Album,
                },
                tracks: Vec::new(),
            },
        }
    }

    #[test]
    fn tracklists_are_kept_whatever_their_age_until_the_cap_then_least_recently_used_go() {
        let file = temp_cache_file("cache-evict-contexts");
        file.update_if_changed(|cache| {
            for n in 0..CONTEXT_TRACKS_CAP as u64 {
                cache
                    .context_tracks
                    .insert(format!("album:{n}"), album_entry(&n.to_string(), n + 1));
            }
            ((), true)
        });
        assert_eq!(
            file.read(|cache| cache.context_tracks.len()),
            CONTEXT_TRACKS_CAP
        );

        file.read_and_touch(CacheSection::ContextTracks, "album:0", |_| ());
        file.update_if_changed(|cache| {
            for n in 0..3 {
                let context = album_entry(&format!("new-{n}"), 0).value.context;
                cache.set_context_tracks(context, Vec::new());
            }
            ((), true)
        });
        file.read(|cache| {
            assert_eq!(cache.context_tracks.len(), CONTEXT_TRACKS_CAP);
            assert!(cache.context_tracks.contains_key("album:0"));
            for evicted in ["album:1", "album:2", "album:3"] {
                assert!(!cache.context_tracks.contains_key(evicted), "{evicted}");
            }
            assert!(cache.context_tracks.contains_key("album:4"));
            assert!(cache.context_tracks.contains_key("album:new-2"));
        });
    }

    #[test]
    fn artist_pages_beyond_the_cap_lose_the_least_recently_used() {
        let file = temp_cache_file("cache-evict-artists");
        file.update_if_changed(|cache| {
            for n in 0..=ARTIST_PAGES_CAP as u64 {
                let mut entry = artist_page_entry(Some(1), Duration::ZERO);
                entry.fetched_at = n + 1;
                cache.artist_pages.insert(format!("artist-{n}"), entry);
            }
            ((), true)
        });
        file.read(|cache| {
            assert_eq!(cache.artist_pages.len(), ARTIST_PAGES_CAP);
            assert!(!cache.artist_pages.contains_key("artist-0"));
            assert!(cache.artist_pages.contains_key("artist-1"));
        });
    }

    #[test]
    fn expired_cooldown_is_dropped_from_the_shared_cache() {
        let key = "expired_cooldown_is_dropped";
        AppConfig::update_cache(|cache| {
            cache
                .cooldowns
                .insert(key.into(), now_epoch_secs().saturating_sub(1))
        });
        assert!(AppConfig::cooldown_remaining(key).is_none());
        assert!(!AppConfig::with_cache(|cache| cache
            .cooldowns
            .contains_key(key)));
    }

    #[test]
    fn auto_update_defaults_on_and_round_trips() {
        assert!(LibraryConfig::default().auto_update);
        let mut config: LibraryConfig = toml::from_str("").unwrap();
        assert!(config.auto_update);
        for enabled in [false, true] {
            config.auto_update = enabled;
            let decoded: LibraryConfig =
                toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
            assert_eq!(decoded.auto_update, enabled);
        }
    }
    #[test]
    fn recent_searches_default_empty_and_round_trip() {
        let mut config: LibraryConfig = toml::from_str("").unwrap();
        assert!(config.recent_searches.is_empty());
        config.recent_searches = vec!["Echo".into(), "音乐".into()];
        let encoded = toml::to_string(&config).unwrap();
        let decoded: LibraryConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.recent_searches, config.recent_searches);
    }
    #[test]
    fn recent_playlist_cache_round_trips_and_expires_after_twenty_four_hours() {
        let playlist: Playlist = serde_json::from_value(
            serde_json::json!({"id":"p","name":"P","owner":"O","owner_id":"o","image_url":null}),
        )
        .unwrap();
        let mut cache = CacheData::default();
        cache.set_recent_playlist(playlist);
        let mut cache: CacheData =
            serde_json::from_str(&serde_json::to_string(&cache).unwrap()).unwrap();
        assert_eq!(cache.get_recent_playlist("p").unwrap().name, "P");
        cache.recent_playlists.get_mut("p").unwrap().fetched_at =
            now_epoch_secs() - ARTIST_PAGE_CACHE_TTL.as_secs() - 1;
        assert!(cache.get_recent_playlist("p").is_none());
        assert!(cache.get_recent_playlist("absent").is_none());
    }

    use super::*;
    use crate::models::AlbumGroup;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[allow(dead_code)]
    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("echo-{}-{}-{}", name, std::process::id(), nanos))
    }

    #[test]
    fn close_to_tray_defaults_on_from_toml_and_default() {
        let parsed: LibraryConfig = toml::from_str("").expect("empty library config parses");
        assert!(parsed.close_to_tray);
        assert!(LibraryConfig::default().close_to_tray);
        let parsed: LibraryConfig =
            toml::from_str("close_to_tray = false").expect("library config parses");
        assert!(!parsed.close_to_tray);
    }

    #[test]
    fn playlist_playback_prefs_survive_a_toml_round_trip() {
        let mut config = AppConfig::default();
        config.library.playlist_playback.insert(
            "playlist-1".to_string(),
            PlaylistPlaybackPref {
                shuffle: true,
                repeat: "Context".to_string(),
            },
        );

        let serialized = toml::to_string_pretty(&config).expect("config serializes");
        let parsed: AppConfig = toml::from_str(&serialized).expect("config parses back");

        assert_eq!(
            parsed.library.playlist_playback.get("playlist-1"),
            Some(&PlaylistPlaybackPref {
                shuffle: true,
                repeat: "Context".to_string(),
            })
        );
    }

    #[test]
    fn cached_entry_respects_ttl() {
        let mut entry = CachedEntry::new(vec!["track".to_string()]);
        assert_eq!(
            entry.fresh_value(Duration::from_secs(60)),
            Some(vec!["track".to_string()])
        );

        entry.fetched_at = now_epoch_secs().saturating_sub(120);
        assert_eq!(entry.fresh_value(Duration::from_secs(60)), None);
    }

    #[test]
    fn generated_contexts_are_not_persisted_as_track_contexts() {
        let mut cache = CacheData::default();
        let context = TrackListContext::generated("TOP_TRACKS", "Top Tracks");

        cache.set_context_tracks(context.clone(), Vec::new());

        assert!(cache.get_context_tracks(&context).is_none());
        assert!(cache.context_tracks.is_empty());
    }

    #[test]
    fn local_contexts_are_not_persisted_as_spotify_track_contexts() {
        let mut cache = CacheData::default();
        let library = TrackListContext::local_library();
        let playlist =
            TrackListContext::local_playlist("local-playlist:one".to_string(), "Local".to_string());

        cache.set_context_tracks(library.clone(), Vec::new());
        cache.set_context_tracks(playlist.clone(), Vec::new());

        assert!(cache.get_context_tracks(&library).is_none());
        assert!(cache.get_context_tracks(&playlist).is_none());
        assert!(cache.context_tracks.is_empty());
    }

    #[test]
    fn persistent_cooldown_reports_remaining_then_expires() {
        let mut cache = CacheData::default();
        cache.set_cooldown("top_tracks", Duration::from_secs(30));

        assert!(cache.cooldown_remaining("top_tracks").is_some());

        cache
            .cooldowns
            .insert("top_tracks".to_string(), now_epoch_secs().saturating_sub(1));
        assert!(cache.cooldown_remaining("top_tracks").is_none());
        assert!(!cache.cooldowns.contains_key("top_tracks"));
    }

    #[test]
    fn rate_limit_cooldown_adds_safety_and_backs_off() {
        let mut cache = CacheData::default();

        let first =
            cache.record_rate_limit_cooldown("artist_albums:artist", Duration::from_secs(30));
        let second =
            cache.record_rate_limit_cooldown("artist_albums:artist", Duration::from_secs(30));

        assert_eq!(first, Duration::from_secs(35));
        assert_eq!(second, Duration::from_secs(40));

        cache.clear_cooldown("artist_albums:artist");
        assert!(!cache.cooldown_failures.contains_key("artist_albums:artist"));
    }

    fn artist_page_entry(track_count: Option<u32>, age: Duration) -> CachedEntry<ArtistPageData> {
        let mut entry = CachedEntry::new(ArtistPageData {
            artist_id: "artist".to_string(),
            artist_name: "Artist".to_string(),
            image_url: None,
            albums: vec![Album {
                id: "album".to_string(),
                name: "Album".to_string(),
                artists: "Artist".to_string(),
                image_url: None,
                thumb_url: None,
                release_year: "2024".to_string(),
                release_date: None,
                track_count,
                group: track_count.map(|_| AlbumGroup::Album),
            }],
            top_tracks: Vec::new(),
            chips: Default::default(),
        });
        entry.fetched_at = now_epoch_secs().saturating_sub(age.as_secs());
        entry
    }

    #[test]
    fn artist_album_cache_missing_track_counts_requires_refresh() {
        let entry = artist_page_entry(None, Duration::from_secs(60));

        assert!(CacheData::artist_page_needs_album_refresh(&entry));
    }

    #[test]
    fn artist_album_cache_missing_group_requires_refresh() {
        let mut entry = artist_page_entry(Some(12), Duration::from_secs(60));
        entry.value.albums[0].group = None;

        assert!(CacheData::artist_page_needs_album_refresh(&entry));
    }

    #[test]
    fn artist_album_cache_recent_complete_entry_does_not_refresh() {
        let entry = artist_page_entry(Some(12), Duration::from_secs(60));

        assert!(!CacheData::artist_page_needs_album_refresh(&entry));
    }

    #[test]
    fn artist_album_cache_soft_stale_entry_requires_refresh() {
        let entry = artist_page_entry(Some(12), ARTIST_ALBUMS_REFRESH_TTL + Duration::from_secs(1));

        assert!(CacheData::artist_page_needs_album_refresh(&entry));
    }

    #[test]
    fn expired_artist_page_entry_can_still_be_read_for_display() {
        let mut cache = CacheData::default();
        let mut entry = artist_page_entry(Some(12), ARTIST_PAGE_CACHE_TTL + Duration::from_secs(1));
        entry.value.albums[0].name = "Cached Album".to_string();
        cache
            .artist_pages
            .insert("artist".to_string(), entry.clone());

        assert!(cache.get_artist_page("artist").is_none());
        assert_eq!(
            cache.get_artist_page_entry("artist").and_then(|entry| entry
                .value
                .albums
                .first()
                .map(|album| album.name.clone())),
            Some("Cached Album".to_string())
        );
    }

    #[test]
    fn library_list_soft_stale_entry_requires_refresh() {
        let mut entry = CachedEntry::new(vec![Playlist {
            description: None,
            public: None,
            collaborative: false,
            track_count: None,
            snapshot_id: None,
            id: "playlist".to_string(),
            name: "Playlist".to_string(),
            owner: "Owner".to_string(),
            owner_id: "owner".to_string(),
            image_url: None,
            thumb_url: None,
        }]);
        entry.fetched_at = now_epoch_secs().saturating_sub(LIBRARY_LIST_REFRESH_TTL.as_secs() + 1);

        assert!(CacheData::library_list_needs_refresh(&entry));
    }

    #[test]
    fn recent_library_list_entry_does_not_refresh() {
        let entry = CachedEntry::new(Vec::<Playlist>::new());

        assert!(!CacheData::library_list_needs_refresh(&entry));
    }

    #[test]
    fn expired_context_track_entry_can_still_be_read_for_display() {
        let mut cache = CacheData::default();
        let context = TrackListContext::playlist(
            "playlist".to_string(),
            "Playlist".to_string(),
            "Owner".to_string(),
            "owner".to_string(),
            None,
        );
        cache.set_context_tracks(context.clone(), Vec::new());
        let key = context_cache_key(&context).expect("cacheable context");
        cache
            .context_tracks
            .get_mut(&key)
            .expect("context cache entry")
            .fetched_at = now_epoch_secs().saturating_sub(PLAYLIST_TRACKS_CACHE_TTL.as_secs() + 1);

        assert!(cache.get_context_tracks(&context).is_none());
        assert!(cache.get_context_tracks_entry(&context).is_some());
    }

    #[test]
    fn playlist_context_soft_stale_entry_requires_refresh() {
        let context = TrackListContext::playlist(
            "playlist".to_string(),
            "Playlist".to_string(),
            "Owner".to_string(),
            "owner".to_string(),
            None,
        );
        let mut entry = CachedEntry::new(ContextTracksCacheEntry {
            context,
            tracks: Vec::new(),
        });
        entry.fetched_at =
            now_epoch_secs().saturating_sub(PLAYLIST_TRACKS_REFRESH_TTL.as_secs() + 1);

        assert!(CacheData::context_tracks_need_refresh(&entry));
    }
}
