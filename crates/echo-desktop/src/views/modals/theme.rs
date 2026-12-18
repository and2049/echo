use super::*;

/// The picker's rows for one appearance, in the order it lists them: its themes, each with
/// its sibling in the other. `EchoApp::theme_modal_index` indexes into this, so keyboard
/// selection and rendering must both go through here or the two drift.
pub fn theme_rows(
    state: &echo_core::app::AppState,
    scheme: echo_core::config::Scheme,
) -> Vec<echo_core::theme::ThemeRow> {
    echo_core::theme::themes_for(&state.ui.themes, scheme)
}

/// The theme picker.
///
/// A theme is chosen per appearance. The header sets the mode (auto / dark / light); the
/// list holds the themes of one appearance, so a pinned mode shows just its own and `Auto`
/// adds a tab for each. A dark/light pair is one row naming both, the listed one first in
/// weight; a theme with no sibling is only in its own appearance's list.
pub fn theme_modal(app: &mut EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    use echo_core::config::ThemeMode;

    let colors = app.colors();

    let config = &app.state.ui.library_config;
    let mode = config.theme_mode.unwrap_or(ThemeMode::Auto);
    let tab = app.theme_modal_tab;
    let rows = theme_rows(&app.state, tab);
    let chosen = echo_core::theme::selected_name(config, &app.state.ui.themes, tab);
    let selected = app.theme_modal_index;

    let swatches = theme_swatches(app, &rows, colors.surface);
    let mode_control = theme_mode_control(app, mode, cx);
    let tabs = theme_scheme_tabs(app, mode, tab, cx);

    modal_backdrop("theme-backdrop", true, cx, |this| {
        this.theme_modal_open = false
    })
    .occlude()
    .child(
        modal_panel("theme-panel", 340.0, colors)
            .max_h(px(480.0))
            .p_3()
            .gap_2()
            .overflow_hidden()
            .on_click(cx.listener(|_this, _event, _window, cx| cx.stop_propagation()))
            .child(
                div()
                    .flex_none()
                    .px_1()
                    .pb_3()
                    .border_b_1()
                    .border_color(colors.palette.menu_border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors.fg)
                            .child(tr(&app.state, keys::desktop::THEME)),
                    )
                    .child(mode_control),
            )
            .when_some(tabs, |el, tabs| el.child(tabs))
            .child(if rows.is_empty() {
                div()
                    .py_4()
                    .text_sm()
                    .text_color(colors.muted)
                    .child(tr(&app.state, keys::desktop::NO_THEMES))
                    .into_any_element()
            } else {
                div()
                    .id("theme-list")
                    .flex()
                    .flex_col()
                    // Sized by its rows, shrinking (and scrolling) once the panel is full.
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&app.theme_modal_scroll)
                    .children(rows.into_iter().zip(swatches).enumerate().map(
                        |(ix, (row, swatch))| {
                            theme_list_row(ix, row, swatch, colors, &chosen, selected, cx)
                        },
                    ))
                    .into_any_element()
            }),
    )
}

/// Background, accent and second accent of each listed theme. Choosing does not preview,
/// and under `Auto` one of the two lists is never on screen, so this is how they compare.
fn theme_swatches(
    app: &EchoApp,
    rows: &[echo_core::theme::ThemeRow],
    surface: Hsla,
) -> Vec<[Hsla; 3]> {
    rows.iter()
        .map(|row| {
            let resolved = app
                .state
                .ui
                .themes
                .get(&row.name)
                .map(echo_core::theme::ResolvedTheme::from_theme);
            match resolved {
                Some(t) => [
                    t.background.gpui(crate::theme::WINDOW_BG()),
                    t.primary.gpui(WINDOW_FG()),
                    t.secondary.gpui(WINDOW_FG()),
                ],
                None => [surface; 3],
            }
        })
        .collect()
}

pub(crate) fn theme_mode_key(mode: echo_core::config::ThemeMode) -> Key {
    use echo_core::config::ThemeMode;
    match mode {
        ThemeMode::Auto => keys::desktop::theme_mode::AUTO,
        ThemeMode::Dark => keys::desktop::theme_mode::DARK,
        ThemeMode::Light => keys::desktop::theme_mode::LIGHT,
    }
}

