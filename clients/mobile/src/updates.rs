//! Manual checks and optional hourly downloads from one selected Android
//! release source. Self-updates require separate consent for that source.
use super::{Connection, State, host};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use std::time::{Duration, Instant};

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub pairing: Option<String>,
    pub nightly: bool,
    pub automatic: bool,
}

impl Source {
    pub fn same(&self, machine: &Option<String>, nightly: bool) -> bool {
        &self.pairing == machine && self.nightly == nightly
    }
    pub fn name(&self, saved: &super::Saved) -> String {
        match &self.pairing {
            Some(id) => saved
                .profiles
                .iter()
                .find(|p| &p.id == id)
                .map_or_else(|| "Removed machine".into(), |p| p.name.clone()),
            None if self.nightly => "GitHub nightly".into(),
            None => "GitHub stable".into(),
        }
    }

    /// The old user-selected channel can be restored. Automatic installation
    /// always requires fresh consent in this client.
    #[cfg(any(target_os = "android", test))]
    pub fn legacy(raw: &str, saved: &super::Saved) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let url = value["url"].as_str()?;
        if value["github"] == true {
            return (url == "solidt-io/Saturn").then(|| Self {
                nightly: value["nightly"] == true,
                ..Default::default()
            });
        }
        let name = value["name"].as_str()?;
        let mut matches = saved.profiles.iter().filter(|p| {
            p.name == name
                && p.pairing().is_ok_and(|pair| {
                    pair.endpoint().trim_end_matches('/') == url.trim_end_matches('/')
                })
        });
        let profile = matches.next()?;
        matches.next().is_none().then(|| Self {
            pairing: Some(profile.id.clone()),
            ..Default::default()
        })
    }
}

impl State {
    fn watching_release(&self) -> bool {
        self.saved
            .preferences
            .updates
            .as_ref()
            .is_some_and(|watch| watch.same(&self.updates.source, self.updates.nightly))
    }

    pub fn follow_updates(&mut self, source: Option<Source>) {
        if self.updates.busy && source.is_some() {
            return;
        }
        self.updates.disarm();
        self.saved.preferences.updates = source.map(|s| Source {
            automatic: false,
            ..s
        });
        self.updates = Updates::default();
        self.next_update = None;
        self.persist();
    }

    pub fn consent_updates(&mut self, enable: bool) {
        let Some(source) = self.saved.preferences.updates.as_mut() else {
            return;
        };
        let flow = &mut self.updates;
        if !enable {
            source.automatic = false;
            flow.disarm();
            flow.status = "Automatic installation off.".into();
            self.persist();
        } else if flow.consent && !flow.busy {
            flow.consent = false;
            let id = Uuid::new_v4().to_string();
            if host::post(json!({"kind":"update","op":"consent","id":id})) {
                flow.grant = Some(id);
                flow.status = "Checking Android installation permission…".into();
            } else {
                flow.status = "Automatic installation unavailable on this device.".into();
            }
        }
    }

    pub fn poll_updates(&mut self, now: f64, tx: &mut super::Tx) -> bool {
        if !cfg!(any(target_os = "android", test))
            || self.hidden
            || self.offline
            || !self.unlocked
            || self.updates.busy
            || self.updates.consent
            || self.updates.grant.is_some()
        {
            return false;
        }
        let Some(source) = self.saved.preferences.updates.clone() else {
            return false;
        };
        if let Some(deadline) = self.next_update
            && deadline > Instant::now()
        {
            tx.wake_at(
                now + deadline
                    .saturating_duration_since(Instant::now())
                    .as_secs_f64(),
            );
            return false;
        }
        if let Some(id) = &source.pairing
            && !self.machines.iter().any(|m| {
                &m.machine.pairing == id
                    && m.machine.environment.is_none()
                    && m.connection == Connection::Ready
            })
        {
            return false;
        }
        // Leave manual offers from other channels alone until the user
        // changes selection. Never silently replace a chosen download.
        if (self.updates.offered() || self.updates.ready) && !self.watching_release() {
            return false;
        }
        self.update_check(source.pairing, source.nightly);
        true
    }

