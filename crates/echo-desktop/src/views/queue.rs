use super::*;

/// A queue row cloned out of the state: its row index and either a header or `(track index, track)`.
type OwnedQueueRow = (usize, Result<(usize, echo_core::models::Track), String>);

pub(super) fn queue_list(app: &mut EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let Colors { fg, muted, .. } = app.colors();

    let count = app.state.data.queue.len();
    let row_count = app.state.queue_rows().len();
    let recent = app.state.ui.queue_tab == QueueTab::Recent;
    let subtitle = if recent {
        tr(&app.state, "desktop.recently_played").to_string()
    } else {
        tr(&app.state, "desktop.queue_upcoming").replace("{}", &count.to_string())
    };

    div()
        .flex_grow(1.0)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .flex_none()
                .px_4()
                .py_3()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_lg()
                        .text_color(fg)
                        .child(tr(&app.state, "ui.queue")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(SharedString::from(subtitle)),
                )
                .child(queue_tab_strip(app, cx)),
        )
        .child(if recent {
            recent_list(app, cx).into_any_element()
        } else if count == 0 {
            centered_note(muted, tr(&app.state, "desktop.queue_empty"))
        } else {
            uniform_list(
                "queue-rows",
                row_count,
                cx.processor(
                    move |this: &mut EchoApp, range: std::ops::Range<usize>, _window, cx| {
                        let Colors { fg, muted, .. } = this.colors();
                        let selected = this.state.ui.selected_queue_index;
                        let visual = visual_range_in(&this.state, ActiveView::Queue);
                        let picked = picked_in(&this.state, ActiveView::Queue);
                        let has_manual = !this.state.data.manual_queue.is_empty();
                        let drags = RowDrags::new(&this.state, ActiveView::Queue);
                        // Cloned out first: the rows borrow the state the drag payload below mutates.
                        let rows: Vec<OwnedQueueRow> = {
                            let rows = this.state.queue_rows();
                            range
                                .map(|row_ix| {
                                    let row = match &rows[row_ix] {
                                        QueueRow::Header(text) => Err(text.clone()),
                                        QueueRow::Track(ix, track) => Ok((*ix, (*track).clone())),
                                    };
                                    (row_ix, row)
                                })
                                .collect()
                        };

                        rows.into_iter()
                            .map(|(row_ix, row)| match row {
                                Err(text) => queue_header(
                                    text,
                                    (row_ix == 0 && has_manual)
                                        .then(|| tr(&this.state, "actions.clear_queue")),
                                    COMPACT_PILL,
                                    fg,
                                    muted,
                                    cx,
                                ),
                                Ok((ix, track)) => {
                                    let marked = row_marked(ix, selected, visual, &picked);
                                    let duration =
                                        div().w(px(48.0)).child(format_time(track.duration_ms));
                                    queue_track_row(
                                        this, &drags, ix, track, marked, "queue", duration, cx,
                                    )
                                }
                            })
                            .collect()
                    },
                ),
            )
            .track_scroll(&app.queue_scroll)
            .flex_grow(1.0)
            .into_any_element()
        })
}

fn queue_tab_strip(app: &EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let c = app.colors();
    let active = app.state.ui.queue_tab;
    let tabs = [
        (
            QueueTab::Queue,
            "queue-tab-queue",
            tr(&app.state, "ui.queue"),
        ),
        (
            QueueTab::Recent,
            "queue-tab-recent",
            tr(&app.state, "desktop.recent"),
        ),
    ];
    div()
        .mt_2()
        .flex()
        .gap_2()
        .children(tabs.into_iter().map(|(tab, id, label)| {
            let is_active = tab == active;
            div()
                .id(id)
                .cursor_pointer()
                .px_3()
                .py_1()
                .rounded_md()
                .text_sm()
                .text_color(if is_active { c.fg } else { c.muted })
                .when(is_active, |el| el.bg(c.palette.row_selected))
                .when(!is_active, |el| {
                    el.hover(move |style| style.bg(c.palette.row_hover))
                })
                .child(label)
                .on_click(cx.listener(
                    move |this: &mut EchoApp, _: &gpui::ClickEvent, _window, cx| {
                        if this.state.ui.queue_tab != tab {
                            echo_core::intent::cycle_queue_tab(&mut this.state);
                        }
                        cx.notify();
                    },
                ))
        }))
}

