use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Offer,
    Opening,
    Listening,
    Stopping,
    Transcribing,
    Sending,
    Waiting,
    Speaking,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    Server,
    Device,
    PhoneService,
}

pub struct Voice {
    id: String,
    pub target: Option<Target>,
    pub input: Input,
    bot: Option<String>,
    revision: u64,
    pub transcriber: Machine,
    pub phase: Phase,
    pub hands_free: bool,
    pub heard: String,
    started: Instant,
    last_tick: u64,
    users: usize,
    reply_id: Option<String>,
    said: usize,
}

impl Voice {
    pub(super) fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.started = Instant::now();
        self.last_tick = 0;
    }
    pub fn elapsed(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
}

pub fn language(code: &str) -> &str {
    match code {
        "da" => "da-DK",
        "en" => "en-US",
        tag if super::languages::valid(tag) => tag,
        _ => "",
    }
}

fn sentence(body: &str, start: usize, busy: bool) -> Option<(String, usize)> {
    let next = body.get(start..)?;
    let mut end = 0;
    for (i, c) in next.char_indices() {
        if matches!(c, '.' | '?' | '!' | '\n') || i >= 1000 {
            end = i + c.len_utf8();
            break;
        }
    }
    if end == 0 && !busy {
        end = next.len();
    }
    if end == 0 {
        return None;
    }
    Some((next[..end].trim().to_owned(), start + end))
}

impl State {
    fn voice_eligible(&self, voice: &Voice) -> bool {
        let Some(machine) = self.current() else {
            return false;
        };
        if self.hidden
            || self.offline
            || machine.connection != Connection::Ready
            || machine.project_revision != voice.revision
            || !self
                .machines
                .iter()
                .any(|m| m.machine == voice.transcriber && m.connection == Connection::Ready)
        {
            return false;
        }
        if let Some(target) = &voice.target {
            self.page == Page::Chat
                && self.active() == Some(target)
                && machine.machine == target.machine
                && self.response.is_none()
                && self.waiting().next().is_none()
                && machine
                    .sessions
                    .get(&target.session)
                    .is_some_and(|session| session.view == "chat")
                && machine
                    .chats
                    .get(&target.session)
                    .is_some_and(|v| v.ready && v.approvals.is_empty())
        } else {
            self.page == Page::Workspace
                && self.tools.confirm.is_none()
                && !self.tools.mutating
                && self.tools.owner == self.machine
                && machine.machine == voice.transcriber
                && self.tools.form.as_ref().is_some_and(|form| {
                    form.kind == tools::Kind::Run
                        && form.original["id"]
                            .as_str()
                            .is_some_and(|id| Some(id) == voice.bot.as_deref())
                })
        }
    }

    pub(super) fn voice_current(&self, id: &str) -> bool {
        self.capture
            .voice
            .as_ref()
            .is_some_and(|v| v.id == id && self.voice_eligible(v))
    }
    pub fn voice_offer(&mut self) {
        if self.capture.voice.is_some() || self.native.dictation.is_some() {
            return;
        }
        let (target, bot, transcriber) = match self.page {
            Page::Chat if self.waiting().next().is_none() => {
                let Some(target) = self.active().cloned() else {
                    return;
                };
                let machine = target.machine.clone();
                (Some(target), None, machine)
            }
            Page::Workspace => {
                let Some(form) = self
                    .tools
                    .form
                    .as_ref()
                    .filter(|v| v.kind == tools::Kind::Run)
                else {
                    return;
                };
                let Some(id) = form.original["id"].as_str() else {
                    return;
                };
                let Some(machine) = self.machine.clone() else {
                    return;
                };
                (None, Some(id.to_owned()), machine)
            }
            _ => return,
        };
        let Some(machine) = self.current() else {
            return;
        };
        let voice = Voice {
            id: ticket(),
            transcriber,
            target,
            bot,
            input: Input::Server,
            revision: machine.project_revision,
            hands_free: false,
            heard: String::new(),
            phase: Phase::Offer,
            started: Instant::now(),
            last_tick: 0,
            users: 0,
            reply_id: None,
            said: 0,
        };
        if !self.voice_eligible(&voice) {
            self.message =
                Some("Reconnect and resolve pending requests before using voice.".into());
            return;
        }
        self.stop_speech();
        self.capture.voice = Some(voice);
    }

    pub fn voice_destination(&mut self, direct: bool) {
        if let Some(v) = &mut self.capture.voice
            && v.phase == Phase::Offer
        {
            let Some(target) = &v.target else { return };
            v.input = Input::Server;
            v.transcriber = target.machine.clone();
            if direct {
                v.transcriber.environment = None;
            }
        }
    }

