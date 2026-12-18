//! The `:` command registry used by the desktop command bar.
//!
//! The command bar edits `state.ui.command_buffer` and calls [`submit`] on Enter; Tab completion
//! goes through [`cycle_suggestion`]. The UI owns only the key handling — everything the commands
//! *do* lives here.

use crate::app::{AppMode, AppState};
use crate::events::AppEvent;
use crate::i18n::{Key, Locale, Message, keys};
use crate::models::TrackListContext;

/// Every `:` command, as `(usage, description)`.
///
/// This is the single source for both Tab completion and the desktop's help overlay — adding a
/// command here makes it complete *and* documented, so the two cannot drift apart. The name is
/// the first whitespace-separated token of the usage string.
pub const COMMANDS: &[(&str, Key)] = &[
    ("q", keys::commands::QUIT),
    ("qa", keys::commands::QUIT),
    ("wq", keys::commands::QUIT),
    ("newfolder <name>", keys::commands::NEWFOLDER),
    ("delfolder", keys::commands::DELFOLDER),
    ("sort <mode>", keys::commands::SORT),
    ("theme <name>", keys::commands::THEME),
    ("mode <auto|dark|light>", keys::commands::MODE),
    ("search <query>", keys::commands::SEARCH),
    ("queue", keys::commands::QUEUE),
    ("clearqueue", keys::commands::CLEARQUEUE),
    ("clearhistory", keys::commands::CLEARHISTORY),
    ("vis", keys::commands::VIS),
    ("visbins <5-32>", keys::commands::VISBINS),
    ("album", keys::commands::ALBUM),
    ("lang <en|zh|zh-CN>", keys::commands::LANG),
    ("newplaylist <name>", keys::commands::NEWPLAYLIST),
    ("newlocalplaylist <name>", keys::commands::NEWLOCALPLAYLIST),
    ("localpath <abs-path>", keys::commands::LOCALPATH),
    ("rescanlocal", keys::commands::RESCANLOCAL),
    ("spotifylogin", keys::commands::SPOTIFYLOGIN),
    ("rename <name>", keys::commands::RENAME),
    ("pixelate <n>", keys::commands::PIXELATE),
    ("backdrop <name>", keys::commands::BACKDROP),
    ("autoupdate [on|off]", keys::commands::AUTOUPDATE),
    ("tray [on|off]", keys::commands::TRAY),
    ("seek <s|+s|-s>", keys::commands::SEEK),
    ("sleep <30m|1h|off>", keys::commands::SLEEP),
    ("mute", keys::commands::MUTE),
    ("open [url|uri]", keys::commands::OPEN),
    ("relative <on|off|toggle>", keys::commands::RELATIVE),
    ("range <short|medium|long>", keys::commands::RANGE),
];

/// Just the command names, for completion matching.
fn command_names() -> Vec<&'static str> {
    COMMANDS
        .iter()
        .map(|(usage, _)| usage.split_whitespace().next().unwrap_or(usage))
        .collect()
}

fn generate_command_suggestions(state: &AppState) -> Vec<String> {
    let commands = command_names();
    let mut parts = state.ui.command_buffer.splitn(2, ' ');
    let cmd = parts.next().unwrap_or("");
    let arg = parts.next();

    if let Some(arg_str) = arg {
        let options: Vec<String> = match cmd {
            "theme" => {
                let mut themes: Vec<String> = state.ui.themes.keys().cloned().collect();
                themes.sort();
                themes
            }
            "sort" => [
                "default", "alpha", "creator", "original", "title", "artist", "album", "duration",
                "added", "addedby", "reverse",
            ]
            .map(String::from)
            .to_vec(),
            "lang" => Locale::CODES.map(String::from).to_vec(),
            "range" => ["short", "medium", "long"].map(String::from).to_vec(),
            "sleep" => ["15m", "30m", "45m", "1h", "90m", "off"]
                .map(String::from)
                .to_vec(),
            "backdrop" => crate::config::BackdropMode::ALL
                .map(|mode| mode.name().to_string())
                .to_vec(),
            "mode" => crate::config::ThemeMode::ALL
                .map(|mode| mode.name().to_string())
                .to_vec(),
            _ => vec![],
        };
        options
            .into_iter()
            .filter(|option| option.starts_with(arg_str))
            .collect()
    } else {
        commands
            .into_iter()
            .filter(|c| c.starts_with(cmd))
            .map(String::from)
            .collect()
    }
}

/// Tab / shift-Tab: generate suggestions on the first press, then cycle through them,
/// rewriting the command buffer with the selected completion.
pub fn cycle_suggestion(state: &mut AppState, forward: bool) {
    if state.ui.command_suggestions.is_empty() {
        state.ui.command_suggestions = generate_command_suggestions(state);
        state.ui.command_suggestion_index = if state.ui.command_suggestions.is_empty() {
            None
        } else {
            Some(0)
        };
        state.ui.command_base_buffer = state.ui.command_buffer.clone();
    } else if let Some(idx) = state.ui.command_suggestion_index {
        if forward {
            state.ui.command_suggestion_index =
                Some((idx + 1) % state.ui.command_suggestions.len());
        } else {
            state.ui.command_suggestion_index = Some(
                (idx + state.ui.command_suggestions.len() - 1) % state.ui.command_suggestions.len(),
            );
        }
    }

    if let Some(idx) = state.ui.command_suggestion_index {
        let suggestion = &state.ui.command_suggestions[idx];
        let mut parts = state.ui.command_base_buffer.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next();

        if arg.is_some() {
            state.ui.command_buffer = format!("{} {}", cmd, suggestion);
        } else {
            state.ui.command_buffer = suggestion.clone();
        }
    }
}

