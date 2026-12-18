use super::*;

/// Keyboard shortcuts, grouped, for the help overlay, as `(section key, [(keys, description
/// key)])` — resolved through [`tr`] at render so `:lang` applies.
///
/// Kept next to the `KeyBinding::new` block in `main()` conceptually — when you add a binding
/// there, add it here too. Commands are not listed: those come from
/// `echo_core::commands::COMMANDS` so they cannot go stale.
pub const KEY_HELP: &[(Key, &[(&str, Key)])] = &[
    (
        keys::desktop::help::NAV,
        &[
            ("j / k / ↓ / ↑", keys::desktop::help::MOVE),
            (
                if cfg!(target_os = "macos") {
                    "ctrl-shift-h"
                } else {
                    "ctrl-h"
                },
                keys::desktop::HOME,
            ),
            ("gg / G / home / end", keys::desktop::help::FIRST_LAST),
            ("ctrl-b / ctrl-f / pgup / pgdn", keys::desktop::help::PAGE),
            ("ctrl-u / ctrl-d", keys::desktop::help::HALF_PAGE),
            ("enter / z", keys::desktop::help::OPEN),
            ("h / esc", keys::desktop::help::BACK),
            ("alt-← / alt-→", keys::desktop::help::HISTORY),
            ("← / →", keys::desktop::help::PANE_FOCUS),
            ("backspace", keys::desktop::help::TO_SIDEBAR),
            ("ctrl-\\", keys::desktop::help::TOGGLE_SIDEBAR),
            ("tab", keys::desktop::help::TABS),
            ("gc", keys::desktop::help::JUMP_PLAYING),
            ("1-9", keys::desktop::help::COUNT),
            ("y", keys::desktop::help::CONFIRM),
        ],
    ),
    (
        keys::desktop::help::PLAYBACK,
        &[
            ("space", keys::desktop::help::PLAY_PAUSE),
            ("[ / ] / ctrl-← / ctrl-→", keys::desktop::help::PREV_NEXT),
            (", / . / shift-← / shift-→", keys::desktop::help::SEEK),
            ("0", keys::desktop::help::SEEK_START),
            ("- / =", keys::desktop::help::VOLUME),
            ("shift-M", keys::desktop::help::MUTE),
            ("s / r", keys::desktop::help::SHUFFLE_REPEAT),
            ("shift-D", keys::desktop::help::DEVICES),
            ("shift-L", keys::desktop::help::LYRICS),
            ("ctrl-shift-L", keys::desktop::help::LYRICS_BAR),
            ("shift-F", keys::desktop::help::IMMERSIVE),
        ],
    ),
    (
        keys::desktop::help::LIBRARY,
        &[
            ("l", keys::desktop::help::LIKE),
            ("a", keys::desktop::help::ADD_PLAYLIST),
            ("shift-A", keys::desktop::help::TRACK_ACTIONS),
            ("q / shift-Q", keys::desktop::help::QUEUE),
            ("shift-J / shift-K", keys::desktop::help::MOVE_TRACK),
            ("dd", keys::desktop::help::DELETE),
            ("v", keys::desktop::help::SELECT_RANGE),
            ("m", keys::desktop::help::PIN),
            ("c / e", keys::desktop::help::NEW_RENAME),
            ("shift-R", keys::desktop::help::REFRESH),
        ],
    ),
    (
        keys::desktop::help::FINDING,
        &[
            ("ctrl-k", keys::desktop::help::SEARCH),
            ("/", keys::desktop::help::FILTER),
            ("n / shift-N", keys::desktop::help::NEXT_MATCH),
            (":", keys::desktop::help::COMMAND_BAR),
            ("f", keys::desktop::help::SEARCH_COMMAND),
            ("t", keys::desktop::help::THEMES),
            ("ctrl-,", keys::desktop::help::SETTINGS),
            ("?", keys::desktop::help::THIS_HELP),
            ("ctrl-q", keys::desktop::help::QUIT),
        ],
    ),
];

/// The help overlay: every keybinding, plus every `:` command straight from the registry.
pub fn help_modal(app: &mut EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let c = app.colors();

    let entry = |keys: &'static str, what: SharedString| {
        div()
            .flex()
            .flex_row()
            .items_baseline()
            .gap_2()
            .py_0p5()
            .child(
                div()
                    .flex_none()
                    .w(px(112.0))
                    .text_xs()
                    .text_color(c.accent)
                    .child(keys),
            )
            .child(div().text_xs().text_color(c.muted).child(what))
    };

    let state = &app.state;
    let section = move |title_key: Key, rows: &'static [(&'static str, Key)]| {
        div()
            .flex()
            .flex_col()
            .pb_2()
            .child(
                div()
                    .pb_1()
                    .text_xs()
                    .text_color(c.fg)
                    .child(tr(state, title_key)),
            )
            .children(
                rows.iter()
                    .map(|(keys, what_key)| entry(keys, tr(state, *what_key))),
            )
    };

    modal_backdrop("help-backdrop", true, cx, |this| this.help_open = false)
        .occlude()
        .child(
            modal_panel("help-panel", 700.0, c)
                .max_h(px(600.0))
                .p_4()
                .overflow_hidden()
                .on_click(cx.listener(|_this, _event, _window, cx| cx.stop_propagation()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .pb_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(c.fg)
                                .child(tr(&app.state, keys::desktop::help::TITLE)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(c.muted)
                                .child(tr(&app.state, keys::desktop::help::ESC_CLOSE)),
                        ),
                )
                .child(
                    div()
                        .id("help-body")
                        .flex()
                        .flex_row()
                        .gap_6()
                        .max_h(px(510.0))
                        .overflow_y_scroll()
                        .track_scroll(&app.help_scroll)
                        .child(
                            div().flex().flex_col().w(px(320.0)).flex_none().children(
                                KEY_HELP.iter().map(|(title, rows)| section(*title, rows)),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_grow(1.0)
                                .child(
                                    div()
                                        .pb_1()
                                        .text_xs()
                                        .text_color(c.fg)
                                        .child(tr(&app.state, keys::desktop::help::COMMANDS)),
                                )
                                .children(echo_core::commands::COMMANDS.iter().map(
                                    |(usage, description)| {
                                        div()
                                            .flex()
                                            .flex_col()
                                            .py_0p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(c.accent)
                                                    .child(SharedString::from(format!(":{usage}"))),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(c.muted)
                                                    .child(tr(&app.state, *description)),
                                            )
                                    },
                                )),
                        ),
                ),
        )
}
