use super::*;

/// Drag payload for a sidebar playlist or folder row. `id` is the row's key: a playlist id, or
/// a folder key.
pub(crate) struct DraggedPlaylist {
    pub id: String,
    pub name: SharedString,
}

/// Drag payload for track rows: the whole selection when the dragged row is part of it, else
/// that one row. `source_context` names the tracklist the rows came from, so a drop back into
/// the same list reorders instead of copying. `name`, `artist` and `cover` feed the preview
/// chip: the dragged row's cover with the track's title and artist, or the song count.
pub(crate) struct DraggedTracks {
    pub tracks: std::sync::Arc<[echo_core::models::Track]>,
    pub from_row: usize,
    pub source_context: Option<String>,
    pub name: SharedString,
    pub artist: SharedString,
    pub cover: Option<std::sync::Arc<gpui::RenderImage>>,
}

/// The payload for dragging one `track` from outside any track list (the playback bar, an
/// artist's Popular rows).
pub(crate) fn single_drag_payload(
    track: &echo_core::models::Track,
    cover: Option<std::sync::Arc<gpui::RenderImage>>,
) -> DraggedTracks {
    one_track(track.clone(), cover)
}

fn one_track(
    track: echo_core::models::Track,
    cover: Option<std::sync::Arc<gpui::RenderImage>>,
) -> DraggedTracks {
    DraggedTracks {
        name: SharedString::from(track.name.clone()),
        artist: SharedString::from(track.artist.clone()),
        tracks: std::sync::Arc::new([track]),
        from_row: 0,
        source_context: None,
        cover,
    }
}

/// The drag payloads for one batch of rows of `view`. gpui wants every row's payload up front,
/// on every render, so the selection is read once for the batch and a multi-row selection's
/// tracks are cloned once, for the first of its rows on screen, and shared by the rest.
pub(super) struct RowDrags {
    selection: Vec<usize>,
    selected: std::cell::OnceCell<(std::sync::Arc<[echo_core::models::Track]>, SharedString)>,
    source_context: Option<String>,
}

impl RowDrags {
    pub(super) fn new(state: &echo_core::app::AppState, view: ActiveView) -> Self {
        let selection = if state.ui.active_view == view {
            echo_core::intent::selected_rows(state)
        } else {
            Vec::new()
        };
        let source_context = (view == ActiveView::TrackList)
            .then(|| {
                state
                    .data
                    .active_tracklist_context
                    .as_ref()
                    .map(|c| c.id.clone())
            })
            .flatten();
        Self {
            selection: if selection.len() > 1 {
                selection
            } else {
                Vec::new()
            },
            selected: std::cell::OnceCell::new(),
            source_context,
        }
    }

    /// The payload for dragging row `ix`, showing `track`: every selected track in display
    /// order when the row is one of several selected, otherwise just `track`.
    pub(super) fn payload(
        &self,
        this: &mut EchoApp,
        ix: usize,
        track: echo_core::models::Track,
    ) -> DraggedTracks {
        let cover = thumb_image(this, track.image_url.as_deref(), DRAG_COVER_EDGE);
        self.payload_with(&this.state, ix, track, cover)
    }

    fn payload_with(
        &self,
        state: &echo_core::app::AppState,
        ix: usize,
        track: echo_core::models::Track,
        cover: Option<std::sync::Arc<gpui::RenderImage>>,
    ) -> DraggedTracks {
        let mut payload = if self.selection.contains(&ix) {
            let (tracks, name) = self
                .selected
                .get_or_init(|| {
                    let tracks: std::sync::Arc<[_]> =
                        echo_core::intent::selected_tracks(state).into();
                    let name = tr(state, "desktop.drag_songs")
                        .replace("{}", &tracks.len().to_string())
                        .into();
                    (tracks, name)
                })
                .clone();
            DraggedTracks {
                tracks,
                from_row: 0,
                source_context: None,
                name,
                artist: SharedString::default(),
                cover,
            }
        } else {
            one_track(track, cover)
        };
        payload.from_row = ix;
        payload.source_context = self.source_context.clone();
        payload
    }
}

