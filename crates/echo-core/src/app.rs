use crate::config::{LibraryConfig, Theme};
use crate::i18n::keys;
use crate::models::{
    ArtistPageData, BrowseNode, BuiltInList, DiscographyFilter, LocalLibrary, LocalPlaylists,
    Playlist, SearchResults, Track, TrackListContext, TrackSource,
};
use crate::theme::ResolvedTheme;
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Sub-states
// ---------------------------------------------------------------------------

pub struct UIState {
    pub mode: AppMode,
    pub active_view: ActiveView,
    pub is_running: bool,
    pub view_history: Vec<NavigationSnapshot>,
    pub forward_history: Vec<NavigationSnapshot>,
    pub active_library_tab: LibraryTab,
    pub active_search_tab: SearchTab,
    /// Which list the [`ActiveView::ArtistList`] view renders.
    pub artist_list_source: ArtistListSource,
    /// A generated-tracklist browse node (Top Tracks / Recently Played) the user opened
    /// while its data was still empty: the fetch was fired and the matching `*Loaded`
    /// reducer completes the navigation. Never set by background fetches, so those
    /// can't navigate. Artist lists don't need this — that view renders live from state.
    pub pending_browse_open: Option<BrowseNode>,
    // Selection indices
    pub selected_playlist_index: usize,
    pub selected_home_index: usize,
    pub selected_artist_index: usize,
    pub selected_whats_new_index: usize,
    pub selected_track_index: usize,
    pub selected_search_index: usize,
    pub selected_queue_index: usize,
    pub queue_tab: QueueTab,
    pub selected_device_index: usize,
    pub artist_page_album_index: usize,
    pub artist_discography_filter: DiscographyFilter,
    pub selected_playlist_modal_index: usize,
    // Prompts / modals
    pub folder_delete_prompt: Option<String>,
    pub playlist_delete_prompt: Option<Vec<String>>,
    pub album_mass_delete_prompt: Option<Vec<String>>,
    pub track_delete_prompt: Option<(String, Vec<String>)>,
    pub liked_track_remove_prompt: Option<String>,
    pub playlist_add_modal_open: bool,
    pub playlist_add_filter: String,
    pub playlist_edit: Option<crate::intent::PlaylistEditDraft>,
    pub duplicate_prompt: Option<crate::intent::DuplicatePrompt>,
    pub device_modal_open: bool,
    /// The desktop's docked queue panel is showing, so the queue is kept fresh the way the
    /// full queue view is.
    pub queue_panel_open: bool,
    pub visual_selection_start: Option<usize>,
    pub picked_rows: std::collections::BTreeSet<usize>,
    pub pending_d_press: bool,
    // Text input (command & search)
    pub command_buffer: String,
    pub command_suggestions: Vec<String>,
    pub command_suggestion_index: Option<usize>,
    pub command_base_buffer: String,
    pub search_query: String,
    pub search_matches: Vec<usize>,
    pub search_context_query: String,
    // Status
    pub status_message: Option<String>,
    pub status_message_expiry: Option<std::time::Instant>,
    pub audio_output_error: Option<String>,
    // Theme / display
    pub themes: HashMap<String, Theme>,
    pub active_theme: ResolvedTheme,
    /// The system's appearance as the frontend last reported it; what `Auto` follows. Dark
    /// until a frontend says otherwise.
    pub system_scheme: crate::config::Scheme,
    pub vis_bins: usize,
    pub condensed_lyrics_enabled: bool,
    // Setup
    pub setup_client_id: String,
    pub setup_client_secret: String,
    // Library config (mutable user settings)
    pub library_config: LibraryConfig,
    // Image rendering
    pub active_library_header_image: Option<crate::artwork::SharedArtwork>,
    pub thumbnails: crate::thumbnails::ThumbnailCache,
    // Operation register (cut/paste)
    pub operation_register: Vec<String>,
    pub track_sort: TrackSort,
    pub track_sort_ascending: bool,
}

impl UIState {
    fn new(
        initial_mode: AppMode,
        condensed_lyrics_enabled: bool,
        vis_bins: usize,
        themes: HashMap<String, Theme>,
        active_theme_config: Theme,
        library_config: LibraryConfig,
    ) -> Self {
        Self {
            mode: initial_mode,
            active_view: ActiveView::Library,
            is_running: true,
            view_history: Vec::new(),
            forward_history: Vec::new(),
            active_library_tab: LibraryTab::Playlists,
            active_search_tab: SearchTab::Tracks,
            artist_list_source: ArtistListSource::Followed,
            pending_browse_open: None,
            selected_playlist_index: 0,
            selected_home_index: 0,
            selected_artist_index: 0,
            selected_whats_new_index: 0,
            selected_track_index: 0,
            selected_search_index: 0,
            selected_queue_index: 0,
            queue_tab: QueueTab::Queue,
            selected_device_index: 0,
            artist_page_album_index: 0,
            artist_discography_filter: DiscographyFilter::All,
            selected_playlist_modal_index: 0,
            folder_delete_prompt: None,
            playlist_delete_prompt: None,
            album_mass_delete_prompt: None,
            track_delete_prompt: None,
            liked_track_remove_prompt: None,
            playlist_add_modal_open: false,
            playlist_add_filter: String::new(),
            playlist_edit: None,
            duplicate_prompt: None,
            device_modal_open: false,
            queue_panel_open: false,
            visual_selection_start: None,
            picked_rows: std::collections::BTreeSet::new(),
            pending_d_press: false,
            command_buffer: String::new(),
            command_suggestions: vec![],
            command_suggestion_index: None,
            command_base_buffer: String::new(),
            search_query: String::new(),
            search_matches: Vec::new(),
            search_context_query: String::new(),
            status_message: None,
            status_message_expiry: None,
            audio_output_error: None,
            themes,
            active_theme: ResolvedTheme::from_theme(&active_theme_config),
            system_scheme: crate::config::Scheme::Dark,
            vis_bins,
            condensed_lyrics_enabled,
            setup_client_id: String::new(),
            setup_client_secret: String::new(),
            library_config,
            active_library_header_image: None,
            thumbnails: crate::thumbnails::ThumbnailCache::default(),
            operation_register: vec![],
            track_sort: TrackSort::Original,
            track_sort_ascending: true,
        }
    }
}

