//! An approved navigation is delivered once, exclusively to an authenticated
//! frontend with the matching session open. No URL or page data is broadcast.
use super::*;
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Claim {
    id: String,
    session_id: String,
}

pub(super) struct Ticket {
    session: String,
    url: String,
    answer: oneshot::Sender<()>,
    check: crate::packages::AgentCheck,
}

struct Pending<'a>(&'a Core, String);

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.mcp.pages.lock().unwrap().remove(&self.1);
    }
}

pub(super) fn address(args: &Value) -> R<String> {
    let value = args
        .get("url")
        .and_then(Value::as_str)
        .context("Expected a web address")?;
    ensure!(
        args.as_object().is_some_and(|o| o.len() == 1)
            && value.len() <= 8192
            && !value.contains(['\\', '\n', '\r', '\t'])
            && ["https://", "http://"]
                .iter()
                .any(|prefix| value.starts_with(prefix)),
        "Expected an absolute HTTP or HTTPS address"
    );
    let uri = Url::parse(value)?;
    ensure!(
        uri.has_host() && uri.username().is_empty() && uri.password().is_none(),
        "Credentials in a browser address are not allowed"
    );
    Ok(uri.to_string())
}

impl Core {
    pub(super) async fn request_browser(&self, effect: &native::Effect) -> R<Value> {
        (effect.check)(self, None)?;
        let url = address(&effect.args)?;
        let id = Uuid::new_v4().to_string();
        let (answer, received) = oneshot::channel();
        {
            let mut pending = self.mcp.pages.lock().unwrap();
            ensure!(pending.len() < 64, "Too many pending browser requests");
            pending.insert(
                id.clone(),
                Ticket {
                    session: effect.session.clone(),
                    url,
                    answer,
                    check: effect.check.clone(),
                },
            );
        }
        let _pending = Pending(self, id.clone());
        self.emit("mcp.browser", &json!({"sessionId":effect.session,"id":id}));
        tokio::time::timeout(Duration::from_secs(8), received)
            .await
            .context("Open this session on a local Saturn desktop with a browser enabled")??;
        Ok(
            json!({"accepted":true,"message":"The desktop accepted the navigation. The user decides which feedback to share."}),
        )
    }

    pub(super) fn claim_browser(&self, claim: Claim) -> R<Value> {
        let ticket = {
            let mut pending = self.mcp.pages.lock().unwrap();
            ensure!(
                pending
                    .get(&claim.id)
                    .is_some_and(|t| t.session == claim.session_id),
                "Unknown browser request in this session"
            );
            pending.remove(&claim.id).unwrap()
        };
        (ticket.check)(self, None)?;
        ticket
            .answer
            .send(())
            .map_err(|_| anyhow::anyhow!("The navigation request expired"))?;
        Ok(json!({"url":ticket.url}))
    }
}
