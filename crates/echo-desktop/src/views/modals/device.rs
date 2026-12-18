use super::*;

/// The Spotify Connect device picker, painted over everything else.
pub fn device_modal(app: &mut EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let c = app.colors();
    let selected = app.state.ui.selected_device_index;

    let devices = app.state.data.devices.clone();

    modal_backdrop("device-backdrop", true, cx, |this| {
        this.state.ui.device_modal_open = false
    })
    .occlude()
    .child(
        modal_panel("device-panel", 400.0, c)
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
                    .child(tr(&app.state, keys::desktop::DEVICES_TITLE)),
            )
            .child(if devices.is_empty() {
                div()
                    .py_4()
                    .text_sm()
                    .text_color(c.muted)
                    .child(tr(&app.state, keys::desktop::DEVICES_NONE))
                    .into_any_element()
            } else {
                div()
                    .id("device-list")
                    .flex()
                    .flex_col()
                    .max_h(px(340.0))
                    .overflow_y_scroll()
                    .track_scroll(&app.device_modal_scroll)
                    .children(devices.into_iter().enumerate().map(|(ix, device)| {
                        let name_color = if device.is_active { c.accent } else { c.fg };
                        menu_item(ix, ix == selected, c)
                            .py_2()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(
                                move |this: &mut EchoApp, _event, _window, cx| {
                                    this.run(cx, |state| {
                                        echo_core::intent::transfer_to_device(state, ix)
                                    });
                                },
                            ))
                            .child(fill_text(name_color, device.name.clone()))
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(c.muted)
                                    .child(SharedString::from(device.device_type.clone())),
                            )
                            .when(device.is_active, |el| {
                                el.child(div().flex_none().text_color(c.accent).child("●"))
                            })
                    }))
                    .into_any_element()
            }),
    )
}