pub struct PlaybackState {
    pub is_playing: bool,
    pub is_shuffled: bool,
    pub progress_ms: u32,
    pub duration_ms: u32,
    pub playing_track_id: Option<String>,
    pub playing_track_title: String,
    pub playing_track_artist: String,
    pub playing_track_album_id: Option<String>,
    pub playing_track_artist_id: Option<String>,
    pub playing_track_source: Option<TrackSource>,
    pub playing_track_local_path: Option<std::path::PathBuf>,
    pub playing_context: Option<crate::models::PlayingContext>,
    pub playing_track_image: Option<crate::artwork::SharedArtwork>,
    pub previous_track_image: Option<crate::artwork::SharedArtwork>,
    pub fetching_track_id: Option<String>,
    pub device_name: String,
    pub repeat_mode: String,
    pub volume: u32,
    pub previous_volume: Option<u32>,
    pub audio_visualization:
        Option<std::sync::Arc<parking_lot::Mutex<[f32; crate::worker::visualization::BANDS]>>>,
    pub enable_visualizer: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub current_lyrics: Option<crate::models::Lyrics>,
    pub current_lyric_track_id: Option<String>,
    pub is_fetching_lyrics: bool,
    pub playback_last_updated_at: Option<std::time::Instant>,
    pub playing_track_image_url: Option<String>,
    pub pending_resume: Option<crate::session::PendingResume>,
    pub session_mark: Option<crate::session::SaveMark>,
    pub listen: Option<crate::history::ListenTimer>,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            is_playing: false,
            is_shuffled: false,
            progress_ms: 0,
            duration_ms: 0,
            playing_track_id: None,
            playing_track_title: String::new(),
            playing_track_artist: String::new(),
            playing_track_album_id: None,
            playing_track_artist_id: None,
            playing_track_source: None,
            playing_track_local_path: None,
            playing_context: None,
            playing_track_image: None,
            previous_track_image: None,
            fetching_track_id: None,
            device_name: crate::worker::audio::DEVICE_NAME.to_string(),
            repeat_mode: "Off".to_string(),
            volume: 100,
            previous_volume: None,
            audio_visualization: None,
            enable_visualizer: None,
            current_lyrics: None,
            current_lyric_track_id: None,
            is_fetching_lyrics: false,
            playback_last_updated_at: None,
            playing_track_image_url: None,
            pending_resume: None,
            session_mark: None,
            listen: None,
        }
    }
}

impl PlaybackState {
    pub fn display_progress_ms(&self) -> u32 {
        if self.is_playing {
            self.playback_last_updated_at
                .map_or(self.progress_ms, |updated| {
                    self.progress_ms
                        .saturating_add(
                            updated.elapsed().as_millis().try_into().unwrap_or(u32::MAX),
                        )
                        .min(self.duration_ms)
                })
        } else {
            self.progress_ms
        }
    }

    pub fn seek_target(&self, offset_seconds: i64) -> u32 {
        let current = i64::from(self.display_progress_ms());
        let target = current.saturating_add(offset_seconds.saturating_mul(1_000));
        target.clamp(0, i64::from(self.duration_ms)) as u32
    }

    pub fn set_optimistic_progress(&mut self, progress_ms: u32) {
        self.progress_ms = progress_ms.min(self.duration_ms);
        self.playback_last_updated_at = Some(std::time::Instant::now());
    }

    /// The playing track's fields, as one value.
    pub fn item(&self) -> Option<crate::models::PlaybackItem> {
        Some(crate::models::PlaybackItem {
            id: self.playing_track_id.clone()?,
            source: self.playing_track_source.unwrap_or_default(),
            local_path: self.playing_track_local_path.clone(),
            title: self.playing_track_title.clone(),
            artist: self.playing_track_artist.clone(),
            duration_ms: self.duration_ms,
            image_url: self.playing_track_image_url.clone(),
            album_id: self.playing_track_album_id.clone(),
            artist_id: self.playing_track_artist_id.clone(),
        })
    }

    pub fn set_item(&mut self, item: &crate::models::PlaybackItem) {
        self.playing_track_id = Some(item.id.clone());
        self.playing_track_title = item.title.clone();
        self.playing_track_artist = item.artist.clone();
        self.playing_track_album_id = item.album_id.clone();
        self.playing_track_artist_id = item.artist_id.clone();
        self.playing_track_source = Some(item.source);
        self.playing_track_local_path = item.local_path.clone();
        self.playing_track_image_url = item.image_url.clone();
        self.duration_ms = item.duration_ms;
    }

    pub fn toggle_mute_target(&mut self) -> u32 {
        if self.volume == 0 {
            self.previous_volume.take().unwrap_or(100).max(1)
        } else {
            self.previous_volume = Some(self.volume);
            0
        }
    }
}

pub struct DataState {
    pub playlists: Vec<Playlist>,
    /// The Spotify rootlist, which says which playlists sit in which Spotify folder.
    pub spotify_rootlist: Vec<crate::models::RootlistEntry>,
    pub local_library: LocalLibrary,
    pub local_playlists: LocalPlaylists,
    pub library_view: Vec<crate::models::LibraryNode>,
    pub saved_albums: Vec<crate::models::Album>,
    pub liked_tracks: std::collections::HashSet<String>,
    pub user_id: Option<String>,
    // Browse data
    pub top_tracks: Vec<Track>,
    pub top_artists: Vec<crate::models::Artist>,
    pub recently_played: Vec<Track>,
    pub recent_contexts: Vec<crate::home::ResolvedRecentContext>,
    pub home_fetches: HashMap<crate::home::HomeFeed, crate::home::HomeFetch>,
    pub followed_artists: Vec<crate::models::Artist>,
    pub whats_new: Vec<crate::models::Album>,
    /// `(done, total)` artists scanned by an in-flight What's New refresh; `None` when idle.
    pub whats_new_progress: Option<(usize, usize)>,
    // Search
    pub search_results: SearchResults,
    // TrackList
    pub tracks: Vec<Track>,
    pub original_tracks: Vec<Track>,
    pub active_tracklist_context: Option<TrackListContext>,
    pub active_context_details: Option<crate::context_details::ContextDetails>,
    pub tracklist_image_url: Option<String>,
    // Queue
    pub queue: Vec<Track>,
    pub manual_queue: Vec<String>,
    pub play_history: Vec<crate::history::PlayRecord>,
    pub recent_plays: Vec<crate::history::PlayRecord>,
    // Devices
    pub devices: Vec<crate::models::Device>,
    // Artist page
    pub artist_page_data: Option<ArtistPageData>,
    pub pending_artist_page_id: Option<String>,
    pub artist_albums_loading: bool,
    pub artist_top_tracks_loading: bool,
}

