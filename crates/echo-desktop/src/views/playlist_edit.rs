use super::*;
use echo_core::intent::{self, PlaylistEditFocus, PlaylistPageAction};

pub fn page_buttons(app: &EchoApp, cx: &mut Context<EchoApp>) -> AnyElement {
    let c = app.colors();
    let actions = intent::playlist_page_actions(&app.state);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .when(!actions.is_empty(), |el| {
            el.child(
                div()
                    .id("page-more")
                    .p_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.palette.wash))
                    .on_click(cx.listener(
                        |this: &mut EchoApp, event: &gpui::ClickEvent, window, cx| {
                            let size = window.viewport_size();
                            let position = event.position();
                            this.page_menu = Some((
                                gpui::point(
                                    position.x.min(size.width - px(238.0)).max(px(8.0)),
                                    position.y.min(size.height - px(190.0)).max(px(8.0)),
                                ),
                                0,
                            ));
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        },
                    ))
                    .child(
                        svg()
                            .path("icons/more.svg")
                            .size(px(22.0))
                            .text_color(c.muted),
                    ),
            )
        })
        .when(actions.contains(&PlaylistPageAction::ToggleSaved), |el| {
            el.child(crate::icon_button(
                "page-save",
                "icons/heart.svg",
                if intent::page_context_saved(&app.state) {
                    c.accent
                } else {
                    c.palette.like_dim
                },
                c.palette.wash,
                cx,
                |this, cx| {
                    this.run(cx, |state| {
                        intent::run_playlist_page_action(state, PlaylistPageAction::ToggleSaved)
                    });
                },
            ))
        })
        .into_any_element()
}

