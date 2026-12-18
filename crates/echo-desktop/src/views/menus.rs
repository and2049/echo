use super::*;

/// The add-to-playlist flyout's preferred dimensions.
const SUBMENU_WIDTH: f32 = 190.0;

const SUBMENU_MAX_H: f32 = 270.0;

/// The sidebar right-click menu: items depend on what the row is, actions run through
/// [`EchoApp::run_menu_action`]. Destructive items stage a prompt for [`prompt_modal`].
pub fn context_menu(
    app: &mut EchoApp,
    window: &Window,
    cx: &mut Context<EchoApp>,
) -> impl IntoElement {
    let menu = app
        .context_menu
        .clone()
        .expect("context_menu rendered without state");
    let c = app.colors();
    let danger_color = gpui::hsla(0.0, 0.7, 0.6, 1.0);

    let mut items: Vec<(SharedString, MenuAction, bool)> = Vec::new();
    if app.state.ui.active_library_tab == LibraryTab::Albums {
        if app.state.data.saved_albums.get(menu.index).is_some() {
            items.push((
                tr(&app.state, keys::desktop::menu::OPEN),
                MenuAction::Open,
                false,
            ));
            items.push((
                tr(&app.state, keys::desktop::menu::REMOVE_LIBRARY),
                MenuAction::RemoveAlbum,
                true,
            ));
        }
    } else if let Some(node) = app.state.data.library_view.get(menu.index) {
        match node {
            LibraryNode::Folder(_) => {
                items.push((
                    tr(&app.state, keys::desktop::menu::RENAME),
                    MenuAction::Rename,
                    false,
                ));
                items.push((
                    tr(&app.state, keys::desktop::menu::DELETE_FOLDER),
                    MenuAction::DeleteFolder,
                    true,
                ));
            }
            LibraryNode::SpotifyFolder { .. } => {}
            LibraryNode::Playlist { playlist, indent } => {
                items.push((
                    tr(&app.state, keys::desktop::menu::OPEN),
                    MenuAction::Open,
                    false,
                ));
                let special = BuiltInList::is_fixed_library_row(&playlist.id);
                let local = playlist.id.starts_with("local-playlist:");
                if !special {
                    let pinned = app.state.ui.library_config.pinned.contains(&playlist.id);
                    items.push((
                        tr(
                            &app.state,
                            if pinned {
                                keys::desktop::menu::UNPIN
                            } else {
                                keys::desktop::menu::PIN
                            },
                        ),
                        MenuAction::TogglePin,
                        false,
                    ));
                }
                if local {
                    items.push((
                        tr(&app.state, keys::desktop::menu::RENAME),
                        MenuAction::Rename,
                        false,
                    ));
                } else if echo_core::intent::owns_playlist(&app.state, &playlist.id) {
                    items.push((
                        tr(&app.state, keys::desktop::EDIT_DETAILS),
                        MenuAction::EditDetails,
                        false,
                    ));
                }
                if *indent >= 1 && !app.state.in_spotify_folder(&playlist.id) {
                    items.push((
                        tr(&app.state, keys::desktop::menu::REMOVE_FOLDER),
                        MenuAction::RemoveFromFolder,
                        false,
                    ));
                }
                let own = app.state.data.user_id.as_ref() == Some(&playlist.owner_id);
                if local || (!special && own) {
                    items.push((
                        tr(&app.state, keys::desktop::menu::DELETE_PLAYLIST),
                        MenuAction::DeletePlaylist,
                        true,
                    ));
                }
            }
        }
    }

    let index = menu.index;
    div()
        .id("context-menu-backdrop")
        .absolute()
        .inset_0()
        .on_click(cx.listener(|this: &mut EchoApp, _event, _window, cx| {
            this.context_menu = None;
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this: &mut EchoApp, _event: &MouseDownEvent, _window, cx| {
                this.context_menu = None;
                cx.notify();
            }),
        )
        .child(menu_placement(
            MenuAnchor::Pointer(menu.position),
            popup_panel("context-menu", c)
                .occlude()
                .w(px(210.0).min(menu_bounds(window).size.width))
                .max_h(menu_bounds(window).size.height)
                .overflow_y_scroll()
                // Clicks on the menu itself must not reach the backdrop's close handler.
                .on_click(cx.listener(|_this, _event, _window, cx| cx.stop_propagation()))
                .children(items.into_iter().map(|(label, action, danger)| {
                    // Inset and rounded like the list rows: a full-bleed highlight would square
                    // off the panel's rounded corners on the first and last item.
                    menu_item(label.clone(), false, c)
                        .flex_shrink_0()
                        .mx_1()
                        .text_color(if danger { danger_color } else { c.fg })
                        .on_click(cx.listener(move |this: &mut EchoApp, _event, window, cx| {
                            this.run_menu_action(action, index, window, cx);
                        }))
                        .child(label)
                })),
        ))
}

/// Right-click menu for a track row. The item set and labels come from the core action-menu
/// model (`ActionMenuContext::actions()` / `action_menu::label`); remove-from-playlist is
/// appended for modifiable playlists.
/// The open track menu's rows: `(label, item, is_destructive)`. Keyboard selection indexes
/// into this, so it is the single source of the menu's contents.
pub fn track_menu_items(app: &EchoApp) -> Vec<(SharedString, TrackMenuItem, bool)> {
    let Some(menu) = app.track_menu.as_ref() else {
        return Vec::new();
    };
    let ctx = &menu.ctx;
    let mut items: Vec<(SharedString, TrackMenuItem, bool)> = ctx
        .actions()
        .into_iter()
        .map(|action| {
            (
                echo_core::action_menu::label(&app.state, ctx, action).into(),
                TrackMenuItem::Action(action),
                false,
            )
        })
        .collect();
    // Queue rows have no playlist behind them — `active_tracklist_context` is whatever was
    // last browsed, so removing would hit the wrong playlist.
    if app.state.ui.active_view != ActiveView::Queue
        && app
            .state
            .data
            .active_tracklist_context
            .as_ref()
            .is_some_and(|context| context.can_modify_playlist(app.state.data.user_id.as_ref()))
    {
        items.push((
            tr(&app.state, keys::desktop::menu::REMOVE_PLAYLIST),
            TrackMenuItem::RemoveFromPlaylist,
            true,
        ));
    }
    items
}

pub fn track_context_menu(
    app: &mut EchoApp,
    window: &Window,
    cx: &mut Context<EchoApp>,
) -> impl IntoElement {
    let menu = app
        .track_menu
        .clone()
        .expect("track_context_menu rendered without state");
    let items = track_menu_items(app);
    let add_row = app.track_menu_add_row();
    let row_bounds = app.submenu_row_bounds.clone();
    // Built first: it reads `app` immutably and hangs off the menu as a sibling, because the
    // menu panel clips its own children.
    let submenu = menu
        .submenu
        .map(|choice| playlist_submenu(app, choice, window, cx));

    let c = app.colors();
    let danger_color = gpui::hsla(0.0, 0.7, 0.6, 1.0);

    let selected = menu.selected;
    let submenu_open = menu.submenu.is_some();

    div()
        .id("track-menu-backdrop")
        .absolute()
        .inset_0()
        .on_click(cx.listener(|this: &mut EchoApp, _event, _window, cx| {
            this.track_menu = None;
            this.state.ui.playlist_add_filter.clear();
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this: &mut EchoApp, _event: &MouseDownEvent, _window, cx| {
                this.track_menu = None;
                this.state.ui.playlist_add_filter.clear();
                cx.notify();
            }),
        )
        .child(menu_placement(
            menu.position
                .map_or(MenuAnchor::Center, MenuAnchor::Pointer),
            popup_panel("track-menu", c)
                .occlude()
                .track_scroll(&app.track_menu_scroll)
                .w(px(210.0).min(menu_bounds(window).size.width))
                .max_h(menu_bounds(window).size.height)
                .overflow_y_scroll()
                // Clicks on the menu itself must not reach the backdrop's close handler.
                .on_click(cx.listener(|_this, _event, _window, cx| cx.stop_propagation()))
                .children(
                    items
                        .into_iter()
                        .enumerate()
                        .map(|(ix, (label, item, danger))| {
                            let is_add = add_row == Some(ix);
                            let is_selected = ix == selected;
                            // A hover-opened flyout leaves the keyboard selection where it was, so its
                            // parent row keeps the hover wash for as long as the flyout is up — the
                            // selected wash would read as a second cursor.
                            let holds_submenu = is_add && submenu_open && !is_selected;
                            let row_bounds = row_bounds.clone();
                            menu_item(label.clone(), is_selected, c)
                                .flex_shrink_0()
                                .relative()
                                .mx_1()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .text_color(if danger { danger_color } else { c.fg })
                                .when(holds_submenu, |el| el.bg(c.palette.menu_hover))
                                // Pointer moves drive the flyout: opening it on the add row, closing it
                                // on any other row the pointer settles on. See
                                // [`EchoApp::hover_track_menu_row`].
                                .on_mouse_move(cx.listener(
                                    move |this: &mut EchoApp,
                                          event: &gpui::MouseMoveEvent,
                                          _window,
                                          cx| {
                                        this.hover_track_menu_row(ix, event.position, cx);
                                    },
                                ))
                                .on_click(cx.listener(
                                    move |this: &mut EchoApp, _event, _window, cx| {
                                        if is_add {
                                            this.open_playlist_submenu(true, cx);
                                        } else {
                                            this.run_track_menu_action(item, cx);
                                        }
                                    },
                                ))
                                .when(is_add, |el| {
                                    // The flyout is a sibling of the menu, so it needs this row's
                                    // rectangle in window space to anchor to.
                                    el.child(
                                        canvas(
                                            move |bounds, _window, _cx| row_bounds.set(bounds),
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .size_full(),
                                    )
                                })
                                .child(div().flex_grow(1.0).child(label))
                                .when(is_add, |el| {
                                    el.child(
                                        div().flex_none().text_xs().text_color(c.muted).child("▸"),
                                    )
                                })
                        }),
                ),
        ))
        .children(submenu)
}

/// The add-to-playlist flyout: the writable playlists, hanging off the track menu's "Add to
/// playlist" row — to its right, or to its left where the window edge leaves no room. A sibling
/// of the menu panel rather than a child of that row, which `overflow_hidden` would clip.
pub(super) fn playlist_submenu(
    app: &EchoApp,
    choice: usize,
    window: &Window,
    cx: &mut Context<EchoApp>,
) -> AnyElement {
    let c = app.colors();

    let bounds = app.submenu_bounds.clone();
    let local_label = tr(&app.state, keys::ui::LOCAL);
    let choices = playlist_choices(&app.state);

    menu_placement(
        MenuAnchor::Row(app.submenu_row_bounds.clone()),
        popup_panel("track-menu-submenu", c)
            .w(px(SUBMENU_WIDTH).min(menu_bounds(window).size.width))
            .max_h(px(SUBMENU_MAX_H).min(menu_bounds(window).size.height))
            // Swallows clicks and wheel events so neither reaches the backdrop or the list behind.
            .occlude()
            .on_click(cx.listener(|_this, _event, _window, cx| cx.stop_propagation()))
            // Type-to-filter. The field stays mounted while the flyout is open, since it holds
            // the keyboard, and takes no room until something is typed.
            .child(
                div()
                    .flex_shrink_0()
                    .key_context(crate::SEARCH_CONTEXT)
                    .on_key_down(cx.listener(EchoApp::handle_playlist_filter_key))
                    .text_sm()
                    .text_color(c.muted)
                    .overflow_hidden()
                    .map(|el| {
                        if app.state.ui.playlist_add_filter.is_empty() {
                            el.h_0()
                        } else {
                            el.px_2().py_1()
                        }
                    })
                    .child(app.playlist_fields.filter.clone()),
            )
            .child(
                canvas(
                    move |painted, _window, _cx| bounds.set(painted),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .id("track-menu-submenu-list")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .max_h(px(SUBMENU_MAX_H - 10.0))
                    .overflow_y_scroll()
                    .track_scroll(&app.submenu_scroll)
                    .children(choices.into_iter().enumerate().map(|(ix, (name, local))| {
                        playlist_choice_row(ix, name, local, ix == choice, &local_label, c)
                            .flex_shrink_0()
                            .mx_1()
                            .on_click(cx.listener(
                                move |this: &mut EchoApp, _event, _window, cx| {
                                    this.commit_playlist_submenu(ix, cx);
                                },
                            ))
                    })),
            ),
    )
    .into_any_element()
}

/// The add-to-playlist choices, a new playlist first, as `(name, is_local)`.
pub(super) fn playlist_choices(state: &echo_core::app::AppState) -> Vec<(SharedString, bool)> {
    let choices = echo_core::action_menu::filtered_playlist_add_choices(state)
        .into_iter()
        .map(|(_, playlist)| (playlist.name.into(), playlist.owner_id == "local"));
    std::iter::once((tr(state, keys::desktop::NEW_PLAYLIST), false))
        .chain(choices)
        .collect()
}

/// One add-to-playlist choice, in the modal and the track menu's flyout alike.
pub(super) fn playlist_choice_row(
    ix: usize,
    name: SharedString,
    local: bool,
    selected: bool,
    local_label: &SharedString,
    c: Colors,
) -> Stateful<Div> {
    menu_item(ix, selected, c)
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(fill_text(c.fg, name))
        .when(local, |el| {
            el.child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(c.muted)
                    .child(local_label.clone()),
            )
        })
}

/// The bordered panel every popup menu is drawn in.
pub(super) fn popup_panel(id: &'static str, c: Colors) -> Stateful<Div> {
    div()
        .id(id)
        .rounded_md()
        .border_1()
        .border_color(c.palette.menu_border)
        .bg(c.surface)
        .py_1()
        .flex()
        .flex_col()
}

/// A clickable row in a menu or picker: washed while `selected`, hover-tinted otherwise.
pub(super) fn menu_item(
    id: impl Into<gpui::ElementId>,
    selected: bool,
    c: Colors,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .when(selected, |el| el.bg(c.palette.menu_selected))
        .when(!selected, |el| {
            el.hover(move |style| style.bg(c.palette.menu_hover))
        })
}

impl EchoApp {
    /// Opens the track menu at `position` for `ctx`, or for the selection when `None`.
    pub(crate) fn open_track_menu(
        &mut self,
        ctx: Option<ActionMenuContext>,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        if let Some(ctx) = ctx.or_else(|| self.action_target()) {
            self.track_menu = Some(crate::TrackMenuState {
                ctx,
                position: Some(position),
                selected: 0,
                submenu: None,
            });
        }
        cx.notify();
    }
}
