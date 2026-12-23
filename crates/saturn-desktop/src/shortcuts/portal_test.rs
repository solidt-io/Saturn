//! An isolated session bus and a small portal double. Does not touch the user's desktop.
use super::*;
use ashpd::zbus::{
    Connection, MessageStream,
    connection::Builder,
    message::Type,
    zvariant::{ObjectPath, OwnedValue, Value},
};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Bus(Child);
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

type Options = HashMap<String, OwnedValue>;
async fn serve(bus: Connection) -> anyhow::Result<()> {
    let mut messages = MessageStream::from(&bus);
    let mut session = String::new();
    while let Some(message) = messages.next().await {
        let message = message?;
        let header = message.header();
        if header.message_type() != Type::MethodCall {
            continue;
        }
        let sender = header.sender().unwrap();
        let owner = sender.trim_start_matches(':').replace('.', "_");
        let (options, result) = match header.member().unwrap().as_str() {
            "Get" => {
                bus.reply(&header, &Value::from(2u32)).await?;
                continue;
            }
            "GetAll" => {
                bus.reply(&header, &HashMap::from([("version", Value::from(2u32))]))
                    .await?;
                continue;
            }
            "CreateSession" => {
                let opts: Options = message.body().deserialize()?;
                let token = opts["session_handle_token"].downcast_ref::<&str>()?;
                session = format!("/org/freedesktop/portal/desktop/session/{owner}/{token}");
                (
                    opts,
                    HashMap::from([("session_handle", Value::from(session.clone()))]),
                )
            }
            "BindShortcuts" => {
                let body = message.body();
                let (path, keys, _, opts): (
                    ObjectPath<'_>,
                    Vec<(String, Options)>,
                    String,
                    Options,
                ) = body.deserialize()?;
                assert_eq!(path.as_str(), session);
                assert_eq!(keys[0].0, STOP);
                assert_eq!(keys[1].0, DRAW);
                let keys = vec![(
                    STOP,
                    HashMap::from([
                        ("description", Value::from("Stop")),
                        ("trigger_description", Value::from("F9")),
                    ]),
                )];
                (opts, HashMap::from([("shortcuts", Value::from(keys))]))
            }
            "Close" => {
                bus.reply(&header, &()).await?;
                return Ok(());
            }
            _ => continue,
        };
        let token = options["handle_token"].downcast_ref::<&str>()?;
        let request = ObjectPath::try_from(format!(
            "/org/freedesktop/portal/desktop/request/{owner}/{token}"
        ))?;
        bus.reply(&header, &request).await?;
        bus.emit_signal(
            Some(sender.as_str()),
            &request,
            "org.freedesktop.portal.Request",
            "Response",
            &(0u32, result),
        )
        .await?;
        if header.member().unwrap().as_str() == "BindShortcuts" {
            for id in [DRAW, STOP] {
                bus.emit_signal(
                    Some(sender.as_str()),
                    "/org/freedesktop/portal/desktop",
                    "org.freedesktop.portal.GlobalShortcuts",
                    "Activated",
                    &(
                        ObjectPath::try_from(session.as_str())?,
                        id,
                        1u64,
                        Options::new(),
                    ),
                )
                .await?;
            }
        }
    }
    anyhow::bail!("portal session was not closed")
}

#[tokio::test]
async fn binds_dispatches_and_releases() -> anyhow::Result<()> {
    let child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn();
    if child
        .as_ref()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    let mut bus = Bus(child?);
    let address = BufReader::new(bus.0.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()?;
    tokio::time::timeout(Duration::from_secs(8), async {
        let service = Builder::address(address.as_str())?.build().await?;
        service
            .request_name("org.freedesktop.portal.Desktop")
            .await?;
        let client = Builder::address(address.as_str())?.build().await?;
        let (tx, rx) = oneshot::channel();
        let mut tx = Some(tx);
        let mut seen = Vec::new();
        let mut pending = true;
        let emit = |event| match event {
            UserEvent::Reply(42, Ok(label)) => assert_eq!(label, "Stop F9"),
            UserEvent::Emit("capture", value) => {
                seen.push(value["event"].as_str().unwrap().to_string());
                if seen.len() == 2 {
                    tx.take().unwrap().send(()).unwrap();
                }
            }
            _ => panic!("unexpected event"),
        };
        tokio::try_join!(serve(service), run(client, emit, 42, rx, &mut pending))?;
        assert!(!pending);
        assert_eq!(seen, ["toggleDraw", "stop"]);
        Ok::<(), anyhow::Error>(())
    })
    .await?
}
