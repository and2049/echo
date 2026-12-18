//! Everything the window draws, one submodule per screen area, plus the row, thumbnail and
//! label helpers they share.
//!
//! Views are thin projections of [`echo_core::app::AppState`]: rows come straight from the
//! state, and keyboard or pointer activation goes through [`echo_core::intent`].
//!
//! Thumbnails ride the core's [`echo_core::thumbnails`] cache. Rendering a row requests its
//! cover; `drain_pending` (called after each row batch) spawns the fetches, and the resulting
//! worker events repaint. This view always renders thumbnails because they fit the available
//! space and render reliably.

use echo_core::app::{ActiveView, AppMode, LibraryTab, QueueRow, QueueTab, SearchTab};
use echo_core::config::RightPanel;
use echo_core::i18n::{Key, Message, keys};
use echo_core::models::{ActionMenuAction, ActionMenuContext, BuiltInList, LibraryNode};
use echo_core::thumbnails::{ThumbState, tier_for_edge};
mod artist;
mod chrome;
mod drag;
mod home;
mod immersive;
mod lyrics;
mod menu_placement;
mod menus;
mod modals;
pub(crate) mod panel_layout;
mod playlist_edit;
mod queue;
mod search;
mod setup;
mod shelf;
mod sidebar;
mod track_list;
use artist::*;
pub(crate) use chrome::*;
pub(crate) use drag::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, Entity, Hsla, MouseButton,
    MouseDownEvent, SharedString, Stateful, Window, canvas, div, ease_out_quint, prelude::*, px,
    relative, svg, uniform_list,
};
use home::*;
pub(crate) use immersive::*;
use lyrics::*;
use menu_placement::{MenuAnchor, menu_bounds, menu_placement};
pub(crate) use menus::*;
pub(crate) use modals::*;
pub use playlist_edit::{playlist_edit_modal, playlist_page_menu};
use queue::*;
use setup::*;
use shelf::*;
pub(crate) use sidebar::*;
pub(crate) use track_list::*;

use crate::backdrop::{Backdrop, ImmersiveColors};
use crate::theme::{Colors, DesktopPalette, ToGpui, WINDOW_FG};
use crate::{ControlColors, EchoApp, MenuAction, TrackMenuItem, UpdateState, format_time};

/// The shape of a selectable list row: the fixed height `uniform_list` measures and the
/// shorter pill drawn inside it. Hover strength comes from the palette slot the caller
/// passes ([`DesktopPalette::row_hover`] for both the sidebar and the main
/// area). See [`pill_row`].
#[derive(Clone, Copy)]
pub(crate) struct PillMetrics {
    row_height: f32,
    pill_height: f32,
}

/// Main-area lists carrying a thumbnail column.
const LIST_PILL: PillMetrics = PillMetrics {
    row_height: 34.0,
    pill_height: 30.0,
};
/// The denser text-only lists — tracks and the queue.
const COMPACT_PILL: PillMetrics = PillMetrics {
    row_height: 30.0,
    pill_height: 26.0,
};

const TRACK_PILL: PillMetrics = PillMetrics {
    row_height: 48.0,
    pill_height: 44.0,
};

/// Whether row `ix` reads as selected: the cursor row, or any row inside a visual range.
/// The range shares the cursor's highlight so the selection looks like one block.
fn row_selected(ix: usize, selected: usize, visual: Option<(usize, usize)>) -> bool {
    ix == selected || visual.is_some_and(|(start, end)| ix >= start && ix <= end)
}

fn row_marked(
    ix: usize,
    selected: usize,
    visual: Option<(usize, usize)>,
    picked: &std::collections::BTreeSet<usize>,
) -> bool {
    row_selected(ix, selected, visual) || picked.contains(&ix)
}

pub(crate) fn tr(state: &echo_core::app::AppState, key: impl Into<Message>) -> SharedString {
    SharedString::from(state.t(key))
}

fn list_title(state: &echo_core::app::AppState, id: &str, title: &str) -> SharedString {
    match BuiltInList::from_id(id) {
        Some(list) => tr(state, list.title_key()),
        None => SharedString::from(title.to_string()),
    }
}