    pub fn voice_input(&mut self, input: Input) {
        if let Some(v) = &mut self.capture.voice
            && v.phase == Phase::Offer
        {
            v.input = input;
        }
    }

    pub fn begin_voice(&mut self, hands_free: bool) {
        let Some(voice) = self.capture.voice.as_ref() else {
            return;
        };
        if !self.voice_eligible(voice)
            || !(voice.phase == Phase::Offer
                || voice.hands_free && hands_free && voice.phase == Phase::Waiting)
        {
            return;
        }
        if hands_free
            && voice.target.as_ref().is_none_or(|target| {
                self.sending.contains(target)
                    || self
                        .current()
                        .and_then(|m| m.chats.get(&target.session))
                        .is_none_or(|v| v.busy)
            })
        {
            self.message = Some("Wait for the current turn to finish.".into());
            return;
        }
        let id = ticket();
        let device = voice.input != Input::Server;
        let online = voice.input == Input::PhoneService;
        let language = language(&self.saved.preferences.language);
        if host::post(
            json!({"kind":"beginRecording","handsFree":hands_free,"id":id,"device":device,"online":online,"language":language}),
        ) {
            let v = self.capture.voice.as_mut().unwrap();
            v.id = id;
            v.hands_free = hands_free;
            v.enter(Phase::Opening);
            self.message = None;
        } else {
            self.cancel_voice();
            self.message = Some(access());
        }
    }

    pub fn end_voice(&mut self) {
        if let Some(v) = self.capture.voice.as_mut()
            && v.phase == Phase::Listening
        {
            if host::post(json!({"kind":"endRecording","id":v.id})) {
                v.enter(Phase::Stopping);
            } else {
                self.cancel_voice();
                self.message = Some(access());
            }
        }
    }
    pub fn cancel_voice(&mut self) {
        if let Some(v) = self.capture.voice.take() {
            if matches!(v.phase, Phase::Opening | Phase::Listening | Phase::Stopping) {
                cancel(&v.id);
            }
            if v.phase == Phase::Speaking {
                self.stop_speech();
            }
        }
    }
    pub fn cut_in(&mut self) {
        let Some(v) = &self.capture.voice else { return };
        if !matches!(v.phase, Phase::Speaking | Phase::Waiting) {
            return;
        }
        if self
            .current()
            .and_then(|m| m.chats.get(&v.target.as_ref()?.session))
            .is_some_and(|v| v.busy)
        {
            self.interrupt();
        }
        self.cancel_voice();
        self.voice_offer();
    }

    pub(super) fn transcribe(&mut self, id: String, data: String) {
        let Some(v) = self.capture.voice.as_ref() else {
            return;
        };
        if v.input != Input::Server || !matches!(v.phase, Phase::Listening | Phase::Stopping) {
            return;
        }
        if data.len() > 2_560_000
            || STANDARD
                .decode(&data)
                .ok()
                .is_none_or(|bytes| bytes.len() < 64 || &bytes[4..8] != b"ftyp")
        {
            self.cancel_voice();
            self.message = Some("Invalid or empty microphone recording.".into());
            return;
        }
        let machine = v.transcriber.clone();
        let (Some(client), Some(jobs)) = (self.owner(&machine), &self.jobs) else {
            return;
        };
        let code = match self
            .saved
            .preferences
            .language
            .split('-')
            .next()
            .unwrap_or_default()
        {
            "da" => "da",
            "en" => "en",
            _ => "auto",
        };
        let args = json!({"data":data,"m4a":true,"language":code});
        self.capture
            .voice
            .as_mut()
            .unwrap()
            .enter(Phase::Transcribing);
        jobs.run(
            async move { client.request(&machine, "voice.transcribe", args).await },
            move |s, result| {
                if !s.voice_current(&id) {
                    return;
                }
                let text = match result {
                    Err(e) => {
                        s.cancel_voice();
                        s.report(e);
                        return;
                    }
                    Ok(value) => value.as_str().unwrap_or("").trim().to_owned(),
                };
                s.accept_speech(id, text);
            },
        );
    }