/// Any edit to the buffer invalidates the completion state.
pub fn clear_suggestions(state: &mut AppState) {
    state.ui.command_suggestions.clear();
    state.ui.command_suggestion_index = None;
    state.ui.command_base_buffer.clear();
}

/// Enter: consume the buffer, leave command mode and run the command. `:q` and friends set
/// `state.ui.is_running = false` — frontends check it after calling this and exit.
pub fn submit(state: &mut AppState) -> Option<AppEvent> {
    clear_suggestions(state);
    let cmd = state.ui.command_buffer.clone();
    state.ui.command_buffer.clear();
    state.ui.mode = AppMode::Normal;
    execute(state, &cmd)
}

pub fn run(state: &mut AppState, cmd: &str) -> Option<AppEvent> {
    execute(state, cmd)
}

fn unquote_path(text: &str) -> &str {
    let text = text.trim();
    let unquoted = text
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .or_else(|| {
            text.strip_prefix('\'')
                .and_then(|inner| inner.strip_suffix('\''))
        })
        .unwrap_or(text);
    unquoted.trim()
}

/// Reads `~` and `~/…` as the home directory, the way a shell would. `~user` is left alone.
pub fn expand_home(text: &str) -> std::path::PathBuf {
    let rest = match text.strip_prefix('~') {
        Some("") => Some(""),
        Some(rest) => rest.strip_prefix(['/', '\\']),
        None => None,
    };
    match (rest, dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => std::path::PathBuf::from(text),
    }
}

fn command_remainder<'a>(command: &'a str, command_name: &str) -> &'a str {
    command
        .trim()
        .strip_prefix(command_name)
        .map(str::trim)
        .unwrap_or_default()
}

/// `:sleep` argument: `off` clears the timer (`Some(None)`), `<n>m`/`<n>h`/bare minutes set
/// it; anything else is invalid (`None`).
fn parse_sleep_arg(arg: &str) -> Option<Option<std::time::Duration>> {
    let arg = arg.trim();
    if arg.eq_ignore_ascii_case("off") {
        return Some(None);
    }
    let (number, unit_secs) = match arg.chars().last() {
        Some('m') | Some('M') => (&arg[..arg.len() - 1], 60u64),
        Some('h') | Some('H') => (&arg[..arg.len() - 1], 3600u64),
        _ => (arg, 60u64),
    };
    let minutes: u64 = number.parse().ok().filter(|n| *n > 0)?;
    Some(Some(std::time::Duration::from_secs(minutes * unit_secs)))
}

/// `on`, `off`, or no argument to flip `current`; `None` for anything else.
fn parse_switch(arg: Option<&str>, current: bool) -> Option<bool> {
    match arg {
        Some("on") => Some(true),
        Some("off") => Some(false),
        None => Some(!current),
        Some(_) => None,
    }
}