/// Adds a Spotify folder and, while it is open, what it holds, in the user's order.
fn push_spotify_node(
    view: &mut Vec<crate::models::LibraryNode>,
    node: &crate::models::RootlistNode,
    indent: usize,
    open: &std::collections::HashSet<&str>,
    position: &std::collections::HashMap<&str, usize>,
    playlists: &[Playlist],
) {
    use crate::models::{LibraryNode, RootlistNode};
    match node {
        RootlistNode::Playlist(id) => {
            if let Some(playlist) = playlists.iter().find(|p| &p.id == id) {
                view.push(LibraryNode::Playlist {
                    playlist: playlist.clone(),
                    indent,
                });
            }
        }
        RootlistNode::Folder { id, name, children } => {
            let is_open = open.contains(id.as_str());
            view.push(LibraryNode::SpotifyFolder {
                id: id.clone(),
                name: name.clone(),
                is_open,
                indent,
            });
            if is_open {
                let mut children: Vec<&RootlistNode> = children.iter().collect();
                children.sort_by_key(|child| {
                    position
                        .get(child.key().as_str())
                        .copied()
                        .unwrap_or(usize::MAX)
                });
                for child in children {
                    push_spotify_node(view, child, indent + 1, open, position, playlists);
                }
            }
        }
    }
}

impl DataState {
    fn new() -> Self {
        Self {
            playlists: Vec::new(),
            spotify_rootlist: Vec::new(),
            local_library: crate::config::AppConfig::load_local_library(),
            local_playlists: crate::config::AppConfig::load_local_playlists(),
            library_view: Vec::new(),
            saved_albums: Vec::new(),
            liked_tracks: std::collections::HashSet::new(),
            user_id: None,
            top_tracks: Vec::new(),
            top_artists: Vec::new(),
            recently_played: Vec::new(),
            recent_contexts: Vec::new(),
            home_fetches: HashMap::new(),
            followed_artists: Vec::new(),
            whats_new: Vec::new(),
            whats_new_progress: None,
            search_results: SearchResults::default(),
            tracks: Vec::new(),
            original_tracks: Vec::new(),
            active_tracklist_context: None,
            active_context_details: None,
            tracklist_image_url: None,
            queue: Vec::new(),
            manual_queue: Vec::new(),
            play_history: Vec::new(),
            recent_plays: Vec::new(),
            devices: Vec::new(),
            artist_page_data: None,
            pending_artist_page_id: None,
            artist_albums_loading: false,
            artist_top_tracks_loading: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

/// Which artist list [`ActiveView::ArtistList`] shows: the followed-artists library
/// or the `/me/top/artists` ranking.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum ArtistListSource {
    Followed,
    Top,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum ActiveView {
    Home,
    Library,
    TrackList,
    SearchResults,
    Queue,
    ArtistList,
    ArtistPage,
    WhatsNew,
}

/// One line of the queue view: manually queued tracks lead under a "Next in queue" header, the
/// rest of the playing context follows under "Next from". Track indices point into `data.queue`.
pub enum QueueRow<'a> {
    Header(String),
    Track(usize, &'a Track),
}

impl AppState {
    pub fn set_status(&mut self, message: impl Into<String>, secs: u64) {
        self.ui.status_message = Some(message.into());
        self.ui.status_message_expiry =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(secs));
    }

    pub fn t(&self, key: impl Into<crate::i18n::Message>) -> String {
        crate::i18n::t(key, &self.ui.library_config.language)
    }

    pub fn queue_rows(&self) -> Vec<QueueRow<'_>> {
        let manual = self.data.manual_queue.len().min(self.data.queue.len());
        let mut rows = Vec::with_capacity(self.data.queue.len() + 2);
        if manual > 0 {
            rows.push(QueueRow::Header(self.t(keys::ui::QUEUE_NEXT_IN)));
        }
        for (ix, track) in self.data.queue.iter().enumerate() {
            if ix == manual {
                rows.push(QueueRow::Header(match self.playing_context_name() {
                    Some(name) => self.t(keys::ui::queue_next_from(name)),
                    None => self.t(keys::ui::QUEUE_NEXT_UP),
                }));
            }
            rows.push(QueueRow::Track(ix, track));
        }
        rows
    }

    pub fn queue_row_of(&self, track_index: usize) -> Option<usize> {
        self.queue_rows()
            .iter()
            .position(|row| matches!(row, QueueRow::Track(ix, _) if *ix == track_index))
    }

    /// Whether the queue is on screen somewhere that should follow playback: the full queue
    /// view or the desktop's docked panel.
    pub fn queue_visible(&self) -> bool {
        self.ui.active_view == ActiveView::Queue || self.ui.queue_panel_open
    }

    /// The rows of whichever queue tab is showing: the live queue, or the recent plays.
    pub fn queue_view_len(&self) -> usize {
        match self.ui.queue_tab {
            QueueTab::Queue => self.data.queue.len(),
            QueueTab::Recent => self.data.recent_plays.len(),
        }
    }

    pub fn queue_view_track(&self, index: usize) -> Option<&Track> {
        match self.ui.queue_tab {
            QueueTab::Queue => self.data.queue.get(index),
            QueueTab::Recent => self
                .data
                .recent_plays
                .get(index)
                .map(|record| &record.track),
        }
    }

    fn playing_context_name(&self) -> Option<String> {
        let context = self.playback.playing_context.as_ref()?;
        if let Some(list) = BuiltInList::from_id(&context.context_id) {
            return Some(self.t(list.title_key()));
        }
        if context.is_album {
            self.data
                .saved_albums
                .iter()
                .find(|a| a.id == context.context_id)
                .map(|a| a.name.clone())
        } else {
            self.data
                .playlists
                .iter()
                .find(|p| p.id == context.context_id)
                .map(|p| p.name.clone())
        }
    }
}

const HISTORY_LIMIT: usize = 20;

#[derive(Clone)]
pub struct NavigationSnapshot {
    selected_home_index: usize,
    active_view: ActiveView,
    selected_playlist_index: usize,
    selected_track_index: usize,
    selected_search_index: usize,
    selected_queue_index: usize,
    selected_artist_index: usize,
    selected_whats_new_index: usize,
    artist_page_album_index: usize,
    artist_discography_filter: DiscographyFilter,
    artist_list_source: ArtistListSource,
    active_library_tab: LibraryTab,
    active_search_tab: SearchTab,
    tracks: Vec<Track>,
    original_tracks: Vec<Track>,
    track_context: Option<TrackListContext>,
    context_details: Option<crate::context_details::ContextDetails>,
    track_sort: TrackSort,
    track_sort_ascending: bool,
    tracklist_image_url: Option<String>,
    search_results: SearchResults,
    artist_page_data: Option<ArtistPageData>,
}

#[derive(PartialEq, Eq, Hash, Clone, Copy, Debug, Default)]
pub enum QueueTab {
    #[default]
    Queue,
    Recent,
}

#[derive(PartialEq, Eq, Hash, Clone, Copy, Debug)]
pub enum SearchTab {
    All,
    Tracks,
    Albums,
    Artists,
    Playlists,
}

#[derive(PartialEq, Debug)]
pub enum AppMode {
    Setup,
    Authenticating,
    Normal,
    Command,
    Search,
    Visual,
}

/// Library sidebar tabs.
#[derive(PartialEq, Clone, Copy, Debug)]
pub enum LibraryTab {
    Playlists,
    Albums,
    Artists,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrackSort {
    Original,
    Title,
    Artist,
    Album,
    Duration,
    Added,
    AddedBy,
}

// ---------------------------------------------------------------------------
// AppState
// ---------------------------------------------------------------------------

pub struct AppState {
    pub ui: UIState,
    pub playback: PlaybackState,
    pub data: DataState,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self::from_config(&crate::config::AppConfig::load())
    }

