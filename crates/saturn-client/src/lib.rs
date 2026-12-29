//! Portable Saturn client. The transport exchanges ordered WebSocket JSON
//! frames without depending on daemon code or a platform-specific UI.
#![forbid(unsafe_code)]

#[cfg(any(test, feature = "testing"))]
pub mod testing;

mod notifications;
mod pairing;
pub mod panes;
pub mod protocol;
mod state;
#[cfg(test)]
mod tests;
pub mod timeline;
mod transport;
mod workspace;

pub use notifications::{
    Notification, NotificationCursor, NotificationFeed, NotificationKind, Notifications,
};
pub use pairing::Pairing;
pub use protocol::*;
pub use transport::{ClientState, SaturnClient, redact};
pub use workspace::Workspace;

/// Optional local services implemented by the renderer. The RPC client has
/// no reference to a host and cannot initiate clipboard or capture requests.
/// Hosts may return Unsupported where a feature or permission is absent.
pub trait HostServices {
    fn clipboard_text(&self) -> ClientResult<String> {
        Err(ClientError::Unsupported("clipboard read"))
    }

    fn set_clipboard_text(&self, _text: &str) -> ClientResult<()> {
        Err(ClientError::Unsupported("clipboard write"))
    }

    fn capture_image(&self) -> ClientResult<ImageUpload> {
        Err(ClientError::Unsupported("capture"))
    }
}
