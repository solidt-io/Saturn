//! Owner-facing profile operations and session-scoped MCP. Opening an MCP
//! connection turns its authenticated WebSocket into a restricted adapter.
//! The caller can never select another session or approve its own request.
mod audit;
mod browser;
mod calls;
mod native;
mod profiles;
mod transport;

use super::{Core, R, p};
use crate::util::now;
use anyhow::{Context as _, bail, ensure};
use saturn_base::protocol::{Access, Session};
use saturn_rune::mcp::{Binding, Decision, Facts, Registry, Selection};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

use calls::Approval;
use profiles::{Catalog, Policy};
use transport::{Connection, Request};

#[derive(Default)]
pub(crate) struct Runtime {
    // A closed adapter stays restricted until the websocket disconnects.
    connections: Mutex<HashMap<u64, Option<Arc<Connection>>>>,
    approvals: Mutex<BTreeMap<String, Approval>>,
    pages: Mutex<BTreeMap<String, browser::Ticket>>,
}

impl Runtime {
    pub(crate) fn bound(&self, socket: u64) -> bool {
        self.connections.lock().unwrap().contains_key(&socket)
    }

    pub(crate) fn disconnect(&self, socket: u64) {
        if let Some(Some(connection)) = self.connections.lock().unwrap().remove(&socket) {
            connection.close();
        }
    }

    fn connection(&self, socket: u64, id: &str) -> R<Arc<Connection>> {
        self.connections
            .lock()
            .unwrap()
            .get(&socket)
            .and_then(|c| c.as_ref())
            .filter(|c| c.id == id)
            .cloned()
            .context("MCP connection is closed or belongs to another client")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SessionId {
    session_id: String,
}

impl Core {
    pub(crate) fn start_mcp(&self) -> R<()> {
        profiles::open(self)?;
        audit::open(self)
    }

    pub(crate) fn emit_mcp(&self, session: Option<&str>) {
        let event = if let Some(sid) = session {
            let pending = self
                .mcp
                .approvals
                .lock()
                .unwrap()
                .values()
                .filter(|a| a.session == sid && a.expires > now() && !a.answer.is_closed())
                .count();
            json!({"sessionId":sid,"pending":pending})
        } else {
            json!({"sessionId":null})
        };
        self.emit("mcp.changed", &event);
    }

    pub(crate) async fn handle_mcp(
        self: Arc<Self>,
        socket: u64,
        method: &str,
        params: Value,
    ) -> R<Value> {
        match method {
            "mcp.open" => self.open_mcp(socket, p(params)?).await,
            "mcp.request" | "mcp.changes" | "mcp.cancel" | "mcp.close" => {
                let request: Request = p(params)?;
                let connection = self.mcp.connection(socket, &request.connection_id)?;
                match method {
                    "mcp.close" => {
                        if let Some(entry) = self.mcp.connections.lock().unwrap().get_mut(&socket) {
                            *entry = None;
                        }
                        connection.close();
                        Ok(json!({}))
                    }
                    "mcp.cancel" => connection.cancel(&request.request_id),
                    "mcp.changes" => connection.changes(&self).await,
                    _ => connection.request(&self, request).await,
                }
            }
            _ if self.mcp.bound(socket) => bail!("An MCP adapter cannot administer Saturn"),
            "mcp.inspect" => self.inspect_mcp(&p::<SessionId>(params)?.session_id).await,
            "mcp.configure" | "mcp.role" | "mcp.preview" => {
                profiles::configure(&self, method, params)
            }
            "mcp.browserClaim" => self.claim_browser(p(params)?),
            "mcp.decide" => {
                let session = self.decide_mcp(p(params)?)?;
                self.inspect_mcp(&session).await
            }
            _ => bail!("Unknown MCP method"),
        }
    }
}