fn recent_list(app: &mut EchoApp, cx: &mut Context<EchoApp>) -> impl IntoElement {
    let muted = app.colors().muted;
    let row_count = app.state.data.recent_plays.len();
    if row_count == 0 {
        return centered_note(muted, tr(&app.state, "desktop.recent_empty"));
    }
    uniform_list(
        "recent-rows",
        row_count,
        cx.processor(
            move |this: &mut EchoApp, range: std::ops::Range<usize>, _window, cx| {
                let selected = this.state.ui.selected_queue_index;
                let visual = visual_range_in(&this.state, ActiveView::Queue);
                let picked = picked_in(&this.state, ActiveView::Queue);
                let drags = RowDrags::new(&this.state, ActiveView::Queue);
                let now = std::time::SystemTime::now().into();
                // Cloned out first: the records borrow the state the drag payload below mutates.
                let rows: Vec<(usize, echo_core::models::Track, String)> = range
                    .filter_map(|ix| {
                        let record = this.state.data.recent_plays.get(ix)?;
                        let played = echo_core::context_details::format_added_at_with(
                            now,
                            &record.played_at,
                            &|key| tr(&this.state, key).to_string(),
                        );
                        Some((ix, record.track.clone(), played))
                    })
                    .collect();

                rows.into_iter()
                    .map(|(ix, track, played)| {
                        let marked = row_marked(ix, selected, visual, &picked);
                        let played_at = div().w(px(112.0)).text_xs().child(played);
                        queue_track_row(this, &drags, ix, track, marked, "recent", played_at, cx)
                    })
                    .collect()
            },
        ),
    )
    .track_scroll(&app.queue_scroll)
    .flex_grow(1.0)
    .into_any_element()
}

/// A track row of the queue or the Recent tab, ending in `trailing` (duration or play time).
/// `ix` is the track's index in its list, which is what selection, drag and play address.
#[allow(clippy::too_many_arguments)]
fn queue_track_row(
    this: &mut EchoApp,
    drags: &RowDrags,
    ix: usize,
    track: echo_core::models::Track,
    marked: bool,
    like_section: &'static str,
    trailing: Div,
    cx: &mut Context<EchoApp>,
) -> AnyElement {
    let c = this.colors();
    let selected = this.state.ui.selected_queue_index;
    let is_liked = this.state.data.liked_tracks.contains(&track.id);
    let (name, artist, id) = (track.name.clone(), track.artist.clone(), track.id.clone());
    let payload = drags.payload(this, ix, track);
    pill_row(
        ix,
        COMPACT_PILL,
        marked,
        c.palette.row_selected,
        c.palette.row_hover,
        |row| {
            row.gap_3()
                .on_drag(payload, move |drag, _offset, _window, cx| {
                    track_drag_preview(drag, c, cx)
                })
                .on_click(cx.listener(
                    move |this: &mut EchoApp, event: &gpui::ClickEvent, _window, cx| {
                        if event.modifiers().shift {
                            this.extend_selection_to(ix, cx);
                            return;
                        }
                        if is_pick_click(event) {
                            echo_core::intent::toggle_picked_row(&mut this.state, ix);
                            cx.notify();
                            return;
                        }
                        this.state.ui.selected_queue_index = ix;
                        this.run(cx, |state| {
                            (event.click_count() >= 2)
                                .then(|| echo_core::intent::play_queue_track_at(state, ix))
                                .flatten()
                        });
                    },
                ))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(
                        move |this: &mut EchoApp, event: &MouseDownEvent, _window, cx| {
                            this.state.ui.selected_queue_index = ix;
                            this.open_track_menu(None, event.position, cx);
                        },
                    ),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(32.0))
                        .text_color(c.muted)
                        .child(row_number(&this.state, ix, selected)),
                )
                .child(text_cell(2.0, c.fg, name))
                .child(text_cell(1.5, c.muted, artist))
                .child(liked_cell(like_section, ix, id, is_liked, c, cx))
                .child(trailing.flex_none().text_color(c.muted))
        },
    )
    .into_any_element()
}

/// A section label inside a queue list. `uniform_list` takes its row pitch from row 0, which is
/// always a header, so the header has to be as tall as the track rows of the list it sits in:
/// `metrics` is that list's. In rows taller than the compact ones the label drops to the bottom
/// edge, next to the tracks it names.
fn queue_header(
    text: String,
    clear_label: Option<SharedString>,
    metrics: PillMetrics,
    fg: Hsla,
    muted: Hsla,
    cx: &mut Context<EchoApp>,
) -> gpui::AnyElement {
    div()
        .w_full()
        .h(px(metrics.row_height))
        .px_4()
        .flex()
        .map(|el| {
            if metrics.row_height > COMPACT_PILL.row_height {
                el.items_end().pb_1()
            } else {
                el.items_center()
            }
        })
        .justify_between()
        .gap_2()
        .text_xs()
        .text_color(muted)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(SharedString::from(text)),
        )
        .when_some(clear_label, |el, label| {
            el.child(
                div()
                    .id("clear-queue")
                    .flex_none()
                    .max_w(relative(0.6))
                    .truncate()
                    .cursor_pointer()
                    .text_color(fg)
                    .hover(move |style| style.text_color(muted))
                    .child(label)
                    .on_click(cx.listener(
                        |this: &mut EchoApp, _: &gpui::ClickEvent, _window, cx| {
                            this.run(cx, echo_core::intent::clear_queue);
                        },
                    )),
            )
        })
        .into_any_element()
}

