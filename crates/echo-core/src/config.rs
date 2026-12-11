use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, Once, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::models::{
    Album, Artist, ArtistPageData, LocalLibrary, LocalPlaylists, Playlist, Track, TrackListContext,
    TrackListContextKind,
};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AuthTokens {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct SpotifyCredentials {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct AppConfig {
    pub spotify_credentials: Option<SpotifyCredentials>,
    pub auth_tokens: Option<AuthTokens>,
    #[serde(default)]
    pub library: LibraryConfig,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct CacheData {
    #[serde(serialize_with = "sorted_set")]
    /// Liked-state hearts: Spotify ids, kept in step by the Liked Songs sync, plus `local:`
    /// ids, which only echo knows about.
    pub liked_tracks: HashSet<String>,
    pub playlists: Option<CachedEntry<Vec<Playlist>>>,
    /// The Spotify rootlist (playlist folders), so the sidebar opens with its folders in place.
    pub spotify_rootlist: Vec<crate::models::RootlistEntry>,
    pub saved_albums: Option<CachedEntry<Vec<Album>>>,
    pub followed_artists: Option<CachedEntry<Vec<Artist>>>,
    pub top_tracks: Option<CachedEntry<Vec<Track>>>,
    /// Only the default (medium) time range is persisted; other ranges live in the
    /// session cache alone.
    pub top_artists: Option<CachedEntry<Vec<Artist>>>,
    pub recently_played: Option<CachedEntry<Vec<Track>>>,
    pub recent_history: Option<CachedEntry<crate::home::RecentHistory>>,
    #[serde(serialize_with = "sorted_map")]
    pub recent_playlists: HashMap<String, CachedEntry<Playlist>>,
    pub whats_new: Option<CachedEntry<Vec<Album>>>,
    #[serde(serialize_with = "sorted_map")]
    pub context_tracks: HashMap<String, CachedEntry<ContextTracksCacheEntry>>,
    #[serde(serialize_with = "sorted_map")]
    pub artist_pages: HashMap<String, CachedEntry<ArtistPageData>>,
    #[serde(serialize_with = "sorted_map")]
    pub cooldowns: HashMap<String, u64>,
    #[serde(serialize_with = "sorted_map")]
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

fn context_refresh_ttl(context: &TrackListContext) -> Duration {
    match context.kind {
        TrackListContextKind::Playlist => PLAYLIST_TRACKS_REFRESH_TTL,
        TrackListContextKind::Album => ALBUM_TRACKS_REFRESH_TTL,
        TrackListContextKind::Generated
        | TrackListContextKind::LocalLibrary
        | TrackListContextKind::LocalPlaylist => Duration::MAX,
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct LibraryConfig {
    pub auto_update: bool,
    pub recent_searches: Vec<String>,
    pub pinned: Vec<String>,
    pub folders: Vec<Folder>,
    /// Ids of the Spotify folders left expanded in the sidebar. The folders themselves come
    /// from Spotify; this is the only part of them echo stores.
    pub open_spotify_folders: Vec<String>,
    /// Order the user dragged folders, and the rows inside Spotify folders, into. Rows are
    /// compared with the rows beside them only; ones not listed follow in their usual order.
    /// Purely echo's: nothing here is sent to Spotify.
    pub library_order: Vec<String>,
    pub sort_mode: SortMode,
    /// Explicit ordering of the loose (unpinned, unfoldered) playlists, written by drag
    /// reordering in the desktop app. Applies under `SortMode::Default`; playlists not listed
    /// keep their API order after the listed ones.
    pub playlist_order: Vec<String>,
    /// The theme in effect when the config was last saved. Since themes are chosen per
    /// appearance (`dark_theme` / `light_theme`), this is only read to migrate configs written
    /// before those existed; it is still written so an older echo opens with the same look.
    pub active_theme: Option<String>,
    /// Dark, light, or follow the system. `None` until the first run with this setting, when
    /// it is filled in from `active_theme` (see `theme::migrate_selection`).
    pub theme_mode: Option<ThemeMode>,
    /// The theme used while the appearance is dark.
    pub dark_theme: Option<String>,
    /// The theme used while the appearance is light.
    pub light_theme: Option<String>,
    pub language: String,
    pub cover_img_pixels: u32,
    pub condensed_lyrics_enabled: bool,
    pub vis_bins: usize,
    pub enable_visualizer: bool,
    pub local_music_dir: Option<PathBuf>,
    pub volume: u32,
    pub relative_line_numbers: bool,
    pub bitrate: u32,
    pub normalisation: bool,
    pub normalisation_pregain: f64,
    /// The picture behind the desktop app's immersive view.
    pub immersive_backdrop: BackdropMode,
    /// Desktop window geometry, so a resized window comes back the same size. `None` until the
    /// desktop app has been run and closed at least once.
    pub sidebar_width: Option<f32>,
    pub sidebar_collapsed: Option<bool>,
    /// The desktop app's docked right-hand panel, if one was open when it last closed.
    pub right_panel: Option<RightPanel>,
    /// One desktop dock width, shared by queue and lyrics.
    pub right_panel_width: Option<f32>,
    pub window_bounds: Option<WindowBoundsConfig>,
    /// The desktop close button hides the window to the tray and keeps playing.
    pub close_to_tray: bool,
    /// The `time_range` window used by the Top Tracks / Top Artists browse lists.
    pub top_items_range: crate::models::TopItemsRange,
    /// Remembered shuffle/repeat per Spotify playlist id, restored when that playlist starts
    /// playing. Kept last so the TOML tables serialize after the scalar fields.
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

impl Default for LibraryConfig {
    fn default() -> Self {
        Self {
            auto_update: true,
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
            vis_bins: 9,
            enable_visualizer: false,
            local_music_dir: None,
            volume: 100,
            relative_line_numbers: false,
            bitrate: 320,
            normalisation: true,
            normalisation_pregain: 3.0,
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
        Self::update(|config| config.auth_tokens = None)
    }

    pub fn config_path() -> PathBuf {
        echo_config_root().join("config.toml")
    }

    /// A copy of the process-wide config. `config.toml` is read once per run, by the first
    /// call; from then on the copy in memory is the truth and every save writes it out whole,
    /// so edits made to the file by hand while echo runs are overwritten by its next save.
    pub fn load() -> Self {
        config_file().snapshot()
    }

    /// Replaces the whole process-wide config with `self` and writes it. Anything another
    /// writer saved since `self` was loaded is lost, so load, change and save without awaiting
    /// in between, or better, use [`Self::update`].
    pub fn save(&self) -> Result<()> {
        config_file().update(|config| *config = self.clone())
    }

    /// Changes the process-wide config under its lock and writes it before returning. Writers
    /// on any thread see each other's changes, so none can revert another's fields.
    pub fn update(change: impl FnOnce(&mut AppConfig)) -> Result<()> {
        config_file().update(change)
    }

    /// [`Self::update`] for settings that change in bursts, such as the volume while its key
    /// repeats: the change is in effect at once and written a second after changes stop, or
    /// by [`Self::flush_config`] on the way out.
    pub fn update_later(change: impl FnOnce(&mut AppConfig)) {
        config_file().update_later(change)
    }

    /// Writes a change [`Self::update_later`] is still holding. Called on the way out of the
    /// app; a no-op when the config was never loaded or nothing is pending.
    pub fn flush_config() {
        if let Some(file) = CONFIG_FILE.get() {
            let _ = file.flush();
        }
    }

    /// Takes the library settings the UI keeps, all but the volume, which the playback state
    /// owns and saves through `AppState::save_volume`.
    pub fn set_library(&mut self, library: LibraryConfig) {
        self.library = LibraryConfig {
            volume: self.library.volume,
            ..library
        };
    }

    /// What was wrong with `config.toml` at launch, if anything.
    pub fn damage() -> Option<ConfigDamage> {
        config_file().damage()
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
        read_json(&Self::local_library_path()).unwrap_or_default()
    }

    pub fn save_local_library(library: &LocalLibrary) -> Result<()> {
        write_atomically(
            &Self::local_library_path(),
            serde_json::to_string_pretty(library)?.as_bytes(),
        )
    }

    pub fn local_playlists_path() -> PathBuf {
        echo_config_root().join("local_playlists.json")
    }

    pub fn load_local_playlists() -> LocalPlaylists {
        read_json(&Self::local_playlists_path()).unwrap_or_default()
    }

    pub fn save_local_playlists(playlists: &LocalPlaylists) -> Result<()> {
        write_atomically(
            &Self::local_playlists_path(),
            serde_json::to_string_pretty(playlists)?.as_bytes(),
        )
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
const CACHE_FLUSH: FlushDelays = FlushDelays {
    quiet: CACHE_FLUSH_QUIET,
    max: CACHE_FLUSH_MAX_DELAY,
};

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

/// How long a deferred write waits for changes to stop, and the longest any change waits.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FlushDelays {
    pub(crate) quiet: Duration,
    pub(crate) max: Duration,
}

/// Whether an in-memory copy holds changes its file does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pending {
    Clean,
    Dirty { first: Instant, last: Instant },
}

impl Pending {
    pub(crate) fn mark(&mut self, now: Instant) {
        *self = match *self {
            Self::Clean => Self::Dirty {
                first: now,
                last: now,
            },
            Self::Dirty { first, .. } => Self::Dirty { first, last: now },
        };
    }

    pub(crate) fn due_at(self, delays: FlushDelays) -> Option<Instant> {
        match self {
            Self::Clean => None,
            Self::Dirty { first, last } => Some((last + delays.quiet).min(first + delays.max)),
        }
    }
}

/// Waits on `changed` until `due_at` says a write is due, then calls `flush` without the
/// lock held, forever. Run on a thread of its own per file.
pub(crate) fn run_flusher<S>(
    lock: &Mutex<S>,
    changed: &Condvar,
    due_at: impl Fn(&S) -> Option<Instant>,
    flush: impl Fn(),
) {
    let mut store = lock.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let Some(due) = due_at(&store) else {
            store = changed.wait(store).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let now = Instant::now();
        if now < due {
            store = changed
                .wait_timeout(store, due - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            continue;
        }
        drop(store);
        flush();
        store = lock.lock().unwrap_or_else(PoisonError::into_inner);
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
        run_flusher(
            &self.store,
            &self.changed,
            |store| store.pending.due_at(CACHE_FLUSH),
            || {
                let _ = self.flush();
            },
        );
    }
}

/// How long [`AppConfig::update_later`] waits for changes to stop, so holding a volume key down
/// costs one write.
const CONFIG_FLUSH: FlushDelays = FlushDelays {
    quiet: Duration::from_secs(1),
    max: Duration::from_secs(5),
};

static CONFIG_FILE: OnceLock<ConfigFile> = OnceLock::new();

fn config_file() -> &'static ConfigFile {
    static FLUSHER: Once = Once::new();
    let file = CONFIG_FILE.get_or_init(|| ConfigFile::open(AppConfig::config_path()));
    FLUSHER.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("config-flush".into())
            .spawn(|| file.run_flusher());
    });
    file
}

/// A `config.toml` echo could not use as it found it. A file that is missing is not damaged:
/// the defaults are what it would have held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigDamage {
    /// The file was moved to `backup`, untouched. Echo runs on what it could still read of it
    /// (see [`salvage_config`]) and saves a new `config.toml`.
    MovedAside { backup: PathBuf },
    /// The file could not be read or moved aside, so it is left where it is and nothing is
    /// saved over it this run; echo runs on defaults.
    LeftInPlace { error: String },
}

impl std::fmt::Display for ConfigDamage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MovedAside { backup } => write!(
                f,
                "config.toml was damaged: kept what could be read, original saved as {}",
                backup.display()
            ),
            Self::LeftInPlace { error } => write!(
                f,
                "config.toml could not be read ({error}): using defaults, settings will not be saved"
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ConfigHealth {
    Sound,
    Damaged(ConfigDamage),
}

struct ConfigStore {
    config: AppConfig,
    health: ConfigHealth,
    pending: Pending,
    /// A hash of what the file holds, so a save that changes nothing is skipped.
    on_disk: Option<u64>,
}

struct ConfigFile {
    path: PathBuf,
    /// Held through each write, so writes land in the order their changes were made.
    store: Mutex<ConfigStore>,
    changed: Condvar,
}

impl ConfigFile {
    fn open(path: PathBuf) -> Self {
        let (config, health, on_disk) = match fs::read(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (AppConfig::default(), ConfigHealth::Sound, None)
            }
            Ok(bytes) => match std::str::from_utf8(&bytes).map(toml::from_str::<AppConfig>) {
                Ok(Ok(config)) => (config, ConfigHealth::Sound, Some(content_hash(&bytes))),
                _ => {
                    let config = salvage_config(&String::from_utf8_lossy(&bytes));
                    let damage = move_aside(&path, "it does not parse".to_string());
                    (config, ConfigHealth::Damaged(damage), None)
                }
            },
            Err(error) => {
                let damage = ConfigDamage::LeftInPlace {
                    error: error.to_string(),
                };
                (AppConfig::default(), ConfigHealth::Damaged(damage), None)
            }
        };
        Self {
            path,
            store: Mutex::new(ConfigStore {
                config,
                health,
                pending: Pending::Clean,
                on_disk,
            }),
            changed: Condvar::new(),
        }
    }

    fn store(&self) -> MutexGuard<'_, ConfigStore> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn snapshot(&self) -> AppConfig {
        self.store().config.clone()
    }

    fn damage(&self) -> Option<ConfigDamage> {
        match &self.store().health {
            ConfigHealth::Sound => None,
            ConfigHealth::Damaged(damage) => Some(damage.clone()),
        }
    }

    fn update(&self, change: impl FnOnce(&mut AppConfig)) -> Result<()> {
        let mut store = self.store();
        change(&mut store.config);
        self.write(&mut store)
    }

    fn update_later(&self, change: impl FnOnce(&mut AppConfig)) {
        let mut store = self.store();
        change(&mut store.config);
        store.pending.mark(Instant::now());
        self.changed.notify_one();
    }

    fn flush(&self) -> Result<()> {
        let mut store = self.store();
        match store.pending {
            Pending::Clean => Ok(()),
            Pending::Dirty { .. } => self.write(&mut store),
        }
    }

    /// Writes the whole config unless the file already holds it. A failed write stays pending,
    /// so the flusher tries again.
    fn write(&self, store: &mut ConfigStore) -> Result<()> {
        if let ConfigHealth::Damaged(ConfigDamage::LeftInPlace { error }) = &store.health {
            store.pending = Pending::Clean;
            anyhow::bail!("config.toml is left untouched because it could not be read: {error}");
        }
        let bytes = toml::to_string_pretty(&store.config)?.into_bytes();
        let hash = content_hash(&bytes);
        if store.on_disk != Some(hash)
            && let Err(error) = write_atomically(&self.path, &bytes)
        {
            store.pending.mark(Instant::now());
            self.changed.notify_one();
            return Err(error);
        }
        store.on_disk = Some(hash);
        store.pending = Pending::Clean;
        Ok(())
    }

    fn run_flusher(&self) {
        run_flusher(
            &self.store,
            &self.changed,
            |store| store.pending.due_at(CONFIG_FLUSH),
            || {
                let _ = self.flush();
            },
        );
    }
}

/// Renames a `config.toml` echo cannot use to a name of its own beside it, so the credentials
/// in it can be recovered by hand and no save ever lands on it.
fn move_aside(path: &Path, reason: String) -> ConfigDamage {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let backup = (0..)
        .map(|n| match n {
            0 => path.with_file_name(format!("config.broken-{stamp}.toml")),
            n => path.with_file_name(format!("config.broken-{stamp}-{n}.toml")),
        })
        .find(|backup| !backup.exists())
        .unwrap_or_default();
    match fs::rename(path, &backup) {
        Ok(()) => ConfigDamage::MovedAside { backup },
        Err(error) => ConfigDamage::LeftInPlace {
            error: format!("{reason}; moving it aside failed: {error}"),
        },
    }
}

/// The config held by the longest run of whole lines from the start of `text` that still
/// parses: a file cut short keeps everything before the cut, and the Spotify credentials and
/// tokens are written first.
fn salvage_config(text: &str) -> AppConfig {
    text.match_indices('\n')
        .map(|(at, _)| at + 1)
        .rev()
        .chain([0])
        .find_map(|end| toml::from_str(&text[..end]).ok())
        .unwrap_or_default()
}

fn content_hash(bytes: &[u8]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// `path` parsed as JSON; `None` when it is missing or unreadable.
pub(crate) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// Writes beside `path` first and renames over it, so an interrupted write leaves the previous
/// file intact.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    write_atomically_with(path, |file| file.write_all(bytes))
}

/// [`write_atomically`] with the contents streamed by `write`. Whatever `write` or the rename
/// fails on, the temporary file is removed and `path` keeps its previous contents. A symlinked
/// `path` is followed, so the link itself survives, and the file's permissions carry over.
pub(crate) fn write_atomically_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<()> {
    let target = follow_symlink(path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = temporary_path(&target);
    let mut file = fs::File::create(&temporary)?;
    let written = write(&mut file).and_then(|()| match fs::metadata(&target) {
        Ok(previous) => file.set_permissions(previous.permissions()),
        Err(_) => Ok(()),
    });
    drop(file);
    if let Err(error) = written.and_then(|()| fs::rename(&temporary, &target)) {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(())
}

fn follow_symlink(path: &Path) -> PathBuf {
    let is_link = fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink());
    match is_link {
        true => fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
        false => path.to_path_buf(),
    }
}

/// The temporary file a write to `target` goes through: hidden, beside it so the rename stays
/// on one filesystem, and named after the process and thread so writers racing on the same
/// target never share one. A thread runs one write at a time, so a name is only ever reused
/// by the same thread once its previous write is over.
pub(crate) fn temporary_path(target: &Path) -> PathBuf {
    static NEXT_WRITER: AtomicU64 = AtomicU64::new(0);
    thread_local! {
        static WRITER: u64 = NEXT_WRITER.fetch_add(1, Ordering::Relaxed);
    }
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let writer = WRITER.with(|writer| *writer);
    target.with_file_name(format!(".{name}.{}-{writer}.tmp", std::process::id()))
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
pub(crate) mod test_files {
    use super::*;

    /// A directory of the test's own, removed when it goes out of scope.
    pub(crate) struct TempDir(pub PathBuf);

    impl TempDir {
        pub(crate) fn new(name: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "echo-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Temporary files left in `dir`.
    pub(crate) fn stray_temporaries(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect()
    }

    /// Runs `write` on this thread with its temporary file for `target` made impossible to
    /// create, as a full disk would, and checks `target` kept its previous bytes.
    pub(crate) fn assert_failed_write_keeps_previous(target: &Path, write: impl FnOnce()) {
        let previous = fs::read(target).unwrap();
        let blocked = temporary_path(target);
        fs::create_dir(&blocked).unwrap();
        write();
        fs::remove_dir(&blocked).unwrap();
        assert_eq!(fs::read(target).unwrap(), previous);
        assert!(stray_temporaries(target.parent().unwrap()).is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::test_files::{TempDir, stray_temporaries};

    #[test]
    fn a_write_failing_part_way_keeps_the_previous_file_and_leaves_no_temporary() {
        let dir = TempDir::new("atomic-partial");
        let path = dir.0.join("state.json");
        write_atomically(&path, b"previous").unwrap();
        let failed = write_atomically_with(&path, |file| {
            file.write_all(b"half of the new")?;
            Err(std::io::Error::other("disk full"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        assert!(stray_temporaries(&dir.0).is_empty());

        write_atomically(&path, b"next").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"next");
        assert!(stray_temporaries(&dir.0).is_empty());
    }

    #[test]
    fn writers_racing_on_one_file_leave_one_whole_version_and_no_temporaries() {
        let dir = TempDir::new("atomic-race");
        let path = dir.0.join("thumb");
        let versions: Vec<Vec<u8>> = (0..8u8).map(|n| vec![n; 64 * 1024]).collect();
        std::thread::scope(|scope| {
            for version in &versions {
                let path = &path;
                scope.spawn(move || {
                    for _ in 0..20 {
                        write_atomically(path, version).unwrap();
                    }
                });
            }
        });
        assert!(versions.contains(&fs::read(&path).unwrap()));
        assert!(stray_temporaries(&dir.0).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_rewrite_keeps_the_files_permissions_and_its_symlink() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("atomic-permissions");
        let real = dir.0.join("real.toml");
        write_atomically(&real, b"first").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.0.join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        write_atomically(&link, b"second").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read(&real).unwrap(), b"second");
        let mode = fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    const RELEASE_CONFIG: &str = r#"[spotify_credentials]
client_id = "client"
client_secret = "secret"

[auth_tokens]
access_token = "access"
refresh_token = "refresh"

[library]
auto_update = false
recent_searches = ["echo"]
pinned = ["playlist-1"]
open_spotify_folders = []
library_order = []
sort_mode = "Alphabetical"
playlist_order = []
active_theme = "echo"
theme_mode = "dark"
dark_theme = "echo"
language = "en"
cover_img_pixels = 0
condensed_lyrics_enabled = false
vis_bins = 9
enable_visualizer = false
volume = 42
relative_line_numbers = false
bitrate = 320
normalisation = true
normalisation_pregain = 3.0
immersive_backdrop = "lights"
sidebar_width = 250.0
close_to_tray = true
top_items_range = "medium"

[[library.folders]]
name = "Folder"
is_open = true
playlists = ["playlist-2"]

[library.window_bounds]
x = 10.0
y = 20.0
width = 1200.0
height = 800.0

[library.playlist_playback.playlist-1]
shuffle = true
repeat = "Context"
"#;

    fn config_dir(name: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new(name);
        let path = dir.0.join("config.toml");
        (dir, path)
    }

    fn backups(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().contains("config.broken-"))
            .collect()
    }

    #[test]
    fn a_missing_config_starts_from_defaults_and_is_only_written_by_a_save() {
        let (_dir, path) = config_dir("config-missing");
        let file = ConfigFile::open(path.clone());
        assert_eq!(file.damage(), None);
        assert!(file.snapshot().spotify_credentials.is_none());
        assert_eq!(file.snapshot().library.volume, 100);
        assert!(!path.exists());

        file.update(|config| config.library.volume = 30).unwrap();
        let mut expected = AppConfig::default();
        expected.library.volume = 30;
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            toml::to_string_pretty(&expected).unwrap()
        );
    }

    #[test]
    fn a_config_from_the_current_release_loads_and_saves_in_the_same_layout() {
        let (_dir, path) = config_dir("config-release");
        let file = |config: &AppConfig| toml::to_string_pretty(config).unwrap();
        let release: AppConfig = toml::from_str(RELEASE_CONFIG).unwrap();
        fs::write(&path, file(&release)).unwrap();

        let opened = ConfigFile::open(path.clone());
        assert_eq!(opened.damage(), None);
        let config = opened.snapshot();
        assert_eq!(config.spotify_credentials.unwrap().client_secret, "secret");
        assert_eq!(
            config.auth_tokens.unwrap().refresh_token.unwrap(),
            "refresh"
        );
        assert_eq!(config.library.volume, 42);
        assert_eq!(config.library.folders[0].playlists, ["playlist-2"]);
        assert!(config.library.playlist_playback["playlist-1"].shuffle);

        opened.update(|_| ()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), file(&release));
        opened.update(|config| config.library.volume = 7).unwrap();
        let mut expected = release;
        expected.library.volume = 7;
        assert_eq!(fs::read_to_string(&path).unwrap(), file(&expected));
    }

    #[test]
    fn a_cut_short_config_is_moved_aside_whole_and_its_credentials_kept() {
        let (dir, path) = config_dir("config-truncated");
        let cut = &RELEASE_CONFIG[..RELEASE_CONFIG.find("sort_mode").unwrap() + 14];
        fs::write(&path, cut).unwrap();

        let file = ConfigFile::open(path.clone());
        let [backup] = backups(&dir.0).try_into().unwrap();
        assert_eq!(
            file.damage(),
            Some(ConfigDamage::MovedAside {
                backup: backup.clone()
            })
        );
        assert_eq!(fs::read_to_string(&backup).unwrap(), cut);
        assert!(!path.exists());
        let config = file.snapshot();
        assert_eq!(config.spotify_credentials.unwrap().client_id, "client");
        assert_eq!(config.auth_tokens.unwrap().access_token.unwrap(), "access");
        assert_eq!(config.library.pinned, ["playlist-1"]);

        file.update(|config| config.library.volume = 55).unwrap();
        let saved: AppConfig = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.spotify_credentials.unwrap().client_secret, "secret");
        assert_eq!(saved.library.volume, 55);
        assert_eq!(fs::read_to_string(&backup).unwrap(), cut);
    }

    #[test]
    fn an_unparseable_config_is_never_replaced_by_defaults() {
        let (dir, path) = config_dir("config-garbage");
        let garbage = [0u8, 159, 146, 150, b'\n', b'=', b'['];
        fs::write(&path, garbage).unwrap();

        let file = ConfigFile::open(path.clone());
        assert!(matches!(
            file.damage(),
            Some(ConfigDamage::MovedAside { .. })
        ));
        assert!(file.snapshot().spotify_credentials.is_none());
        let [backup] = backups(&dir.0).try_into().unwrap();
        assert_eq!(fs::read(&backup).unwrap(), garbage);

        let reopened = ConfigFile::open(path.clone());
        assert_eq!(reopened.damage(), None);
        assert_eq!(backups(&dir.0).len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_damaged_config_that_cannot_be_moved_aside_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, path) = config_dir("config-stuck");
        fs::write(&path, "[spotify_credentials\nclient_id = ").unwrap();
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o555)).unwrap();

        let file = ConfigFile::open(path.clone());
        let saved = file.update(|config| config.library.volume = 1);
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            file.damage(),
            Some(ConfigDamage::LeftInPlace { .. })
        ));
        assert!(saved.is_err());
        assert_eq!(file.snapshot().library.volume, 1);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[spotify_credentials\nclient_id = "
        );
    }

    #[test]
    fn writers_on_different_threads_keep_each_others_changes() {
        let (_dir, path) = config_dir("config-writers");
        let file = ConfigFile::open(path.clone());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for volume in 0..=50 {
                    file.update(|config| config.library.volume = volume)
                        .unwrap();
                }
            });
            scope.spawn(|| {
                for n in 0..=50 {
                    file.update(|config| {
                        config.auth_tokens = Some(AuthTokens {
                            access_token: Some(format!("access-{n}")),
                            refresh_token: None,
                        })
                    })
                    .unwrap();
                }
            });
        });
        let saved: AppConfig = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.library.volume, 50);
        assert_eq!(
            saved.auth_tokens.unwrap().access_token.unwrap(),
            "access-50"
        );
    }

    fn saved_volume(path: &Path) -> u32 {
        toml::from_str::<AppConfig>(&fs::read_to_string(path).unwrap())
            .unwrap()
            .library
            .volume
    }

    #[test]
    fn a_burst_of_volume_steps_is_written_once_with_the_last_value() {
        let (_dir, path) = config_dir("config-volume-burst");
        let file = ConfigFile::open(path.clone());
        file.update(|config| config.library.volume = 50).unwrap();
        for step in 1..=20 {
            file.update_later(|config| config.library.volume = 50 + step);
            assert_eq!(file.snapshot().library.volume, 50 + step);
        }
        assert_eq!(saved_volume(&path), 50);
        file.flush().unwrap();
        assert_eq!(saved_volume(&path), 70);

        fs::write(&path, "marker").unwrap();
        file.flush().unwrap();
        file.update_later(|config| config.library.volume = 70);
        file.flush().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "marker");
    }

    #[test]
    fn a_deferred_change_is_written_once_changes_stop() {
        let (_dir, path) = config_dir("config-volume-quiet");
        let file: &'static ConfigFile = Box::leak(Box::new(ConfigFile::open(path.clone())));
        std::thread::spawn(|| file.run_flusher());
        let start = Instant::now();
        file.update_later(|config| config.library.volume = 12);
        while !path.exists() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(start.elapsed() >= CONFIG_FLUSH.quiet);
        assert_eq!(saved_volume(&path), 12);
    }

    #[test]
    fn saving_the_library_settings_keeps_the_volume_saved_since_launch() {
        let mut config = AppConfig::default();
        let launch_library = config.library.clone();
        config.library.volume = 35;
        let mut library = launch_library;
        library.sidebar_collapsed = Some(true);
        config.set_library(library);
        assert_eq!(config.library.volume, 35);
        assert_eq!(config.library.sidebar_collapsed, Some(true));
    }

    #[test]
    fn a_failed_config_save_keeps_the_previous_file() {
        let (_dir, path) = config_dir("config-interrupted");
        let file = ConfigFile::open(path.clone());
        file.update(|config| config.library.volume = 20).unwrap();
        super::test_files::assert_failed_write_keeps_previous(&path, || {
            assert!(file.update(|config| config.library.volume = 80).is_err());
        });
        file.update(|_| ()).unwrap();
        let saved: AppConfig = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.library.volume, 80);
    }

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
        assert_eq!(pending.due_at(CACHE_FLUSH), None);
        pending.mark(start);
        assert_eq!(pending.due_at(CACHE_FLUSH), Some(start + CACHE_FLUSH_QUIET));
        let later = start + Duration::from_secs(3);
        pending.mark(later);
        assert_eq!(pending.due_at(CACHE_FLUSH), Some(later + CACHE_FLUSH_QUIET));
        let mut at = later;
        while at < start + CACHE_FLUSH_MAX_DELAY {
            at += Duration::from_secs(1);
            pending.mark(at);
        }
        assert_eq!(
            pending.due_at(CACHE_FLUSH),
            Some(start + CACHE_FLUSH_MAX_DELAY)
        );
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

        let temporary = temporary_path(&file.path);
        fs::create_dir(&temporary).unwrap();
        insert_cooldown(&file, "second");
        assert!(file.flush().is_err());
        assert_eq!(fs::read(&file.path).unwrap(), previous);
        assert!(file.store().pending.due_at(CACHE_FLUSH).is_some());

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
    fn visualizer_bins_are_the_same_with_or_without_a_config_file() {
        let parsed: LibraryConfig = toml::from_str("").unwrap();
        let without_library: AppConfig = toml::from_str("").unwrap();
        assert_eq!(parsed.vis_bins, 9);
        assert_eq!(LibraryConfig::default().vis_bins, 9);
        assert_eq!(without_library.library.vis_bins, 9);
    }

    #[test]
    fn missing_library_settings_take_their_defaults() {
        let toml = |config: &LibraryConfig| toml::to_string(config).unwrap();
        let empty: LibraryConfig = toml::from_str("").unwrap();
        assert_eq!(toml(&empty), toml(&LibraryConfig::default()));

        let partial: LibraryConfig = toml::from_str("volume = 40").unwrap();
        let expected = LibraryConfig {
            volume: 40,
            ..LibraryConfig::default()
        };
        assert_eq!(toml(&partial), toml(&expected));
    }

    #[test]
    fn missing_cache_sections_take_their_defaults() {
        let json = |cache: &CacheData| serde_json::to_string(cache).unwrap();
        let empty: CacheData = serde_json::from_str("{}").unwrap();
        assert_eq!(json(&empty), json(&CacheData::default()));

        let partial: CacheData = serde_json::from_str(r#"{"cooldowns":{"a":1}}"#).unwrap();
        let mut expected = CacheData::default();
        expected.cooldowns.insert("a".to_string(), 1);
        assert_eq!(json(&partial), json(&expected));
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
        let playlist = |id: &str| Playlist {
            name: id.to_uppercase(),
            ..crate::fixtures::playlist(id, "")
        };
        let mut cache = CacheData::default();
        cache.set_recent_playlist(playlist("p"));
        let mut cache: CacheData =
            serde_json::from_str(&serde_json::to_string(&cache).unwrap()).unwrap();
        assert_eq!(cache.recent_playlists["p"].value.name, "P");
        cache.set_recent_playlist(playlist("q"));
        assert!(cache.recent_playlists.contains_key("p"));
        cache.recent_playlists.get_mut("p").unwrap().fetched_at =
            now_epoch_secs() - ARTIST_PAGE_CACHE_TTL.as_secs() - 1;
        cache.set_recent_playlist(playlist("q"));
        assert!(!cache.recent_playlists.contains_key("p"));
    }

    use super::*;
    use crate::models::AlbumGroup;
    use std::time::{SystemTime, UNIX_EPOCH};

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

        assert!(cache.get_context_tracks_entry(&context).is_none());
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

        assert!(cache.get_context_tracks_entry(&library).is_none());
        assert!(cache.get_context_tracks_entry(&playlist).is_none());
        assert!(cache.context_tracks.is_empty());
    }

    #[test]
    fn persistent_cooldown_reports_remaining_then_expires() {
        let mut cache = CacheData::default();
        cache.record_rate_limit_cooldown("top_tracks", Duration::from_secs(30));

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
                track_count,
                group: track_count.map(|_| AlbumGroup::Album),
                ..crate::fixtures::album("album", "Album")
            }],
            top_tracks: Vec::new(),
            chips: Default::default(),
        });
        entry.fetched_at = now_epoch_secs().saturating_sub(age.as_secs());
        entry
    }

    #[test]
    fn artist_album_cache_refreshes_when_soft_stale_or_missing_metadata() {
        let recent = Duration::from_secs(60);
        let stale = ARTIST_ALBUMS_REFRESH_TTL + Duration::from_secs(1);
        for (case, track_count, keep_group, age, refresh) in [
            ("missing track count", None, true, recent, true),
            ("missing group", Some(12), false, recent, true),
            ("recent and complete", Some(12), true, recent, false),
            ("soft stale", Some(12), true, stale, true),
        ] {
            let mut entry = artist_page_entry(track_count, age);
            if !keep_group {
                entry.value.albums[0].group = None;
            }
            assert_eq!(
                CacheData::artist_page_needs_album_refresh(&entry),
                refresh,
                "{case}"
            );
        }
    }

    #[test]
    fn expired_artist_page_entry_can_still_be_read_for_display() {
        let mut cache = CacheData::default();
        let mut entry = artist_page_entry(Some(12), ARTIST_PAGE_CACHE_TTL + Duration::from_secs(1));
        entry.value.albums[0].name = "Cached Album".to_string();
        cache
            .artist_pages
            .insert("artist".to_string(), entry.clone());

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
            name: "Playlist".to_string(),
            owner: "Owner".to_string(),
            ..crate::fixtures::playlist("playlist", "owner")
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
