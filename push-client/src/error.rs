//! The worker's errors, carried to callers as an iii error code.

use iii_sdk::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// The request is malformed; the text names the field.
    Invalid(String),
    /// The relay URL's host is not in `allowed_relay_hosts`, or the URL is
    /// not https.
    RelayNotAllowed(String),
    /// This engine already holds the most active registrations it takes.
    TooManyDevices,
    /// Replacing an active registration without the sender secret it holds.
    NotAuthorized,
    /// The device's stored registration can't be read: register it again.
    DeviceCorrupt,
    /// No device has this id.
    DeviceUnknown,
    /// The device is dead: the app registers it again.
    DeviceDead,
    /// The payload does not fit in a push even cut.
    TooLarge(String),
    /// The `state` worker did not answer.
    StateUnavailable(String),
    /// The `queue` worker did not take a delivery; the text names the
    /// devices whose delivery was not queued.
    QueueUnavailable(String),
    /// The registration kept changing under a write.
    Conflict,
    /// A delivery to try again later (the queue retries it): the relay was
    /// unreachable, busy or rate limiting.
    Retry(String),
}

impl ClientError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "INVALID",
            Self::RelayNotAllowed(_) => "RELAY_NOT_ALLOWED",
            Self::TooManyDevices => "TOO_MANY_DEVICES",
            Self::NotAuthorized => "NOT_AUTHORIZED",
            Self::DeviceCorrupt => "DEVICE_CORRUPT",
            Self::DeviceUnknown => "DEVICE_UNKNOWN",
            Self::DeviceDead => "DEVICE_DEAD",
            Self::TooLarge(_) => "TOO_LARGE",
            Self::StateUnavailable(_) => "STATE_UNAVAILABLE",
            Self::QueueUnavailable(_) => "QUEUE_UNAVAILABLE",
            Self::Conflict => "CONFLICT",
            Self::Retry(_) => "RETRY",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Invalid(detail) => format!("invalid request: {detail}"),
            Self::RelayNotAllowed(detail) => detail.clone(),
            Self::TooManyDevices => format!(
                "this engine already has {} active devices registered",
                crate::service::MAX_DEVICES
            ),
            Self::NotAuthorized => "replacing this device's registration needs \
                current_sender_secret: the sender secret it was registered with"
                .into(),
            Self::DeviceCorrupt => {
                "the device's registration can't be read; register it again".into()
            }
            Self::DeviceUnknown => "no device has this id".into(),
            Self::DeviceDead => "the device is dead; register it again".into(),
            Self::TooLarge(detail) => detail.clone(),
            Self::StateUnavailable(detail) => format!("the state worker is unavailable: {detail}"),
            Self::QueueUnavailable(detail) => format!("the queue worker is unavailable: {detail}"),
            Self::Conflict => "the registration changed while it was written; try again".into(),
            Self::Retry(detail) => format!("delivery to retry: {detail}"),
        }
    }
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for ClientError {}

impl From<crate::store::StoreError> for ClientError {
    fn from(error: crate::store::StoreError) -> Self {
        Self::StateUnavailable(error.to_string())
    }
}

impl From<ClientError> for Error {
    fn from(error: ClientError) -> Self {
        Error::Remote {
            code: error.code().to_string(),
            message: error.message(),
            stacktrace: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iii_errors_keep_the_code() {
        let error: Error = ClientError::DeviceUnknown.into();
        assert!(matches!(error, Error::Remote { ref code, .. } if code == "DEVICE_UNKNOWN"));
    }
}
