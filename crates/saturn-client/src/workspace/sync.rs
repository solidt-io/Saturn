use super::*;
use crate::state::{Followup, decode};

impl Workspace {
    pub(super) fn schedule(&self, work: Vec<Followup>) {
        for action in work {
            if let Followup::Chat(stamp, id) = &action {
                let mut memory = self.0.lock();
                let Ok(route) = memory.route(stamp) else {
                    continue;
                };
                if !route.watching.contains(id) || !route.scheduled.insert(id.clone()) {
                    continue;
                }
            }
            let client = self.clone();
            tokio::spawn(async move {
                match action {
                    Followup::Sync(stamp) => {
                        if let Err(error) = client.sync(&stamp).await {
                            let mut memory = client.0.lock();
                            if let Ok(route) = memory.route(&stamp) {
                                route.view.error = Some(error.to_string());
                                route.view.connection = Connection::Failed;
                                route.failure = Some(error);
                            }
                            drop(memory);
                            client.0.notify();
                        }
                    }
                    Followup::Chat(stamp, id) => {
                        // Coalesce pre-snapshot deltas. A protocol v1 snapshot
                        // has no cursor, so a raced delta must never be appended
                        // speculatively to the returned text.
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        let due = client
                            .0
                            .lock()
                            .route(&stamp)
                            .is_ok_and(|route| route.scheduled.remove(&id));
                        if due {
                            let _ = client.fetch_chat(&stamp, &id, false).await;
                        }
                    }
                }
            });
        }
    }

    async fn sync(&self, stamp: &Stamp) -> ClientResult<()> {
        let hello = self
            .read(stamp, "hello", json!({}), |memory, stamp, value| {
                let hello: Hello = decode(value, "hello")?;
                hello.negotiate()?;
                if !hello.supports("sessions", 1) {
                    return Err(ClientError::Unsupported("sessions"));
                }
                memory.route(stamp)?.view.hello = Some(hello.clone());
                Ok(hello)
            })
            .await?;

        if stamp.machine.environment.is_none()
            && (hello.capabilities.is_empty() || hello.supports("hub", 1))
        {
            let client = self.clone();
            let stamp = stamp.clone();
            tokio::spawn(async move {
                client.discover(&stamp).await;
            });
        }

        let sessions = self.read(stamp, "sessions.list", json!({}), |memory, stamp, value| {
            memory
                .route(stamp)?
                .sessions(decode(value, "sessions.list")?);
            Ok(())
        });
        let projects = self.read(stamp, "projects.list", json!({}), |memory, stamp, value| {
            memory
                .route(stamp)?
                .projects(decode(value, "projects.list")?);
            Ok(())
        });
        let statuses = async {
            if hello.supports("chat", 1) {
                let result = self
                    .read(stamp, "chat.statuses", json!({}), |memory, stamp, value| {
                        memory
                            .route(stamp)?
                            .statuses(decode(value, "chat.statuses")?);
                        Ok(())
                    })
                    .await;
                // Older v1 peers include approvals only in chat.get.
                if !matches!(result, Err(ClientError::Rejected(_))) {
                    result?;
                }
            }
            Ok(())
        };
        tokio::try_join!(sessions, projects, statuses)?;

        let (chats, terminals, agents_ticket) = {
            let mut memory = self.0.lock();
            let route = memory.route(stamp)?;
            route.ready();
            let chats = route.watching.iter().cloned().collect::<Vec<_>>();
            let terminals = route
                .view
                .terminals
                .iter()
                .filter(|(_, terminal)| !terminal.exited)
                .map(|(id, t)| (id.clone(), t.cols, t.rows))
                .collect::<Vec<_>>();
            route.agents_ticket = crate::state::sequence();
            (chats, terminals, route.agents_ticket)
        };
        self.0.notify();
        // Recreate subscriptions only. Inputs, prompts, draft submissions,
        // decisions and worker requests are never part of reconnection.
        for id in chats {
            let client = self.clone();
            let stamp = stamp.clone();
            tokio::spawn(async move {
                let _ = client.fetch_chat(&stamp, &id, false).await;
            });
        }
        for (id, cols, rows) in terminals {
            let client = self.clone();
            let stamp = stamp.clone();
            tokio::spawn(async move {
                let _ = client.attach_to(&stamp, &id, cols, rows, true).await;
            });
        }
        // Slow provider probes and optional settings cannot delay sessions.
        let app = self.read(stamp, "app.get", json!({}), |memory, stamp, value| {
            memory.route(stamp)?.app(value);
            Ok(())
        });
        let agents = self.fetch_agents(stamp, agents_ticket, false);
        let _ = tokio::join!(app, agents);
        Ok(())
    }

    /// Refresh labels, capabilities and models on exactly this machine.
    /// A slow initial probe must not overwrite a newer explicit refresh.
    pub async fn refresh_agents(&self, machine: &Machine) -> ClientResult<()> {
        let ticket = crate::state::sequence();
        let stamp = {
            let mut memory = self.0.lock();
            let stamp = memory.stamp(machine)?;
            memory.route(&stamp)?.agents_ticket = ticket;
            stamp
        };
        self.fetch_agents(&stamp, ticket, true).await
    }

    async fn fetch_agents(&self, stamp: &Stamp, ticket: u64, force: bool) -> ClientResult<()> {
        let params = if force {
            json!({"refresh":true})
        } else {
            json!({})
        };
        self.read(stamp, "agents.list", params, move |memory, stamp, value| {
            let route = memory.route(stamp)?;
            if route.agents_ticket != ticket {
                return Err(ClientError::Stale);
            }
            route.view.agents = decode(value, "agents.list")?;
            Ok(())
        })
        .await
    }

    async fn discover(&self, stamp: &Stamp) {
        // A Hub connection event may race the initial environment snapshot.
        // Skip a stale snapshot and repeat only this read.
        for _ in 0..3 {
            let revision = self.0.lock().environment_revision;
            let response = self
                .read(
                    stamp,
                    "hub.environments",
                    json!({}),
                    move |memory, _, value| {
                        if revision != memory.environment_revision {
                            return Ok(None);
                        }
                        memory
                            .discover(decode(value, "hub.environments")?, true)
                            .map(Some)
                    },
                )
                .await;
            match response {
                Ok(Some(work)) => {
                    self.schedule(work);
                    return;
                }
                Ok(None) => continue,
                Err(_) => return,
            }
        }
    }
}