/// The visual range for one pane. The range is bare row indices measured against the active
/// view's cursor, so panes other than the one visual mode was entered in must ignore it.
fn visual_range_in(state: &echo_core::app::AppState, view: ActiveView) -> Option<(usize, usize)> {
    (state.ui.active_view == view)
        .then(|| state.get_visual_selection_range())
        .flatten()
}

/// A selectable list row, drawn as an inset rounded pill.
///
/// Every list in the app shares this shell. `uniform_list` measures a fixed row height, so the
/// pill takes its vertical inset from being shorter than the row rather than from a margin, which
/// would drift the list's item accounting; the horizontal inset is padding on the inert outer div,
/// leaving the pill's own padding free for per-list indents.
///
/// `build` decorates the pill — children, gaps, click handlers, drag sources. Hover is skipped on
/// the selected row: the hover tint is fainter than the selection colour, so it would otherwise
/// wash the selection out as the cursor passes over it.
fn pill_row(
    ix: usize,
    metrics: PillMetrics,
    selected: bool,
    selected_bg: Hsla,
    hover_bg: Hsla,
    build: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
) -> Div {
    let pill = div()
        .id(ix)
        .w_full()
        .h(px(metrics.pill_height))
        .px_2()
        .rounded_md()
        .flex()
        .flex_row()
        .items_center()
        .text_sm()
        .when(selected, |el| el.bg(selected_bg))
        .when(!selected, |el| el.hover(move |style| style.bg(hover_bg)))
        .cursor_pointer();

    div()
        .w_full()
        .h(px(metrics.row_height))
        .px_2()
        .flex()
        .items_center()
        .child(build(pill))
}

/// The picked rows of `view`, when it is the one on screen.
fn picked_in(
    state: &echo_core::app::AppState,
    view: ActiveView,
) -> std::collections::BTreeSet<usize> {
    if state.ui.active_view == view {
        state.ui.picked_rows.clone()
    } else {
        std::collections::BTreeSet::new()
    }
}

fn is_pick_click(event: &gpui::ClickEvent) -> bool {
    let modifiers = event.modifiers();
    modifiers.secondary() || modifiers.control
}

