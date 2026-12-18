use tokio::sync::mpsc;

use crate::{
    app::{self, AppState},
    events::{AppEvent, RequestFailure, RequestLabel},
    i18n::keys,
};

pub fn set_timed_status(state: &mut AppState, message: String, seconds: u64) {
    state.set_status(message, seconds);
}

pub fn handle_force_context_refresh(state: &AppState, app_tx: &mpsc::UnboundedSender<AppEvent>) {
    if state.ui.active_view == app::ActiveView::TrackList
        && let Some(context) = state.data.active_tracklist_context.clone()
        && context.requires_worker_load()
    {
        let _ = app_tx.send(AppEvent::RefreshContextTracks(context));
    }
}

pub fn handle_api_request_failed(
    state: &mut AppState,
    label: RequestLabel,
    message: RequestFailure,
) {
    let label = match label {
        RequestLabel::Operation(key) => state.t(key),
        RequestLabel::Title(title) => title,
    };
    // A failed browse fetch must drop any pending open, or an unrelated later load
    // could consume it and navigate unexpectedly.
    state.ui.pending_browse_open = None;
    let text = match message {
        RequestFailure::RateLimited(duration) => {
            let seconds = duration.as_secs().max(1);
            let delay = match seconds {
                1..60 => keys::errors::seconds(seconds),
                60..3600 => keys::errors::minutes(seconds.div_ceil(60)),
                _ => keys::errors::hours(seconds.div_ceil(3600)),
            };
            state.t(keys::errors::rate_limited(label, state.t(delay)))
        }
        RequestFailure::Localized(message) => {
            state.t(keys::messages::request_failed(label, state.t(message)))
        }
        RequestFailure::Detail(detail) => state.t(keys::messages::request_failed(label, detail)),
    };
    state.set_status(text, 5);
}

pub fn handle_audio_output_unavailable(state: &mut AppState, message: String) {
    state.playback.progress_ms = state.playback.display_progress_ms();
    state.playback.is_playing = false;
    state.playback.playback_last_updated_at = Some(std::time::Instant::now());
    let message = message.trim_end_matches(['.', ' ']);
    state.ui.audio_output_error = Some(state.t(keys::messages::audio_output_disconnected(message)));
}

pub fn handle_audio_output_recovered(state: &mut AppState) {
    state.ui.audio_output_error = None;
}

pub fn handle_sleep_timer_expired(state: &mut AppState) {
    state.playback.is_playing = false;
    state.set_status(state.t(keys::messages::SLEEP_TIMER_EXPIRED), 5);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_failures_use_the_language_active_on_delivery() {
        let mut state = AppState::new();
        let failure = RequestFailure::from(keys::errors::MISSING_PLAYLIST);
        state.ui.library_config.language = "zh-CN".into();
        handle_api_request_failed(&mut state, keys::operations::LOCAL_PLAYLIST.into(), failure);
        assert_eq!(
            state.ui.status_message.as_deref(),
            Some("本地歌单失败：找不到歌单")
        );
        for (seconds, expected) in [(43, "43 秒"), (61, "2 分钟"), (3600, "1 小时")] {
            handle_api_request_failed(
                &mut state,
                keys::library::TOP_TRACKS.into(),
                RequestFailure::RateLimited(std::time::Duration::from_secs(seconds)),
            );
            assert_eq!(
                state.ui.status_message,
                Some(format!("热门曲目请求受限，请在 {expected} 后重试。"))
            );
        }
    }

    #[test]
    fn audio_output_error_is_persistent() {
        let mut state = AppState::new();
        state.playback.is_playing = true;
        state.playback.progress_ms = 1_000;
        state.playback.duration_ms = 10_000;
        state.playback.playback_last_updated_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(1));

        handle_audio_output_unavailable(&mut state, "device is not available".to_string());

        assert!(!state.playback.is_playing);
        assert!(state.playback.progress_ms >= 2_000);
        assert_eq!(
            state.playback.display_progress_ms(),
            state.playback.progress_ms
        );
        assert!(state.ui.status_message_expiry.is_none());
        assert!(
            state
                .ui
                .audio_output_error
                .as_deref()
                .unwrap()
                .contains("press Space to resume")
        );

        handle_audio_output_recovered(&mut state);
        assert!(state.ui.audio_output_error.is_none());
    }
}
