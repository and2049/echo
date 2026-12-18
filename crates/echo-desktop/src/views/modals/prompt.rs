use super::*;

/// Confirm dialog for whichever destructive prompt is staged, resolved through
/// `intent::confirm_prompt`/`cancel_prompt`.
pub fn prompt_modal(app: &mut EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let colors = app.colors();
    let Colors {
        palette,
        fg,
        muted,
        error: danger_color,
        ..
    } = colors;

    let ui = &app.state.ui;
    let delete_label = tr(&app.state, keys::desktop::prompt::DELETE);
    let remove_label = tr(&app.state, keys::desktop::prompt::REMOVE);
    let (message, confirm_label): (SharedString, SharedString) =
        if let Some(prompt) = &ui.duplicate_prompt {
            let message = if prompt.duplicates.len() == 1 {
                let song = prompt
                    .tracks
                    .iter()
                    .find(|t| prompt.duplicates.contains(&t.id))
                    .map(|t| t.name.as_str())
                    .unwrap_or_default();
                keys::desktop::duplicate_one(song, &prompt.playlist_name)
            } else {
                keys::desktop::duplicate_many(prompt.duplicates.len(), &prompt.playlist_name)
            };
            (
                tr(&app.state, message),
                tr(&app.state, keys::desktop::ADD_ANYWAY),
            )
        } else if let Some(name) = &ui.folder_delete_prompt {
            (
                tr(&app.state, keys::desktop::prompt::delete_folder(name)),
                delete_label,
            )
        } else if let Some(ids) = &ui.playlist_delete_prompt {
            let name = ids
                .first()
                .and_then(|id| {
                    app.state
                        .data
                        .library_view
                        .iter()
                        .find_map(|node| match node {
                            LibraryNode::Playlist { playlist, .. } if &playlist.id == id => {
                                Some(playlist.name.clone())
                            }
                            _ => None,
                        })
                })
                .unwrap_or_else(|| app.state.t(keys::desktop::prompt::THIS_PLAYLIST));
            (
                tr(&app.state, keys::desktop::prompt::delete_playlist(&name)),
                delete_label,
            )
        } else if let Some(ids) = &ui.album_mass_delete_prompt {
            let name = ids
                .first()
                .and_then(|id| {
                    app.state
                        .data
                        .saved_albums
                        .iter()
                        .find(|album| &album.id == id)
                        .map(|album| album.name.clone())
                })
                .unwrap_or_else(|| app.state.t(keys::desktop::prompt::THIS_ALBUM));
            (
                tr(&app.state, keys::desktop::prompt::remove_album(&name)),
                remove_label,
            )
        } else if ui.track_delete_prompt.is_some() {
            (
                tr(&app.state, keys::desktop::prompt::REMOVE_TRACKS),
                remove_label,
            )
        } else {
            (
                tr(&app.state, keys::desktop::prompt::REMOVE_LIKED),
                remove_label,
            )
        };

    let button = |id: &'static str,
                  label: SharedString,
                  color: gpui::Hsla,
                  border: gpui::Hsla,
                  hover_bg: gpui::Hsla| {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(border)
            .text_sm()
            .text_color(color)
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .child(label)
    };

    modal_backdrop("prompt-backdrop", true, cx, |this| {
        echo_core::intent::cancel_prompt(&mut this.state)
    })
    .child(
        modal_panel("prompt-panel", 380.0, colors)
            .p_4()
            .gap_3()
            .on_click(cx.listener(|_this, _event, _window, cx| cx.stop_propagation()))
            .child(div().text_sm().text_color(fg).child(message))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        button(
                            "prompt-cancel",
                            tr(&app.state, keys::desktop::prompt::CANCEL),
                            muted,
                            palette.menu_border,
                            palette.menu_hover,
                        )
                        .on_click(cx.listener(
                            |this: &mut EchoApp, _event, _window, cx| {
                                echo_core::intent::cancel_prompt(&mut this.state);
                                cx.notify();
                            },
                        )),
                    )
                    .when(
                        ui.duplicate_prompt.as_ref().is_some_and(|p| {
                            p.tracks.iter().any(|t| !p.duplicates.contains(&t.id))
                        }),
                        |el| {
                            el.child(
                                button(
                                    "duplicate-skip",
                                    tr(&app.state, keys::desktop::SKIP_DUPLICATES),
                                    fg,
                                    palette.menu_border,
                                    palette.menu_hover,
                                )
                                .on_click(cx.listener(
                                    |this: &mut EchoApp, _, _, cx| {
                                        this.run(cx, echo_core::intent::confirm_duplicate_skip);
                                    },
                                )),
                            )
                        },
                    )
                    .child(
                        button(
                            "prompt-confirm",
                            confirm_label,
                            danger_color,
                            palette.danger_border,
                            palette.danger_wash,
                        )
                        .on_click(cx.listener(
                            |this: &mut EchoApp, _event, _window, cx| {
                                this.run(cx, echo_core::intent::confirm_prompt);
                            },
                        )),
                    ),
            ),
    )
}
