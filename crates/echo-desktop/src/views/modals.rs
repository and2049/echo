use super::*;

mod device;
mod help;
mod playlist_add;
mod prompt;
mod settings;
mod theme;

pub use device::*;
pub use help::*;
pub use playlist_add::*;
pub use prompt::*;
pub use settings::*;
pub use theme::*;

/// The layer a modal sits on, centring its panel over the whole window and dimming what is
/// behind when `dim`. A click on it lands outside the panel and runs `dismiss`.
pub(super) fn modal_backdrop(
    id: &'static str,
    dim: bool,
    cx: &Context<EchoApp>,
    dismiss: impl Fn(&mut EchoApp) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .when(dim, |el| el.bg(gpui::hsla(0.0, 0.0, 0.0, 0.55)))
        .flex()
        .items_center()
        .justify_center()
        .on_click(cx.listener(move |this: &mut EchoApp, _, _, cx| {
            dismiss(this);
            cx.notify();
        }))
}

/// A modal's bordered panel, `width` wide, its children stacked.
pub(super) fn modal_panel(id: &'static str, width: f32, colors: Colors) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(width))
        .rounded_lg()
        .border_1()
        .border_color(colors.palette.menu_border)
        .bg(colors.surface)
        .flex()
        .flex_col()
}

/// Options joined into one bordered bar, the active one washed: `(id, label, active, click)`.
pub(super) fn segmented_control<F: Fn(&mut EchoApp, &mut Context<EchoApp>) + 'static>(
    c: Colors,
    segments: impl IntoIterator<Item = (SharedString, SharedString, bool, F)>,
    cx: &mut Context<EchoApp>,
) -> Div {
    div()
        .flex_none()
        .h(px(24.0))
        .flex()
        .flex_row()
        .rounded_md()
        .border_1()
        .border_color(c.palette.menu_border)
        .overflow_hidden()
        .children(
            segments
                .into_iter()
                .enumerate()
                .map(|(ix, (id, label, active, click))| {
                    div()
                        .id(id)
                        .h_full()
                        .px_3()
                        .flex()
                        .items_center()
                        .text_xs()
                        .text_color(if active { c.fg } else { c.muted })
                        .when(ix > 0, |el| {
                            el.border_l_1().border_color(c.palette.menu_border)
                        })
                        .when(active, |el| el.bg(c.palette.menu_selected))
                        .when(!active, |el| {
                            el.cursor_pointer()
                                .hover(move |style| style.bg(c.palette.menu_hover))
                        })
                        .on_click(cx.listener(move |this: &mut EchoApp, _event, _window, cx| {
                            click(this, cx)
                        }))
                        .child(label)
                }),
        )
}
