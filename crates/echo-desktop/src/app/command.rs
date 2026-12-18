use super::*;

impl EchoApp {
    /// Apply a sort from the picker by running the matching `:sort` command, so picker behavior
    /// cannot drift from the command.
    pub(crate) fn apply_sort(&mut self, arg: &str, cx: &mut Context<Self>) {
        self.sort_menu_open = false;
        self.run(cx, |state| {
            echo_core::commands::run(state, &format!("sort {arg}"))
        });
    }

    /// Consume the pending vim count, defaulting to a single step.
    pub(crate) fn take_count(&mut self) -> isize {
        self.pending_count.take().unwrap_or(1).max(1) as isize
    }

    pub(crate) fn open_command(
        &mut self,
        prefill: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        echo_core::commands::clear_suggestions(&mut self.state);
        self.state.ui.mode = AppMode::Command;
        self.state.ui.command_buffer = prefill.to_string();
        self.state.ui.status_message = None;
        window.focus(&self.command_focus.clone(), cx);
        cx.notify();
    }

    pub(crate) fn open_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.ui.mode = AppMode::Search;
        self.state.ui.search_query.clear();
        self.state.ui.search_matches.clear();
        self.state.ui.status_message = None;
        window.focus(&self.command_focus.clone(), cx);
        cx.notify();
    }

    /// `e` in the sidebar: prefill `:rename` with the selected playlist/folder name.
    pub(crate) fn rename_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.ui.active_view == ActiveView::Library {
            self.rename_node_at(self.state.ui.selected_playlist_index, window, cx);
        }
    }

    /// Prefill `:rename` with the name of library row `index`, selecting it first.
    pub(crate) fn rename_node_at(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match self.state.data.library_view.get(index) {
            Some(echo_core::models::LibraryNode::Playlist { playlist, .. }) => {
                playlist.name.clone()
            }
            Some(echo_core::models::LibraryNode::Folder(f)) => f.name.clone(),
            // Spotify's folders keep the name Spotify gives them.
            Some(echo_core::models::LibraryNode::SpotifyFolder { .. }) | None => return,
        };
        self.state.ui.selected_playlist_index = index;
        self.open_command(&format!("rename {name}"), window, cx);
    }

    /// Keeps the core's `command_buffer` or `search_query`, whichever the bar is editing, in step
    /// with the field, and runs what each edit triggers: completion state is dropped, the filter's
    /// matches are recomputed.
    pub(crate) fn on_command_field_event(
        &mut self,
        field: Entity<TextField>,
        _: &TextFieldEvent,
        cx: &mut Context<Self>,
    ) {
        let text = field.read(cx).text().to_string();
        match self.state.ui.mode {
            AppMode::Command => {
                echo_core::commands::clear_suggestions(&mut self.state);
                self.state.ui.command_buffer = text;
            }
            AppMode::Search => {
                self.state.ui.search_query = text;
                echo_core::intent::update_search_matches(&mut self.state);
                self.scroll_to_selected_track();
            }
            _ => return,
        }
        cx.notify();
    }

    /// Enter, Escape and Tab for the `:`/`/` bar; editing is the field's own.
    fn handle_command_bar_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_field.read(cx).is_composing() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if self.state.ui.mode == AppMode::Command {
            self.handle_command_key(key, event.keystroke.modifiers.shift, window, cx);
        } else {
            self.handle_filter_key(key, window, cx);
        }
    }

    fn handle_command_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match key {
            "enter" => {
                if let Some(event) = echo_core::commands::submit(&mut self.state) {
                    self.dispatch(event);
                }
                window.focus(&self.focus_handle.clone(), cx);
                // `:q` and friends land here.
                if !self.state.ui.is_running {
                    cx.quit();
                }
            }
            "escape" => {
                echo_core::commands::clear_suggestions(&mut self.state);
                self.state.ui.mode = AppMode::Normal;
                self.state.ui.command_buffer.clear();
                window.focus(&self.focus_handle.clone(), cx);
            }
            "tab" => echo_core::commands::cycle_suggestion(&mut self.state, !shift),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn handle_filter_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            "enter" => {
                self.state.ui.mode = AppMode::Normal;
                if !self.state.ui.search_matches.is_empty() {
                    self.state.ui.selected_track_index = self.state.ui.search_matches[0];
                    self.scroll_to_selected_track();
                }
                window.focus(&self.focus_handle.clone(), cx);
            }
            "escape" => {
                self.state.ui.mode = AppMode::Normal;
                self.state.ui.search_query.clear();
                self.state.ui.search_matches.clear();
                window.focus(&self.focus_handle.clone(), cx);
            }
            // Tab means nothing here, and must not reach the field as text.
            "tab" => {}
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The `:`/`/` bar. Rendered only while one of the two modes is active; carries the
    /// search key context so plain letters type instead of triggering list bindings.
    pub(crate) fn render_command_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors();

        let is_command = self.state.ui.mode == AppMode::Command;
        let prefix: SharedString = if is_command { ":" } else { "/" }.into();
        let buffer = if is_command {
            &self.state.ui.command_buffer
        } else {
            &self.state.ui.search_query
        };
        let field_colors = views::text_field_colors(&colors);
        self.command_field.update(cx, |field, _| {
            field.show_text(buffer);
            field.configure(SharedString::default(), field_colors);
        });
        let suggestions = self.state.ui.command_suggestions.clone();
        let selected_suggestion = self.state.ui.command_suggestion_index;
        let match_hint: Option<SharedString> =
            (!is_command && !self.state.ui.search_query.is_empty()).then(|| {
                views::tr(
                    &self.state,
                    keys::desktop::search_matches(self.state.ui.search_matches.len()),
                )
            });

        div()
            .id("command-bar")
            .key_context(SEARCH_CONTEXT)
            .on_key_down(cx.listener(Self::handle_command_bar_key))
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_1()
            .border_t_1()
            .border_color(colors.palette.border)
            .when(is_command && !suggestions.is_empty(), |el| {
                el.child(
                    div().flex().flex_row().gap_2().overflow_hidden().children(
                        suggestions
                            .into_iter()
                            .enumerate()
                            .map(|(index, suggestion)| {
                                let selected = selected_suggestion == Some(index);
                                div()
                                    .px_2()
                                    .rounded_sm()
                                    .text_xs()
                                    .map(|el| {
                                        if selected {
                                            el.bg(colors.palette.row_selected).text_color(colors.fg)
                                        } else {
                                            el.text_color(colors.muted)
                                        }
                                    })
                                    .child(SharedString::from(suggestion))
                            }),
                    ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(div().text_sm().text_color(colors.accent).child(prefix))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(colors.fg)
                            .child(self.command_field.clone()),
                    )
                    .when_some(match_hint, |el, hint| {
                        el.child(div().flex_grow(1.0))
                            .child(div().text_xs().text_color(colors.muted).child(hint))
                    }),
            )
    }

    /// Enter, Tab and Escape for the two setup fields: Enter submits the credentials, Tab
    /// moves to the other field, Escape leaves the card.
    pub(crate) fn handle_setup_key(
        &mut self,
        secret: bool,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (field, other) = if secret {
            (&self.setup_secret_field, &self.setup_id_field)
        } else {
            (&self.setup_id_field, &self.setup_secret_field)
        };
        if field.read(cx).is_composing() {
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" => {
                if let Some(event) = echo_core::intent::submit_setup_credentials(&mut self.state) {
                    self.dispatch(event);
                }
            }
            "tab" => {
                let target = other.read(cx).focus_handle();
                window.focus(&target, cx);
            }
            "escape" => window.focus(&self.focus_handle.clone(), cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Enter and Escape for the search box; editing is the field's own.
    pub(crate) fn handle_search_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.search_field.read(cx);
        if field.is_composing() {
            return;
        }
        let empty = field.text().is_empty();
        match event.keystroke.key.as_str() {
            "enter" => {
                let query = field.text().to_string();
                if let Some(event) = echo_core::intent::global_search(&mut self.state, &query) {
                    self.dispatch(event);
                }
                window.focus(&self.focus_handle, cx);
            }
            "escape" if empty => window.focus(&self.focus_handle, cx),
            "escape" => self.search_field.update(cx, |field, _| field.set_text("")),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
