use super::*;

pub(crate) const SIDEBAR_WIDTH: f32 = 240.0;

const THUMB_EDGE: f32 = 26.0;

/// True for the sidebar rows drag-and-drop must not move (their position is fixed, mirroring
/// `echo_core::intent`'s own check).
fn is_fixed_library_row(id: &str) -> bool {
    id == "LIKED_SONGS" || id == "local-library"
}

pub fn sidebar(app: &mut EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let tab = app.state.ui.active_library_tab;
    let count = match tab {
        LibraryTab::Albums => app.state.data.saved_albums.len(),
        LibraryTab::Artists => app.state.data.followed_artists.len(),
        _ => app.state.data.library_view.len(),
    };

    let nav_row = div()
        .flex()
        .flex_row()
        .items_center()
        .px_2()
        .pt_2()
        .child(nav_button_cluster(app, cx));

    div()
        .relative()
        .flex_none()
        .w(px(app.sidebar_width))
        .h_full()
        .flex()
        .flex_col()
        .child(nav_row)
        .child(home_link(app, cx))
        .child(library_tabs(app, cx))
        .child(browse_links(app, cx))
        .child(section_rule(app.colors().palette.border))
        .child(
            uniform_list(
                "library-rows",
                count,
                cx.processor(
                    |this: &mut EchoApp, range: std::ops::Range<usize>, _window, cx| {
                        library_rows(this, range, cx)
                    },
                ),
            )
            .track_scroll(&app.library_scroll)
            // Scrolls with the rows: at the top it matches the space between the rule and the
            // browse pill above it, whose container pads it by 4 where a row's pill sits 2 in.
            .pt(px(2.0))
            .on_drag_move(cx.listener(
                |this: &mut EchoApp, event: &gpui::DragMoveEvent<DraggedTracks>, _window, cx| {
                    this.drag_autoscroll(
                        crate::DragList::Library,
                        event.event.position.y,
                        event.bounds,
                        cx,
                    );
                },
            ))
            .on_drag_move(cx.listener(
                |this: &mut EchoApp, event: &gpui::DragMoveEvent<DraggedPlaylist>, _window, cx| {
                    this.drag_autoscroll(
                        crate::DragList::Library,
                        event.event.position.y,
                        event.bounds,
                        cx,
                    );
                },
            ))
            .flex_grow(1.0),
        )
        .child(
            resize_handle(app, ResizeEdge::Sidebar)
                .right_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this: &mut EchoApp, event: &MouseDownEvent, _window, cx| {
                        this.begin_sidebar_resize(event.position.x, cx);
                        cx.stop_propagation();
                    }),
                ),
        )
}

fn home_link(app: &EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement + use<> {
    let c = app.colors();

    div()
        .id("home-link")
        .mx_2()
        .mt_2()
        .px_2()
        .py_2()
        .rounded_md()
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .text_color(if app.state.ui.active_view == ActiveView::Home {
            c.accent
        } else {
            c.muted
        })
        .when(app.state.ui.active_view == ActiveView::Home, |el| {
            el.bg(c.palette.row_selected)
        })
        .hover(move |style| style.bg(c.palette.row_hover))
        .cursor_pointer()
        .on_click(cx.listener(|this: &mut EchoApp, _, window, cx| {
            this.open_home(cx);
            window.focus(&this.focus_handle, cx);
        }))
        .child(
            svg()
                .path("icons/home.svg")
                .size(px(18.0))
                .text_color(c.muted),
        )
        .child(tr(&app.state, "desktop.home"))
}

fn library_tabs(app: &EchoApp, cx: &mut Context<EchoApp>) -> Div {
    let c = app.colors();
    let tab = app.state.ui.active_library_tab;

    let tab_button = |id: &'static str, label: SharedString, target: LibraryTab, active: bool| {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_md()
            .text_sm()
            .text_color(if active { c.accent } else { c.muted })
            .hover(move |style| style.bg(c.palette.row_hover))
            .on_click(cx.listener(move |this: &mut EchoApp, _event, _window, cx| {
                this.state.ui.active_library_tab = target;
                this.state.ui.selected_playlist_index = 0;
                if target == LibraryTab::Artists && this.state.data.followed_artists.is_empty() {
                    this.dispatch(echo_core::events::AppEvent::FetchFollowedArtists);
                }
                cx.notify();
            }))
            .child(label)
    };

    div().flex().flex_row().gap_1().p_2().children(
        [
            ("Playlists", "ui.playlists", LibraryTab::Playlists),
            ("Albums", "ui.albums", LibraryTab::Albums),
            ("Artists", "ui.artists", LibraryTab::Artists),
        ]
        .map(|(id, key, target)| tab_button(id, tr(&app.state, key), target, tab == target)),
    )
}