    pub(super) fn accept_speech(&mut self, id: String, text: String) {
        if !self.voice_current(&id) {
            return;
        }
        let v = self.capture.voice.as_ref().unwrap();
        if text.trim().is_empty() || text.len() > 16 * 1024 {
            self.cancel_voice();
            self.message = Some("No usable speech was detected.".into());
        } else if v.hands_free {
            self.send_spoken(id, text);
        } else if v.bot.is_some() {
            self.cancel_voice();
            if let Some(form) = self.tools.form.as_mut() {
                let previous = form.get("task");
                let combined = if previous.trim().is_empty()
                    || form.original["task"].as_str() == Some(previous)
                {
                    text
                } else {
                    format!("{previous}\n{text}")
                };
                form.set("task", &combined);
            }
        } else {
            self.cancel_voice();
            self.composer.insert(&text);
            self.draft_changed();
        }
    }

    fn send_spoken(&mut self, id: String, text: String) {
        let Some(target) = self.active().cloned() else {
            return;
        };
        let Some(chat) = self.current().and_then(|m| m.chats.get(&target.session)) else {
            return;
        };
        if chat.busy || self.sending.contains(&target) {
            self.cancel_voice();
            self.composer.insert(&text);
            self.message =
                Some("The agent started working. The transcript was kept in the draft.".into());
            return;
        }
        let users = chat.items.iter().filter(|v| v.kind == "user").count();
        let (Some(client), Some(jobs)) = (self.owner(&target.machine), &self.jobs) else {
            return;
        };
        let v = self.capture.voice.as_mut().unwrap();
        let revision = v.revision;
        v.enter(Phase::Sending);
        v.heard = text.clone();
        v.users = users;
        v.reply_id = None;
        v.said = 0;
        self.sending.insert(target.clone());
        jobs.run(
            async move {
                let result = client.send_if_idle(&target, &text, revision).await;
                (target, result)
            },
            move |s, (target, result)| {
                s.sending.remove(&target);
                if !s.voice_current(&id) {
                    return;
                }
                match result {
                    Ok(()) => s.capture.voice.as_mut().unwrap().enter(Phase::Waiting),
                    Err(error) => {
                        s.cancel_voice();
                        s.report(error);
                    }
                }
            },
        );
    }

    pub(super) fn poll_voice(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Some(voice) = self.capture.voice.as_ref() else {
            return false;
        };
        if !self.voice_eligible(voice) {
            self.cancel_voice();
            return true;
        }
        let phase = voice.phase;
        let elapsed = voice.elapsed();
        if phase == Phase::Offer {
            return false;
        }
        tx.wake_at(now + 0.4);
        let timeout = match phase {
            Phase::Opening | Phase::Stopping => 30,
            Phase::Listening => 65,
            Phase::Speaking => 180,
            _ => 600,
        };
        if elapsed >= timeout {
            self.cancel_voice();
            self.message =
                Some("Voice timed out. Check the conversation before trying again.".into());
            return true;
        }
        if phase == Phase::Speaking && self.native.speaking.is_none() {
            self.capture.voice.as_mut().unwrap().enter(Phase::Waiting);
            tx.request_poll();
            return true;
        }
        if phase != Phase::Waiting {
            let v = self.capture.voice.as_mut().unwrap();
            let changed = v.last_tick != elapsed;
            v.last_tick = elapsed;
            return changed;
        }
        let Some(chat) = self
            .current()
            .and_then(|m| m.chats.get(&voice.target.as_ref()?.session))
        else {
            return false;
        };
        if chat.items.iter().filter(|v| v.kind == "user").count() <= voice.users {
            return false;
        }
        let Some(latest) = chat.items.iter().rposition(|v| v.kind == "user") else {
            return false;
        };
        if chat.items[latest].content().trim() != voice.heard.trim() {
            self.cancel_voice();
            self.message = Some("Voice paused because this conversation changed.".into());
            return true;
        }
        let replies = &chat.items[latest + 1..];
        let last = voice
            .reply_id
            .as_ref()
            .and_then(|id| replies.iter().position(|v| &v.id == id))
            .unwrap_or(0);
        let mut received = false;
        for item in &replies[last..] {
            if item.kind != "assistant" || item.content().is_empty() {
                continue;
            }
            received = true;
            let skip = if voice.reply_id.as_ref() == Some(&item.id) {
                voice.said
            } else {
                0
            };
            if let Some((sentence, end)) = sentence(item.content(), skip, chat.busy) {
                let item_id = item.id.clone();
                let voice = self.capture.voice.as_mut().unwrap();
                voice.reply_id = Some(item_id);
                voice.said = end;
                if !sentence.is_empty() {
                    voice.enter(Phase::Speaking);
                    self.speak_text(sentence);
                    if self.native.speaking.is_none() {
                        self.cancel_voice();
                    }
                }
                tx.request_poll();
                return true;
            }
        }
        if !chat.busy && received {
            self.begin_voice(true);
            return true;
        }
        false
    }
}