    fn update_grant(&mut self, report: &Report) -> bool {
        if self.updates.grant.as_ref() != Some(&report.id) {
            return false;
        }
        self.updates.grant = None;
        if report.event == "permitted"
            && let Some(source) = self.saved.preferences.updates.as_mut()
        {
            source.automatic = true;
            self.persist();
            self.updates.status = "Automatic installation enabled for this source.".into();
            if self.updates.ready && self.watching_release() {
                self.updates.command("arm");
            }
        } else {
            self.updates.status = if report.event == "permission" {
                "After allowing Android installs, select Enable again."
            } else {
                "Automatic installation unavailable. Use Install after verification."
            }
            .into();
        }
        true
    }
}

const BLOCK: u64 = 512 * 1024;
const MAX: u64 = 256 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    version_code: u64,
    sha256: String,
    size: u64,
}
impl Release {
    fn valid(&self) -> bool {
        (1..=2_100_000_000).contains(&self.version_code)
            && (1..=MAX).contains(&self.size)
            && self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
    fn block(&self, offset: u64) -> Option<usize> {
        (offset < self.size && offset.is_multiple_of(BLOCK))
            .then(|| (self.size - offset).min(BLOCK) as usize)
    }
}

#[derive(Default)]
pub struct Updates {
    id: String,
    source: Option<String>,
    nightly: bool,
    pub consent: bool,
    grant: Option<String>,
    release: Option<Release>,
    pub status: String,
    pub busy: bool,
    pub ready: bool,
}

#[derive(Deserialize)]
struct Report {
    kind: String,
    id: String,
    event: String,
    release: Option<Release>,
    offset: Option<u64>,
}

impl Updates {
    fn disarm(&mut self) {
        self.consent = false;
        self.grant = None;
        let _ = host::post(json!({"kind":"releaseClear"}));
    }

    pub fn offered(&self) -> bool {
        self.release.is_some() && !self.busy && !self.ready
    }

    fn fail(&mut self, detail: &str) {
        self.status = detail.to_owned();
        self.busy = false;
        self.ready = false;
        self.release = None;
        self.id.clear();
    }

    fn command(&mut self, op: &str) {
        self.busy = true;
        if !host::post(
            json!({"kind":"update","op":op,"id":self.id,"release":self.release,
            "github":self.source.is_none()}),
        ) {
            self.fail("This update source is unavailable.");
        }
    }

    pub fn download(&mut self) {
        if self.offered() {
            self.status = "Downloading and verifying…".into();
            self.command("begin");
        }
    }

    pub fn install(&mut self) {
        if self.ready && !self.busy {
            self.disarm();
            self.status = "Checking the app signature…".into();
            self.command("install");
        }
    }

    pub fn forget(&mut self, id: &str) {
        if self.source.as_deref() == Some(id) {
            self.disarm();
            *self = Self::default();
        }
    }
}

impl State {
    pub fn update_check(&mut self, machine: Option<String>, nightly: bool) {
        if self.updates.busy || self.hidden {
            return;
        }
        self.updates.disarm();
        self.next_update = Some(Instant::now() + Duration::from_secs(3600));
        let id = Uuid::new_v4().to_string();
        self.updates = Updates {
            id: id.clone(),
            source: machine.clone(),
            nightly,
            busy: true,
            status: "Checking for updates…".into(),
            ..Updates::default()
        };
        let Some(pairing) = machine else {
            self.updates
                .command(if nightly { "nightly" } else { "stable" });
            return;
        };
        let (Some(client), Some(jobs)) = (self.clients.get(&pairing).cloned(), &self.jobs) else {
            self.updates.fail("This machine is unavailable.");
            return;
        };
        if !self
            .machines
            .iter()
            .any(|m| m.machine == client.direct() && m.connection == Connection::Ready)
        {
            self.updates.fail("Reconnect to this machine first.");
            return;
        }
        jobs.run(
            async move {
                client
                    .request(&client.direct(), "android.latest", json!({}))
                    .await
            },
            move |s, result| {
                let flow = &mut s.updates;
                if flow.id != id {
                    return;
                }
                match result {
                    Ok(value) if value.is_null() => {
                        flow.fail("No build is published on this machine.")
                    }
                    Ok(value) => {
                        let Some(release) = serde_json::from_value::<Release>(value)
                            .ok()
                            .filter(Release::valid)
                        else {
                            flow.fail("Invalid Android release.");
                            return;
                        };
                        flow.release = Some(release);
                        flow.command("compare");
                    }
                    Err(_) => flow.fail("Could not check the paired release source."),
                }
            },
        );
    }

