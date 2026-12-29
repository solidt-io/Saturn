use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use rune_ui::{FileHandle, PhotoPickerOptions};
use saturn_client::{Answers, ClientError, Decision, Session};
use serde_json::json;
use std::io::Read;

#[derive(Default)]
pub struct NewChat {
    pub project: String,
    pub agent: String,
    pub model: TextEdit,
    pub filter: TextEdit,
    pub browse: bool,
    pub model_limit: usize,
    pub effort: Option<(String, String)>,
    pub prompt: TextEdit,
    pub access: String,
    pub summary: Option<serde_json::Value>,
    pub busy: bool,
}

impl State {
    pub(crate) fn report(&mut self, error: ClientError) {
        self.message = Some(error.to_string());
    }

    pub fn preview_pairing(&mut self) {
        let offer = self.pair_text.expose_secret(Pairing::parse_link);
        self.pair_text.clear_and_hide();
        match offer {
            Ok(pair) => {
                self.offer = Some(pair);
                self.message = None;
            }
            Err(_) => self.message = Some("Paste a complete link from saturn pair.".into()),
        }
    }

    pub fn confirm_pairing(&mut self) {
        if !self.unlocked {
            return;
        }
        let Some(pair) = self.offer.as_ref() else {
            return;
        };
        let id = match self.saved.add(pair) {
            Ok(id) => id,
            Err(error) => {
                self.message = Some(error.into());
                return;
            }
        };
        let client = match pair.workspace(&id, true) {
            Ok(client) => client,
            Err(error) => {
                self.saved.forget(&id);
                self.report(error);
                return;
            }
        };
        self.close_chat();
        self.offer = None;
        self.wanted = None;
        self.message = None;
        self.machine = Some(client.direct());
        if let Some(jobs) = &self.jobs {
            jobs.watch(&client);
        }
        self.resume(&client);
        self.clients.insert(id, client);
        self.refresh();
        self.persist();
    }

    pub fn remove(&mut self, id: &str) {
        if self.forget.as_deref() != Some(id) {
            self.forget = Some(id.to_owned());
            return;
        }
        self.forget = None;
        if self.machine.as_ref().is_some_and(|m| m.pairing == id) {
            self.close_chat();
            self.machine = None;
        }
        if let Some(client) = self.clients.remove(id) {
            self.remove_alerts(id, client);
        }
        self.photos.retain(|t, _| t.machine.pairing != id);
        self.review.forget(id);
        if self
            .saved
            .preferences
            .updates
            .as_ref()
            .is_some_and(|v| v.pairing.as_deref() == Some(id))
        {
            self.follow_updates(None);
        }
        self.updates.forget(id);
        self.saved.forget(id);
        self.publish_alert_policy();
        host::post(json!({"kind":"forgetAlerts","pairing":id}));
        self.refresh();
        self.page = if self.clients.is_empty() {
            Page::Connect
        } else {
            Page::Machines
        };
        self.persist();
    }

    pub fn switch(&mut self, machine: Machine) {
        self.close_chat();
        self.machine = Some(machine);
        self.wanted = None;
        self.message = None;
        self.forget = None;
    }

    pub fn close_chat(&mut self) {
        self.pictures = Default::default();
        self.outbox = Default::default();
        self.cancel_voice();
        self.capture.open_voice = None;
        self.cancel_scan();
        self.tools = tools::Tools::default();
        self.legacy_route = None;
        self.notification = None;
        self.native.dictation = None;
        self.stop_speech();
        self.wanted = None;
        self.draft_changed();
        if let Some(target) = self.saved.active.take() {
            if let Some(client) = self.owner(&target.machine) {
                client.close_chat(&target);
            }
            self.persist();
        }
        self.composer = TextEdit::new("");
        self.loading = None;
        self.response = None;
        self.page = Page::Sessions;
    }

    pub fn open(&mut self, target: Target) {
        let Some(client) = self.owner(&target.machine) else {
            return;
        };
        self.close_chat();
        self.machine = Some(target.machine.clone());
        self.message = None;
        self.page = Page::Chat;
        self.history_count = 60;
        self.composer = TextEdit::new(self.saved.draft(&target));
        self.saved.active = Some(target.clone());
        self.wanted = None;
        self.persist();
        if self
            .current()
            .is_none_or(|m| m.connection != Connection::Ready)
        {
            self.wanted = Some(target);
            return;
        }
        let Some(jobs) = &self.jobs else { return };
        self.loading = Some(target.clone());
        let request = target.clone();
        jobs.run(
            async move { client.open_chat(&request).await.map(drop) },
            move |state, result| {
                if state.loading.as_ref() == Some(&target) {
                    state.loading = None;
                    if let Err(error) = result
                        && !state.hidden
                        && !state.offline
                    {
                        state.report(error);
                    }
                    state.refresh();
                }
            },
        );
    }