pub fn playlist_edit_modal(app: &EchoApp, cx: &mut Context<EchoApp>) -> AnyElement {
    let draft = app.state.ui.playlist_edit.as_ref().unwrap();
    let c = app.colors();
    let field = |focus, key, input: &Entity<crate::text_field::TextField>| {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(c.muted)
                    .child(tr(&app.state, key)),
            )
            .child(
                div()
                    .id(("playlist-field", input.entity_id()))
                    .px_3()
                    .py_2()
                    .min_h(px(if focus == PlaylistEditFocus::Description {
                        72.0
                    } else {
                        36.0
                    }))
                    .rounded_md()
                    .border_1()
                    .border_color(if draft.focus == focus {
                        c.accent
                    } else {
                        c.palette.menu_border
                    })
                    .bg(c.palette.wash)
                    .text_sm()
                    .text_color(c.fg)
                    .overflow_hidden()
                    .key_context(crate::SEARCH_CONTEXT)
                    .on_key_down(cx.listener(EchoApp::handle_playlist_edit_key))
                    // The draft's focus decides which field holds the keyboard.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this: &mut EchoApp, _, _, cx| {
                            if let Some(d) = this.state.ui.playlist_edit.as_mut() {
                                d.focus = focus;
                            }
                            cx.notify();
                        }),
                    )
                    .child(input.clone()),
            )
    };
    let button = |id: &'static str, key: Key| {
        div()
            .id(id)
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(c.palette.menu_border)
            .text_sm()
            .cursor_pointer()
            .hover(move |s| s.bg(c.palette.menu_hover))
            .child(tr(&app.state, key))
    };
    modal_backdrop("playlist-edit-backdrop", false, cx, |this| {
        intent::cancel_playlist_edit(&mut this.state)
    })
    .occlude()
    .child(
        modal_panel("playlist-edit-panel", 440.0, c)
            .max_w_full()
            .p_4()
            .text_color(c.fg)
            .gap_3()
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(tr(
                        &app.state,
                        if draft.id.starts_with("local-playlist:") {
                            keys::desktop::menu::RENAME
                        } else {
                            keys::desktop::EDIT_DETAILS
                        },
                    )),
            )
            .child(field(
                PlaylistEditFocus::Name,
                keys::desktop::NAME,
                &app.playlist_fields.name,
            ))
            .when(!draft.id.starts_with("local-playlist:"), |el| {
                el.child(field(
                    PlaylistEditFocus::Description,
                    keys::desktop::DESCRIPTION,
                    &app.playlist_fields.description,
                ))
                .child(
                    div().flex().gap_2().children(
                        [
                            (true, "playlist-public", keys::desktop::PUBLIC),
                            (false, "playlist-private", keys::desktop::PRIVATE),
                        ]
                        .into_iter()
                        .map(|(public, id, key)| {
                            button(id, key)
                                .rounded_full()
                                .when(draft.public == public, |el| {
                                    el.bg(c.palette.menu_selected).text_color(c.accent)
                                })
                                .on_click(cx.listener(move |this: &mut EchoApp, _, _, cx| {
                                    if let Some(d) = this.state.ui.playlist_edit.as_mut() {
                                        d.public = public;
                                    }
                                    cx.notify();
                                }))
                        }),
                    ),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("edit-cancel", keys::desktop::CANCEL).on_click(cx.listener(
                            |this: &mut EchoApp, _, _, cx| {
                                intent::cancel_playlist_edit(&mut this.state);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("edit-save", keys::desktop::SAVE)
                            .text_color(if draft.name.trim().is_empty() {
                                c.muted
                            } else {
                                c.accent
                            })
                            .on_click(cx.listener(|this: &mut EchoApp, _, _, cx| {
                                this.save_playlist_edit(cx)
                            })),
                    ),
            ),
    )
    .into_any_element()
}

pub fn playlist_page_menu(app: &EchoApp, cx: &mut Context<EchoApp>) -> AnyElement {
    let (position, selected) = app.page_menu.unwrap();
    let c = app.colors();
    div()
        .id("page-menu-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .on_click(cx.listener(|this: &mut EchoApp, _, _, cx| {
            this.page_menu = None;
            cx.notify();
        }))
        .child(
            popup_panel("page-menu", c)
                .absolute()
                .left(position.x)
                .top(position.y)
                .w(px(230.0))
                .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .children(
                    intent::playlist_page_actions(&app.state)
                        .into_iter()
                        .enumerate()
                        .map(|(index, action)| {
                            let key = match action {
                                PlaylistPageAction::Edit => keys::desktop::EDIT_DETAILS,
                                PlaylistPageAction::Rename => keys::desktop::menu::RENAME,
                                PlaylistPageAction::Queue => keys::desktop::ADD_TO_QUEUE,
                                PlaylistPageAction::Refresh => keys::desktop::menu::REFRESH,
                                PlaylistPageAction::CopyLink => keys::desktop::COPY_LINK,
                                PlaylistPageAction::Delete => keys::desktop::menu::DELETE_PLAYLIST,
                                PlaylistPageAction::ToggleSaved => {
                                    if intent::page_context_saved(&app.state) {
                                        keys::desktop::REMOVE_FROM_LIBRARY
                                    } else {
                                        keys::desktop::SAVE_TO_LIBRARY
                                    }
                                }
                            };
                            // Hover tints the selected item too.
                            menu_item(index, index == selected, c)
                                .mx_1()
                                .py_2()
                                .text_color(c.fg)
                                .when(action == PlaylistPageAction::Delete, |el| {
                                    el.border_1().border_color(c.palette.danger_border)
                                })
                                .hover(move |s| s.bg(c.palette.menu_hover))
                                .on_click(cx.listener(move |this: &mut EchoApp, _, window, cx| {
                                    this.run_page_action(action, cx);
                                    if this.state.ui.mode == AppMode::Command {
                                        window.focus(&this.command_focus, cx);
                                    } else {
                                        window.focus(&this.focus_handle, cx);
                                    }
                                }))
                                .child(tr(&app.state, key))
                        }),
                ),
        )
        .into_any_element()
}
