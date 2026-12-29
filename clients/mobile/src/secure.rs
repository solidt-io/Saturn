//! Versioned secure storage. Read and write only on a background worker.
use rune_ui::credentials::Credentials;
use saturn_client::{Draft, Pairing, Target};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const SERVICE: &str = "dev.saturn.mobile.profiles";
const ACCOUNT: &str = "owner";
const LIMIT: usize = 60 * 1024;
const INVALID: &str = "Saved profiles could not be read. No credentials were replaced.";

#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    url: String,
    token: String,
}

impl Profile {
    pub fn from_pairing(pair: &Pairing) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: pair
                .name()
                .map(str::to_owned)
                .unwrap_or_else(|| pair.endpoint().trim_end_matches('/').to_owned()),
            url: pair.endpoint().to_owned(),
            token: pair.secret_token().to_owned(),
        }
    }

    pub fn pairing(&self) -> Result<Pairing, &'static str> {
        Pairing::new(&self.url, &self.token, Some(&self.name)).map_err(|_| INVALID)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub alerts: crate::alerts::Policy,
    pub updates: Option<crate::updates::Source>,
    pub theme: String,
    pub language: String,
    pub compact: bool,
    pub steer: Option<bool>,
    pub hide_tools: bool,
    pub hide_reasoning: bool,
    pub last: Option<Last>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Last {
    pub machine: saturn_client::Machine,
    pub project: String,
    pub agent: String,
    pub model: String,
    #[serde(default)]
    pub effort: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Saved {
    #[serde(default)]
    pub preferences: Preferences,
    version: u32,
    pub profiles: Vec<Profile>,
    pub drafts: Vec<Draft>,
    #[serde(default)]
    pub queue: Vec<crate::outbox::Queued>,
    pub active: Option<Target>,
    #[serde(default)]
    pub mode: crate::alerts::Mode,
    #[serde(default)]
    pub registrations: BTreeMap<String, String>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            version: 1,
            preferences: Preferences::default(),
            profiles: vec![],
            drafts: vec![],
            queue: vec![],
            active: None,
            mode: crate::alerts::Mode::Off,
            registrations: BTreeMap::new(),
        }
    }
}

