use super::*;
use echo_core::{
    intent,
    search::{SearchRow, TopResult, all_tab_rows, search_row_item},
};

pub fn empty_results(app: &EchoApp) -> AnyElement {
    let Colors { fg, muted, .. } = app.colors();
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_4()
        .child(
            div()
                .font_weight(gpui::FontWeight::BOLD)
                .text_lg()
                .text_color(fg)
                .child(tr(
                    &app.state,
                    keys::desktop::search_no_results(&app.state.ui.search_context_query),
                )),
        )
        .child(
            div()
                .text_sm()
                .text_color(muted)
                .child(tr(&app.state, keys::desktop::SEARCH_NO_RESULTS_HINT)),
        )
        .into_any_element()
}

/// Recent searches under the search box while it has focus, narrowed to the entries that
/// contain what has been typed; `None` once nothing matches. Painted deferred so it lies over
/// the page. Rows act on mouse down, not click: the window's own focus handle takes focus on any
/// mouse down outside the box, so a click would have closed the dropdown before the button came
/// back up.
pub fn recent_searches(app: &EchoApp, cx: &mut Context<EchoApp>) -> Option<AnyElement> {
    let matches = echo_core::search::matching_recent_searches(
        &app.state.ui.library_config.recent_searches,
        app.search_field.read(cx).text(),
    );
    if matches.is_empty() {
        return None;
    }
    let c = app.colors();
    let rows: Vec<_> = matches
        .into_iter()
        .map(|(index, query)| {
            let query = query.to_string();
            let run = query.clone();
            menu_item(("recent-search", index), false, c)
                .mx_1()
                .flex()
                .items_center()
                .gap_2()
                .text_color(c.fg)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut EchoApp, _, window, cx| {
                        if let Some(event) = intent::global_search(&mut this.state, &run) {
                            this.dispatch(event);
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }),
                )
                .child(
                    svg()
                        .path("icons/clock.svg")
                        .flex_none()
                        .size(px(14.0))
                        .text_color(c.muted),
                )
                .child(div().flex_1().min_w_0().truncate().child(query))
                .child(
                    div()
                        .id("remove-recent")
                        .flex_none()
                        .p_1()
                        .rounded_full()
                        .hover(move |s| s.bg(c.palette.wash))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this: &mut EchoApp, _, window, cx| {
                                intent::remove_recent_search(&mut this.state, index);
                                cx.stop_propagation();
                                window.prevent_default();
                                cx.notify();
                            }),
                        )
                        .child(
                            svg()
                                .path("icons/win-close.svg")
                                .size(px(12.0))
                                .text_color(c.muted),
                        ),
                )
        })
        .collect();
    Some(
        gpui::deferred(
            popup_panel("recent-searches", c)
                .absolute()
                .top(relative(1.0))
                .left_0()
                .right_0()
                .mt_1()
                .overflow_hidden()
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(c.muted)
                        .child(tr(&app.state, keys::desktop::RECENT_SEARCHES)),
                )
                .children(rows)
                .child(
                    menu_item("clear-recent", false, c)
                        .mx_1()
                        .text_xs()
                        .text_color(c.muted)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this: &mut EchoApp, _, window, cx| {
                                intent::clear_recent_searches(&mut this.state);
                                cx.stop_propagation();
                                window.prevent_default();
                                cx.notify();
                            }),
                        )
                        .child(tr(&app.state, keys::desktop::CLEAR_RECENT_SEARCHES)),
                ),
        )
        .into_any_element(),
    )
}