fn nav_button_cluster(app: &EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let Colors { palette, muted, .. } = app.colors();
    let can_back = !app.state.ui.view_history.is_empty();
    let can_forward = !app.state.ui.forward_history.is_empty();

    let history_button = |id: &'static str,
                          icon: &'static str,
                          enabled: bool,
                          cx: &mut Context<EchoApp>,
                          go: fn(&mut EchoApp, &mut Context<EchoApp>)| {
        if enabled {
            crate::icon_button(id, icon, muted, palette.wash, cx, go).into_any_element()
        } else {
            // `border` rather than `wash`: at icon-glyph size the 15% wash all but vanishes.
            crate::icon_button(
                id,
                icon,
                palette.border,
                gpui::transparent_black(),
                cx,
                |_, _| {},
            )
            .into_any_element()
        }
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .child(crate::icon_button(
            "sidebar-toggle",
            "icons/sidebar-left.svg",
            muted,
            palette.wash,
            cx,
            |this, cx| this.toggle_sidebar(cx),
        ))
        .child(history_button(
            "history-back",
            "icons/arrow-left.svg",
            can_back,
            cx,
            |this, cx| {
                this.history_back(cx);
            },
        ))
        .child(history_button(
            "history-forward",
            "icons/arrow-right.svg",
            can_forward,
            cx,
            |this, cx| {
                this.history_forward(cx);
            },
        ))
}

pub fn main_area(
    app: &mut EchoApp,
    window: &mut Window,
    cx: &mut Context<EchoApp>,
) -> impl IntoElement {
    let search = search_bar(app, window, cx).into_any_element();
    let body = if app.state.ui.mode == AppMode::Setup {
        setup_view(app, window, cx).into_any_element()
    } else {
        match app.state.ui.active_view {
            ActiveView::Home => home_view(app, window, cx).into_any_element(),
            ActiveView::TrackList => track_list(app, window, cx).into_any_element(),
            ActiveView::Queue => queue_list(app, cx).into_any_element(),
            ActiveView::SearchResults => search::search_results(app, window, cx).into_any_element(),
            ActiveView::ArtistList => artist_list(app, cx).into_any_element(),
            ActiveView::ArtistPage => artist_page(app, cx).into_any_element(),
            ActiveView::WhatsNew => whats_new(app, cx).into_any_element(),
            _ if app.state.ui.mode != AppMode::Authenticating
                && (app.state.data.active_tracklist_context.is_some()
                    || !app.state.data.tracks.is_empty()) =>
            {
                track_list(app, window, cx).into_any_element()
            }
            _ if app.state.ui.mode == AppMode::Authenticating => library_placeholder(app),
            _ => home_view(app, window, cx).into_any_element(),
        }
    };

    let c = app.colors();
    let body = if app.sidebar_collapsed {
        body
    } else {
        rounded_content_frame(body, c.background, c.palette.border).into_any_element()
    };

    div()
        .flex_grow(1.0)
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(search)
        .child(body)
}

/// A thin rule between a fixed block and the list scrolling under it, so rows passing beneath
/// the block read as scrolled off rather than cut off.
fn section_rule(color: Hsla) -> Div {
    div().flex_none().w_full().h(px(1.0)).bg(color)
}

/// Join the library edge to the search header with an inner top-left corner. GPUI's
/// overflow mask is rectangular, so paint the corner cutout after the scrolling content.
/// The border belongs to this frame, not the sidebar/header, avoiding a square junction.
fn rounded_content_frame(body: AnyElement, background: Hsla, border: Hsla) -> impl IntoElement {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .pt(px(1.0))
        .pl(px(1.0))
        .child(body)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let radius = px(12.0).min(bounds.size.width).min(bounds.size.height);
                    let point = |x, y| bounds.origin + gpui::point(x, y);
                    // A circular quarter-arc, approximated by a cubic Bezier.
                    let control = radius * (1.0 - 0.552_284_8);
                    let mut mask = gpui::PathBuilder::fill();
                    mask.move_to(point(px(0.0), px(0.0)));
                    mask.line_to(point(radius, px(0.0)));
                    mask.cubic_bezier_to(
                        point(px(0.0), radius),
                        point(control, px(0.0)),
                        point(px(0.0), control),
                    );
                    mask.close();
                    if let Ok(path) = mask.build() {
                        window.paint_path(path, background);
                    }

                    let half = px(0.5);
                    let control = radius - (radius - half) * 0.552_284_8;
                    let mut edge = gpui::PathBuilder::stroke(px(1.0));
                    edge.move_to(point(bounds.size.width, half));
                    edge.line_to(point(radius, half));
                    edge.cubic_bezier_to(
                        point(half, radius),
                        point(control, half),
                        point(half, control),
                    );
                    edge.line_to(point(half, bounds.size.height));
                    if let Ok(path) = edge.build() {
                        window.paint_path(path, border);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

/// How every text field paints its placeholder, caret and selection in the current theme.
pub(crate) fn text_field_colors(c: &crate::theme::Colors) -> crate::text_field::TextFieldColors {
    crate::text_field::TextFieldColors {
        placeholder: c.muted,
        caret: c.fg,
        selection: c.accent.opacity(0.3),
    }
}

/// The global search box: a [`crate::text_field::TextField`] with Enter to search and Escape
/// to clear, then leave.
fn search_bar(
    app: &mut EchoApp,
    window: &mut Window,
    cx: &mut Context<EchoApp>,
) -> impl IntoElement {
    let c = app.colors();
    let focused = app.search_focus.is_focused(window);
    let pending = app.pending_search_text.take();
    let placeholder = tr(&app.state, keys::desktop::SEARCH_PLACEHOLDER);
    let colors = text_field_colors(&c);
    let query = app.search_field.update(cx, |field, _| {
        if let Some(text) = pending {
            field.set_text(&text);
        }
        field.configure(placeholder, colors);
        field.text().to_string()
    });
    let collapsed = app.sidebar_collapsed;
    let nav_cluster = collapsed.then(|| nav_button_cluster(app, cx).into_any_element());
    let recent = focused.then(|| search::recent_searches(app, cx)).flatten();

    div()
        .flex_none()
        // Left/top spacing mirrors the sidebar header so its button cluster stays aligned.
        // Equal bottom spacing keeps scrolling content clear of the search box.
        .pl_2()
        .pr_4()
        .py_2()
        .when(collapsed, |el| {
            el.border_b_1().border_color(c.palette.border)
        })
        .flex()
        .flex_row()
        .items_center()
        // With the sidebar collapsed its button cluster moves here; otherwise an invisible
        // stand-in balancing the right-side buttons (104 = immersive + themes + settings +
        // pr_4 - pl_2) so the search box centers exactly.
        .map(|el| match nav_cluster {
            Some(cluster) => el.child(cluster),
            None => el.child(div().flex_none().w(px(104.0))),
        })
        .child(div().flex_grow(1.0))
        .child(
            div()
                .id("search-box")
                .key_context(crate::SEARCH_CONTEXT)
                .relative()
                .children(recent)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    this.handle_search_key(event, window, cx)
                }))
                .w(px(360.0))
                .px_3()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(if focused { c.accent } else { c.palette.border })
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(cx.listener(|this: &mut EchoApp, _event, window, cx| {
                    window.focus(&this.search_focus, cx);
                    cx.notify();
                }))
                .child(
                    svg()
                        .path("icons/search.svg")
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .text_color(c.muted),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(c.fg)
                        .child(app.search_field.clone()),
                )
                .when(!query.is_empty(), |el| {
                    el.child(
                        div()
                            .id("clear-search")
                            .flex_none()
                            .p_1()
                            .rounded_full()
                            .hover(move |s| s.bg(c.palette.wash))
                            .on_click(cx.listener(|this: &mut EchoApp, _, window, cx| {
                                this.search_field.update(cx, |field, _| field.set_text(""));
                                window.focus(&this.search_focus, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(
                                svg()
                                    .path("icons/win-close.svg")
                                    .size(px(14.0))
                                    .text_color(c.muted),
                            ),
                    )
                }),
        )
        .child(div().flex_grow(1.0))
        .child(immersive_button(c.muted, c.palette.wash, cx))
        .child(crate::icon_button(
            "themes",
            "icons/paint-board.svg",
            c.muted,
            c.palette.wash,
            cx,
            |this, cx| this.toggle_themes(cx),
        ))
        .child(crate::icon_button(
            "settings",
            "icons/settings.svg",
            c.muted,
            c.palette.wash,
            cx,
            |this, cx| this.toggle_settings(cx),
        ))
}

/// "Playing from {}" label for the playback bar, resolving the playing context id to a
/// name from whatever state already holds it (loaded track list, library lists, artist
/// page, What's New). Falls back to a generic "a playlist"/"an album" when the id is not
/// loaded anywhere; `None` when nothing tracks the context at all.
pub(crate) fn playing_context_label(state: &echo_core::app::AppState) -> Option<String> {
    let context = state.playback.playing_context.as_ref()?;
    let from_tracklist = state
        .data
        .active_tracklist_context
        .as_ref()
        .filter(|c| c.id == context.context_id)
        .map(|c| c.title.clone());
    let name = if let Some(list) = BuiltInList::from_id(&context.context_id) {
        state.t(list.title_key())
    } else if context.is_album {
        from_tracklist
            .or_else(|| {
                state
                    .data
                    .saved_albums
                    .iter()
                    .find(|album| album.id == context.context_id)
                    .map(|album| album.name.clone())
            })
            .or_else(|| {
                state.data.artist_page_data.as_ref().and_then(|data| {
                    data.albums
                        .iter()
                        .find(|album| album.id == context.context_id)
                        .map(|album| album.name.clone())
                })
            })
            .or_else(|| {
                state
                    .data
                    .whats_new
                    .iter()
                    .find(|album| album.id == context.context_id)
                    .map(|album| album.name.clone())
            })
            .unwrap_or_else(|| tr(state, keys::desktop::PLAYING_FROM_ALBUM).to_string())
    } else {
        state
            .data
            .playlists
            .iter()
            .find(|playlist| playlist.id == context.context_id)
            .map(|playlist| playlist.name.clone())
            .or_else(|| {
                state
                    .data
                    .local_playlists
                    .playlists
                    .iter()
                    .find(|playlist| playlist.id == context.context_id)
                    .map(|playlist| playlist.name.clone())
            })
            .or(from_tracklist)
            .unwrap_or_else(|| tr(state, keys::desktop::PLAYING_FROM_PLAYLIST).to_string())
    };
    Some(state.t(keys::desktop::playing_from(name)))
}

/// A short muted message centred in the space left to it, for empty or loading lists.
fn centered_note(color: Hsla, text: impl Into<SharedString>) -> AnyElement {
    div()
        .flex_grow(1.0)
        .flex()
        .items_center()
        .justify_center()
        .text_color(color)
        .child(text.into())
        .into_any_element()
}

/// A title over a smaller subtitle, each cut short with an ellipsis.
fn two_line(
    title: impl Into<SharedString>,
    title_color: Hsla,
    subtitle: impl Into<SharedString>,
    subtitle_color: Hsla,
) -> Div {
    let line = |text: SharedString| div().truncate().child(text);
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .child(line(title.into()).text_sm().text_color(title_color))
        .child(line(subtitle.into()).text_xs().text_color(subtitle_color))
}

/// Text taking up the rest of its row, cut short with an ellipsis.
fn fill_text(color: Hsla, text: impl Into<SharedString>) -> Div {
    div()
        .flex_grow(1.0)
        .truncate()
        .text_color(color)
        .child(text.into())
}

/// A list column sharing the row's free width with its siblings in proportion to `grow`.
fn text_cell(grow: f32, color: Hsla, text: impl Into<SharedString>) -> Div {
    fill_text(color, text).flex_grow(grow).flex_basis(px(0.0))
}

/// Index-column text for a list row: numbered from 1, or vim-style distances from the
/// selected row under `relative_line_numbers`.
fn row_number(state: &echo_core::app::AppState, ix: usize, selected: usize) -> SharedString {
    SharedString::from(
        echo_core::app::displayed_track_number(
            ix,
            selected,
            state.ui.library_config.relative_line_numbers,
        )
        .to_string(),
    )
}

/// A fixed-width heart slot ahead of the duration column: filled when the track is in
/// Liked Songs, faint otherwise so durations stay aligned across rows. Clicking toggles
/// the like (un-liking through the confirm prompt), same as `l` on the row.
fn liked_cell(
    section: &'static str,
    ix: usize,
    track_id: String,
    liked: bool,
    c: Colors,
    cx: &mut Context<EchoApp>,
) -> Stateful<Div> {
    let id = format!("liked-{section}-{ix}").into();
    like_button(id, track_id, liked, 12.0, true, c, cx).w(px(14.0))
}

/// A heart toggling whether `track_id` is liked, `icon` pixels across. `id` also names the
/// hover group that fills a faint heart while the pointer is over it.
pub(crate) fn like_button(
    id: SharedString,
    track_id: String,
    liked: bool,
    icon: f32,
    stop_propagation: bool,
    c: Colors,
    cx: &mut Context<EchoApp>,
) -> Stateful<Div> {
    div()
        .id(id.clone())
        .group(id.clone())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_click(cx.listener(
            move |this: &mut EchoApp, _event: &gpui::ClickEvent, _window, cx| {
                if stop_propagation {
                    cx.stop_propagation();
                }
                this.run(cx, |state| {
                    echo_core::intent::toggle_like_track(state, track_id.clone())
                });
            },
        ))
        .child(
            // gpui svgs don't inherit text color, so the tint (and its hover swap) must
            // live on the svg itself.
            svg()
                .path("icons/heart.svg")
                .size(px(icon))
                .text_color(if liked {
                    c.secondary
                } else {
                    c.palette.like_dim
                })
                .when(!liked, |el| {
                    el.group_hover(id, move |style| style.text_color(c.secondary))
                }),
        )
}

/// A cover thumbnail box riding the core thumbnail cache, or a music-note placeholder.
/// A square, centre-cropped picture with `radius` corners. Painted on a canvas rather than
/// through `img`: gpui stamps the picture's aspect ratio onto the box and taffy then lets a
/// portrait picture grow taller than the height it was given, which turned artist portraits
/// into ovals that ran into the row below.
pub(crate) fn cover_image(
    image: std::sync::Arc<gpui::RenderImage>,
    edge: f32,
    radius: f32,
) -> impl IntoElement {
    let radii = gpui::Corners::all(px(radius));
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let image_bounds = gpui::ObjectFit::Cover.get_bounds(bounds, image.size(0));
            window
                .paint_image(bounds, image_bounds, radii, image, 0, false)
                .ok();
        },
    )
    .flex_none()
    .size(px(edge))
}

/// The cached thumbnail for `url` at `edge`, requesting it when missing.
fn thumb_image(
    this: &mut EchoApp,
    url: Option<&str>,
    edge: f32,
) -> Option<std::sync::Arc<gpui::RenderImage>> {
    let url = url?;
    let tier = tier_for_edge(edge);
    this.state.ui.thumbnails.request(url, tier);
    let artwork = match this.state.ui.thumbnails.get(url, tier) {
        Some(ThumbState::Ready { artwork }) => artwork.clone(),
        _ => return None,
    };
    this.images.get(&artwork)
}

/// The cached cover for `url` at `edge`, or a placeholder box holding `icon` (path, edge,
/// colour) while it loads. Round covers are circles; square ones get rounder corners when large.
fn thumb_with(
    this: &mut EchoApp,
    url: Option<&str>,
    edge: f32,
    round: bool,
    icon: (&'static str, f32, Hsla),
) -> AnyElement {
    let radius = if round {
        edge / 2.0
    } else if edge >= 56.0 {
        8.0
    } else {
        4.0
    };
    match thumb_image(this, url, edge) {
        Some(image) => cover_image(image, edge, radius).into_any_element(),
        None => cover_placeholder(edge, radius, this.colors().palette.wash, Some(icon))
            .into_any_element(),
    }
}

/// [`thumb_with`] a music note as the placeholder.
fn thumb_element(this: &mut EchoApp, url: Option<&str>, edge: f32, round: bool) -> AnyElement {
    let icon = (
        "icons/music-note.svg",
        (edge * 0.45).max(10.0),
        this.colors().muted,
    );
    thumb_with(this, url, edge, round, icon)
}

/// A cover-sized box standing in for missing artwork, with `icon` (path, edge, colour) centred.
pub(crate) fn cover_placeholder(
    edge: f32,
    radius: f32,
    bg: Hsla,
    icon: Option<(&'static str, f32, Hsla)>,
) -> Div {
    div()
        .flex_none()
        .size(px(edge))
        .rounded(px(radius))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .when_some(icon, |el, (path, size, color)| {
            el.child(svg().path(path).size(px(size)).text_color(color))
        })
}

impl EchoApp {
    /// The open track list's or artist page's header picture.
    pub(crate) fn header_cover(&mut self) -> Option<std::sync::Arc<gpui::RenderImage>> {
        let artwork = self.state.ui.active_library_header_image.clone()?;
        self.images.get(&artwork)
    }

    /// The playing track's cover, or the previous track's while the current one refetches.
    pub(crate) fn playing_cover(&mut self) -> Option<std::sync::Arc<gpui::RenderImage>> {
        let playback = &self.state.playback;
        let artwork = playback
            .playing_track_image
            .as_ref()
            .or(playback.previous_track_image.as_ref())
            .cloned()?;
        self.images.get(&artwork)
    }
}

/// The Top Tracks / Top Artists time-window selector: three small pills, the active one
/// accent-bordered. Persisting the choice and refetching go through the shared intent.
fn range_switcher(app: &EchoApp, cx: &mut Context<EchoApp>) -> Div {
    use echo_core::models::TopItemsRange;
    let c = app.colors();
    let active = app.state.ui.library_config.top_items_range;

    let mut row = div().flex().flex_row().items_center().gap_1();
    for (range, id, key) in [
        (TopItemsRange::Short, "short", keys::desktop::RANGE_SHORT),
        (TopItemsRange::Medium, "medium", keys::desktop::RANGE_MEDIUM),
        (TopItemsRange::Long, "long", keys::desktop::RANGE_LONG),
    ] {
        let is_active = range == active;
        let label = tr(&app.state, key);
        row = row.child(
            chip(format!("range-{id}"), is_active, label, c).on_click(cx.listener(
                move |this: &mut EchoApp, _event, _window, cx| {
                    this.run(cx, |state| {
                        echo_core::intent::set_top_items_range(state, range)
                    });
                },
            )),
        );
    }
    row
}

/// A small pill in a row of choices, the active one accent-bordered.
fn chip(id: String, active: bool, label: SharedString, c: Colors) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .px_2()
        .py_1()
        .rounded_full()
        .border_1()
        .text_xs()
        .when(active, |el| el.border_color(c.accent).text_color(c.accent))
        .when(!active, |el| {
            el.border_color(c.palette.border).text_color(c.muted)
        })
        .hover(move |style| style.bg(c.palette.row_hover))
        .cursor_pointer()
        .child(label)
}

/// The docked column to the right of the main area: the queue or the lyrics, whichever the
/// playback bar's buttons (or `shift-L`) opened. Persistent UI rather than an overlay, so
/// escape leaves it alone and it comes back on the next launch.
pub fn right_panel(
    app: &mut EchoApp,
    panel: RightPanel,
    window: &Window,
    cx: &mut Context<EchoApp>,
) -> AnyElement {
    let width = app.effective_right_panel_width(window);
    let c = app.colors();
    let title = match panel {
        RightPanel::Queue => tr(&app.state, keys::ui::QUEUE),
        RightPanel::Lyrics => tr(&app.state, keys::desktop::LYRICS_PANEL),
    };
    let subtitle: Option<SharedString> = match panel {
        RightPanel::Queue => None,
        RightPanel::Lyrics => (!app.state.playback.playing_track_title.is_empty())
            .then(|| app.state.playback.playing_track_title.clone().into()),
    };
    let body = match panel {
        RightPanel::Queue => queue_panel_body(app, width, cx),
        RightPanel::Lyrics => lyric_status(app, c.muted).unwrap_or_else(|| {
            lyric_list(app, LyricColors::resolve(app), PANEL_LYRIC_ROW, false, cx)
        }),
    };

    div()
        .id("right-panel")
        .relative()
        .flex_none()
        .w(px(width))
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .border_l_1()
        .border_color(c.palette.border)
        .child(
            div()
                .flex_none()
                .pl_4()
                .pr_2()
                .py_2()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_grow(1.0)
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(c.fg)
                                .truncate()
                                .child(title),
                        )
                        .when_some(subtitle, |el, subtitle| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(c.muted)
                                    .truncate()
                                    .child(subtitle),
                            )
                        }),
                )
                .child(crate::icon_button(
                    "right-panel-close",
                    "icons/win-close.svg",
                    c.muted,
                    c.palette.wash,
                    cx,
                    |this, cx| this.set_right_panel(None, cx),
                )),
        )
        .child(body)
        .child(
            resize_handle(app, ResizeEdge::RightPanel)
                .left_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this: &mut EchoApp, event: &MouseDownEvent, window, cx| {
                        this.begin_right_panel_resize(event.position.x, window, cx);
                        cx.stop_propagation();
                    }),
                ),
        )
        .into_any_element()
}