    pub fn from_config(config: &crate::config::AppConfig) -> Self {
        let condensed_lyrics_enabled = config.library.condensed_lyrics_enabled;
        let vis_bins = config.library.vis_bins;
        let has_local_music_dir = config.library.local_music_dir.is_some();
        let initial_mode = if config.spotify_credentials.is_none() && has_local_music_dir {
            AppMode::Normal
        } else {
            AppMode::Setup
        };

        let themes = crate::config::load_themes().unwrap_or_else(|_| {
            let mut fallback = HashMap::new();
            fallback.insert("echo".to_string(), crate::config::bundled_default_theme());
            fallback
        });

        let mut library_config = config.library.clone();
        crate::theme::migrate_selection(&mut library_config, &themes);
        // The system's appearance is not known yet; the frontend reports it before its first
        // frame (`intent::set_system_scheme`), so dark here is only a starting point.
        let active_theme_name = crate::theme::selected_name(
            &library_config,
            &themes,
            crate::theme::active_scheme(&library_config, crate::config::Scheme::Dark),
        );
        let active_theme_config = themes
            .get(&active_theme_name)
            .cloned()
            .unwrap_or_else(crate::config::bundled_default_theme);
        library_config.active_theme = Some(active_theme_name);

        Self {
            ui: UIState::new(
                initial_mode,
                condensed_lyrics_enabled,
                vis_bins,
                themes,
                active_theme_config,
                library_config,
            ),
            playback: PlaybackState {
                volume: config.library.volume,
                ..Default::default()
            },
            data: DataState::new(),
        }
    }

    pub fn get_visual_selection_range(&self) -> Option<(usize, usize)> {
        if self.ui.mode != AppMode::Visual {
            return None;
        }

        if let Some(start) = self.ui.visual_selection_start {
            let current = match self.ui.active_view {
                ActiveView::Home => return None,
                ActiveView::TrackList => self.ui.selected_track_index,
                ActiveView::SearchResults => self.ui.selected_search_index,
                ActiveView::Queue => self.ui.selected_queue_index,
                ActiveView::Library => self.ui.selected_playlist_index,
                ActiveView::ArtistList => self.ui.selected_artist_index,
                ActiveView::ArtistPage => self.ui.artist_page_album_index,
                ActiveView::WhatsNew => self.ui.selected_whats_new_index,
            };
            Some((std::cmp::min(start, current), std::cmp::max(start, current)))
        } else {
            None
        }
    }

    pub fn sort_tracks(&mut self, sort: TrackSort) {
        if sort != self.ui.track_sort {
            self.ui.track_sort_ascending = true;
        }
        let selected_id = self
            .data
            .tracks
            .get(self.ui.selected_track_index)
            .map(|track| track.id.clone());

        if sort == TrackSort::Original {
            // A freshly loaded list already is the original; comparing allocates nothing.
            if self.data.tracks != self.data.original_tracks {
                self.data.tracks.clone_from(&self.data.original_tracks);
            }
            if !self.ui.track_sort_ascending {
                self.data.tracks.reverse();
            }
        } else {
            // Each key is built once per track rather than once per comparison.
            let mut keyed: Vec<_> = std::mem::take(&mut self.data.tracks)
                .into_iter()
                .map(|track| {
                    let text = match sort {
                        TrackSort::Title => track.name.to_lowercase(),
                        TrackSort::Artist => track.artist.to_lowercase(),
                        TrackSort::Album => track.album.to_lowercase(),
                        TrackSort::AddedBy => {
                            track.added_by.as_deref().unwrap_or_default().to_lowercase()
                        }
                        _ => String::new(),
                    };
                    let duration = (sort == TrackSort::Duration).then_some(track.duration_ms);
                    let added = (sort == TrackSort::Added)
                        .then(|| track.added_at.clone())
                        .flatten();
                    ((text, duration, added, track.id.clone()), track)
                })
                .collect();
            let ascending = self.ui.track_sort_ascending;
            keyed.sort_by(|(left, _), (right, _)| {
                if ascending {
                    left.cmp(right)
                } else {
                    right.cmp(left)
                }
            });
            self.data.tracks = keyed.into_iter().map(|(_, track)| track).collect();
        }
        self.ui.track_sort = sort;
        self.ui.selected_track_index = selected_id
            .and_then(|id| self.data.tracks.iter().position(|track| track.id == id))
            .unwrap_or(0);
    }

    fn navigation_snapshot(&self) -> NavigationSnapshot {
        NavigationSnapshot {
            selected_home_index: self.ui.selected_home_index,
            active_view: self.ui.active_view,
            selected_playlist_index: self.ui.selected_playlist_index,
            selected_track_index: self.ui.selected_track_index,
            selected_search_index: self.ui.selected_search_index,
            selected_queue_index: self.ui.selected_queue_index,
            selected_artist_index: self.ui.selected_artist_index,
            selected_whats_new_index: self.ui.selected_whats_new_index,
            artist_page_album_index: self.ui.artist_page_album_index,
            artist_discography_filter: self.ui.artist_discography_filter,
            artist_list_source: self.ui.artist_list_source,
            active_library_tab: self.ui.active_library_tab,
            active_search_tab: self.ui.active_search_tab,
            tracks: self.data.tracks.clone(),
            original_tracks: self.data.original_tracks.clone(),
            track_context: self.data.active_tracklist_context.clone(),
            context_details: self.data.active_context_details.clone(),
            track_sort: self.ui.track_sort,
            track_sort_ascending: self.ui.track_sort_ascending,
            tracklist_image_url: self.data.tracklist_image_url.clone(),
            search_results: self.data.search_results.clone(),
            artist_page_data: self.data.artist_page_data.clone(),
        }
    }

