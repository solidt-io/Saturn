//! Treat launch links and notifications as navigation hints. A message
//! cannot add a credential, submit an answer or start a session.
use super::*;
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::json;
use url::Url;
use uuid::Uuid;

#[derive(Deserialize)]
struct Route {
    environment: Option<String>,
    session: String,
}

fn segments(url: &str, prefix: &str) -> Option<Vec<String>> {
    if url.len() > 4096 || !url.starts_with(prefix) {
        return None;
    }
    let url = Url::parse(url).ok()?;
    if url.fragment().is_some() || url.query().is_some() {
        return None;
    }
    url.path_segments()?
        .map(|value| {
            let value = percent_decode_str(value).decode_utf8().ok()?;
            (!value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control))
                .then(|| value.into_owned())
        })
        .collect()
}

fn session_link(url: &str) -> Option<(String, String)> {
    let [name, session]: [String; 2] = segments(url, "saturn://session/")?.try_into().ok()?;
    Some((name, session))
}

fn direct_route(url: &str) -> Option<Target> {
    let [pairing, route, session]: [String; 3] =
        segments(url, "saturn://route/")?.try_into().ok()?;
    if Uuid::parse_str(&pairing).ok()?.to_string() != pairing {
        return None;
    }
    let environment = if route == "local" {
        None
    } else {
        let name = route.strip_prefix("via:")?;
        if name.is_empty() {
            return None;
        }
        Some(name.to_string())
    };
    Some(
        Machine {
            pairing,
            environment,
        }
        .session(session),
    )
}

impl State {
    pub fn open_url(&mut self, url: &str) {
        if let Ok(pair) = Pairing::parse_link(url) {
            self.pair_text.clear_and_hide();
            self.offer = Some(pair);
            self.page = Page::Connect;
        } else if let Some(route) = direct_route(url) {
            if self.unlocked && !self.clients.contains_key(&route.machine.pairing) {
                self.message = Some("This machine is no longer paired.".into());
                return;
            }
            self.wanted = Some(route);
            self.legacy_route = None;
            self.notification = None;
            self.refresh();
        } else if let Some(route) = session_link(url) {
            self.wanted = None;
            self.legacy_route = Some(route);
            self.notification = None;
            self.refresh();
        } else {
            self.message = Some("Unrecognized Saturn link.".into());
        }
    }

    pub fn notification(&mut self, payload: &str) {
        #[derive(Deserialize)]
        struct Payload {
            #[serde(rename = "saturnRoute")]
            id: String,
        }
        if payload.len() <= 4096
            && let Ok(payload) = serde_json::from_str::<Payload>(payload)
            && let Ok(id) = Uuid::parse_str(&payload.id)
            && payload.id == id.to_string()
        {
            self.notification = Some(id);
            self.wanted = None;
            self.queried.clear();
            self.legacy_route = None;
            self.resolve_links();
        }
    }

    pub fn resolve_links(&mut self) {
        if let Some((name, sid)) = &self.legacy_route {
            let mut candidates = self.saved.profiles.iter().filter_map(|p| {
                let environment = if *name == p.id || *name == p.name {
                    None
                } else {
                    let via = name.strip_prefix(&p.name)?.strip_prefix(" › ")?;
                    if via.is_empty() {
                        return None;
                    }
                    Some(via.to_owned())
                };
                Some(Machine {
                    pairing: p.id.clone(),
                    environment,
                })
            });
            if let Some(machine) = candidates.next() {
                if candidates.next().is_none() {
                    self.wanted = Some(machine.session(sid));
                } else {
                    self.message = Some(
                        "This link matches multiple machines. Choose the conversation manually."
                            .into(),
                    );
                }
                self.legacy_route = None;
            }
        }
        let (Some(id), Some(jobs)) = (self.notification, &self.jobs) else {
            return;
        };
        for client in self.clients.values() {
            let direct = client.direct();
            if !self
                .machines
                .iter()
                .any(|m| m.machine == direct && m.connection == Connection::Ready)
            {
                self.queried.remove(&direct.pairing);
                continue;
            }
            if !self.queried.insert(direct.pairing.clone()) {
                continue;
            }
            let remote = client.clone();
            let owner = direct.clone();
            jobs.run(
                async move {
                    let value = remote
                        .request(&owner, "push.resolve", json!({"id":id.to_string()}))
                        .await
                        .ok()?;
                    serde_json::from_value::<Route>(value).ok()
                },
                move |s, result| {
                    if let Some(route) = result
                        && s.notification == Some(id)
                        && s.clients.contains_key(&direct.pairing)
                    {
                        s.notification = None;
                        s.wanted = Some(
                            Machine {
                                environment: route.environment,
                                ..direct
                            }
                            .session(route.session),
                        );
                        s.refresh();
                    }
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_route_keeps_hub_identity_and_cannot_submit_an_action() {
        let id = Uuid::new_v4().to_string();
        let first = direct_route(&format!("saturn://route/{id}/local/chat")).unwrap();
        let second =
            direct_route(&format!("saturn://route/{id}/via%3Aoffice%20%C3%B8/chat")).unwrap();
        assert_eq!(second.machine.environment.as_deref(), Some("office ø"));
        assert_ne!(first, second);
        assert!(direct_route(&format!("saturn://route/{id}/via%3A/chat")).is_none());
        assert!(direct_route(&format!("saturn://route/{id}/local/chat?approve=true")).is_none());
        assert!(direct_route("saturn://route/unpaired/local/chat").is_none());
    }
    #[test]
    fn legacy_links_only_accept_the_exact_session_shape() {
        assert_eq!(
            session_link("saturn://session/Min%20%C3%98/demo"),
            Some(("Min Ø".into(), "demo".into()))
        );
        for link in [
            "https://example.com",
            "saturn://session/foo/bar/delete",
            "saturn://session/foo/bar?method=chat.send",
            "saturn://session/foo/%00",
        ] {
            assert!(session_link(link).is_none());
        }
    }
}