/// Browse nodes presented as quick links.
fn browse_links(app: &EchoApp, cx: &mut Context<EchoApp>) -> Div {
    let Colors { palette, muted, .. } = app.colors();

    let browse_link =
        |id: &'static str,
         icon: &'static str,
         label: SharedString,
         open: fn(&mut echo_core::app::AppState) -> Option<echo_core::events::AppEvent>| {
            div()
                .id(id)
                .mx_2()
                .px_2()
                .py_1()
                .rounded_md()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .text_sm()
                .text_color(muted)
                .hover(move |style| style.bg(palette.row_hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this: &mut EchoApp, _event, _window, cx| {
                    this.run(cx, open);
                }))
                .child(
                    svg()
                        .path(icon)
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .text_color(muted),
                )
                .child(label)
        };
    div()
        .flex_none()
        .flex()
        .flex_col()
        .pb_1()
        .child(browse_link(
            "top-tracks",
            "icons/star.svg",
            tr(&app.state, "desktop.top_tracks"),
            echo_core::intent::open_top_tracks,
        ))
        .child(browse_link(
            "recently-played",
            "icons/clock.svg",
            tr(&app.state, "desktop.recently_played"),
            echo_core::intent::open_recently_played,
        ))
        .child(browse_link(
            "top-artists",
            "icons/mic.svg",
            tr(&app.state, "desktop.top_artists"),
            echo_core::intent::open_top_artists,
        ))
        .child(browse_link(
            "whats-new",
            "icons/sparkles.svg",
            tr(&app.state, "desktop.whats_new"),
            echo_core::intent::open_whats_new,
        ))
}

/// What one sidebar row shows. Folders carry no cover; playlists, albums and artists get a
/// thumb box even while (or if never) loaded, so the text column stays aligned. Folders get a
/// chevron icon, pinned playlists a pin icon; artist thumbs are circular.
#[derive(Default)]
struct LibraryRow {
    label: SharedString,
    label_color: Hsla,
    indent_px: f32,
    thumb_url: Option<String>,
    has_thumb: bool,
    chevron: Option<&'static str>,
    pinned: bool,
    round_thumb: bool,
    /// Liked Songs, whose box holds a heart instead of a cover.
    liked: bool,
    /// A local playlist or one of echo's own folders, tagged as such.
    local: bool,
    /// What dragging the row carries: `(key, name)`.
    drag_source: Option<(String, SharedString)>,
}

impl LibraryRow {
    fn of(
        state: &echo_core::app::AppState,
        ix: usize,
        tab: LibraryTab,
        fg: Hsla,
        accent: Hsla,
    ) -> Self {
        let folder_chevron = |is_open: bool| {
            Some(if is_open {
                "icons/arrow-down.svg"
            } else {
                "icons/arrow-right.svg"
            })
        };
        if tab == LibraryTab::Albums {
            let album = &state.data.saved_albums[ix];
            return Self {
                label: album.name.clone().into(),
                label_color: fg,
                thumb_url: album.thumb_url.clone().or_else(|| album.image_url.clone()),
                has_thumb: true,
                ..Self::default()
            };
        }
        if tab == LibraryTab::Artists {
            let artist = &state.data.followed_artists[ix];
            return Self {
                label: artist.name.clone().into(),
                label_color: fg,
                thumb_url: artist.image_url.clone(),
                has_thumb: true,
                round_thumb: true,
                ..Self::default()
            };
        }
        let node = &state.data.library_view[ix];
        let drag_source = library_drag_source(node);
        match node {
            LibraryNode::Folder(f) => Self {
                label: f.name.clone().into(),
                label_color: accent,
                chevron: folder_chevron(f.is_open),
                local: true,
                drag_source,
                ..Self::default()
            },
            LibraryNode::SpotifyFolder {
                name,
                is_open,
                indent,
                ..
            } => Self {
                label: name.clone().into(),
                label_color: accent,
                indent_px: *indent as f32 * 14.0,
                chevron: folder_chevron(*is_open),
                drag_source,
                ..Self::default()
            },
            LibraryNode::Playlist { playlist, indent } => Self {
                label: playlist.name.clone().into(),
                label_color: fg,
                indent_px: *indent as f32 * 14.0,
                thumb_url: playlist
                    .thumb_url
                    .clone()
                    .or_else(|| playlist.image_url.clone()),
                has_thumb: true,
                pinned: state.ui.library_config.pinned.contains(&playlist.id),
                liked: playlist.id == "LIKED_SONGS",
                local: playlist.id.starts_with("local-playlist:"),
                drag_source,
                ..Self::default()
            },
        }
    }
}

