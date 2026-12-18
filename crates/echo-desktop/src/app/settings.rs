use super::*;

impl EchoApp {
    /// Open or close the settings sheet, seeding the folder field from the saved config.
    pub(crate) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        self.settings_dropdown = None;
        if self.settings_open {
            let saved = self
                .state
                .ui
                .library_config
                .local_music_dir
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            self.settings_path_field
                .update(cx, |field, _| field.set_text(&saved));
        }
        cx.notify();
    }

    /// Run a settings control through the `:` registry. Every command the sheet exposes already
    /// validates its own input and sets its own status message, so the rows stay declarative.
    pub(crate) fn run_setting(&mut self, cmd: String, cx: &mut Context<Self>) {
        self.run(cx, |state| echo_core::commands::run(state, &cmd));
    }

    /// Audio-quality keys have no `:` command, so they write the config directly. They are read
    /// when the librespot daemon starts, hence the "next launch" note in the sheet.
    pub(crate) fn set_audio_quality(
        &mut self,
        apply: impl FnOnce(&mut echo_core::config::LibraryConfig),
        cx: &mut Context<Self>,
    ) {
        apply(&mut self.state.ui.library_config);
        self.state.save_library_config();
        self.state
            .set_status(self.state.t(keys::desktop::SAVED_NEXT_LAUNCH), 3);
        cx.notify();
    }

    /// True when the folder field holds something other than the saved folder, including when
    /// none is saved yet.
    pub(crate) fn local_folder_unsaved(&self, cx: &App) -> bool {
        let saved = self
            .state
            .ui
            .library_config
            .local_music_dir
            .as_ref()
            .map(|path| path.display().to_string());
        saved.as_deref() != Some(self.settings_path_field.read(cx).text().trim())
    }

    /// Enter in the folder field, or its button: save and scan what was typed, or rescan when
    /// the field already matches the saved folder.
    pub(crate) fn apply_or_rescan_local_folder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.local_folder_unsaved(cx) {
            let path = self.settings_path_field.read(cx).text().trim().to_string();
            if !path.is_empty() {
                self.run_setting(format!("localpath {path}"), cx);
                // Show the folder as saved: `~` expanded, and the button back to rescan.
                if let Some(saved) = &self.state.ui.library_config.local_music_dir
                    && echo_core::commands::expand_home(&path) == *saved
                {
                    let saved = saved.display().to_string();
                    self.settings_path_field
                        .update(cx, |field, _| field.set_text(&saved));
                }
            }
        } else {
            self.run_setting("rescanlocal".to_string(), cx);
        }
        window.focus(&self.focus_handle.clone(), cx);
        cx.notify();
    }

    /// Enter and Escape in the settings sheet's local-folder field; Enter submits it as
    /// `:localpath`, Escape leaves it.
    pub(crate) fn handle_settings_path_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_path_field.read(cx).is_composing() {
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" => self.apply_or_rescan_local_folder(window, cx),
            "escape" => window.focus(&self.focus_handle.clone(), cx),
            "tab" => {}
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
