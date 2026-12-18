use super::*;

/// Add-to-playlist picker over the core choices (own Spotify playlists plus local ones); Enter
/// and row clicks resolve through `action_menu::commit_playlist_add`.
pub fn playlist_add_modal(app: &mut EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let c = app.colors();
    let selected = app.state.ui.selected_playlist_modal_index;
    // Materialized before the element closures capture anything from `app`.
    let choices = playlist_choices(&app.state);
    let local_label = tr(&app.state, keys::ui::LOCAL);
    modal_backdrop("playlist-add-backdrop", true, cx, |this| {
        echo_core::action_menu::cancel_playlist_add(&mut this.state)
    })
    // Modal: the backdrop swallows pointer events, so a scroll wheel over it can't reach the
    // track list behind the overlay.
    .occlude()
    .child(
        modal_panel("playlist-add-panel", 400.0, c)
            .max_h(px(420.0))
            .p_3()
            .gap_1()
            .overflow_hidden()
            // Clicks on the panel itself must not reach the backdrop's close handler.
            .on_click(cx.listener(|_this, _event, _window, cx| cx.stop_propagation()))
            .child(
                div()
                    .pb_2()
                    .text_sm()
                    .text_color(c.muted)
                    .child(tr(&app.state, keys::desktop::PLAYLIST_ADD_TITLE)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .bg(c.palette.wash)
                    .text_sm()
                    .text_color(c.muted)
                    .key_context(crate::SEARCH_CONTEXT)
                    .on_key_down(cx.listener(EchoApp::handle_playlist_filter_key))
                    .child(
                        svg()
                            .path("icons/search.svg")
                            .size(px(14.0))
                            .text_color(c.muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(c.fg)
                            .child(app.playlist_fields.filter.clone()),
                    ),
            )
            .child(
                div()
                    .id("playlist-add-list")
                    .flex()
                    .flex_col()
                    .max_h(px(340.0))
                    .overflow_y_scroll()
                    .track_scroll(&app.playlist_modal_scroll)
                    .children(choices.into_iter().enumerate().map(|(ix, (name, local))| {
                        playlist_choice_row(ix, name, local, ix == selected, &local_label, c)
                            .py_2()
                            .on_click(cx.listener(
                                move |this: &mut EchoApp, _event, _window, cx| {
                                    this.run(cx, |state| {
                                        echo_core::action_menu::commit_filtered_playlist_add(
                                            state, ix,
                                        )
                                    });
                                },
                            ))
                    })),
            ),
    )
}
