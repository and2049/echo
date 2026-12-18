use crate::{events::RequestFailure, i18n::keys};

pub(crate) fn artist_retry_after_secs(err: &anyhow::Error) -> Option<u64> {
    super::api::first_party::rate_limit_error(err).map(|err| err.retry_after_secs())
}

pub(crate) fn api_request_error_message(err: &anyhow::Error) -> RequestFailure {
    if let Some(rate_limit) = super::api::first_party::rate_limit_error(err) {
        return RequestFailure::RateLimited(rate_limit.cooldown());
    }
    if super::api::rate_limit::is_probable_rate_limit(err) {
        return RequestFailure::RateLimited(super::api::rate_limit::DEFAULT_RATE_LIMIT_COOLDOWN);
    }

    RequestFailure::Detail(err.to_string())
}

/// User-facing message for a failed play request.
///
/// The dominant failure is echo's own librespot Connect device not being registered, which
/// Spotify reports as a bare HTTP 404 on `/v1/me/player/play`. Surfaced verbatim that reads
/// like a bad track id, so it gets named for what it is and points at the daemon log.
pub(crate) fn playback_error_message(err: &anyhow::Error) -> RequestFailure {
    let rendered = format!("{err:?}");
    if rendered.contains(super::api::playback::NO_DEVICE_ERROR)
        || rendered.contains("status: 404")
        || rendered.contains("status code 404")
    {
        return keys::errors::NO_DEVICE.into();
    }
    api_request_error_message(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn typed_rate_limit_drives_artist_retry_after() {
        let err: anyhow::Error = crate::worker::api::first_party::SpotifyRateLimitError {
            retry_after: Some(Duration::from_secs(4)),
            body: String::new(),
        }
        .into();

        assert_eq!(artist_retry_after_secs(&err), Some(4));
    }

    #[test]
    fn typed_rate_limit_preserves_browse_cooldown() {
        let err: anyhow::Error = crate::worker::api::first_party::SpotifyRateLimitError {
            retry_after: Some(Duration::from_secs(43)),
            body: String::new(),
        }
        .into();

        assert_eq!(
            api_request_error_message(&err),
            RequestFailure::RateLimited(Duration::from_secs(43))
        );
    }

    #[test]
    fn missing_device_is_named_rather_than_shown_as_a_404() {
        let err = anyhow::anyhow!(crate::worker::api::playback::NO_DEVICE_ERROR);
        assert_eq!(playback_error_message(&err), keys::errors::NO_DEVICE.into());

        // Spotify's own 404 for the same condition maps to the same message.
        let http = anyhow::anyhow!(
            "Http(StatusCode(Response {{ url: \"https://api.spotify.com/v1/me/player/play\", status: 404 }}))"
        );
        assert_eq!(
            playback_error_message(&http),
            keys::errors::NO_DEVICE.into()
        );
    }

    #[test]
    fn unrelated_errors_keep_their_own_message() {
        // A 404 appearing in a track id or URL must not be read as a missing device.
        let err = anyhow::anyhow!("bad track id 404abc404def");
        assert_eq!(
            playback_error_message(&err),
            RequestFailure::Detail("bad track id 404abc404def".into())
        );
    }
}