fn library_rows(
    this: &mut EchoApp,
    range: std::ops::Range<usize>,
    cx: &mut Context<EchoApp>,
) -> Vec<Div> {
    let c = this.colors();
    let selected_bg = if this.state.ui.active_view == ActiveView::Library {
        c.palette.row_selected
    } else {
        c.palette.row_hover
    };
    let drag_colors = this.colors();
    let tab = this.state.ui.active_library_tab;
    let selected = this.state.ui.selected_playlist_index;
    let visual = visual_range_in(&this.state, ActiveView::Library);

    let rows: Vec<_> = range
        .map(|ix| {
            let LibraryRow {
                label,
                label_color,
                indent_px,
                thumb_url,
                has_thumb,
                chevron,
                pinned,
                round_thumb,
                liked,
                local,
                drag_source,
            } = LibraryRow::of(&this.state, ix, tab, c.fg, c.accent);

            // Liked Songs has no cover, so its box holds the heart icon, which
            // takes the theme's accent. (An emoji in the name would not: macOS
            // draws those in full colour.)
            let thumb: Option<AnyElement> = has_thumb.then(|| {
                let icon = if liked {
                    ("icons/heart.svg", 12.0, c.accent)
                } else {
                    ("icons/music-note.svg", 12.0, c.muted)
                };
                thumb_with(this, thumb_url.as_deref(), THUMB_EDGE, round_thumb, icon)
            });

            // Local playlists and echo's own folders look like Spotify's in the
            // sidebar, so they are tagged to keep the distinction visible.
            let local_badge = local.then(|| tr(&this.state, "desktop.local_badge"));

            // Playlists can be dragged between folders, the pinned block and the
            // loose list, and folders among themselves; every playlist-tab row
            // is a drop target (the intent rejects invalid ones).
            pill_row(
                ix,
                LIST_PILL,
                row_selected(ix, selected, visual),
                selected_bg,
                c.palette.row_hover,
                |row| {
                    row.pl(px(8.0 + indent_px))
                        .gap_2()
                        .text_color(label_color)
                        .when(tab != LibraryTab::Artists, |el| {
                            // Artists have no row actions, so no context menu.
                            el.on_mouse_down(
                                MouseButton::Right,
                                cx.listener(
                                    move |this: &mut EchoApp,
                                          event: &MouseDownEvent,
                                          _window,
                                          cx| {
                                        open_library_row_menu(this, ix, event.position, cx);
                                    },
                                ),
                            )
                        })
                        .when_some(drag_source, |el, (id, name)| {
                            el.on_drag(
                                DraggedPlaylist { id, name },
                                move |drag, _offset, _window, cx| {
                                    let name = drag.name.clone();
                                    cx.new(|_| DragPreview::label(name, drag_colors))
                                },
                            )
                        })
                        .when(tab == LibraryTab::Playlists, |el| {
                            el.drag_over::<DraggedPlaylist>(move |style, _, _, _| {
                                style.bg(c.palette.drag_target)
                            })
                            .on_drop(cx.listener(
                                move |this: &mut EchoApp, drag: &DraggedPlaylist, _window, cx| {
                                    if echo_core::intent::move_library_row(
                                        &mut this.state,
                                        &drag.id,
                                        ix,
                                    ) {
                                        cx.notify();
                                    }
                                },
                            ))
                            .drag_over::<DraggedTracks>(move |style, _, _, _| {
                                style.bg(c.palette.drag_target)
                            })
                            .on_drop(cx.listener(
                                move |this: &mut EchoApp, drag: &DraggedTracks, _window, cx| {
                                    for event in echo_core::intent::drop_tracks_on_library_row(
                                        &mut this.state,
                                        ix,
                                        drag.tracks.to_vec(),
                                    ) {
                                        this.dispatch(event);
                                    }
                                    cx.notify();
                                },
                            ))
                        })
                        .on_click(cx.listener(
                            move |this: &mut EchoApp, event: &gpui::ClickEvent, _window, cx| {
                                activate_library_row(this, ix, event.click_count(), cx);
                            },
                        ))
                        .when_some(chevron, |el, icon| {
                            el.child(
                                svg()
                                    .path(icon)
                                    .flex_none()
                                    .w(px(12.0))
                                    .h(px(12.0))
                                    .text_color(c.accent),
                            )
                        })
                        .when_some(thumb, |el, thumb| el.child(thumb))
                        .when(pinned, |el| {
                            el.child(
                                svg()
                                    .path("icons/pin.svg")
                                    .flex_none()
                                    .w(px(12.0))
                                    .h(px(12.0))
                                    .text_color(c.muted),
                            )
                        })
                        .child(div().truncate().child(label))
                        .when_some(local_badge, |el, badge| {
                            el.child(
                                div()
                                    .ml_auto()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(c.muted)
                                    .child(badge),
                            )
                        })
                },
            )
        })
        .collect();

    // Kick off fetches for whatever the rows above just requested.
    echo_core::thumbnails::drain_pending(&mut this.state, &this.worker_tx);

    rows
}