    fn restore_navigation_snapshot(&mut self, snapshot: NavigationSnapshot) {
        self.ui.selected_home_index = snapshot.selected_home_index;
        self.ui.active_view = snapshot.active_view;
        self.ui.selected_playlist_index = snapshot.selected_playlist_index;
        self.ui.selected_track_index = snapshot.selected_track_index;
        self.ui.selected_search_index = snapshot.selected_search_index;
        self.ui.selected_queue_index = snapshot.selected_queue_index;
        self.ui.selected_artist_index = snapshot.selected_artist_index;
        self.ui.selected_whats_new_index = snapshot.selected_whats_new_index;
        self.ui.artist_page_album_index = snapshot.artist_page_album_index;
        self.ui.artist_discography_filter = snapshot.artist_discography_filter;
        self.ui.artist_list_source = snapshot.artist_list_source;
        self.ui.active_library_tab = snapshot.active_library_tab;
        self.ui.active_search_tab = snapshot.active_search_tab;
        self.data.tracks = snapshot.tracks;
        self.data.original_tracks = snapshot.original_tracks;
        self.data.active_tracklist_context = snapshot.track_context;
        self.data.active_context_details = snapshot.context_details;
        self.ui.track_sort = snapshot.track_sort;
        self.ui.track_sort_ascending = snapshot.track_sort_ascending;
        self.data.tracklist_image_url = snapshot.tracklist_image_url;
        self.data.search_results = snapshot.search_results;
        self.data.artist_page_data = snapshot.artist_page_data;
    }

    fn push_capped(stack: &mut Vec<NavigationSnapshot>, snapshot: NavigationSnapshot) {
        if stack.len() == HISTORY_LIMIT {
            stack.remove(0);
        }
        stack.push(snapshot);
    }

    pub fn push_view_history(&mut self) {
        let snapshot = self.navigation_snapshot();
        self.ui.picked_rows.clear();
        Self::push_capped(&mut self.ui.view_history, snapshot);
        self.ui.forward_history.clear();
    }

    pub fn pop_view_history(&mut self) -> bool {
        let Some(snapshot) = self.ui.view_history.pop() else {
            return false;
        };
        let current = self.navigation_snapshot();
        Self::push_capped(&mut self.ui.forward_history, current);
        self.restore_navigation_snapshot(snapshot);
        true
    }

    pub fn forward_view_history(&mut self) -> bool {
        let Some(snapshot) = self.ui.forward_history.pop() else {
            return false;
        };
        let current = self.navigation_snapshot();
        Self::push_capped(&mut self.ui.view_history, current);
        self.restore_navigation_snapshot(snapshot);
        true
    }

    pub fn reverse_tracks(&mut self) {
        self.ui.track_sort_ascending = !self.ui.track_sort_ascending;
        let selected_id = self
            .data
            .tracks
            .get(self.ui.selected_track_index)
            .map(|track| track.id.clone());
        self.data.tracks.reverse();
        self.ui.selected_track_index = selected_id
            .and_then(|id| self.data.tracks.iter().position(|track| track.id == id))
            .unwrap_or(0);
    }