/// The queue panel: the playing track on top, then the same rows as the full queue view in a
/// narrower two-line layout. Double-click plays a row, right-click opens its track menu; the
/// keyboard-driven selection stays with the full view.
pub(super) fn queue_panel_body(
    app: &mut EchoApp,
    width: f32,
    cx: &mut Context<EchoApp>,
) -> AnyElement {
    let show_duration = panel_layout::show_queue_duration(width);
    let Colors {
        muted,
        accent,
        palette,
        ..
    } = app.colors();
    let now_playing = app.state.playback.playing_track_id.is_some().then(|| {
        let cover = app.playing_cover();
        let playback = &app.state.playback;
        (
            SharedString::from(playback.playing_track_title.clone()),
            SharedString::from(playback.playing_track_artist.clone()),
            cover,
        )
    });
    let row_count = app.state.queue_rows().len();
    let under_rule = now_playing.is_some();

    div()
        .flex_grow(1.0)
        .flex()
        .flex_col()
        .overflow_hidden()
        .when_some(now_playing, |el, (title, artist, cover)| {
            el.child(
                div()
                    .flex_none()
                    .px_4()
                    .pb_1()
                    .text_xs()
                    .text_color(muted)
                    .child(tr(&app.state, "desktop.now_playing")),
            )
            .child(
                div()
                    .flex_none()
                    .mx_2()
                    .px_2()
                    .h(px(TRACK_PILL.pill_height))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(match cover {
                        Some(image) => cover_image(image, 32.0, 4.0).into_any_element(),
                        None => cover_placeholder(32.0, 4.0, palette.wash, None).into_any_element(),
                    })
                    .child(
                        two_line(title, accent, artist, muted).flex_grow(1.0),
                    ),
            )
            .child(div().flex_none().h_1())
            .child(section_rule(palette.border))
        })
        .child(if row_count == 0 {
            centered_note(muted, tr(&app.state, "desktop.queue_empty"))
        } else {
            let list = uniform_list(
                "queue-panel-rows",
                row_count,
                cx.processor(move |this: &mut EchoApp, range: std::ops::Range<usize>, _window, cx| {
                    let Colors { fg, muted, palette, .. } = this.colors();
                    let has_manual = !this.state.data.manual_queue.is_empty();
                    // Cloned out first: the rows borrow the state the thumbnails below mutate.
                    let rows: Vec<(usize, Option<String>, Option<echo_core::models::Track>)> = {
                        let rows = this.state.queue_rows();
                        range
                            .map(|row_ix| match &rows[row_ix] {
                                QueueRow::Header(text) => (row_ix, Some(text.clone()), None),
                                QueueRow::Track(ix, track) => (*ix, None, Some((*track).clone())),
                            })
                            .collect()
                    };

                    rows.into_iter()
                        .map(|(ix, header, track)| {
                            if let Some(text) = header {
                                return queue_header(
                                    text,
                                    (ix == 0 && has_manual).then(|| tr(&this.state, "actions.clear_queue")),
                                    TRACK_PILL,
                                    fg,
                                    muted,
                                    cx,
                                );
                            }
                            let Some(track) = track else {
                                return div().into_any_element();
                            };
                            let thumb = thumb_element(this, track.image_url.as_deref(), 32.0, false);
                            let ctx = ActionMenuContext::from(&track);
                            pill_row(ix, TRACK_PILL, false, palette.row_selected, palette.row_hover, |row| {
                                row.gap_3()
                                    .on_click(cx.listener(move |this: &mut EchoApp, event: &gpui::ClickEvent, _window, cx| {
                                        this.run(cx, |state| (event.click_count() >= 2).then(|| echo_core::intent::play_queue_track_at(state, ix)).flatten());
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this: &mut EchoApp, event: &MouseDownEvent, _window, cx| {
                                            this.open_track_menu(Some(ctx.clone()), event.position, cx);
                                        }),
                                    )
                                    .child(thumb)
                                    .child(
                                        two_line(track.name.clone(), fg, track.artist.clone(), muted).flex_grow(1.0),
                                    )
                                    .when(show_duration, |row| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(SharedString::from(format_time(track.duration_ms))),
                                        )
                                    })
                            })
                            .into_any_element()
                        })
                        .collect()
                }),
            )
            .track_scroll(&app.queue_panel_scroll)
            .flex_grow(1.0)
            .when(under_rule, |list| list.mt(px(-QUEUE_PANEL_HEADER_LIFT)));
            // The list starts with a header as tall as a track row, its label at the bottom.
            // Lifted into a clipping frame, that label sits as far below the rule as the
            // playing track sits above it, and scrolled rows still never cross the rule.
            div()
                .flex_grow(1.0)
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(list)
                .into_any_element()
        })
        .into_any_element()
}

/// How much of the first queue header's empty top the panel hides under the rule.
const QUEUE_PANEL_HEADER_LIFT: f32 = 20.0;