    pub fn new_chat(&mut self) {
        if self.new.busy {
            return;
        }
        let Some(machine) = self.current() else {
            return;
        };
        let same = self
            .saved
            .preferences
            .last
            .as_ref()
            .filter(|last| last.machine == machine.machine);
        let agents = agents::catalog(machine)
            .filter(|v| v.available())
            .map(|v| v.id)
            .collect::<Vec<_>>();
        let agent = machine.app["default_agent"]
            .as_str()
            .filter(|v| agents.contains(v))
            .or_else(|| {
                same.map(|v| v.agent.as_str())
                    .filter(|v| agents.contains(v))
            })
            .or_else(|| agents.first().copied())
            .unwrap_or_default();
        let preferred = same
            .filter(|v| v.agent == agent)
            .map(|v| v.model.as_str())
            .or_else(|| {
                machine.app["default_model"]
                    .as_str()
                    .filter(|_| machine.app["default_agent"] == agent)
            })
            .unwrap_or_default();
        let model = agents::find(machine, agent)
            .map(|a| a.initial_model(preferred))
            .unwrap_or_default();
        let effort = same
            .filter(|v| v.agent == agent && v.model == model)
            .and_then(|v| v.effort.clone())
            .map(|level| (model.clone(), level));
        let project = same
            .map(|v| &v.project)
            .filter(|v| machine.projects.contains_key(v.as_str()))
            .or_else(|| machine.projects.keys().next())
            .cloned()
            .unwrap_or_default();
        self.new = NewChat {
            project,
            agent: agent.to_string(),
            model: TextEdit::new(model),
            effort,
            ..Default::default()
        };
        self.page = Page::New;
    }

    pub fn create(&mut self) {
        let Some(machine) = self.machine.clone() else {
            return;
        };
        let (Some(client), Some(jobs)) = (self.owner(&machine), &self.jobs) else {
            return;
        };
        if let Err(message) = self.check_access() {
            self.message = Some(message.into());
            return;
        }
        let effort = self.effort().map(str::to_owned);
        let new = &mut self.new;
        if new.busy
            || new.project.is_empty()
            || new.agent.is_empty()
            || new.prompt.text.trim().is_empty()
        {
            return;
        }
        new.busy = true;
        let access = match new.access.as_str() {
            "auto" => "auto",
            "full" => "full",
            "readonly" => "readonly",
            _ => "ask",
        };
        let mut params = json!({"view":"chat","access":access,"projectId":new.project,
            "agent":new.agent,"model":new.model.text.trim(),"prompt":new.prompt.text});
        if let Some(level) = &effort {
            params["effort"] = json!(level);
        }
        if let Some(summary) = &new.summary {
            if summary["projectId"] != new.project
                || summary["summaryPath"].as_str().is_none_or(str::is_empty)
            {
                new.busy = false;
                self.message = Some("The summary no longer belongs to this project.".into());
                return;
            }
            params["attachments"] = json!([{"kind":"file","label":format!("Settled · {}",summary["title"].as_str().unwrap_or_default()),"value":summary["summaryPath"]}]);
            if let Some(branch) = summary["branch"].as_str() {
                params["branch"] = json!(branch);
            }
        }
        let last = secure::Last {
            machine: machine.clone(),
            project: new.project.clone(),
            agent: new.agent.clone(),
            model: new.model.text.trim().to_owned(),
            effort,
        };
        let selected = machine.clone();
        jobs.run(
            async move {
                let value = client.request(&selected, "compose.start", params).await?;
                serde_json::from_value::<Session>(value)
                    .map_err(|_| ClientError::Invalid("created session"))
            },
            move |s, result| {
                s.new.busy = false;
                if s.machine.as_ref() != Some(&machine) {
                    return;
                }
                match result {
                    Ok(session) => {
                        s.new = NewChat::default();
                        s.saved.preferences.last = Some(last);
                        s.persist();
                        if s.page == Page::New {
                            s.wanted = Some(machine.session(session.id));
                            s.refresh();
                        }
                    }
                    Err(error) => s.report(error),
                }
            },
        );
    }

    pub fn send(&mut self) {
        self.draft_changed();
        let Some(target) = self.active().cloned() else {
            return;
        };
        let (Some(client), Some(jobs)) = (self.owner(&target.machine), &self.jobs) else {
            return;
        };
        let text = self.composer.text.clone();
        let images = self.photos.get(&target).cloned().unwrap_or_default();
        if !images.is_empty()
            && self
                .agent_for_chat(&target)
                .is_some_and(|a| a.provider() && !a.has("images"))
        {
            self.message = Some(
                "This agent cannot receive images. Remove the attachments to send this draft."
                    .into(),
            );
            return;
        }
        if text.trim().is_empty() && images.is_empty() || !self.sending.insert(target.clone()) {
            return;
        }
        self.message = None;
        let request = target.clone();
        jobs.run(
            async move {
                let result = client.send_images(&request, &text, &images).await;
                (result, text, images)
            },
            move |s, (result, text, images)| {
                s.sending.remove(&target);
                match result {
                    Ok(()) => {
                        if s.saved.draft(&target) == text {
                            s.saved.set_draft(&target, "");
                            if s.active() == Some(&target) && s.composer.text == text {
                                s.composer = TextEdit::new("");
                            }
                            s.persist();
                        }
                        if s.photos.get(&target) == Some(&images) {
                            s.photos.remove(&target);
                        }
                    }
                    Err(error) if s.active() == Some(&target) => s.report(error),
                    _ => (),
                }
            },
        );
    }