    pub fn compute_library_view(&mut self) {
        use crate::config::SortMode;
        use crate::models::LibraryNode;
        use std::collections::HashSet;

        let mut view = Vec::new();

        // 0. Liked Songs (Always at the top)
        view.push(LibraryNode::Playlist {
            playlist: crate::models::Playlist {
                id: BuiltInList::LikedSongs.id().to_string(),
                name: self.t(BuiltInList::LikedSongs.title_key()),
                owner_id: "spotify".to_string(),
                ..Default::default()
            },
            indent: 0,
        });

        if self.ui.library_config.local_music_dir.is_some()
            || !self.data.local_library.tracks.is_empty()
        {
            view.push(LibraryNode::Playlist {
                playlist: crate::models::Playlist {
                    id: BuiltInList::LocalMusic.id().to_string(),
                    name: self.t(BuiltInList::LocalMusic.title_key()),
                    owner: self.t(keys::ui::LOCAL),
                    owner_id: "local".to_string(),
                    ..Default::default()
                },
                indent: 0,
            });
        }

        // Local playlists go through the same pinned/folder/loose pipeline as Spotify ones so
        // they can be pinned, foldered and reordered identically. Listing them first keeps them
        // at the top of the loose block under the default (manual) sort.
        let local_playlists = self
            .data
            .local_playlists
            .to_library_playlists(&self.data.local_library);
        let all: Vec<&crate::models::Playlist> = local_playlists
            .iter()
            .chain(self.data.playlists.iter())
            .collect();

        let pinned_set: HashSet<String> = self.ui.library_config.pinned.iter().cloned().collect();
        let mut folder_playlists: HashSet<String> = HashSet::new();

        // 1. Pinned Playlists
        for pid in &self.ui.library_config.pinned {
            if let Some(p) = all.iter().find(|p| &p.id == pid) {
                view.push(LibraryNode::Playlist {
                    playlist: (*p).clone(),
                    indent: 0,
                });
            }
        }

        // 2. Folders: Spotify's, nested as Spotify nests them, then echo's own, unless the
        // user has dragged them into another order. Spotify's folders win a playlist: one
        // Spotify has filed stays there, whatever an older config says.
        let spotify_foldered =
            crate::models::RootlistEntry::foldered_playlists(&self.data.spotify_rootlist);
        let open_spotify: HashSet<&str> = self
            .ui
            .library_config
            .open_spotify_folders
            .iter()
            .map(String::as_str)
            .collect();
        let position = self.library_order_positions();
        let tree = crate::models::RootlistEntry::tree(&self.data.spotify_rootlist);
        enum Block<'a> {
            Spotify(&'a crate::models::RootlistNode),
            Echo(&'a crate::config::Folder),
        }
        let mut blocks: Vec<(String, Block)> = tree
            .iter()
            .filter(|node| matches!(node, crate::models::RootlistNode::Folder { .. }))
            .map(|node| (node.key(), Block::Spotify(node)))
            .chain(self.ui.library_config.folders.iter().map(|folder| {
                (
                    crate::models::echo_folder_key(&folder.name),
                    Block::Echo(folder),
                )
            }))
            .collect();
        blocks.sort_by_key(|(key, _)| position.get(key.as_str()).copied().unwrap_or(usize::MAX));

        for (_, block) in blocks {
            match block {
                Block::Spotify(node) => push_spotify_node(
                    &mut view,
                    node,
                    0,
                    &open_spotify,
                    &position,
                    &self.data.playlists,
                ),
                Block::Echo(folder) => {
                    let members: Vec<&String> = folder
                        .playlists
                        .iter()
                        .filter(|pid| !spotify_foldered.contains(*pid))
                        .collect();
                    for pid in &members {
                        folder_playlists.insert((*pid).clone());
                    }
                    view.push(LibraryNode::Folder(folder.clone()));
                    if folder.is_open {
                        for pid in members {
                            if let Some(p) = all.iter().find(|p| &p.id == pid) {
                                view.push(LibraryNode::Playlist {
                                    playlist: (*p).clone(),
                                    indent: 1,
                                });
                            }
                        }
                    }
                }
            }
        }

        // 4. Loose playlists
        let mut loose: Vec<_> = all
            .iter()
            .filter(|p| {
                !pinned_set.contains(&p.id)
                    && !folder_playlists.contains(&p.id)
                    && !spotify_foldered.contains(&p.id)
            })
            .map(|p| (*p).clone())
            .collect();

        match self.ui.library_config.sort_mode {
            SortMode::Alphabetical => loose.sort_by_key(|a| a.name.to_lowercase()),
            SortMode::Creator => loose.sort_by_key(|a| a.owner.to_lowercase()),
            SortMode::Default => {
                // Drag reordering writes an explicit order; unknown playlists keep their API
                // order after the listed ones (the sort is stable).
                let order = &self.ui.library_config.playlist_order;
                if !order.is_empty() {
                    let position: std::collections::HashMap<&str, usize> = order
                        .iter()
                        .enumerate()
                        .map(|(index, id)| (id.as_str(), index))
                        .collect();
                    loose.sort_by_key(|p| {
                        position.get(p.id.as_str()).copied().unwrap_or(usize::MAX)
                    });
                }
            }
        }

        for p in loose {
            view.push(LibraryNode::Playlist {
                playlist: p,
                indent: 0,
            });
        }

        self.data.library_view = view;
    }

    fn library_order_positions(&self) -> std::collections::HashMap<&str, usize> {
        self.ui
            .library_config
            .library_order
            .iter()
            .enumerate()
            .map(|(index, key)| (key.as_str(), index))
            .collect()
    }

    /// Every set of rows that can be reordered among themselves, in displayed order and by
    /// key, with the key of the folder holding them: the folders at the top level (`None`),
    /// then the contents of each Spotify folder.
    pub fn library_sibling_groups(&self) -> Vec<(Option<String>, Vec<String>)> {
        use crate::models::RootlistNode;
        fn walk(
            nodes: &[RootlistNode],
            parent: Option<String>,
            position: &std::collections::HashMap<&str, usize>,
            out: &mut Vec<(Option<String>, Vec<String>)>,
        ) {
            let mut keys: Vec<String> = nodes.iter().map(RootlistNode::key).collect();
            keys.sort_by_key(|key| position.get(key.as_str()).copied().unwrap_or(usize::MAX));
            out.push((parent, keys));
            for node in nodes {
                if let RootlistNode::Folder { children, .. } = node {
                    walk(children, Some(node.key()), position, out);
                }
            }
        }

        let position = self.library_order_positions();
        let tree = crate::models::RootlistEntry::tree(&self.data.spotify_rootlist);
        let mut top: Vec<String> = tree
            .iter()
            .filter(|node| matches!(node, RootlistNode::Folder { .. }))
            .map(RootlistNode::key)
            .chain(
                self.ui
                    .library_config
                    .folders
                    .iter()
                    .map(|folder| crate::models::echo_folder_key(&folder.name)),
            )
            .collect();
        top.sort_by_key(|key| position.get(key.as_str()).copied().unwrap_or(usize::MAX));
        let mut groups = vec![(None, top)];
        for node in &tree {
            if let RootlistNode::Folder { children, .. } = node {
                walk(children, Some(node.key()), &position, &mut groups);
            }
        }
        groups
    }

    /// True when Spotify keeps this playlist inside one of its folders.
    pub fn in_spotify_folder(&self, playlist_id: &str) -> bool {
        crate::models::RootlistEntry::foldered_playlists(&self.data.spotify_rootlist)
            .contains(playlist_id)
    }

    pub fn save_library_config(&self) {
        let library = self.ui.library_config.clone();
        let _ = crate::config::AppConfig::update(|config| config.set_library(library));
    }

    pub fn save_volume(&self) {
        let volume = self.playback.volume;
        crate::config::AppConfig::update_later(|config| config.library.volume = volume);
    }

    pub fn begin_tracklist_load(&mut self, context: TrackListContext) {
        self.open_tracklist(context, Vec::new());
    }

    pub fn show_generated_tracks(&mut self, tracks: Vec<Track>, context: TrackListContext) {
        self.open_tracklist(context, tracks);
    }

    pub fn show_local_library(&mut self) {
        let tracks = self.data.local_library.to_tracks();
        self.open_tracklist(TrackListContext::local_library(), tracks);
    }

    pub fn show_local_playlist(&mut self, playlist_id: &str, title: String) {
        let tracks = self
            .data
            .local_playlists
            .tracks_for_playlist(playlist_id, &self.data.local_library);
        let context = TrackListContext::local_playlist(playlist_id.to_string(), title);
        self.open_tracklist(context, tracks);
    }

    fn open_tracklist(&mut self, context: TrackListContext, tracks: Vec<Track>) {
        let context_changed = self.ui.active_view != ActiveView::TrackList
            || self
                .data
                .active_tracklist_context
                .as_ref()
                .is_none_or(|active| active.id != context.id || active.kind != context.kind);
        if context_changed {
            self.push_view_history();
        }
        self.ui.active_view = ActiveView::TrackList;
        self.data.original_tracks.clone_from(&tracks);
        self.data.tracks = tracks;
        self.ui.selected_track_index = 0;
        self.data.tracklist_image_url = context.image_url.clone();
        self.data.active_tracklist_context = Some(context);
        self.data.active_context_details = None;
        self.ui.track_sort = TrackSort::Original;
        self.ui.track_sort_ascending = true;
        self.clear_header_image();
        self.clear_pending_artist_page();
    }

    /// The list the artist-list view currently shows; every len/render/activate site
    /// resolves rows through this so the source can't drift between them.
    pub fn artist_list(&self) -> &[crate::models::Artist] {
        match self.ui.artist_list_source {
            ArtistListSource::Followed => &self.data.followed_artists,
            ArtistListSource::Top => &self.data.top_artists,
        }
    }

    pub fn begin_artist_page_load(
        &mut self,
        artist_id: String,
        artist_name: String,
        image_url: Option<String>,
    ) {
        let artist_changed = self.ui.active_view != ActiveView::ArtistPage
            || self
                .data
                .artist_page_data
                .as_ref()
                .is_none_or(|artist| artist.artist_id != artist_id);
        if artist_changed {
            self.push_view_history();
        }
        self.data.artist_page_data = Some(ArtistPageData {
            artist_id: artist_id.clone(),
            artist_name,
            image_url,
            albums: Vec::new(),
            top_tracks: Vec::new(),
            chips: Default::default(),
        });
        self.data.pending_artist_page_id = Some(artist_id);
        self.ui.artist_page_album_index = 0;
        self.ui.artist_discography_filter = DiscographyFilter::All;
        self.data.artist_albums_loading = true;
        self.data.artist_top_tracks_loading = true;
        self.ui.active_view = ActiveView::ArtistPage;
        self.clear_header_image();
    }

    pub fn clear_pending_artist_page(&mut self) {
        self.data.pending_artist_page_id = None;
        self.data.artist_albums_loading = false;
        self.data.artist_top_tracks_loading = false;
    }

    fn clear_header_image(&mut self) {
        self.ui.active_library_header_image = None;
    }
}

/// The number shown in a list's index column: rows count from 1, while `relative` shows
/// vim-style distances from the selected row (which keeps its absolute number).
pub fn displayed_track_number(index: usize, selected: usize, relative: bool) -> usize {
    if relative && index != selected {
        index.abs_diff(selected)
    } else {
        index + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TrackListContextKind;

    #[test]
    fn relative_numbers_keep_current_absolute_and_show_distance_elsewhere() {
        assert_eq!(displayed_track_number(4, 4, true), 5);
        assert_eq!(displayed_track_number(1, 4, true), 3);
        assert_eq!(displayed_track_number(7, 4, true), 3);
        assert_eq!(displayed_track_number(1, 4, false), 2);
    }

    #[test]
    fn begin_tracklist_load_preserves_album_context() {
        let mut state = AppState::new();
        let context = TrackListContext::album(
            "album-id".to_string(),
            "Album".to_string(),
            "Artist".to_string(),
            Some("cover".to_string()),
        );

        state.begin_tracklist_load(context.clone());

        assert_eq!(state.data.active_tracklist_context, Some(context));
        assert_eq!(
            state
                .data
                .active_tracklist_context
                .as_ref()
                .map(|ctx| ctx.kind),
            Some(TrackListContextKind::Album)
        );
        assert_eq!(state.data.tracklist_image_url.as_deref(), Some("cover"));
    }

    #[test]
    fn generated_tracklists_do_not_look_like_playlists() {
        let mut state = AppState::new();
        state.show_generated_tracks(
            Vec::new(),
            TrackListContext::generated(
                BuiltInList::TopTracks.id(),
                BuiltInList::TopTracks.default_title(),
            ),
        );

        let context = state.data.active_tracklist_context.as_ref().unwrap();
        assert_eq!(context.kind, TrackListContextKind::Generated);
        assert!(!context.can_modify_playlist(Some(&"user".to_string())));
    }

    #[test]
    fn beginning_tracklist_load_clears_pending_artist() {
        let mut state = AppState::new();
        state.begin_artist_page_load("artist-id".to_string(), "Artist".to_string(), None);

        state.begin_tracklist_load(TrackListContext::playlist(
            "playlist-id".to_string(),
            "Playlist".to_string(),
            "Owner".to_string(),
            "owner-id".to_string(),
            None,
        ));

        assert_eq!(state.data.pending_artist_page_id, None);
    }

    #[test]
    fn local_music_entry_is_shown_when_library_has_tracks() {
        let mut state = AppState::new();
        state.data.local_library.tracks = vec![crate::models::LocalTrack {
            id: "local:track".to_string(),
            path: std::path::PathBuf::from("/music/track.mp3"),
            title: "Track".to_string(),
            artist: String::new(),
            album: String::new(),
            duration_ms: 0,
            artwork_path: None,
            file_size: 1,
            modified_unix_secs: 1,
        }];

        state.compute_library_view();

        assert!(state.data.library_view.iter().any(|node| matches!(
            node,
            crate::models::LibraryNode::Playlist { playlist, .. }
                if playlist.id == "local-library"
        )));
    }

    #[test]
    fn local_playlists_are_shown_in_library_view() {
        let mut state = AppState::new();
        state.data.local_playlists = crate::models::LocalPlaylists {
            playlists: vec![crate::models::LocalPlaylist {
                id: "local-playlist:one".to_string(),
                name: "Road".to_string(),
                created_unix_secs: 1,
                updated_unix_secs: 1,
                entries: Vec::new(),
            }],
        };

        state.compute_library_view();

        assert!(state.data.library_view.iter().any(|node| matches!(
            node,
            crate::models::LibraryNode::Playlist { playlist, .. }
                if playlist.id == "local-playlist:one" && playlist.owner_id == "local"
        )));
    }

    #[test]
    fn progress_estimation_when_playing() {
        let state = AppState::new();
        let pb = &state.playback;
        let effective = pb.display_progress_ms();
        assert_eq!(effective, 0);
    }

    #[test]
    fn set_status_sets_the_message_and_its_expiry() {
        let mut state = AppState::new();
        let before = std::time::Instant::now();
        state.set_status("Saved", 4);
        let after = std::time::Instant::now();
        assert_eq!(state.ui.status_message.as_deref(), Some("Saved"));
        let expiry = state.ui.status_message_expiry.unwrap();
        let secs = std::time::Duration::from_secs(4);
        assert!(before + secs <= expiry && expiry <= after + secs);
    }

    #[test]
    fn t_looks_up_the_configured_language() {
        let mut state = AppState::new();
        state.ui.library_config.language = "zh-CN".to_string();
        let translated = state.t(keys::ui::QUEUE_NEXT_UP);
        assert_eq!(translated, crate::i18n::t(keys::ui::QUEUE_NEXT_UP, "zh-CN"));
        assert_ne!(translated, crate::i18n::t(keys::ui::QUEUE_NEXT_UP, "en"));
        state.ui.library_config.language = "fr".to_string();
        assert_eq!(
            state.t(keys::ui::queue_next_from("Mix")),
            crate::i18n::t(keys::ui::queue_next_from("Mix"), "en")
        );
    }

    #[test]
    fn progress_capped_at_duration() {
        let mut state = AppState::new();
        state.playback.duration_ms = 5000;
        state.playback.progress_ms = 4900;
        state.playback.is_playing = true;
        state.playback.playback_last_updated_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(10));
        let effective = state.playback.display_progress_ms();
        assert_eq!(effective, 5000);
    }

    #[test]
    fn progress_paused_uses_stored_value() {
        let mut state = AppState::new();
        state.playback.duration_ms = 10000;
        state.playback.progress_ms = 3000;
        state.playback.is_playing = false;
        state.playback.playback_last_updated_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(5));
        let effective = state.playback.display_progress_ms();
        assert_eq!(effective, 3000);
    }