fn library_drag_source(node: &LibraryNode) -> Option<(String, SharedString)> {
    match node {
        LibraryNode::Playlist { playlist, .. } if !is_fixed_library_row(&playlist.id) => {
            Some((playlist.id.clone(), playlist.name.clone().into()))
        }
        LibraryNode::Playlist { .. } => None,
        LibraryNode::Folder(folder) => Some((
            echo_core::models::echo_folder_key(&folder.name),
            folder.name.clone().into(),
        )),
        LibraryNode::SpotifyFolder { id, name, .. } => Some((
            echo_core::models::spotify_folder_key(id),
            name.clone().into(),
        )),
    }
}

fn open_library_row_menu(
    this: &mut EchoApp,
    ix: usize,
    position: gpui::Point<gpui::Pixels>,
    cx: &mut Context<EchoApp>,
) {
    this.state.ui.selected_playlist_index = ix;
    this.track_menu = None;
    this.state.ui.playlist_add_filter.clear();
    // Spotify's folders are read-only, so they have no
    // row actions to offer.
    if this.state.ui.active_library_tab == LibraryTab::Playlists
        && matches!(
            this.state.data.library_view.get(ix),
            Some(LibraryNode::SpotifyFolder { .. })
        )
    {
        this.context_menu = None;
        cx.notify();
        return;
    }
    this.context_menu = Some(crate::ContextMenuState {
        index: ix,
        position,
    });
    cx.notify();
}

fn activate_library_row(
    this: &mut EchoApp,
    ix: usize,
    click_count: usize,
    cx: &mut Context<EchoApp>,
) {
    this.state.ui.selected_playlist_index = ix;
    let tab = this.state.ui.active_library_tab;
    // The first click of a double-click already opened the
    // entry; the second one starts it playing.
    if click_count >= 2 {
        return this.run(cx, |state| match tab {
            LibraryTab::Albums => echo_core::intent::play_album_at(state, ix),
            LibraryTab::Artists => None,
            _ => echo_core::intent::play_library_entry(state, ix),
        });
    }
    this.run(cx, |state| match tab {
        LibraryTab::Albums => echo_core::intent::open_album(state, ix),
        LibraryTab::Artists => echo_core::intent::open_followed_artist(state, ix),
        _ => echo_core::intent::open_library_entry(state, ix),
    });
}
