use super::*;

/// First-run credentials: a BYOK (bring-your-own-key) card writing to the
/// `state.ui.setup_*` fields and submitting through the setup intent.
pub(super) fn setup_view(
    app: &mut EchoApp,
    window: &mut Window,
    cx: &mut Context<EchoApp>,
) -> impl IntoElement {
    let c = app.colors();

    let colors = text_field_colors(&c);
    for (field, text) in [
        (&app.setup_id_field, &app.state.ui.setup_client_id),
        (&app.setup_secret_field, &app.state.ui.setup_client_secret),
    ] {
        field.update(cx, |field, _| {
            field.show_text(text);
            field.configure(SharedString::default(), colors);
        });
    }
    let ready =
        !app.state.ui.setup_client_id.is_empty() && !app.state.ui.setup_client_secret.is_empty();
    let uri_copied = app.setup_uri_copied;

    let field = |id: &'static str,
                 label: SharedString,
                 input: &Entity<crate::text_field::TextField>,
                 secret: bool| {
        let focused = input.read(cx).is_focused(window);
        let handle = input.read(cx).focus_handle();
        div()
            .id(id)
            .key_context(crate::SEARCH_CONTEXT)
            .on_key_down(cx.listener(move |this: &mut EchoApp, event, window, cx| {
                this.handle_setup_key(secret, event, window, cx)
            }))
            .w_full()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(if focused { c.accent } else { c.palette.border })
            .flex()
            .flex_col()
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(move |_this, _event, window, cx| {
                window.focus(&handle, cx);
                cx.notify();
            }))
            .child(div().text_xs().text_color(c.muted).child(label))
            .child(
                div()
                    .text_sm()
                    .text_color(c.fg)
                    .overflow_hidden()
                    .child(input.clone()),
            )
    };

    div()
        .flex_grow(1.0)
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(460.0))
                .p_4()
                .rounded_lg()
                .border_1()
                .border_color(c.palette.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_lg()
                        .text_color(c.fg)
                        .child(tr(&app.state, keys::desktop::setup::TITLE)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_sm()
                        .text_color(c.muted)
                        .child(tr(&app.state, keys::desktop::setup::STEP1))
                        .child(tr(&app.state, keys::desktop::setup::STEP2))
                        .child(
                            div()
                                .id("setup-redirect-uri")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(c.palette.border)
                                .bg(c.palette.wash)
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .cursor_pointer()
                                .hover(|style| style.border_color(c.accent))
                                .on_click(cx.listener(|this: &mut EchoApp, _event, _window, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        echo_core::worker::api::REDIRECT_URI.to_string(),
                                    ));
                                    this.setup_uri_copied = true;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_color(c.fg)
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .child(echo_core::worker::api::REDIRECT_URI),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if uri_copied { c.accent } else { c.muted })
                                        .child(tr(
                                            &app.state,
                                            if uri_copied {
                                                keys::desktop::setup::COPIED
                                            } else {
                                                keys::desktop::setup::COPY
                                            },
                                        )),
                                ),
                        )
                        .child(tr(&app.state, keys::desktop::setup::STEP3)),
                )
                .child(
                    div()
                        .id("open-dashboard")
                        .text_sm()
                        .text_color(c.accent)
                        .cursor_pointer()
                        .hover(|style| style.underline())
                        .on_click(|_event, _window, _cx| {
                            let _ = webbrowser::open("https://developer.spotify.com/dashboard");
                        })
                        .child(tr(&app.state, keys::desktop::setup::DASHBOARD)),
                )
                .child(field(
                    "setup-client-id",
                    tr(&app.state, keys::desktop::setup::CLIENT_ID),
                    &app.setup_id_field,
                    false,
                ))
                .child(field(
                    "setup-client-secret",
                    tr(&app.state, keys::desktop::setup::CLIENT_SECRET),
                    &app.setup_secret_field,
                    true,
                ))
                .child(
                    div()
                        .id("setup-submit")
                        .mt_1()
                        .px_4()
                        .py_2()
                        .rounded_md()
                        .flex()
                        .justify_center()
                        .text_sm()
                        .bg(if ready { c.accent } else { c.palette.wash })
                        .text_color(if ready {
                            gpui::hsla(0.0, 0.0, 0.08, 1.0)
                        } else {
                            c.muted
                        })
                        .when(ready, |el| el.cursor_pointer())
                        .on_click(cx.listener(|this: &mut EchoApp, _event, _window, cx| {
                            this.run(cx, echo_core::intent::submit_setup_credentials);
                        }))
                        .child(tr(&app.state, keys::desktop::setup::SAVE)),
                ),
        )
}
