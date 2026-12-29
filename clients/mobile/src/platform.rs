//! Platform input returns to the same conversation which requested it.
//! Dictation edits a local draft. Only the Send button submits a turn.
use crate::{Page, State, host};
use saturn_client::Target;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[derive(Default)]
pub struct Native {
    pub inbox: Option<std::sync::mpsc::Receiver<String>>,
    pub dictation: Option<(String, Target)>,
    pub speaking: Option<String>,
    pub recovery: Option<String>,
    #[cfg(any(target_os = "ios", test))]
    pub speech: Option<rune_speech::Speech>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Event {
    Voice {
        id: String,
        text: Option<String>,
        error: Option<bool>,
    },
    Spoken {
        id: String,
        error: bool,
    },
    Recovered {
        id: String,
        records: Option<String>,
        updates: Option<String>,
        voice: Option<String>,
    },
}

impl State {
    pub fn platform_event(&mut self, payload: &str) {
        if self.capture_event(payload) || self.update_event(payload) {
            return;
        }
        let Ok(event) = serde_json::from_str::<Event>(payload) else {
            self.alert_event(payload);
            return;
        };
        match event {
            Event::Voice { id, text, error } => {
                let Some((request, target)) = self.native.dictation.as_ref() else {
                    return;
                };
                if *request != id {
                    return;
                }
                let valid = self.active() == Some(target) && self.page == Page::Chat;
                self.native.dictation = None;
                if !valid {
                    return;
                }
                if error == Some(true) {
                    self.message = Some("Speech input is unavailable on this device.".into());
                } else if let Some(text) = text
                    && !text.trim().is_empty()
                    && text.len() <= 16 * 1024
                {
                    self.composer.insert(text.trim());
                    self.draft_changed();
                }
            }
            Event::Spoken { id, error } if self.native.speaking.as_ref() == Some(&id) => {
                self.native.speaking = None;
                if error {
                    self.cancel_voice();
                    self.message = Some("Voice playback is unavailable.".into());
                }
            }
            Event::Recovered {
                id,
                records,
                updates,
                voice,
            } if self.native.recovery.as_ref() == Some(&id) => {
                self.native.recovery = None;
                if !self.unlocked
                    || !self.clients.is_empty()
                    || self.offer.is_some()
                    || self.page != Page::Connect
                {
                    return;
                }
                #[cfg(any(target_os = "android", test))]
                if let Some(mut saved) = records
                    .as_deref()
                    .and_then(|v| crate::Saved::legacy(v.as_bytes()).ok())
                    .filter(|s| !s.profiles.is_empty())
                {
                    if let Some(raw) = voice.as_ref() {
                        saved.legacy_voice(raw.as_bytes());
                    }
                    saved.preferences.updates = updates
                        .as_deref()
                        .and_then(|raw| crate::updates::Source::legacy(raw, &saved));
                    self.page = Page::Sessions;
                    self.loaded(Ok(saved));
                    self.persist();
                    self.message = Some("Recovered your saved machines.".into());
                    return;
                }
                let _ = (records, updates, voice);
                self.message = Some(
                    "Cannot recover machines here. The original profiles are unchanged.".into(),
                );
            }
            _ => {}
        }
    }

    pub fn recover(&mut self) {
        if self.native.recovery.is_some() || !self.unlocked || !self.clients.is_empty() {
            return;
        }
        let id = Uuid::new_v4().to_string();
        if host::post(json!({"kind":"recover", "id":id})) {
            self.native.recovery = Some(id);
        } else {
            self.message = Some("Machine recovery is unavailable.".into());
        }
    }

    pub fn dictate(&mut self) {
        let Some(target) = self.active().cloned() else {
            return;
        };
        if self.native.dictation.is_some() {
            return;
        }
        let id = Uuid::new_v4().to_string();
        let language = crate::capture::language(&self.saved.preferences.language);
        if host::post(json!({"kind":"dictate", "id":id, "language":language})) {
            self.native.dictation = Some((id, target));
        } else {
            self.message = Some("Speech input is unavailable on this device.".into());
        }
    }

    pub fn read_aloud(&mut self) {
        if self.native.speaking.is_some() {
            self.stop_speech();
            return;
        }
        let Some(message) = self
            .active()
            .and_then(|t| self.current()?.chats.get(&t.session))
            .and_then(|c| {
                c.items
                    .iter()
                    .rev()
                    .find(|i| i.kind == "assistant" && !i.content().is_empty())
            })
        else {
            return;
        };
        if self.capture.voice.is_some() {
            self.cancel_voice();
            return;
        }
        self.speak_text(message.content().chars().take(1800).collect::<String>());
    }

    pub fn speak_text(&mut self, text: String) {
        let language = crate::capture::language(&self.saved.preferences.language);
        let id = Uuid::new_v4().to_string();
        #[cfg(any(target_os = "ios", test))]
        if let Some(speech) = &self.native.speech {
            speech.speak(
                text,
                &rune_speech::SpeechOptions::default().language(language),
            );
            self.native.speaking = Some(id);
            return;
        }
        if host::post(json!({"kind":"speak", "id":id, "text":text,"language":language})) {
            self.native.speaking = Some(id);
        } else {
            self.message = Some("Voice playback is unavailable.".into());
        }
    }

    pub fn stop_speech(&mut self) {
        if self.native.speaking.take().is_none() {
            return;
        }
        #[cfg(any(target_os = "ios", test))]
        if let Some(speech) = &self.native.speech {
            speech.stop();
            return;
        }
        host::post(json!({"kind":"silence"}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_client::Machine;
    #[test]
    fn speech_cannot_send_or_cross_a_session_boundary() {
        let machine = Machine {
            pairing: "a".into(),
            environment: Some("work".into()),
        };
        let target = machine.session("chat");
        let mut state = State {
            page: Page::Chat,
            ..State::default()
        };
        state.saved.active = Some(target.clone());
        state.native.dictation = Some(("first".into(), target.clone()));
        state.platform_event(r#"{"kind":"voice","id":"other","text":"ignored"}"#);
        assert!(state.composer.text.is_empty());
        state.platform_event(r#"{"kind":"voice","id":"first","text":"Hej Ø"}"#);
        assert_eq!(state.saved.draft(&target), "Hej Ø");
        assert!(state.sending.is_empty());
        state.platform_event(r#"{"kind":"voice","id":"first","text":"replay"}"#);
        state.native.dictation = Some(("second".into(), target.clone()));
        state.saved.active = Some(machine.session("second"));
        state.platform_event(r#"{"kind":"voice","id":"second","text":"ignored"}"#);
        assert_eq!(state.composer.text, "Hej Ø");
    }
}
