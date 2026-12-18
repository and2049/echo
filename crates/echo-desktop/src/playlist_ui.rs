use crate::EchoApp;
use crate::text_field::{InputFilter, TextField, TextFieldEvent};
use echo_core::i18n::keys;
use echo_core::intent::{self, PlaylistEditFocus, PlaylistPageAction};
use gpui::{AppContext, ClipboardItem, Context, Entity, SharedString, Subscription, Window};

/// The playlist dialogs' text fields. They mirror the core's `playlist_edit` draft and
/// `playlist_add_filter`, which open, close and clear from many places, so the root view
/// reconciles them with the state once per frame in [`EchoApp::sync_playlist_fields`].
pub(crate) struct PlaylistFields {
    pub(crate) name: Entity<TextField>,
    pub(crate) description: Entity<TextField>,
    /// The add-to-playlist filter, shared by the modal picker and the track menu's flyout,
    /// which are never open together.
    pub(crate) filter: Entity<TextField>,
    /// Which field held the keyboard at the last frame.
    input: PlaylistInput,
    _changed: [Subscription; 3],
}

/// The playlist field that should hold the keyboard, if a playlist dialog is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PlaylistInput {
    Closed,
    Name,
    Description,
    Filter,
}

impl PlaylistFields {
    pub(crate) fn new(cx: &mut Context<EchoApp>) -> Self {
        let name = cx.new(|cx| TextField::new(cx.focus_handle(), InputFilter::NewlinesToSpaces));
        let description =
            cx.new(|cx| TextField::new(cx.focus_handle(), InputFilter::NewlinesToSpaces));
        let filter = cx.new(|cx| TextField::new(cx.focus_handle(), InputFilter::NewlinesToSpaces));
        let changed = [
            cx.subscribe(&name, |this, field, _, cx| {
                this.edit_draft(PlaylistEditFocus::Name, field, cx)
            }),
            cx.subscribe(&description, |this, field, _, cx| {
                this.edit_draft(PlaylistEditFocus::Description, field, cx)
            }),
            cx.subscribe(&filter, EchoApp::on_playlist_filter_event),
        ];
        Self {
            name,
            description,
            filter,
            input: PlaylistInput::Closed,
            _changed: changed,
        }
    }

    fn field(&self, input: PlaylistInput) -> Option<&Entity<TextField>> {
        match input {
            PlaylistInput::Closed => None,
            PlaylistInput::Name => Some(&self.name),
            PlaylistInput::Description => Some(&self.description),
            PlaylistInput::Filter => Some(&self.filter),
        }
    }
}

impl EchoApp {
    fn playlist_input(&self) -> PlaylistInput {
        match &self.state.ui.playlist_edit {
            Some(draft) if draft.focus == PlaylistEditFocus::Name => PlaylistInput::Name,
            Some(_) => PlaylistInput::Description,
            None if self.state.ui.playlist_add_modal_open || self.submenu_open() => {
                PlaylistInput::Filter
            }
            None => PlaylistInput::Closed,
        }
    }

    /// Shows the core's text in the playlist fields and keeps the keyboard on the one an open
    /// dialog edits; when the dialog closes, the keyboard goes back to the list, unless
    /// something else took it meanwhile.
    pub(crate) fn sync_playlist_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.playlist_input();
        let fields = &self.playlist_fields;
        let Some(focused) = fields.field(input) else {
            if fields
                .field(fields.input)
                .is_some_and(|field| field.read(cx).is_focused(window))
            {
                window.focus(&self.focus_handle, cx);
            }
            self.playlist_fields.input = input;
            return;
        };
        let handle = focused.read(cx).focus_handle();
        if !handle.is_focused(window) {
            window.focus(&handle, cx);
        }

        let colors = crate::views::text_field_colors(&self.colors());
        if let Some(draft) = &self.state.ui.playlist_edit {
            for (field, text) in [
                (&fields.name, &draft.name),
                (&fields.description, &draft.description),
            ] {
                field.update(cx, |field, _| {
                    field.show_text(text);
                    field.configure(SharedString::default(), colors);
                });
            }
        } else {
            let placeholder = crate::views::tr(&self.state, keys::desktop::FILTER_PLAYLISTS);
            fields.filter.update(cx, |field, _| {
                field.show_text(&self.state.ui.playlist_add_filter);
                field.configure(placeholder, colors);
            });
        }
        self.playlist_fields.input = input;
    }

    fn edit_draft(
        &mut self,
        focus: PlaylistEditFocus,
        field: Entity<TextField>,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.state.ui.playlist_edit.as_mut() {
            let text = field.read(cx).text().to_string();
            match focus {
                PlaylistEditFocus::Name => draft.name = text,
                PlaylistEditFocus::Description => draft.description = text,
            }
            cx.notify();
        }
    }

    /// Every filter edit starts the choices over from the top.
    fn on_playlist_filter_event(
        &mut self,
        field: Entity<TextField>,
        _: &TextFieldEvent,
        cx: &mut Context<Self>,
    ) {
        self.state.ui.playlist_add_filter = field.read(cx).text().to_string();
        self.state.ui.selected_playlist_modal_index = 0;
        if let Some(menu) = self.track_menu.as_mut() {
            menu.submenu = Some(0);
        }
        self.playlist_modal_scroll.scroll_to_item(0);
        self.submenu_scroll.scroll_to_item(0);
        cx.notify();
    }

    pub(crate) fn save_playlist_edit(&mut self, cx: &mut Context<Self>) {
        self.run(cx, intent::submit_playlist_edit);
    }

    pub(crate) fn run_page_action(&mut self, action: PlaylistPageAction, cx: &mut Context<Self>) {
        self.page_menu = None;
        if action != PlaylistPageAction::CopyLink {
            return self.run(cx, |state| intent::run_playlist_page_action(state, action));
        }
        if let Some(link) = intent::page_context_link(&self.state) {
            cx.write_to_clipboard(ClipboardItem::new_string(link));
            self.state
                .set_status(self.state.t(keys::desktop::LINK_COPIED), 3);
        }
        cx.notify();
    }

    /// Enter, Tab and Escape in the edit-details dialog: Enter saves from the name field, Tab
    /// moves between the two fields (a local playlist has only a name), Escape cancels.
    pub(crate) fn handle_playlist_edit_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fields = &self.playlist_fields;
        if fields.name.read(cx).is_composing() || fields.description.read(cx).is_composing() {
            return;
        }
        let Some(draft) = self.state.ui.playlist_edit.as_mut() else {
            return;
        };
        match event.keystroke.key.as_str() {
            "enter" => {
                if draft.focus == PlaylistEditFocus::Name {
                    self.save_playlist_edit(cx);
                }
            }
            "tab" => {
                if !draft.id.starts_with("local-playlist:") {
                    draft.focus = match draft.focus {
                        PlaylistEditFocus::Name => PlaylistEditFocus::Description,
                        PlaylistEditFocus::Description => PlaylistEditFocus::Name,
                    };
                }
            }
            "escape" => self.dismiss(cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Keys the add-to-playlist filter leaves to its list: up and down move the selection,
    /// Enter adds to the selected playlist, Escape closes the picker or the flyout.
    pub(crate) fn handle_playlist_filter_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.playlist_fields.filter.read(cx).is_composing() {
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" => self.activate_selection(cx),
            "up" => self.move_selection(-1, cx),
            "down" => self.move_selection(1, cx),
            "escape" => self.dismiss(cx),
            "tab" => {}
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
