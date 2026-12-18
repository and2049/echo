use crate::app::{self, AppState};
use crate::events::{AppEvent, AuthenticationFailure};
use crate::i18n::keys;
use tokio::sync::mpsc;

pub fn handle(state: &mut AppState) {
    state
        .data
        .home_fetches
        .entry(crate::home::HomeFeed::MadeForYou)
        .or_default()
        .in_flight = true;
    state.ui.mode = app::AppMode::Normal;
    state.ui.status_message = None;
    state.ui.status_message_expiry = None;
}

pub fn handle_reauthorization_required(
    state: &mut AppState,
    app_tx: &mpsc::UnboundedSender<AppEvent>,
) {
    if state.ui.mode != app::AppMode::Authenticating {
        state.ui.mode = app::AppMode::Authenticating;
        let _ = app_tx.send(AppEvent::StartAuth);
    }
}

pub fn handle_failure(state: &mut AppState, failure: AuthenticationFailure) {
    state.ui.mode = app::AppMode::Normal;
    let message = match failure {
        AuthenticationFailure::MissingCredentials => state.t(keys::errors::MISSING_CREDENTIALS),
        AuthenticationFailure::Interrupted => state.t(keys::errors::AUTH_INTERRUPTED),
        AuthenticationFailure::Detail(detail) => detail,
    };
    state.set_status(state.t(keys::messages::spotify_auth_failed(message)), 10);
}

pub fn handle_user_identity(state: &mut AppState, user_id: String) {
    state.data.user_id = Some(user_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentication_failure_returns_to_local_capable_mode() {
        let mut state = AppState::new();
        state.ui.mode = app::AppMode::Authenticating;

        handle_failure(
            &mut state,
            AuthenticationFailure::Detail("cancelled".into()),
        );

        assert!(state.ui.mode == app::AppMode::Normal);
        assert!(
            state
                .ui
                .status_message
                .as_deref()
                .is_some_and(|message| message.contains(":spotifylogin"))
        );
    }

    #[test]
    fn reauthorization_starts_once_while_authenticating() {
        let mut state = AppState::new();
        let (tx, mut rx) = mpsc::unbounded_channel();

        handle_reauthorization_required(&mut state, &tx);
        handle_reauthorization_required(&mut state, &tx);

        assert!(matches!(rx.try_recv(), Ok(AppEvent::StartAuth)));
        assert!(rx.try_recv().is_err());
    }
}