pub(super) const DRAG_COVER_EDGE: f32 = 32.0;

const DRAG_CHIP_MAX_WIDTH: f32 = 320.0;

/// The chip that follows the cursor while something is dragged: a name, or for tracks the
/// cover with title and artist like a shortened track row.
pub(crate) struct DragPreview {
    name: SharedString,
    artist: SharedString,
    cover: Option<std::sync::Arc<gpui::RenderImage>>,
    colors: Colors,
}

impl DragPreview {
    pub(super) fn label(name: SharedString, colors: Colors) -> Self {
        Self {
            name,
            artist: SharedString::default(),
            cover: None,
            colors,
        }
    }
}

/// The preview entity for a track drag, for `on_drag`.
pub(crate) fn track_drag_preview(
    drag: &DraggedTracks,
    colors: Colors,
    cx: &mut App,
) -> Entity<DragPreview> {
    let preview = DragPreview {
        name: drag.name.clone(),
        artist: drag.artist.clone(),
        cover: drag.cover.clone(),
        colors,
    };
    cx.new(|_| preview)
}

impl gpui::Render for DragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors;
        let line = |text: SharedString| div().truncate().child(text);
        div()
            .max_w(px(DRAG_CHIP_MAX_WIDTH))
            .px_2()
            .py_1()
            .rounded_md()
            .bg(colors.surface)
            .border_1()
            .border_color(colors.palette.menu_border)
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .when_some(self.cover.clone(), |el, image| {
                el.child(cover_image(image, DRAG_COVER_EDGE, 4.0))
            })
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(line(self.name.clone()).text_sm().text_color(colors.fg))
                    .when(!self.artist.is_empty(), |el| {
                        el.child(line(self.artist.clone()).text_xs().text_color(colors.muted))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::app::AppState;
    use echo_core::models::Track;

    fn state_with_tracks(n: usize) -> AppState {
        let mut state = AppState::new();
        state.ui.active_view = ActiveView::TrackList;
        state.data.tracks = (0..n)
            .map(|i| Track {
                id: format!("t{i}"),
                name: format!("name {i}"),
                ..Track::default()
            })
            .collect();
        state
    }

    fn drag(drags: &RowDrags, state: &AppState, ix: usize) -> DraggedTracks {
        drags.payload_with(state, ix, state.data.tracks[ix].clone(), None)
    }

    #[test]
    fn an_unselected_or_lone_row_drags_itself() {
        let mut state = state_with_tracks(4);
        state.ui.selected_track_index = 1;
        let drags = RowDrags::new(&state, ActiveView::TrackList);
        for ix in [1, 2] {
            let payload = drag(&drags, &state, ix);
            assert_eq!(payload.tracks.len(), 1);
            assert_eq!(payload.tracks[0].id, format!("t{ix}"));
            assert_eq!(
                (payload.from_row, payload.name.as_ref()),
                (ix, &*format!("name {ix}"))
            );
        }
    }

    #[test]
    fn a_picked_row_drags_the_whole_selection_shared_by_every_picked_row() {
        let mut state = state_with_tracks(5);
        state.ui.picked_rows = [0, 2, 3].into();
        let drags = RowDrags::new(&state, ActiveView::TrackList);
        let (first, second) = (drag(&drags, &state, 0), drag(&drags, &state, 3));
        let ids: Vec<_> = first.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["t0", "t2", "t3"]);
        assert!(std::sync::Arc::ptr_eq(&first.tracks, &second.tracks));
        assert_eq!((first.from_row, second.from_row), (0, 3));
        assert!(first.artist.is_empty());
        assert_eq!(drag(&drags, &state, 1).tracks.len(), 1);
    }

    #[test]
    fn rows_of_a_view_without_focus_ignore_its_selection() {
        let mut state = state_with_tracks(3);
        state.ui.picked_rows = [0, 1].into();
        state.ui.active_view = ActiveView::Queue;
        let drags = RowDrags::new(&state, ActiveView::TrackList);
        assert_eq!(drag(&drags, &state, 0).tracks.len(), 1);
    }
}