fn set_status(state: &mut AppState, message: impl Into<Message>) {
    state.set_status(state.t(message), 3);
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum SpotifyTarget {
    Track(String),
    Album(String),
    Artist(String),
    Playlist(String),
}

fn parse_spotify_target(value: &str) -> Option<SpotifyTarget> {
    let value = value.trim();
    let (kind, id) = if let Some(uri) = value.strip_prefix("spotify:") {
        let mut parts = uri.split(':');
        (parts.next()?, parts.next()?)
    } else {
        let path = value
            .strip_prefix("https://open.spotify.com/")
            .or_else(|| value.strip_prefix("http://open.spotify.com/"))?;
        let mut parts = path.split('/');
        (parts.next()?, parts.next()?.split(['?', '#']).next()?)
    };
    if id.is_empty()
        || !id
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(match kind {
        "track" => SpotifyTarget::Track(id.to_string()),
        "album" => SpotifyTarget::Album(id.to_string()),
        "artist" => SpotifyTarget::Artist(id.to_string()),
        "playlist" => SpotifyTarget::Playlist(id.to_string()),
        _ => return None,
    })
}

fn open_spotify_target(state: &mut AppState, target: SpotifyTarget) -> Option<AppEvent> {
    match target {
        SpotifyTarget::Track(track_id) => Some(AppEvent::PlayTrack {
            target: crate::models::PlaybackTarget::SpotifyTrack {
                track_id: track_id.clone(),
            },
            track_id,
            title: String::new(),
            artist: String::new(),
            duration_ms: 0,
            image_url: None,
            album_id: None,
        }),
        SpotifyTarget::Album(album_id) => {
            let context = TrackListContext::album(
                album_id,
                state.t(keys::ui::SPOTIFY_ALBUM),
                String::new(),
                None,
            );
            crate::intent::load_context(state, context)
        }
        SpotifyTarget::Playlist(playlist_id) => {
            let context = TrackListContext::playlist(
                playlist_id,
                state.t(keys::ui::SPOTIFY_PLAYLIST),
                String::new(),
                String::new(),
                None,
            );
            crate::intent::load_context(state, context)
        }
        SpotifyTarget::Artist(artist_id) => {
            let name = state.t(keys::ui::SPOTIFY_ARTIST);
            state.begin_artist_page_load(artist_id.clone(), name, None);
            Some(AppEvent::LoadArtistPage {
                artist_id,
                artist_name: None,
                artist_image_url: None,
            })
        }
    }
}

fn set_language(state: &mut AppState, code: &str) -> bool {
    let Some(locale) = Locale::parse(code) else {
        state.set_status(state.t(keys::messages::unknown_language(code)), 4);
        return false;
    };
    state.ui.library_config.language = locale.code().to_string();
    state.compute_library_view();
    state.set_status(state.t(keys::messages::language_set(locale.name())), 4);
    true
}

fn execute(state: &mut AppState, cmd: &str) -> Option<AppEvent> {
    let mut args = cmd.split_whitespace();
    if let Some(cmd_name) = args.next() {
        match cmd_name {
            "q" | "qa" | "wq" => {
                state.ui.is_running = false;
            }
            "spotifylogin" => {
                state.ui.mode = AppMode::Authenticating;
                return Some(AppEvent::StartAuth);
            }
            "seek" => {
                let Some(value) = args.next() else {
                    set_status(state, keys::messages::SEEK_USAGE);
                    return None;
                };
                let Ok(seconds) = value.parse::<i64>() else {
                    set_status(state, keys::messages::SEEK_INVALID);
                    return None;
                };
                let target = if value.starts_with('+') || value.starts_with('-') {
                    state.playback.seek_target(seconds)
                } else {
                    seconds
                        .max(0)
                        .saturating_mul(1_000)
                        .min(i64::from(state.playback.duration_ms)) as u32
                };
                if state.playback.playing_track_id.is_none() || state.playback.duration_ms == 0 {
                    set_status(state, keys::messages::NOTHING_SEEKABLE);
                    return None;
                }
                return crate::intent::seek_to(state, target);
            }
            "range" => {
                let parsed = match args.next() {
                    Some("short") => Some(crate::models::TopItemsRange::Short),
                    Some("medium") => Some(crate::models::TopItemsRange::Medium),
                    Some("long") => Some(crate::models::TopItemsRange::Long),
                    _ => None,
                };
                let Some(range) = parsed else {
                    set_status(state, keys::messages::RANGE_USAGE);
                    return None;
                };
                return crate::intent::set_top_items_range(state, range);
            }
            "mute" => return Some(crate::intent::toggle_mute(state)),
            "sleep" => {
                let arg = command_remainder(cmd, "sleep");
                let Some(duration) = parse_sleep_arg(arg) else {
                    set_status(state, keys::messages::SLEEP_USAGE);
                    return None;
                };
                match duration {
                    Some(_) => set_status(state, keys::messages::sleep_timer_set(arg)),
                    None => set_status(state, keys::messages::SLEEP_TIMER_OFF),
                }
                return Some(AppEvent::SetSleepTimer { duration });
            }
            "open" => {
                let value = {
                    let remainder = command_remainder(cmd, "open");
                    if remainder.is_empty() {
                        match crate::platform::read_clipboard() {
                            Ok(value) => value,
                            Err(error) => {
                                set_status(state, keys::messages::clipboard_read_failed(error));
                                return None;
                            }
                        }
                    } else {
                        remainder.to_string()
                    }
                };
                let Some(target) = parse_spotify_target(&value) else {
                    set_status(state, keys::messages::OPEN_USAGE);
                    return None;
                };
                return open_spotify_target(state, target);
            }
            "relative" => {
                let current = state.ui.library_config.relative_line_numbers;
                let arg = args.next().filter(|arg| *arg != "toggle");
                let Some(enabled) = parse_switch(arg, current) else {
                    set_status(state, keys::messages::RELATIVE_USAGE);
                    return None;
                };
                state.ui.library_config.relative_line_numbers = enabled;
                state.save_library_config();
                set_status(
                    state,
                    if state.ui.library_config.relative_line_numbers {
                        keys::messages::RELATIVE_ON
                    } else {
                        keys::messages::RELATIVE_OFF
                    },
                );
            }
            "backdrop" => {
                let names = crate::config::BackdropMode::ALL
                    .map(|mode| mode.name())
                    .join("|");
                match args.next().and_then(crate::config::BackdropMode::parse) {
                    Some(mode) => {
                        state.ui.library_config.immersive_backdrop = mode;
                        state.save_library_config();
                        set_status(state, keys::messages::backdrop_set(mode.name()));
                    }
                    None => set_status(state, keys::messages::backdrop_usage(names)),
                }
            }
            "mode" => match args.next().and_then(crate::config::ThemeMode::parse) {
                Some(mode) => {
                    crate::intent::set_theme_mode(state, mode);
                    set_status(state, keys::messages::mode_set(mode.name()));
                }
                None => set_status(state, keys::messages::MODE_USAGE),
            },
            "newfolder" => {
                let name = args.collect::<Vec<&str>>().join(" ");
                if !name.is_empty() {
                    state.ui.library_config.folders.push(crate::config::Folder {
                        name,
                        is_open: true,
                        playlists: vec![],
                    });
                    state.save_library_config();
                    state.compute_library_view();
                }
            }
            "sort" => {
                if let Some(mode) = args.next() {
                    match mode {
                        // The manual order drag-and-drop builds in `playlist_order`. Without
                        // this there is no way back to it once alpha or creator is picked.
                        "default" => {
                            state.ui.library_config.sort_mode = crate::config::SortMode::Default
                        }
                        "alpha" => {
                            state.ui.library_config.sort_mode =
                                crate::config::SortMode::Alphabetical
                        }
                        "creator" => {
                            state.ui.library_config.sort_mode = crate::config::SortMode::Creator
                        }
                        "original" | "title" | "artist" | "album" | "duration" | "added"
                        | "addedby" | "reverse" => {
                            if state.ui.active_view != crate::app::ActiveView::TrackList {
                                set_status(state, keys::messages::SORT_NEEDS_TRACK_LIST);
                            } else {
                                let sort = match mode {
                                    "title" => crate::app::TrackSort::Title,
                                    "artist" => crate::app::TrackSort::Artist,
                                    "album" => crate::app::TrackSort::Album,
                                    "duration" => crate::app::TrackSort::Duration,
                                    "added" => crate::app::TrackSort::Added,
                                    "addedby" => crate::app::TrackSort::AddedBy,
                                    _ => crate::app::TrackSort::Original,
                                };
                                if mode == "reverse" {
                                    state.reverse_tracks();
                                    set_status(state, keys::messages::TRACKS_REVERSED);
                                } else {
                                    state.ui.track_sort_ascending = true;
                                    state.sort_tracks(sort);
                                    set_status(state, keys::messages::tracks_sorted(mode));
                                }
                            }
                            return None;
                        }
                        _ => set_status(state, keys::messages::SORT_USAGE),
                    }
                    state.save_library_config();
                    state.compute_library_view();
                }
            }
            "delfolder" => {
                // Deletes currently selected folder
                if state.ui.active_view == crate::app::ActiveView::Library
                    && state.ui.selected_playlist_index < state.data.library_view.len()
                    && let crate::models::LibraryNode::Folder(f) =
                        &state.data.library_view[state.ui.selected_playlist_index]
                {
                    let name = f.name.clone();
                    state.ui.library_config.folders.retain(|fd| fd.name != name);
                    let key = crate::models::echo_folder_key(&name);
                    state.ui.library_config.library_order.retain(|k| k != &key);
                    state.save_library_config();
                    state.compute_library_view();
                }
            }
            "theme" => {
                if let Some(theme_name) = args.next() {
                    let message = if crate::intent::apply_theme(state, theme_name) {
                        // Under `auto`, a theme for the appearance the system is not in is
                        // saved without showing, so say when it will.
                        let shown =
                            state.ui.library_config.active_theme.as_deref() == Some(theme_name);
                        if shown {
                            keys::messages::theme_set(theme_name)
                        } else {
                            let scheme =
                                crate::theme::scheme_of(theme_name, &state.ui.themes[theme_name]);
                            keys::messages::theme_set_for_mode(theme_name, scheme.name())
                        }
                    } else {
                        let mut theme_names: Vec<&String> = state.ui.themes.keys().collect();
                        theme_names.sort();
                        keys::messages::unknown_theme(
                            theme_name,
                            theme_names
                                .iter()
                                .map(|s| s.as_str())
                                .collect::<Vec<_>>()
                                .join(", "),
                        )
                    };
                    state.set_status(state.t(message), 4);
                }
            }
            "lang" => {
                if let Some(code) = args.next()
                    && set_language(state, code)
                {
                    state.save_library_config();
                }
            }
            "pixelate" => {
                if let Some(pixel_str) = args.next() {
                    if let Ok(pixels) = pixel_str.parse::<u32>() {
                        state.ui.library_config.cover_img_pixels = pixels;
                        state.save_library_config();
                        set_status(state, keys::messages::pixelate_set(pixels));

                        // Transfer current track image to previous to prevent blanking during re-fetch
                        state.playback.previous_track_image =
                            state.playback.playing_track_image.take();
                        state.playback.fetching_track_id = None;

                        if state.ui.active_view == crate::app::ActiveView::TrackList {
                            return Some(AppEvent::ReloadHeaderImage);
                        }
                    } else {
                        set_status(state, keys::messages::PIXELATE_INVALID);
                    }
                } else {
                    let pixels = state.ui.library_config.cover_img_pixels;
                    set_status(state, keys::messages::pixelate_current(pixels));
                }
            }
            "autoupdate" => {
                let Some(enabled) = parse_switch(args.next(), state.ui.library_config.auto_update)
                else {
                    set_status(state, keys::desktop::settings::updates::AUTO_USAGE);
                    return None;
                };
                state.ui.library_config.auto_update = enabled;
                state.save_library_config();
                let key = if state.ui.library_config.auto_update {
                    keys::desktop::settings::updates::AUTO_ON
                } else {
                    keys::desktop::settings::updates::AUTO_OFF
                };
                set_status(state, key);
            }
            "tray" => {
                let Some(enabled) =
                    parse_switch(args.next(), state.ui.library_config.close_to_tray)
                else {
                    set_status(state, keys::messages::TRAY_USAGE);
                    return None;
                };
                state.ui.library_config.close_to_tray = enabled;
                state.save_library_config();
                set_status(
                    state,
                    if state.ui.library_config.close_to_tray {
                        keys::messages::TRAY_ON
                    } else {
                        keys::messages::TRAY_OFF
                    },
                );
            }
            "search" => {
                let query = args.collect::<Vec<&str>>().join(" ");
                if let Some(event) = crate::intent::global_search(state, &query) {
                    return Some(event);
                }
                set_status(state, keys::messages::SEARCH_USAGE);
            }
            "album" => {
                if let Some(album_id) =
                    crate::intent::focused_track(state).and_then(|track| track.album_id)
                {
                    let context = TrackListContext::album(
                        album_id.clone(),
                        state.t(keys::ui::ALBUM),
                        String::new(),
                        None,
                    );
                    return crate::intent::load_context(state, context);
                } else {
                    set_status(state, keys::messages::NO_ALBUM_FOR_TRACK);
                }
            }
            "newplaylist" | "newlocalplaylist" => {
                let name = args.collect::<Vec<&str>>().join(" ");
                if !name.is_empty() {
                    let local = cmd_name == "newlocalplaylist";
                    set_status(
                        state,
                        if local {
                            keys::messages::creating_local_playlist(&name)
                        } else {
                            keys::messages::creating_playlist(&name)
                        },
                    );
                    return Some(if local {
                        AppEvent::CreateLocalPlaylist(name)
                    } else {
                        AppEvent::CreatePlaylist(name)
                    });
                }
            }
            "localpath" => {
                let path_text = unquote_path(command_remainder(cmd, "localpath"));
                if path_text.is_empty() {
                    set_status(state, keys::messages::LOCALPATH_USAGE);
                } else {
                    let path = expand_home(path_text);
                    if !path.is_absolute() {
                        set_status(state, keys::messages::LOCALPATH_NOT_ABSOLUTE);
                    } else if !path.is_dir() {
                        set_status(state, keys::messages::LOCALPATH_NOT_DIRECTORY);
                    } else {
                        state.ui.library_config.local_music_dir = Some(path.clone());
                        state.save_library_config();
                        state.compute_library_view();
                        set_status(state, keys::messages::scanning_local_music(path.display()));
                        return Some(AppEvent::ScanLocalLibrary(path));
                    }
                }
            }
            "rescanlocal" => {
                if let Some(path) = state.ui.library_config.local_music_dir.clone() {
                    set_status(
                        state,
                        keys::messages::rescanning_local_music(path.display()),
                    );
                    return Some(AppEvent::RescanLocalLibrary);
                } else {
                    set_status(state, keys::messages::NO_LOCAL_MUSIC_PATH);
                }
            }
            "rename" => {
                // Renames the selected sidebar node regardless of the active view — the
                // desktop's context menu reaches here while a track list is showing.
                let name = args.collect::<Vec<&str>>().join(" ");
                if !name.is_empty()
                    && let Some(node) = state
                        .data
                        .library_view
                        .get(state.ui.selected_playlist_index)
                {
                    match node {
                        crate::models::LibraryNode::Playlist { playlist, .. } => {
                            return Some(AppEvent::RenamePlaylist(playlist.id.clone(), name));
                        }
                        crate::models::LibraryNode::Folder(f) => {
                            let old_name = f.name.clone();
                            if let Some(idx) = state
                                .ui
                                .library_config
                                .folders
                                .iter()
                                .position(|fd| fd.name == old_name)
                            {
                                state.ui.library_config.folders[idx].name = name.clone();
                                let old_key = crate::models::echo_folder_key(&old_name);
                                for key in &mut state.ui.library_config.library_order {
                                    if *key == old_key {
                                        *key = crate::models::echo_folder_key(&name);
                                    }
                                }
                            }
                            state.save_library_config();
                            state.compute_library_view();
                            set_status(state, keys::messages::folder_renamed(&name));
                        }
                        crate::models::LibraryNode::SpotifyFolder { .. } => {
                            set_status(state, keys::messages::SPOTIFY_FOLDER_RENAME);
                        }
                    }
                }
            }
            "clearqueue" => return crate::intent::clear_queue(state),
            "clearhistory" => crate::intent::clear_play_history(state),
            "queue" => {
                state.ui.active_view = crate::app::ActiveView::Queue;
                state.ui.selected_queue_index = 0;
                return Some(AppEvent::FetchQueue);
            }
            "vis" => {
                let mut next_val = !state.ui.library_config.enable_visualizer;
                if let Some(flag) = &state.playback.enable_visualizer {
                    let current = flag.load(std::sync::atomic::Ordering::Relaxed);
                    next_val = !current;
                    flag.store(next_val, std::sync::atomic::Ordering::Relaxed);
                }
                state.ui.library_config.enable_visualizer = next_val;
                state.save_library_config();
                set_status(
                    state,
                    if next_val {
                        keys::messages::VISUALIZER_ON
                    } else {
                        keys::messages::VISUALIZER_OFF
                    },
                );
            }
            "visbins" => {
                let message = if let Some(bins_str) = args.next() {
                    if let Ok(bins) = bins_str.parse::<usize>() {
                        if (5..=32).contains(&bins) {
                            state.ui.vis_bins = bins;
                            state.ui.library_config.vis_bins = bins;
                            state.save_library_config();
                            keys::messages::visbins_set(bins)
                        } else {
                            keys::messages::VISBINS_RANGE.into()
                        }
                    } else {
                        keys::messages::INVALID_NUMBER.into()
                    }
                } else {
                    keys::messages::visbins_current(state.ui.vis_bins)
                };
                set_status(state, message);
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn autoupdate_command_toggles_and_takes_on_off() {
        let mut state = AppState::new();
        for (command, enabled, message) in [
            ("autoupdate", false, "Automatic updates off"),
            ("autoupdate on", true, "Automatic updates on"),
            ("autoupdate off", false, "Automatic updates off"),
            ("autoupdate invalid", false, "Usage: autoupdate [on|off]"),
        ] {
            assert!(submit_command(&mut state, command).is_none());
            assert_eq!(state.ui.library_config.auto_update, enabled);
            assert_eq!(state.ui.status_message.as_deref(), Some(message));
            assert!(state.ui.status_message_expiry.is_some());
        }
    }
    use super::*;

    #[test]
    fn sleep_arg_parses_minutes_hours_and_off() {
        use std::time::Duration;
        assert_eq!(
            parse_sleep_arg("30m"),
            Some(Some(Duration::from_secs(30 * 60)))
        );
        assert_eq!(
            parse_sleep_arg("2h"),
            Some(Some(Duration::from_secs(2 * 3600)))
        );
        assert_eq!(
            parse_sleep_arg("45"),
            Some(Some(Duration::from_secs(45 * 60)))
        );
        assert_eq!(parse_sleep_arg("off"), Some(None));
        assert_eq!(parse_sleep_arg("OFF"), Some(None));
        assert_eq!(parse_sleep_arg(""), None);
        assert_eq!(parse_sleep_arg("0m"), None);
        assert_eq!(parse_sleep_arg("soon"), None);
    }

    fn submit_command(state: &mut AppState, command: &str) -> Option<AppEvent> {
        state.ui.command_buffer = command.to_string();
        submit(state)
    }

    #[test]
    fn mode_and_theme_choose_per_appearance() {
        use crate::config::{Scheme, ThemeMode};
        let mut state = AppState::new();
        let active = |state: &AppState| state.ui.library_config.active_theme.clone().unwrap();

        // Pinned dark, a light theme is picked: the pin follows so the choice shows.
        submit_command(&mut state, "mode dark");
        submit_command(&mut state, "theme noir");
        assert_eq!(active(&state), "noir");
        submit_command(&mut state, "theme cloud");
        assert_eq!(state.ui.library_config.theme_mode, Some(ThemeMode::Light));
        assert_eq!(active(&state), "cloud");
        // The dark choice was kept for when dark comes back.
        submit_command(&mut state, "mode dark");
        assert_eq!(active(&state), "noir");

        // Auto follows the system, and a theme for the other appearance waits its turn.
        submit_command(&mut state, "mode auto");
        crate::intent::set_system_scheme(&mut state, Scheme::Light);
        assert_eq!(active(&state), "cloud");
        submit_command(&mut state, "theme gruvbox");
        assert_eq!(state.ui.library_config.theme_mode, Some(ThemeMode::Auto));
        assert_eq!(active(&state), "cloud");
        assert!(
            state
                .ui
                .status_message
                .as_deref()
                .is_some_and(|message| message.contains("dark mode"))
        );
        assert!(crate::intent::set_system_scheme(&mut state, Scheme::Dark));
        assert_eq!(active(&state), "gruvbox");

        submit_command(&mut state, "mode sepia");
        assert_eq!(state.ui.library_config.theme_mode, Some(ThemeMode::Auto));
    }

    #[test]
    fn backdrop_sets_a_known_mode_and_lists_the_rest() {
        use crate::config::BackdropMode;
        let mut state = AppState::new();
        submit_command(&mut state, "backdrop nebula");
        assert_eq!(
            state.ui.library_config.immersive_backdrop,
            BackdropMode::Nebula
        );
        submit_command(&mut state, "backdrop plaid");
        assert_eq!(
            state.ui.library_config.immersive_backdrop,
            BackdropMode::Nebula
        );
        assert!(
            state
                .ui
                .status_message
                .as_deref()
                .is_some_and(|m| m.contains("lights|mesh"))
        );
        assert_eq!(BackdropMode::parse("lights"), Some(BackdropMode::Lights));
        assert_eq!(BackdropMode::parse("Lights"), None);
    }

    #[test]
    fn localpath_remainder_preserves_spaces() {
        assert_eq!(
            command_remainder("localpath C:\\Users\\sun\\Music Folder", "localpath"),
            "C:\\Users\\sun\\Music Folder"
        );
    }

    #[test]
    fn localpath_remainder_trims_outer_whitespace() {
        assert_eq!(
            command_remainder("  localpath   /Users/sun/Music Library  ", "localpath"),
            "/Users/sun/Music Library"
        );
    }

    #[test]
    fn unquote_path_strips_surrounding_quotes_and_whitespace() {
        assert_eq!(
            unquote_path("\"C:\\Users\\user\\Music\""),
            "C:\\Users\\user\\Music"
        );
        assert_eq!(
            unquote_path("'/Users/user/Music Library'"),
            "/Users/user/Music Library"
        );
        assert_eq!(unquote_path("  /Users/user/Music  "), "/Users/user/Music");
        assert_eq!(unquote_path("\"/Users/user/Music"), "\"/Users/user/Music");
    }

    #[test]
    fn newlocalplaylist_command_emits_local_playlist_event() {
        let mut state = AppState::new();

        let Some(AppEvent::CreateLocalPlaylist(name)) =
            submit_command(&mut state, "newlocalplaylist Road Mix")
        else {
            panic!("expected CreateLocalPlaylist");
        };

        assert_eq!(name, "Road Mix");
    }

    #[test]
    fn spotifylogin_command_starts_authentication() {
        let mut state = AppState::new();

        assert!(matches!(
            submit_command(&mut state, "spotifylogin"),
            Some(AppEvent::StartAuth)
        ));
        assert!(state.ui.mode == AppMode::Authenticating);
    }

    #[test]
    fn every_documented_command_is_offered_by_completion() {
        let mut state = AppState::new();
        state.ui.command_buffer.clear();
        let suggestions = generate_command_suggestions(&state);
        for name in command_names() {
            assert!(
                suggestions.iter().any(|s| s == name),
                "{name} is documented but never completes"
            );
        }
    }

    #[test]
    fn a_leading_tilde_is_the_home_directory() {
        let home = dirs::home_dir().expect("home directory");
        assert_eq!(expand_home("~"), home);
        assert_eq!(expand_home("~/Music/"), home.join("Music/"));
        assert_eq!(
            expand_home("/srv/music"),
            std::path::Path::new("/srv/music")
        );
        assert_eq!(
            expand_home("~other/Music"),
            std::path::Path::new("~other/Music")
        );
    }

    #[test]
    fn command_names_are_unique_and_documented() {
        let names = command_names();
        for (index, name) in names.iter().enumerate() {
            assert!(!name.is_empty());
            assert!(
                !names[index + 1..].contains(name),
                "{name} is listed twice in COMMANDS"
            );
        }
        for (usage, description) in COMMANDS {
            for locale in Locale::ALL {
                assert!(
                    !crate::i18n::t(*description, locale.code()).is_empty(),
                    "{usage} has no {} description",
                    locale.name()
                );
            }
        }
    }

    #[test]
    fn lang_normalizes_known_codes_and_reports_unknown_ones() {
        let mut state = AppState::new();
        assert!(set_language(&mut state, "zh"));
        assert_eq!(state.ui.library_config.language, "zh-CN");
        assert_eq!(
            state.ui.status_message,
            Some(crate::i18n::t(
                keys::messages::language_set(Locale::ChineseSimplified.name()),
                "zh-CN"
            ))
        );
        assert!(state.data.library_view.iter().any(|node| matches!(
            node,
            crate::models::LibraryNode::Playlist { playlist, .. }
                if playlist.name == crate::i18n::t(keys::library::LIKED_SONGS, "zh-CN")
        )));
        assert!(!set_language(&mut state, "fr"));
        assert_eq!(state.ui.library_config.language, "zh-CN");
        assert_eq!(
            state.ui.status_message,
            Some(crate::i18n::t(
                keys::messages::unknown_language("fr"),
                "zh-CN"
            ))
        );
        assert!(set_language(&mut state, "en"));
        assert_eq!(state.ui.library_config.language, "en");
    }

    #[test]
    fn quit_commands_stop_the_app() {
        for command in ["q", "qa", "wq"] {
            let mut state = AppState::new();
            assert!(submit_command(&mut state, command).is_none());
            assert!(!state.ui.is_running, "{command}");
        }
    }

    #[test]
    fn parses_spotify_urls_and_uris_without_network_access() {
        assert_eq!(
            parse_spotify_target("spotify:track:abc123"),
            Some(SpotifyTarget::Track("abc123".to_string()))
        );
        assert_eq!(
            parse_spotify_target("https://open.spotify.com/playlist/list123?si=value"),
            Some(SpotifyTarget::Playlist("list123".to_string()))
        );
        assert_eq!(parse_spotify_target("https://example.com/track/abc"), None);
    }

    #[test]
    fn tray_command_toggles_and_takes_on_off() {
        let mut state = AppState::new();
        state.ui.library_config.close_to_tray = true;
        assert!(submit_command(&mut state, "tray").is_none());
        assert!(!state.ui.library_config.close_to_tray);
        assert_eq!(
            state.ui.status_message.as_deref(),
            Some("Close to tray off")
        );
        assert!(submit_command(&mut state, "tray on").is_none());
        assert!(state.ui.library_config.close_to_tray);
        assert_eq!(state.ui.status_message.as_deref(), Some("Close to tray on"));
        assert!(submit_command(&mut state, "tray off").is_none());
        assert!(!state.ui.library_config.close_to_tray);
        assert!(submit_command(&mut state, "tray sideways").is_none());
        assert!(!state.ui.library_config.close_to_tray);
        assert_eq!(
            state.ui.status_message.as_deref(),
            Some("Usage: tray [on|off]")
        );
    }

    #[test]
    fn relative_command_status_expires() {
        let mut state = AppState::new();

        assert!(submit_command(&mut state, "relative on").is_none());
        assert_eq!(
            state.ui.status_message.as_deref(),
            Some("Relative line numbers enabled")
        );
        assert!(state.ui.status_message_expiry.is_some());
    }

    #[test]
    fn added_command_errors_expire() {
        for command in [
            "seek",
            "open invalid",
            "relative invalid",
            "sort invalid",
            "tray invalid",
        ] {
            let mut state = AppState::new();
            assert!(submit_command(&mut state, command).is_none(), "{command}");
            assert!(state.ui.status_message.is_some(), "{command}");
            assert!(state.ui.status_message_expiry.is_some(), "{command}");
        }
    }

    #[test]
    fn submitting_returns_to_normal_mode_and_clears_the_buffer() {
        let mut state = AppState::new();
        state.ui.mode = AppMode::Command;

        submit_command(&mut state, "theme");

        assert_eq!(state.ui.mode, AppMode::Normal);
        assert!(state.ui.command_buffer.is_empty());
    }

    #[test]
    fn album_on_the_queue_view_opens_the_album_of_the_row_under_the_queue_cursor() {
        use crate::app::{ActiveView, QueueTab};
        let track = |id: &str, album: &str| crate::models::Track {
            album_id: Some(album.to_string()),
            ..crate::fixtures::track(id)
        };
        let mut state = AppState::new();
        state.ui.active_view = ActiveView::Queue;
        state.data.queue = vec![track("q0", "queued-0"), track("q1", "queued-1")];
        state.data.recent_plays = vec![crate::history::PlayRecord {
            track: track("r0", "recent-0"),
            played_at: String::new(),
            context: None,
        }];
        state.ui.selected_track_index = 0;
        state.ui.selected_queue_index = 1;
        let opened = |state: &mut AppState| match submit_command(state, "album") {
            Some(AppEvent::LoadContextTracks(context)) => context.id,
            _ => panic!("expected LoadContextTracks"),
        };
        assert_eq!(opened(&mut state), "queued-1");

        state.ui.active_view = ActiveView::Queue;
        state.ui.queue_tab = QueueTab::Recent;
        state.ui.selected_queue_index = 0;
        assert_eq!(opened(&mut state), "recent-0");
    }

    #[test]
    fn seek_before_a_restored_session_starts_moves_its_resume_point() {
        let mut state = AppState::new();
        state.playback.playing_track_id = Some("a".to_string());
        state.playback.duration_ms = 200_000;
        state.playback.pending_resume = Some(crate::session::PendingResume {
            track_id: "a".to_string(),
            target: crate::models::PlaybackTarget::SpotifyTrack {
                track_id: "a".to_string(),
            },
            progress_ms: 0,
            queue: Vec::new(),
        });
        assert!(submit_command(&mut state, "seek 30").is_none());
        assert_eq!(state.playback.pending_resume.unwrap().progress_ms, 30_000);
        assert_eq!(state.playback.progress_ms, 30_000);
    }

    #[test]
    fn pixelate_status_expires_in_a_track_list_and_bare_theme_or_lang_leave_the_status_alone() {
        let mut state = AppState::new();
        state.ui.active_view = crate::app::ActiveView::TrackList;
        assert!(matches!(
            submit_command(&mut state, "pixelate 0"),
            Some(AppEvent::ReloadHeaderImage)
        ));
        assert!(state.ui.status_message_expiry.is_some());

        for command in ["theme", "lang"] {
            state.ui.status_message = Some("Refreshing library...".to_string());
            state.ui.status_message_expiry = None;
            submit_command(&mut state, command);
            assert_eq!(
                state.ui.status_message.as_deref(),
                Some("Refreshing library...")
            );
            assert!(state.ui.status_message_expiry.is_none(), "{command}");
        }
    }

    #[test]
    fn sort_completes_every_mode_it_accepts() {
        let mut state = AppState::new();
        state.ui.command_buffer = "sort ".to_string();
        let suggestions = generate_command_suggestions(&state);
        for mode in [
            "default", "alpha", "creator", "original", "title", "artist", "album", "duration",
            "added", "addedby", "reverse",
        ] {
            assert!(suggestions.iter().any(|s| s == mode), "{mode}");
        }
    }

    #[test]
    fn tab_completion_cycles_through_matching_commands() {
        let mut state = AppState::new();
        state.ui.command_buffer = "ne".to_string();

        cycle_suggestion(&mut state, true);
        assert_eq!(state.ui.command_buffer, "newfolder");
        cycle_suggestion(&mut state, true);
        assert_eq!(state.ui.command_buffer, "newplaylist");
        cycle_suggestion(&mut state, false);
        assert_eq!(state.ui.command_buffer, "newfolder");
    }
}