/// A pane edge that can be dragged to resize the pane.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResizeEdge {
    Sidebar,
    RightPanel,
}

/// The invisible strip along a pane edge that resizes it. It never fills: the sidebar and the
/// main area's rounded corner read as one arch, which a full-height highlight would cut through.
/// Instead a short grip line appears at mid-height on hover and stays, accented, while the
/// edge is being dragged. It sits inside the pane so it is drawn by that pane's own region.
fn resize_handle(app: &EchoApp, edge: ResizeEdge) -> Div {
    let Colors { muted, accent, .. } = app.colors();
    let dragging = app.resizing_edge() == Some(edge);
    let group = match edge {
        ResizeEdge::Sidebar => "sidebar-resize",
        ResizeEdge::RightPanel => "right-panel-resize",
    };
    div()
        .group(group)
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(9.0))
        .cursor_col_resize()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(2.0))
                .h(px(36.0))
                .rounded_full()
                .bg(if dragging { accent } else { muted })
                .opacity(if dragging { 1.0 } else { 0.0 })
                .group_hover(group, |style| style.opacity(1.0)),
        )
}

/// The main-area status text while authenticating.
fn library_placeholder(app: &EchoApp) -> AnyElement {
    let muted = app.colors().muted;
    centered_note(muted, tr(&app.state, keys::desktop::setup::AUTHENTICATING))
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::app::AppState;
    use echo_core::models::{PlayingContext, Playlist, TrackListContext};

    fn state_in(language: &str) -> AppState {
        let mut state = AppState::new();
        state.ui.library_config.language = language.to_string();
        state
    }

    fn playlist(id: &str, name: &str) -> Playlist {
        Playlist {
            id: id.to_string(),
            name: name.to_string(),
            ..Playlist::default()
        }
    }

    #[test]
    fn built_in_lists_show_their_translated_title_and_others_keep_their_own() {
        let mut state = state_in("zh-CN");
        for (id, expected) in [
            ("LIKED_SONGS", "喜欢的歌曲"),
            ("TOP_TRACKS", "热门曲目"),
            ("RECENTLY_PLAYED", "最近播放"),
            ("local-library", "本地音乐"),
        ] {
            assert_eq!(list_title(&state, id, "stored"), expected);
        }
        assert_eq!(list_title(&state, "p1", "Top Tracks"), "Top Tracks");
        state.ui.library_config.language = "en".into();
        assert_eq!(list_title(&state, "TOP_TRACKS", "stored"), "Top Tracks");
    }

    #[test]
    fn the_playing_context_label_translates_built_in_lists_and_keeps_named_ones() {
        let mut state = state_in("zh-CN");
        state.data.playlists = vec![
            playlist("LIKED_SONGS", "Liked Songs"),
            playlist("p1", "Recently Played"),
        ];
        let label_for = |state: &mut AppState, id: &str, is_album: bool| {
            state.playback.playing_context = Some(PlayingContext {
                context_id: id.to_string(),
                is_album,
            });
            playing_context_label(state).unwrap()
        };

        assert_eq!(
            label_for(&mut state, "LIKED_SONGS", false),
            "正在播放：喜欢的歌曲"
        );
        assert_eq!(
            label_for(&mut state, "p1", false),
            "正在播放：Recently Played"
        );

        state.data.active_tracklist_context =
            Some(TrackListContext::generated("TOP_TRACKS", "Top Tracks"));
        assert_eq!(
            label_for(&mut state, "TOP_TRACKS", false),
            "正在播放：热门曲目"
        );
        assert_eq!(label_for(&mut state, "missing", true), "正在播放：专辑");
    }

    #[test]
    fn the_playing_context_label_fills_the_english_template() {
        let mut state = state_in("en");
        state.data.playlists = vec![playlist("p1", "Road Trip {}")];
        state.playback.playing_context = Some(PlayingContext {
            context_id: "p1".to_string(),
            is_album: false,
        });
        assert_eq!(
            playing_context_label(&state).as_deref(),
            Some("Playing from Road Trip {}")
        );
    }
}