fn section_title(app: &EchoApp, key: Key, tab: SearchTab, cx: &mut Context<EchoApp>) -> AnyElement {
    let Colors { fg, muted, .. } = app.colors();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(shelf_title(fg, tr(&app.state, key)))
        .child(
            div()
                .id("show-all")
                .text_sm()
                .text_color(muted)
                .cursor_pointer()
                .on_click(cx.listener(move |this: &mut EchoApp, _, window, cx| {
                    this.state.ui.active_search_tab = tab;
                    this.state.ui.selected_search_index = 0;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(tr(&app.state, keys::desktop::SEARCH_SHOW_ALL)),
        )
        .into_any_element()
}

fn top_card(app: &mut EchoApp, item: TopResult, cx: &mut Context<EchoApp>) -> AnyElement {
    let c = app.colors();
    let subtitle = tr(&app.state, item.subtitle_message());
    let cover = thumb_element(
        app,
        item.image_url.as_deref(),
        92.0,
        item.kind == SearchTab::Artists,
    );
    let row = item.row;
    let playable = item.playable();
    div()
        .flex_none()
        .w(px(280.0))
        .max_w_full()
        .flex()
        .flex_col()
        .gap_3()
        .child(shelf_title(
            c.fg,
            tr(&app.state, keys::desktop::SEARCH_TOP_RESULT),
        ))
        .child(
            div()
                .id("search-top-card")
                .group("search-top")
                .relative()
                .p_4()
                .h(px(238.0))
                .rounded_lg()
                .bg(c.surface)
                .border_1()
                .border_color(if app.state.ui.selected_search_index == 0 {
                    c.palette.border
                } else {
                    c.palette.menu_border
                })
                .flex()
                .flex_col()
                .gap_3()
                .cursor_pointer()
                .hover(move |s| s.bg(c.palette.menu_hover))
                .on_click(cx.listener(|this: &mut EchoApp, _, window, cx| {
                    if let Some(event) = intent::activate_search_result(&mut this.state, 0) {
                        this.dispatch(event);
                    }
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(cover)
                .child(
                    div()
                        .text_size(px(22.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(c.fg)
                        .line_clamp(2)
                        .child(item.title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(c.muted)
                        .truncate()
                        .child(subtitle),
                )
                .when(playable, |el| {
                    el.child(
                        div()
                            .id("top-play")
                            .absolute()
                            .right(px(12.0))
                            .bottom(px(12.0))
                            .size(px(40.0))
                            .rounded_full()
                            .bg(c.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover("search-top", |s| s.visible())
                            .on_click(cx.listener(move |this: &mut EchoApp, _, window, cx| {
                                if let Some(event) = intent::play_search_row(&mut this.state, row) {
                                    this.dispatch(event);
                                }
                                window.focus(&this.focus_handle, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(
                                svg()
                                    .path("icons/play.svg")
                                    .size(px(20.0))
                                    .text_color(c.background),
                            ),
                    )
                }),
        )
        .into_any_element()
}

fn song_row(
    app: &mut EchoApp,
    row: SearchRow,
    flat: usize,
    cx: &mut Context<EchoApp>,
) -> AnyElement {
    let track = app.state.data.search_results.tracks[row.index].clone();
    let c = app.colors();
    let cover = thumb_element(app, track.image_url.as_deref(), 40.0, false);
    div()
        .id(("all-song", flat))
        .h(px(56.0))
        .flex_none()
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .when(app.state.ui.selected_search_index == flat, |el| {
            el.bg(c.palette.row_selected)
        })
        .hover(move |s| s.bg(c.palette.row_hover))
        .cursor_pointer()
        .on_click(cx.listener(
            move |this: &mut EchoApp, event: &gpui::ClickEvent, window, cx| {
                this.state.ui.selected_search_index = flat;
                if event.click_count() >= 2
                    && let Some(event) = intent::activate_search_result(&mut this.state, flat)
                {
                    this.dispatch(event);
                }
                window.focus(&this.focus_handle, cx);
                cx.notify();
            },
        ))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(
                move |this: &mut EchoApp, event: &MouseDownEvent, _window, cx| {
                    this.state.ui.selected_search_index = flat;
                    this.open_track_menu(None, event.position, cx);
                },
            ),
        )
        .child(cover)
        .child(two_line(track.name, c.fg, track.artist, c.muted).flex_1())
        .child(
            div()
                .text_xs()
                .text_color(c.muted)
                .child(format_time(track.duration_ms)),
        )
        .into_any_element()
}

pub fn all_results(
    app: &mut EchoApp,
    window: &mut Window,
    cx: &mut Context<EchoApp>,
) -> AnyElement {
    let rows = all_tab_rows(
        &app.state.data.search_results,
        &app.state.ui.search_context_query,
    );
    app.search_all_positions = vec![(0, None); rows.len()];
    let c = app.colors();
    let narrow = app.main_content_width(window) < 620.0;
    let mut top_band = div().flex().gap_4().when(narrow, |el| el.flex_col());
    if let Some(row) = rows.first()
        && let Some(item) = search_row_item(&app.state.data.search_results, *row)
    {
        top_band = top_band.child(top_card(app, item, cx));
    }
    let song_rows: Vec<_> = rows
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, row)| !row.top && row.tab == SearchTab::Tracks)
        .collect();
    if !song_rows.is_empty() {
        let mut songs = div()
            .id("all-songs")
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_title(
                app,
                keys::desktop::SEARCH_SONGS,
                SearchTab::Tracks,
                cx,
            ));
        for (flat, row) in song_rows {
            songs = songs.child(song_row(app, row, flat, cx));
        }
        top_band = top_band.child(songs);
    }
    let mut content = div()
        .id("search-all-scroll")
        .flex_1()
        .min_h_0()
        .py_4()
        .flex()
        .flex_col()
        .gap_6()
        .overflow_y_scroll()
        // A sideways swipe over a shelf scrolls the shelf; without this the page would take
        // the horizontal motion as vertical too.
        .restrict_scroll_to_axis()
        .track_scroll(&app.search_all_scroll)
        .child(top_band.flex_none().px_4());
    let mut section = 1;
    for (tab, key) in [
        (SearchTab::Albums, keys::ui::ALBUMS),
        (SearchTab::Artists, keys::ui::ARTISTS),
        (SearchTab::Playlists, keys::ui::PLAYLISTS),
    ] {
        let cards: Vec<_> = rows
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, row)| !row.top && row.tab == tab)
            .collect();
        if cards.is_empty() {
            continue;
        }
        let scroll = app.search_section_scrolls.entry(tab).or_default().clone();
        let mut card_row = super::shelf_row("cards", &scroll, cx);
        for (flat, row) in cards {
            app.search_all_positions[flat] = (section, Some((tab, row.index)));
            let Some(item) = search_row_item(&app.state.data.search_results, row) else {
                continue;
            };
            let kind = match tab {
                SearchTab::Artists => echo_core::home::HomeItemKind::Artist,
                SearchTab::Albums => echo_core::home::HomeItemKind::Album,
                _ => echo_core::home::HomeItemKind::Playlist,
            };
            card_row = card_row.child(home_card(
                app,
                echo_core::home::HomeItem {
                    id: item.id,
                    kind,
                    title: item.title,
                    subtitle: item.credit,
                    image_url: item.image_url,
                    owner_id: None,
                    track: None,
                    release_year: None,
                },
                flat,
                false,
                Some(row),
                cx,
            ));
        }
        content = content.child(
            div()
                .id(SharedString::from(format!("search-section-{tab:?}")))
                .flex_none()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().px_4().child(section_title(app, key, tab, cx)))
                .child(card_row)
                .child(super::shelf_scrollbar(scroll, c.palette, c.accent, cx)),
        );
        section += 1;
    }
    echo_core::thumbnails::drain_pending(&mut app.state, &app.worker_tx);
    content.into_any_element()
}

pub(super) fn search_results(
    app: &mut EchoApp,
    window: &mut Window,
    cx: &mut Context<EchoApp>,
) -> impl IntoElement {
    let tab = app.state.ui.active_search_tab;
    let query = app.state.ui.search_context_query.clone();
    let results = &app.state.data.search_results;
    let (n_tracks, n_albums, n_artists, n_playlists) = (
        results.tracks.len(),
        results.albums.len(),
        results.artists.len(),
        results.playlists.len(),
    );
    let count = match tab {
        SearchTab::All => echo_core::search::all_tab_rows(results, &query).len(),
        SearchTab::Tracks => n_tracks,
        SearchTab::Albums => n_albums,
        SearchTab::Artists => n_artists,
        SearchTab::Playlists => n_playlists,
    };

    div()
        .flex_grow(1.0)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(search_header(app, cx))
        .child(if count == 0 {
            search::empty_results(app)
        } else if tab == SearchTab::All {
            search::all_results(app, window, cx)
        } else {
            uniform_list(
                "search-rows",
                count,
                cx.processor(
                    |this: &mut EchoApp, range: std::ops::Range<usize>, _window, cx| {
                        search_rows(this, range, cx)
                    },
                ),
            )
            .track_scroll(&app.search_scroll)
            .flex_grow(1.0)
            .into_any_element()
        })
}

/// The query line over the tab pills.
fn search_header(app: &EchoApp, cx: &mut Context<EchoApp>) -> Div {
    let Colors {
        palette: outer_palette,
        fg,
        muted,
        accent,
        ..
    } = app.colors();
    let tab = app.state.ui.active_search_tab;
    let query = &app.state.ui.search_context_query;

    let tab_button = |id: &'static str, label: SharedString, target: SearchTab, active: bool| {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_full()
            .bg(outer_palette.wash)
            .text_sm()
            .text_color(if active { accent } else { muted })
            .hover(move |style| style.bg(outer_palette.row_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this: &mut EchoApp, _event, _window, cx| {
                this.state.ui.active_search_tab = target;
                this.state.ui.selected_search_index = 0;
                cx.notify();
            }))
            .child(label)
    };

    div()
        .flex_none()
        .px_4()
        .py_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_lg()
                .text_color(fg)
                .child(SharedString::from(format!(
                    "{}{query}",
                    tr(&app.state, keys::prompts::SEARCH)
                ))),
        )
        .child(
            div().flex().flex_row().gap_1().flex_wrap().children(
                [
                    ("search-all", keys::desktop::SEARCH_ALL, SearchTab::All),
                    (
                        "search-tracks",
                        keys::desktop::SEARCH_SONGS,
                        SearchTab::Tracks,
                    ),
                    ("search-albums", keys::ui::ALBUMS, SearchTab::Albums),
                    ("search-artists", keys::ui::ARTISTS, SearchTab::Artists),
                    (
                        "search-playlists",
                        keys::ui::PLAYLISTS,
                        SearchTab::Playlists,
                    ),
                ]
                .map(|(id, key, target)| {
                    tab_button(id, tr(&app.state, key), target, tab == target)
                }),
            ),
        )
}

fn search_rows(
    this: &mut EchoApp,
    range: std::ops::Range<usize>,
    cx: &mut Context<EchoApp>,
) -> Vec<AnyElement> {
    let c = this.colors();
    let selected_bg = c.palette.row_selected;
    let tab = this.state.ui.active_search_tab;
    let selected = this.state.ui.selected_search_index;
    let visual = visual_range_in(&this.state, ActiveView::SearchResults);

    let rows: Vec<AnyElement> = range
        .map(|ix| {
            pill_row(
                ix,
                LIST_PILL,
                row_selected(ix, selected, visual),
                selected_bg,
                c.palette.row_hover,
                |row| {
                    let row = row.gap_3().on_click(cx.listener(
                        move |this: &mut EchoApp, event: &gpui::ClickEvent, _window, cx| {
                            this.state.ui.selected_search_index = ix;
                            this.run(cx, |state| {
                                (tab != SearchTab::Tracks || event.click_count() >= 2)
                                    .then(|| echo_core::intent::activate_search_result(state, ix))
                                    .flatten()
                            });
                        },
                    ));

                    match tab {
                        SearchTab::All => row,
                        SearchTab::Tracks => search_track_row(this, row, ix, c, cx),
                        SearchTab::Albums => {
                            let album = this.state.data.search_results.albums[ix].clone();
                            let thumb =
                                thumb_element(this, album.image_url.as_deref(), 26.0, false);
                            row.child(thumb)
                                .child(text_cell(2.0, c.fg, album.name))
                                .child(text_cell(1.0, c.muted, album.artist))
                        }
                        SearchTab::Artists => {
                            let artist = this.state.data.search_results.artists[ix].clone();
                            let thumb =
                                thumb_element(this, artist.image_url.as_deref(), 26.0, true);
                            row.child(thumb).child(text_cell(1.0, c.fg, artist.name))
                        }
                        SearchTab::Playlists => {
                            let playlist = this.state.data.search_results.playlists[ix].clone();
                            let thumb_url = playlist
                                .thumb_url
                                .clone()
                                .or_else(|| playlist.image_url.clone());
                            let thumb = thumb_element(this, thumb_url.as_deref(), 26.0, false);
                            row.child(thumb)
                                .child(text_cell(2.0, c.fg, playlist.name))
                                .child(text_cell(1.0, c.muted, playlist.owner))
                        }
                    }
                },
            )
            .into_any_element()
        })
        .collect();

    echo_core::thumbnails::drain_pending(&mut this.state, &this.worker_tx);
    rows
}

fn search_track_row(
    this: &mut EchoApp,
    row: Stateful<Div>,
    ix: usize,
    c: Colors,
    cx: &mut Context<EchoApp>,
) -> Stateful<Div> {
    let track = this.state.data.search_results.tracks[ix].clone();
    let is_liked = this.state.data.liked_tracks.contains(&track.id);
    row.on_mouse_down(
        MouseButton::Right,
        cx.listener(
            move |this: &mut EchoApp, event: &MouseDownEvent, _window, cx| {
                this.state.ui.selected_search_index = ix;
                this.open_track_menu(None, event.position, cx);
            },
        ),
    )
    .child(text_cell(2.0, c.fg, track.name))
    .child(text_cell(1.5, c.muted, track.artist))
    .child(text_cell(1.5, c.muted, track.album))
    .child(liked_cell("search", ix, track.id.clone(), is_liked, c, cx))
    .child(
        div()
            .flex_none()
            .w(px(48.0))
            .text_color(c.muted)
            .child(SharedString::from(format_time(track.duration_ms))),
    )
}