/// One joined bar, the same control as the Mode row in Settings.
fn theme_mode_control(
    app: &EchoApp,
    mode: echo_core::config::ThemeMode,
    cx: &mut Context<EchoApp>,
) -> Div {
    use echo_core::config::ThemeMode;
    let mode_label = |mode: ThemeMode| tr(&app.state, theme_mode_key(mode));

    let segments = ThemeMode::ALL.into_iter().map(|option| {
        let id = format!("theme-mode-{}", option.name()).into();
        let click =
            move |this: &mut EchoApp, cx: &mut Context<EchoApp>| this.set_theme_mode(option, cx);
        (id, mode_label(option), option == mode, click)
    });
    segmented_control(app.colors(), segments, cx)
}

/// Under `Auto` only: one tab per appearance, the listed one underlined.
fn theme_scheme_tabs(
    app: &EchoApp,
    mode: echo_core::config::ThemeMode,
    tab: echo_core::config::Scheme,
    cx: &mut Context<EchoApp>,
) -> Option<Div> {
    use echo_core::config::{Scheme, ThemeMode};
    let c = app.colors();
    let scheme_label = |scheme: Scheme| {
        tr(
            &app.state,
            match scheme {
                Scheme::Dark => keys::desktop::theme_mode::DARK,
                Scheme::Light => keys::desktop::theme_mode::LIGHT,
            },
        )
    };

    (mode == ThemeMode::Auto).then(|| {
        div()
            .flex_none()
            .flex()
            .flex_row()
            .gap_4()
            .px_2()
            .pt_1()
            .children([Scheme::Dark, Scheme::Light].into_iter().map(|scheme| {
                let active = scheme == tab;
                div()
                    .id(SharedString::from(format!("theme-tab-{}", scheme.name())))
                    .pb_1()
                    .border_b_2()
                    .border_color(if active {
                        c.accent
                    } else {
                        gpui::transparent_black()
                    })
                    .text_sm()
                    .text_color(if active { c.fg } else { c.muted })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this: &mut EchoApp, _event, _window, cx| {
                        this.show_theme_list(scheme, cx);
                    }))
                    .child(scheme_label(scheme))
            }))
    })
}

fn theme_list_row(
    ix: usize,
    row: echo_core::theme::ThemeRow,
    swatch: [Hsla; 3],
    colors: Colors,
    chosen: &str,
    selected: usize,
    cx: &mut Context<EchoApp>,
) -> Stateful<Div> {
    let is_chosen = row.name == chosen;
    let is_selected = ix == selected;
    let clicked = row.name.clone();
    div()
        .id(ix)
        .px_2()
        .h(px(30.0))
        .flex_none()
        .rounded_md()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .text_sm()
        .when(is_selected, |el| el.bg(colors.palette.menu_selected))
        .when(!is_selected, |el| {
            el.hover(move |style| style.bg(colors.palette.menu_hover))
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this: &mut EchoApp, _event, _window, cx| {
            echo_core::intent::apply_theme(&mut this.state, &clicked);
            this.theme_modal_open = false;
            cx.notify();
        }))
        .child(
            // The theme's background, accent and second accent
            // as one joined chip.
            div()
                .flex_none()
                .flex()
                .flex_row()
                .rounded_sm()
                .border_1()
                .border_color(colors.palette.menu_border)
                .overflow_hidden()
                .children(
                    swatch
                        .into_iter()
                        .map(|color| div().w(px(12.0)).h(px(14.0)).bg(color)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .gap_1()
                .child(
                    div()
                        .text_color(if is_chosen { colors.accent } else { colors.fg })
                        .child(SharedString::from(row.name)),
                )
                .when_some(row.sibling, |el, sibling| {
                    el.child(
                        div()
                            .text_color(colors.muted)
                            .child(SharedString::from(format!("/ {sibling}"))),
                    )
                }),
        )
        .when(is_chosen, |el| {
            el.child(div().flex_none().text_color(colors.accent).child("✓"))
        })
}