    #[test]
    fn progress_no_timestamp_defaults_to_stored() {
        let mut state = AppState::new();
        state.playback.duration_ms = 10000;
        state.playback.progress_ms = 5000;
        state.playback.is_playing = true;
        state.playback.playback_last_updated_at = None;
        let effective = state.playback.display_progress_ms();
        assert_eq!(effective, 5000);
    }

    #[test]
    fn progress_advances_with_elapsed_time() {
        let mut state = AppState::new();
        state.playback.duration_ms = 300000;
        state.playback.progress_ms = 10000;
        state.playback.is_playing = true;
        state.playback.playback_last_updated_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(3));
        let effective = state.playback.display_progress_ms();
        // 10000 + ~3000ms = ~13000, allow 120ms tolerance
        assert!(
            (12940..=13060).contains(&effective),
            "expected ~13000, got {effective}"
        );
    }

    #[test]
    fn track_sort_preserves_selection_and_original_order() {
        let mut state = AppState::new();
        let track = |id: &str, name: &str, duration_ms| crate::models::Track {
            name: name.to_string(),
            duration_ms,
            ..crate::fixtures::track(id)
        };
        state.data.tracks = vec![track("b", "Beta", 2), track("a", "Alpha", 3)];
        state.data.original_tracks = state.data.tracks.clone();
        state.ui.selected_track_index = 0;

        state.sort_tracks(TrackSort::Title);
        assert_eq!(state.data.tracks[0].id, "a");
        assert_eq!(state.ui.selected_track_index, 1);

        state.reverse_tracks();
        assert_eq!(state.data.tracks[0].id, "b");
        assert_eq!(state.ui.selected_track_index, 0);

        state.sort_tracks(TrackSort::Original);
        assert_eq!(state.data.tracks[0].id, "b");
    }