    pub fn update_event(&mut self, payload: &str) -> bool {
        let Ok(report) = serde_json::from_str::<Report>(payload) else {
            return false;
        };
        if report.kind != "updated" {
            return false;
        }
        if self.update_grant(&report) {
            return true;
        }
        let follow = self.watching_release();
        let install = follow
            && self
                .saved
                .preferences
                .updates
                .as_ref()
                .is_some_and(|v| v.automatic);
        let flow = &mut self.updates;
        if !flow.id.is_empty()
            && report.id == flow.id
            && !flow.busy
            && flow.ready
            && install
            && matches!(report.event.as_str(), "requested" | "manual")
        {
            flow.status = if report.event == "requested" {
                "Android received the update. If this version stays installed, tap Install."
            } else {
                "Automatic installation unavailable for this build. Tap Install."
            }
            .into();
            return true;
        }
        if flow.id.is_empty() || report.id != flow.id || !flow.busy {
            return true;
        }
        match report.event.as_str() {
            "current" => flow.fail("No newer compatible release is available."),
            "mismatch" => flow.fail("The build uses another signing key. Keep this installation."),
            "offered" => {
                let Some(release) = report.release.filter(Release::valid) else {
                    flow.fail("Invalid Android release.");
                    return true;
                };
                flow.status = format!(
                    "Build {} · {:.1} MiB",
                    release.version_code,
                    release.size as f64 / 1048576.
                );
                flow.release = Some(release);
                flow.busy = false;
                if follow && !self.hidden && !self.offline {
                    flow.download();
                }
            }
            "next" => {
                let (Some(pairing), Some(release), Some(offset)) =
                    (&flow.source, &flow.release, report.offset)
                else {
                    flow.fail("Unexpected update response.");
                    return true;
                };
                let (Some(client), Some(size), Some(jobs)) = (
                    self.clients.get(pairing).cloned(),
                    release.block(offset),
                    &self.jobs,
                ) else {
                    flow.fail("Interrupted download. Check for updates again to resume.");
                    return true;
                };
                let id = flow.id.clone();
                let hash = release.sha256.clone();
                flow.status = format!("Downloading · {}%", 100 * offset / release.size);
                jobs.run(async move {
                    client.request(&client.direct(), "android.read", json!({"sha256":hash,"offset":offset})).await
                }, move |s, result| {
                    let flow = &mut s.updates;
                    if flow.id != id { return; }
                    if let Ok(value) = result && let Some(data) = value.as_str()
                        && data.len() == size.div_ceil(3) * 4
                        && host::post(json!({"kind":"update","op":"append","id":id,"release":flow.release,"offset":offset,"data":data})) {
                        return;
                    }
                    flow.fail("Interrupted download. Check for updates again to resume.");
                });
            }
            "armed" | "manual" | "ready" | "permission" | "installer" if flow.release.is_some() => {
                flow.busy = false;
                flow.ready = true;
                flow.status = match report.event.as_str() {
                    "permission" => "Allow app installs, then return and tap Install.",
                    "installer" => "The Android installer opened.",
                    "armed" => "Verified. Android will try to update when you leave Saturn.",
                    "manual" => "Automatic installation unavailable for this build. Tap Install.",
                    _ => "Signature, version and package verified.",
                }
                .to_owned();
                if report.event == "ready" && install && !self.hidden {
                    flow.command("arm");
                }
            }
            _ => flow
                .fail("Update unavailable or verification failed. The installed app is unchanged."),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_release_chunks_and_stale_callbacks() {
        let mut release = Release {
            version_code: 3,
            size: BLOCK + 15,
            sha256: "af".repeat(32),
        };
        assert!(release.valid());
        assert_eq!(release.block(BLOCK), Some(15));
        assert_eq!(release.block(2), None);
        assert_eq!(release.block(BLOCK * 2), None);
        release.size = MAX + 1;
        assert!(!release.valid());
        release.size = 10;
        release.sha256 = "ab".repeat(33);
        assert!(!release.valid());
        let mut state = State::default();
        state.updates.busy = true;
        state.updates.id = "new".into();
        assert!(state.update_event(r#"{"kind":"updated","id":"old","event":"ready"}"#));
        assert!(!state.updates.ready);
        assert!(state.updates.busy);
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod policy_tests {
    use super::*;
    use crate::Saved;

    #[test]
    fn expo_source_needs_a_unique_match_and_never_grants_automatic_installation() {
        let mut saved =
            Saved::legacy(br#"[{"name":"desk","url":"ws://host","token":"one"}]"#).unwrap();
        let raw = r#"{"name":"desk","url":"ws://host","automatic":true}"#;
        let source = Source::legacy(raw, &saved).unwrap();
        assert_eq!(source.pairing.as_ref(), Some(&saved.profiles[0].id));
        assert!(!source.automatic);
        assert!(Source::legacy(r#"{"name":"desk","url":"ws://other"}"#, &saved).is_none());
        let other = crate::Pairing::new("ws://host", "two", Some("desk")).unwrap();
        saved.add(&other).unwrap();
        assert!(Source::legacy(raw, &saved).is_none());
        assert!(Source::legacy(r#"{"github":true,"url":"other/repository"}"#, &saved).is_none());
        let nightly = Source::legacy(
            r#"{"github":true,"url":"solidt-io/Saturn","nightly":true,"automatic":true}"#,
            &saved,
        )
        .unwrap();
        assert!(nightly.nightly);
        assert!(!nightly.automatic);
        let id = saved.profiles[0].id.clone();
        saved.preferences.updates = Some(source);
        saved.forget(&id);
        assert!(saved.preferences.updates.is_none());
    }

    #[test]
    fn auto_update_requires_local_consent_and_the_exact_verified_channel() {
        let mut state = State::default();
        host::recording();
        state.follow_updates(Some(Source {
            automatic: true,
            ..Default::default()
        }));
        assert!(!state.saved.preferences.updates.as_ref().unwrap().automatic);
        state.consent_updates(true);
        assert!(state.updates.grant.is_none());
        state.updates.consent = true;
        state.consent_updates(true);
        let stamp = state.updates.grant.clone().unwrap();
        let grant = json!({"kind":"updated","event":"permitted","id":stamp});
        state.follow_updates(Some(Source {
            nightly: true,
            ..Default::default()
        }));
        state.update_event(&grant.to_string());
        assert!(!state.saved.preferences.updates.as_ref().unwrap().automatic);

        state.updates.consent = true;
        state.consent_updates(true);
        let stamp = state.updates.grant.clone().unwrap();
        state.update_event(&json!({"kind":"updated","event":"permitted","id":stamp}).to_string());
        assert!(state.saved.preferences.updates.as_ref().unwrap().automatic);
        let release = json!({"versionCode":42,"size":150000,"sha256":"af".repeat(32)});
        for nightly in [false, true] {
            state.update_check(None, nightly);
            let id = state.updates.id.clone();
            host::recording();
            state.update_event(
                &json!({"kind":"updated","event":"offered","id":id,"release":release}).to_string(),
            );
            if !nightly {
                assert!(host::recording().is_empty());
                state.updates.download();
            }
            assert_eq!(host::recording().first().unwrap()["op"], "begin");
            state.update_event(&json!({"kind":"updated","event":"ready","id":"stale"}).to_string());
            assert!(host::recording().is_empty());
            state.update_event(&json!({"kind":"updated","event":"ready","id":id}).to_string());
            let commands = host::recording();
            if nightly {
                assert_eq!(commands[0]["op"], "arm");
                state.update_event(&json!({"kind":"updated","event":"manual","id":id}).to_string());
                assert!(state.updates.ready && !state.updates.busy);
                state.consent_updates(false);
                assert!(
                    host::recording()
                        .iter()
                        .any(|cmd| cmd["kind"] == "releaseClear")
                );
            } else {
                assert!(commands.is_empty());
            }
        }
    }
}