impl Saved {
    pub fn add(&mut self, pair: &Pairing) -> Result<String, &'static str> {
        if self
            .profiles
            .iter()
            .any(|p| p.url == pair.endpoint() && p.token == pair.secret_token())
        {
            return Err("This machine is already paired.");
        }
        let profile = Profile::from_pairing(pair);
        let id = profile.id.clone();
        self.profiles.push(profile);
        if let Err(message) = self.bytes() {
            self.profiles.pop();
            return Err(message);
        }
        Ok(id)
    }

    pub fn forget(&mut self, id: &str) {
        self.registrations.remove(id);
        if self
            .preferences
            .updates
            .as_ref()
            .is_some_and(|source| source.pairing.as_deref() == Some(id))
        {
            self.preferences.updates = None;
        }
        if self
            .preferences
            .last
            .as_ref()
            .is_some_and(|last| last.machine.pairing == id)
        {
            self.preferences.last = None;
        }
        self.profiles.retain(|p| p.id != id);
        if self.profiles.is_empty() {
            self.mode = crate::alerts::Mode::Off;
        }
        self.drafts.retain(|d| d.target.machine.pairing != id);
        self.queue.retain(|q| q.target.machine.pairing != id);
        if self
            .active
            .as_ref()
            .is_some_and(|t| t.machine.pairing == id)
        {
            self.active = None;
        }
    }

    pub fn draft(&self, target: &Target) -> &str {
        self.drafts
            .iter()
            .find(|d| &d.target == target)
            .map_or("", |d| &d.text)
    }

    pub fn set_draft(&mut self, target: &Target, text: &str) {
        self.drafts.retain(|d| d.target != *target);
        if !text.is_empty() {
            self.drafts.push(Draft {
                target: target.clone(),
                text: text.to_owned(),
            });
        }
    }

    pub(crate) fn bytes(&self) -> Result<Vec<u8>, &'static str> {
        let bytes = serde_json::to_vec(self).map_err(|_| INVALID)?;
        if bytes.len() > LIMIT {
            return Err("Saved drafts are full. Shorten a draft to resume secure saving.");
        }
        Ok(bytes)
    }

    pub fn write(&self, store: &Credentials) -> Result<(), &'static str> {
        store
            .write_account(SERVICE, ACCOUNT, &self.bytes()?)
            .map_err(|_| "Secure saving failed. Unlock this device and try again.")
    }

    pub fn load(store: &Credentials) -> Result<Self, &'static str> {
        if let Some(record) = store.read_account(SERVICE, ACCOUNT).map_err(|_| INVALID)? {
            let state: Self = serde_json::from_slice(record.secret()).map_err(|_| INVALID)?;
            let mut ids = BTreeSet::new();
            for profile in &state.profiles {
                profile.pairing()?;
                if !ids.insert(profile.id.as_str()) || Uuid::parse_str(&profile.id).is_err() {
                    return Err(INVALID);
                }
            }
            let mut drafts = BTreeSet::new();
            let mut queued = BTreeSet::new();
            if record.secret().len() > LIMIT
                || state.version != 1
                || state
                    .active
                    .as_ref()
                    .is_some_and(|t| !ids.contains(t.machine.pairing.as_str()))
                || state
                    .registrations
                    .keys()
                    .any(|id| !ids.contains(id.as_str()))
                || state
                    .preferences
                    .updates
                    .as_ref()
                    .and_then(|v| v.pairing.as_ref())
                    .is_some_and(|id| !ids.contains(id.as_str()))
                || state.queue.len() > crate::outbox::MAX_PENDING
                || state.queue.iter().any(|q| {
                    !ids.contains(q.target.machine.pairing.as_str())
                        || q.text.trim().is_empty()
                        || Uuid::parse_str(&q.id).is_err()
                        || !queued.insert(q.id.as_str())
                })
                || state.drafts.iter().any(|d| {
                    !ids.contains(d.target.machine.pairing.as_str()) || !drafts.insert(&d.target)
                })
            {
                return Err(INVALID);
            }
            return Ok(state);
        }
        // Older iOS builds use the Expo SecureStore generic-password
        // service. Keep the original entry intact for rollback.
        #[cfg(target_os = "ios")]
        for service in ["app:no-auth", "app"] {
            if let Some(record) = store
                .read_account(service, "saturn.machines")
                .map_err(|_| INVALID)?
            {
                let mut saved = Self::legacy(record.secret())?;
                if let Ok(Some(voice)) = store.read_account(service, "saturn.voice") {
                    saved.legacy_voice(voice.secret());
                }
                return Ok(saved);
            }
        }
        Ok(Self::default())
    }

    #[cfg(any(target_os = "ios", target_os = "android", test))]
    pub fn legacy_voice(&mut self, bytes: &[u8]) {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes)
            && let Some(language) = value["lang"].as_str()
        {
            let tag = language.replace('_', "-");
            if crate::capture::valid_language(&tag) {
                self.preferences.language = tag;
            }
        }
    }

    #[cfg(any(target_os = "ios", target_os = "android", test))]
    pub fn legacy(bytes: &[u8]) -> Result<Self, &'static str> {
        #[derive(Deserialize)]
        struct Existing {
            url: String,
            token: String,
            name: String,
        }
        let rows: Vec<Existing> = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        let mut state = Self::default();
        for row in rows {
            let pair = Pairing::new(&row.url, &row.token, Some(&row.name)).map_err(|_| INVALID)?;
            state.add(&pair)?;
        }
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrupt_state_cannot_replace_the_last_secure_record() {
        let store = Credentials::memory();
        let bytes = br#"{"version":42,"profiles":[],"drafts":[]}"#;
        store.write_account(SERVICE, ACCOUNT, bytes).unwrap();
        assert!(Saved::load(&store).is_err());
        assert_eq!(
            store
                .read_account(SERVICE, ACCOUNT)
                .unwrap()
                .unwrap()
                .secret(),
            bytes
        );
    }
    #[test]
    fn imports_legacy_shape_and_keeps_profiles_and_drafts_isolated() {
        let original = br#"[{"name":"home","url":"ws://host","token":"first"},{"name":"home","url":"ws://other","token":"second"}]"#;
        let mut saved = Saved::legacy(original).unwrap();
        let store = Credentials::memory();
        let first = saved.profiles[0].id.clone();
        let second = saved.profiles[1].id.clone();
        let a = saved.profiles[0]
            .pairing()
            .unwrap()
            .workspace(&first, false)
            .unwrap()
            .direct()
            .session("1");
        let b = saved.profiles[1]
            .pairing()
            .unwrap()
            .workspace(&second, false)
            .unwrap()
            .direct()
            .session("1");
        saved.set_draft(&a, "æøå");
        saved.set_draft(&b, "keep");
        saved.active = Some(a.clone());
        saved.write(&store).unwrap();
        let mut restored = Saved::load(&store).unwrap();
        assert_eq!(restored.draft(&a), "æøå");
        restored.forget(&first);
        assert!(restored.active.is_none());
        assert_eq!(restored.draft(&a), "");
        assert_eq!(restored.draft(&b), "keep");
        restored.set_draft(&b, &"x".repeat(LIMIT));
        assert!(restored.write(&store).is_err());
        assert_eq!(Saved::load(&store).unwrap().draft(&b), "keep");
        assert!(Saved::legacy(br#"[{"name":"fail","url":"file:///x","token":"x"}]"#).is_err());
    }
}