    #[test]
    fn track_sorts_ignore_case_and_break_ties_by_id_in_either_direction() {
        let mut state = AppState::new();
        let track = |id: &str, name: &str, added_at: Option<&str>| crate::models::Track {
            name: name.to_string(),
            added_at: added_at.map(str::to_string),
            ..crate::fixtures::track(id)
        };
        state.data.tracks = vec![
            track("c", "beta", Some("2")),
            track("a", "Beta", None),
            track("b", "alpha", Some("1")),
        ];
        let ids = |state: &AppState| -> Vec<String> {
            state.data.tracks.iter().map(|t| t.id.clone()).collect()
        };
        state.sort_tracks(TrackSort::Title);
        assert_eq!(ids(&state), ["b", "a", "c"]);
        state.ui.track_sort_ascending = false;
        state.sort_tracks(TrackSort::Title);
        assert_eq!(ids(&state), ["c", "a", "b"]);
        state.sort_tracks(TrackSort::Added);
        assert_eq!(ids(&state), ["a", "b", "c"]);
        state.ui.track_sort_ascending = false;
        state.sort_tracks(TrackSort::Added);
        assert_eq!(ids(&state), ["c", "b", "a"]);
    }

    #[test]
    fn seek_target_clamps_relative_offsets() {
        let playback = PlaybackState {
            duration_ms: 60_000,
            progress_ms: 2_000,
            ..Default::default()
        };
        assert_eq!(playback.seek_target(-5), 0);
        assert_eq!(playback.seek_target(90), 60_000);
    }

    #[test]
    fn mute_restores_previous_volume() {
        let mut playback = PlaybackState {
            volume: 37,
            ..Default::default()
        };
        assert_eq!(playback.toggle_mute_target(), 0);
        playback.volume = 0;
        assert_eq!(playback.toggle_mute_target(), 37);
    }

    #[test]
    fn view_history_restores_tracklist_without_refetching() {
        let mut state = AppState::new();
        state.show_generated_tracks(
            vec![crate::models::Track {
                name: "Track".to_string(),
                duration_ms: 0,
                ..crate::fixtures::track("track")
            }],
            TrackListContext::generated("one", "One"),
        );
        state.ui.selected_track_index = 0;
        state.push_view_history();
        state.ui.active_view = ActiveView::Queue;
        state.data.tracks.clear();

        assert!(state.pop_view_history());
        assert_eq!(state.ui.active_view, ActiveView::TrackList);
        assert_eq!(state.data.tracks[0].id, "track");
    }

    #[test]
    fn forward_history_restores_after_back() {
        let mut state = AppState::new();
        state.show_generated_tracks(
            vec![crate::models::Track {
                name: "Track".to_string(),
                duration_ms: 0,
                ..crate::fixtures::track("track")
            }],
            TrackListContext::generated("one", "One"),
        );
        state.push_view_history();
        state.ui.active_view = ActiveView::Queue;
        state.data.tracks.clear();

        assert!(state.pop_view_history());
        assert_eq!(state.ui.active_view, ActiveView::TrackList);

        assert!(state.forward_view_history());
        assert_eq!(state.ui.active_view, ActiveView::Queue);
        assert!(state.data.tracks.is_empty());

        assert!(state.pop_view_history());
        assert_eq!(state.ui.active_view, ActiveView::TrackList);
        assert_eq!(state.data.tracks[0].id, "track");
        assert!(state.forward_view_history());
        assert_eq!(state.ui.active_view, ActiveView::Queue);
    }

    #[test]
    fn new_navigation_clears_forward_history() {
        let mut state = AppState::new();
        state.push_view_history();
        state.ui.active_view = ActiveView::Queue;
        assert!(state.pop_view_history());
        assert!(!state.ui.forward_history.is_empty());

        state.push_view_history();
        assert!(state.ui.forward_history.is_empty());
        assert!(!state.forward_view_history());
    }
}
