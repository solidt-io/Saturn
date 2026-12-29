//! The dedicated phone channel is receive-only and cannot issue RPCs.
//! Credentials travel in the handshake header. Never construct this URL
//! from a push payload or pass the paired token to the notification UI.
use crate::{
    ClientError, ClientResult, Pairing,
    transport::{Socket, dial},
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio_tungstenite::tungstenite::{
    Message,
    client::IntoClientRequest,
    http::{HeaderValue, header::AUTHORIZATION},
};
use url::Url;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NotificationCursor {
    pub epoch: String,
    pub seq: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationKind {
    Approval,
    Done,
    Dismiss,
    Test,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub kind: NotificationKind,
    pub session: String,
    pub environment: Option<String>,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
pub struct Notifications {
    pub cursor: NotificationCursor,
    pub notes: Vec<Notification>,
}

pub struct NotificationFeed {
    socket: Socket,
    last: Option<NotificationCursor>,
}

impl Pairing {
    /// Connect only to a saved direct pairing. The daemon includes linked
    /// notifications under their environment name. Enabling previews can
    /// disclose agent output on the lock screen.
    pub async fn notifications(
        &self,
        after: Option<NotificationCursor>,
        previews: bool,
    ) -> ClientResult<NotificationFeed> {
        let invalid = |_| ClientError::Invalid("notification endpoint");
        let mut url = Url::parse(self.endpoint()).map_err(invalid)?;
        url.query_pairs_mut()
            .append_pair("notifications", "1")
            .append_pair("previews", if previews { "1" } else { "0" });
        if let Some(cursor) = &after {
            url.query_pairs_mut()
                .append_pair("epoch", &cursor.epoch)
                .append_pair("seq", &cursor.seq.to_string());
        }
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| ClientError::Invalid("notification URL"))?;
        let mut token = HeaderValue::from_str(&format!("Bearer {}", self.secret_token()))
            .map_err(|_| ClientError::Invalid("notification token"))?;
        token.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, token);
        let socket = tokio::time::timeout(Duration::from_secs(12), dial(request))
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(|_| ClientError::Offline)?;
        Ok(NotificationFeed {
            socket,
            last: after,
        })
    }
}

impl NotificationFeed {
    /// The first frame reconciles outstanding approvals. On reconnect use
    /// the cursor from the last batch processed by the platform.
    pub async fn next_batch(&mut self) -> ClientResult<Notifications> {
        loop {
            let frame = match self.socket.next().await {
                Some(Ok(Message::Text(text))) => text,
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                _ => return Err(ClientError::Offline),
            };
            let batch: Notifications = serde_json::from_str(&frame)
                .map_err(|_| ClientError::Invalid("notification batch"))?;
            if self.last.as_ref().is_some_and(|last| {
                last.epoch == batch.cursor.epoch && last.seq >= batch.cursor.seq
            }) && !batch.notes.is_empty()
            {
                continue;
            }
            self.last = Some(batch.cursor.clone());
            return Ok(batch);
        }
    }
}
