//! Public phone wire and the native pairing client against two real owners.
//! These sockets have no request dispatcher or project subscription.
use super::*;
use futures_util::{SinkExt, StreamExt};
use saturn_client::{Notification, NotificationFeed, NotificationKind, Notifications, Pairing};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        http::{HeaderValue, header::AUTHORIZATION},
    },
};

async fn batch(feed: &mut NotificationFeed) -> Result<Notifications> {
    Ok(timeout(LIMIT, feed.next_batch()).await??)
}

#[tokio::test]
async fn phone_handshake_uses_bearer_and_allows_only_a_reachability_probe() -> Result<()> {
    let owner = Daemon::new("phone").await?;
    let endpoint = format!("{}/?notifications=1", owner.url);
    // A machine token in a URL must not authenticate this channel.
    for url in [
        endpoint.clone(),
        format!("{endpoint}&token={}", owner.token),
    ] {
        let reply = timeout(LIMIT, connect_async(url)).await?;
        assert!(
            matches!(reply,Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status()==401)
        );
    }
    let pairing = Pairing::new(&owner.url, "invalid", None)?;
    assert!(pairing.notifications(None, false).await.is_err());
    let mut request = endpoint.into_client_request()?;
    let mut bearer = HeaderValue::from_str(&format!("Bearer {}", owner.token))?;
    bearer.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, bearer);
    let (mut socket, _) = timeout(LIMIT, connect_async(request)).await??;
    let initial = timeout(LIMIT, socket.next())
        .await?
        .context("missing initial notification frame")??;
    let snapshot: Notifications = serde_json::from_str(initial.to_text()?)?;
    assert!(snapshot.notes.is_empty());
    socket.send(Message::Text("test".into())).await?;
    let reply = timeout(LIMIT, socket.next())
        .await?
        .context("missing probe response")??;
    assert_eq!(
        serde_json::from_str::<Value>(reply.to_text()?)?,
        json!({"test":true})
    );
    socket
        .send(Message::Text(
            json!({"id":1,"method":"projects.list","params":{}})
                .to_string()
                .into(),
        ))
        .await?;
    let closed = timeout(LIMIT, socket.next()).await?;
    assert!(matches!(
        closed,
        None | Some(Ok(Message::Close(_))) | Some(Err(_))
    ));
    assert_eq!(
        rows(&owner.call("projects.list", json!({})).await?).len(),
        1
    );
    owner.stop().await
}

#[tokio::test]
async fn direct_subscription_replays_one_missed_peer_alert_with_private_previews() -> Result<()> {
    let owner = Daemon::new("phone").await?;
    let worker = Daemon::new("desk").await?;
    owner.hub(true).await?;
    owner.link(&worker).await?;
    let pairing = Pairing::new(&owner.url, &owner.token, None)?;
    let mut feed = pairing.notifications(None, false).await?;
    let snapshot = batch(&mut feed).await?;
    assert!(snapshot.notes.is_empty());
    let chat = worker.chat("use a tool").await?;
    let approval = batch(&mut feed).await?;
    assert_eq!(approval.cursor.epoch, snapshot.cursor.epoch);
    assert!(approval.cursor.seq > snapshot.cursor.seq);
    let message = Notification {
        kind: NotificationKind::Approval,
        environment: Some("desk".into()),
        session: string(&chat).into(),
        title: "Saturn".into(),
        body: "A chat is waiting for you.".into(),
    };
    assert_eq!(approval.notes, [message.clone()]);
    let mut preview = pairing.notifications(None, true).await?;
    assert_eq!(batch(&mut preview).await?.notes, approval.notes);
    drop(feed);
    let request = worker.approval(&chat).await?;
    worker
        .call(
            "chat.approve",
            json!({"id":chat,"approval":request["id"],"decision":"allow"}),
        )
        .await?;
    let dismiss = batch(&mut preview).await?;
    assert_eq!(dismiss.notes.len(), 1);
    assert_eq!(dismiss.notes[0].kind, NotificationKind::Dismiss);
    let live = batch(&mut preview).await?;
    assert_eq!(live.notes.len(), 1);
    assert_eq!(live.notes[0].kind, NotificationKind::Done);
    assert_eq!(live.notes[0].body, "ran it");
    assert_eq!(live.notes[0].session, message.session);
    drop(preview);
    let mut resumed = pairing.notifications(Some(approval.cursor), false).await?;
    let summary = batch(&mut resumed).await?;
    assert_eq!(summary.cursor, live.cursor);
    let done = Notification {
        kind: NotificationKind::Done,
        body: "A chat finished a turn.".into(),
        ..message
    };
    assert_eq!(summary.notes, [done.clone()]);
    for cursor in [None, Some(summary.cursor)] {
        let mut recent = pairing.notifications(cursor, false).await?;
        assert!(batch(&mut recent).await?.notes.is_empty());
    }
    let local = owner.chat("Local private title").await?;
    let alert = batch(&mut resumed).await?;
    assert_eq!(
        alert.notes,
        [Notification {
            environment: None,
            session: string(&local).into(),
            ..done
        }]
    );
    drop(resumed);
    owner.stop().await?;
    worker.stop().await
}