    pub fn interrupt(&self) {
        let Some(target) = self.active().cloned() else {
            return;
        };
        if self
            .agent_for_chat(&target)
            .is_some_and(|a| a.provider() && !a.has("interrupt"))
        {
            return;
        }
        if let (Some(client), Some(jobs)) = (self.owner(&target.machine), &self.jobs) {
            jobs.run(
                async move { client.interrupt(&target).await },
                |s, result| {
                    if let Err(error) = result {
                        s.report(error);
                    }
                },
            );
        }
    }

    pub fn resolve(&mut self, prompt: PendingApproval, choice: Option<Decision>) {
        if self.deciding.is_some() || self.active() != Some(prompt.target()) {
            return;
        }
        let Some(response) = self.response.as_mut().filter(|r| r.prompt == prompt) else {
            return;
        };
        let mut answers = Answers::new();
        if choice.is_none() {
            for q in &prompt.approval().questions {
                let mut values: Vec<_> = response
                    .choices
                    .get(&q.id)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect();
                if let Some(edit) = response.fields.get(&q.id)
                    && !edit.text.trim().is_empty()
                {
                    values.push(edit.text.clone());
                }
                if let Some(secret) = response.secrets.get(&q.id)
                    && !secret.is_empty()
                {
                    values.push(secret.expose_secret(str::to_owned));
                }
                if values.is_empty() || !q.multi && values.len() > 1 {
                    self.message = Some("Check the answers to all questions.".into());
                    return;
                }
                answers.insert(q.id.clone(), values);
            }
            for secret in response.secrets.values_mut() {
                secret.clear_and_hide();
            }
        }
        let (Some(client), Some(jobs)) = (self.owner(&prompt.target().machine), &self.jobs) else {
            return;
        };
        self.deciding = Some(prompt.clone());
        jobs.run(
            async move {
                match choice {
                    Some(choice) => client.approve(&prompt, choice).await,
                    None => client.answer(&prompt, &answers).await,
                }
            },
            |s, result| {
                s.deciding = None;
                if let Err(error) = result {
                    s.report(error);
                }
                s.refresh();
            },
        );
    }

    pub fn pick_image(&self, tx: &mut Tx) {
        let Some(target) = self.active().cloned() else {
            return;
        };
        tx.pick_photos(PhotoPickerOptions::new(), move |s: &mut Self, answer, _| {
            let entries = match answer {
                Ok(Some(files)) => files,
                Ok(None) => return,
                Err(_) => {
                    s.message = Some("The photo picker is unavailable.".into());
                    return;
                }
            };
            let (Some(file), Some(jobs)) = (entries.into_iter().next(), &s.jobs) else {
                return;
            };
            jobs.run(
                async move { tokio::task::spawn_blocking(move || image(file)).await },
                move |s, result| {
                    if s.active() != Some(&target) {
                        return;
                    }
                    match result {
                        Ok(Ok(image)) => {
                            let items = s.photos.entry(target).or_default();
                            let size = items.iter().map(|i| i.data.len()).sum::<usize>()
                                + image.data.len();
                            if items.len() >= 10 || size > 14 * 1024 * 1024 {
                                s.message = Some("This message has too many attachments.".into());
                            } else {
                                items.push(image);
                            }
                        }
                        _ => {
                            s.message = Some("Select a PNG, JPEG, GIF or WebP under 5 MiB.".into())
                        }
                    }
                },
            );
        });
    }
}

fn image(file: FileHandle) -> Result<ImageUpload, ()> {
    let mut bytes = vec![];
    file.reader()
        .map_err(|_| ())?
        .take(5 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() > 5 * 1024 * 1024 {
        return Err(());
    }
    let media = match &bytes[..] {
        [137, 80, 78, 71, 13, 10, 26, 10, ..] => "image/png",
        [255, 216, 255, ..] => "image/jpeg",
        [71, 73, 70, 56, ..] => "image/gif",
        [82, 73, 70, 70, _, _, _, _, 87, 69, 66, 80, ..] => "image/webp",
        _ => return Err(()),
    };
    Ok(ImageUpload {
        media_type: media.into(),
        data: STANDARD.encode(bytes),
    })
}
