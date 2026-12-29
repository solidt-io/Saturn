//! New-thread modes. Terminal commands are built by the owning daemon from
//! its configured CLI template, never interpreted or executed by the UI.
use super::*;
use saturn_base::protocol::ChatDriver;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Chat,
    Plan,
    Terminal,
}

impl Mode {
    pub(super) fn supports(self, agent: &AgentDef) -> bool {
        match self {
            Self::Plan => matches!(
                agent.chat,
                Some(ChatDriver::Claude | ChatDriver::Pi | ChatDriver::Codex)
            ),
            Self::Chat => agent.chat.is_some(),
            Self::Terminal => {
                agent.chat != Some(ChatDriver::Provider) && !agent.run.trim().is_empty()
            }
        }
    }

    pub(super) fn allows(self, agent: &AgentDef, level: &str) -> bool {
        if self == Self::Terminal {
            if level == "readonly" {
                return false;
            }
            if agent.chat.is_none() {
                return level == "ask";
            }
        }
        allowed(agent, level)
    }

    pub(super) fn choose(self, d: &mut Dialog) {
        d.choice.picker = None;
        d.choice.mode = self;
        d.error = None;
        // Never silently substitute a different model while toggling Plan.
        // CLI-only and packaged agents each appear in their supported view.
        if let Some(selected) = d
            .agents
            .iter()
            .find(|a| a.name == d.choice.agent && self.supports(a))
        {
            if !self.allows(selected, ACCESS[d.choice.access]) {
                d.choice.access = 1;
            }
        } else if let Some(i) = d.agents.iter().position(|a| self.supports(a)) {
            select_agent(d, i);
        } else {
            d.choice.agent.clear();
            d.choice.effort = None;
            d.choice.model.clear();
            d.error = Some(
                match self {
                    Self::Terminal => "No installed terminal agents on this machine.",
                    Self::Chat => "No installed chat agents on this machine.",
                    Self::Plan => "Plan mode requires Claude, Pi or Codex chat.",
                }
                .into(),
            );
        }
    }
}

pub(super) fn modes(s: &State) -> El {
    let t = &s.theme;
    let d = &s.ui.dialog;
    let mut bar = row().w_full().gap(5.).center_y().flex_wrap();
    for (mode, key, title) in [
        (Mode::Chat, "dialog-chat", "Chat"),
        (Mode::Terminal, "dialog-terminal", "Terminal"),
        (Mode::Plan, "dialog-plan", "Plan"),
    ] {
        if mode == Mode::Plan
            && d.choice.mode != Mode::Plan
            && !d
                .agents
                .iter()
                .any(|a| a.name == d.choice.agent && mode.supports(a))
        {
            continue;
        }
        let active = mode == d.choice.mode;
        let item = row()
            .key(key)
            .label(title)
            .role("button")
            .focusable(true)
            .center()
            .h(29.)
            .px(13.)
            .radius(8.)
            .fill(c(if active { t.selected } else { t.panel }))
            .hover(c(t.hover))
            .child(label(
                title,
                13.,
                500.,
                if active { t.text } else { t.muted },
            ))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                mode.choose(&mut s.ui.dialog);
                tx.focus_when_shown("dialog-input", false);
                tx.request_poll();
            });
        bar = bar.child(item);
    }
    if d.choice.mode == Mode::Plan {
        bar = bar.child(
            label(
                "Read only · Inspect and plan without editing files.",
                12.,
                450.,
                t.accent,
            )
            .wrap(),
        );
    }
    bar
}

#[derive(Default)]
pub(super) struct Preview {
    // Match the exact input before displaying an asynchronous reply. Keep only
    // the latest request and do not allocate another prompt on every frame.
    params: Value,
    due: Option<f64>,
    in_flight: Option<u64>,
    display: Option<Result<String, String>>,
}

impl Preview {
    fn matches(&self, d: &Dialog) -> bool {
        let c = &d.choice;
        d.kind == Kind::Thread
            && c.mode == Mode::Terminal
            && !c.agent.is_empty()
            && self.params["agent"] == c.agent
            && self.params["model"] == c.model.text.trim()
            && self.params["prompt"] == d.body.text.trim()
            && self.params["attachments"] == json!(d.summary.as_slice())
            && self.params["access"] == ACCESS[c.access]
            && self.params["effort"].as_str() == effort(d).map(|v| v.as_str())
    }
}

fn effort(d: &Dialog) -> Option<saturn_base::protocol::Effort> {
    let c = &d.choice;
    c.effort.filter(|level| {
        d.agents
            .iter()
            .find(|a| a.name == c.agent)
            .is_some_and(|a| a.effort_options(&c.model.text).contains(level))
    })
}

pub(in crate::view::dialog) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let d = &mut s.ui.dialog;
    let c = &d.choice;
    if d.kind != Kind::Thread
        || c.mode != Mode::Terminal
        || c.agent.is_empty()
        || d.busy
        || !d
            .agents
            .iter()
            .any(|a| a.name == c.agent && c.mode.supports(a))
    {
        d.choice.preview = Preview::default();
        return false;
    }
    if !c.preview.matches(d) {
        let params = json!({"agent":c.agent,"model":c.model.text.trim(),"prompt":d.body.text.trim(),
            "access":ACCESS[c.access],"effort":effort(d),"attachments":d.summary.as_slice()});
        d.choice.preview = Preview {
            params,
            due: Some(now + 0.12),
            ..Default::default()
        };
        tx.wake_after(Duration::from_millis(125));
        return true;
    }
    let Some(at) = c.preview.due else {
        return false;
    };
    if now < at {
        tx.wake_after(Duration::from_secs_f64(at - now));
        return false;
    }
    let host = d.host.clone();
    let generation = d.generation;
    let ticket = s.sequence;
    let preview = &mut d.choice.preview;
    preview.due = None;
    preview.in_flight = Some(ticket);
    let params = preview.params.clone();
    s.request(&host, "compose.preview", params, move |s, result, _| {
        let d = &mut s.ui.dialog;
        if d.generation != generation
            || d.choice.preview.in_flight != Some(ticket)
            || !d.choice.preview.matches(d)
        {
            return;
        }
        let preview = &mut d.choice.preview;
        preview.in_flight = None;
        preview.display = Some(result.and_then(|v| {
            v["display"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "The host returned no command preview.".to_owned())
        }));
    });
    tx.request_poll();
    false
}

pub(in crate::view::dialog) fn render(s: &State) -> Option<El> {
    let t = &s.theme;
    let d = &s.ui.dialog;
    if d.kind != Kind::Thread || d.choice.mode != Mode::Terminal || d.choice.agent.is_empty() {
        return None;
    }
    let preview = &d.choice.preview;
    let result = preview.display.as_ref().filter(|_| preview.matches(d));
    let (display, color) = match result {
        Some(Ok(text)) => (text.as_str(), t.text),
        Some(Err(error)) => (error.as_str(), t.error),
        None => ("Preparing command…", t.muted),
    };
    let mut head = row()
        .w_full()
        .center_y()
        .child(label("Command preview", 12., 500., t.muted));
    if !d.files.items.is_empty() {
        head=head.child(label(" · Staged file paths are added at launch.",12.,400.,t.muted).wrap());
    }
    if matches!(result, Some(Ok(_))) {
        head = head.child(spring()).child(
            row()
                .key("dialog-copy-preview")
                .label("Copy command")
                .role("button")
                .focusable(true)
                .px(8.)
                .h(23.)
                .radius(6.)
                .hover(c(t.hover))
                .center()
                .child(label("Copy command", 12., 500., t.accent))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    let d = &s.ui.dialog;
                    if let Some(Ok(display)) = &d.choice.preview.display
                        && d.choice.preview.matches(d)
                    {
                        tx.copy(display);
                    }
                }),
        );
    }
    // Rendering a very long prompt in full can stall text shaping. Copy still
    // yields the complete host-supplied command.
    let line = if display.len() > 4096 {
        format!("{}…", &display[..display.floor_char_boundary(4096)])
    } else {
        display.to_owned()
    };
    Some(
        col()
            .w_full()
            .gap(5.)
            .px(10.)
            .py(7.)
            .radius(8.)
            .fill(c(t.background))
            .child(head)
            .child(
                col()
                    .w_full()
                    .max_h(78.)
                    .scroll(ScrollSpec::default())
                    .child(
                        style::mono(&line, 12., color)
                            .key("dialog-command-preview")
                            .role("status")
                            .label(line.clone())
                            .wrap_anywhere(),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dialog() -> Dialog {
        let mut d = Dialog {
            kind: Kind::Thread,
            ..Default::default()
        };
        d.choice.git = Some(true);
        d.choice.worktree = true;
        d.choice.branch = TextEdit::new("main");
        d.project = "@1:project".into();
        d.agents=serde_json::from_value(json!([
            {"name":"demo-cli","run":"demo {prompt}","models":[]},
            {"name":"codex","run":"codex {model} {prompt}","chat":"codex","models":["custom-model"]},
            {"name":"vibe","run":"","chat":"provider","models":["mistral"]}
        ])).unwrap();
        Mode::Chat.choose(&mut d);
        d
    }
    #[test]
    fn plain_folders_suppress_git_options_without_losing_preference() {
        let mut d = dialog();
        assert_eq!(params(&d).unwrap()["base"], "main");
        d.choice.git = None;
        assert!(params(&d).is_err());
        d.choice.git = Some(false);
        let plain = params(&d).unwrap();
        assert_eq!(plain["worktree"], false);
        assert!(plain["branch"].is_null() && plain["base"].is_null());
        d.choice.git = Some(true);
        assert_eq!(params(&d).unwrap()["worktree"], true);
        d.choice.worktree = false;
        assert_eq!(params(&d).unwrap()["branch"], "main");
    }
    #[test]
    fn only_supported_modes_can_launch_and_plan_keeps_future_access() {
        let mut d = dialog();
        Mode::Plan.choose(&mut d);
        assert_eq!(method(&d), "compose.plan");
        let p = params(&d).unwrap();
        assert_eq!(p["agent"], "codex");
        assert_eq!(p["access"], "auto");
        assert_eq!(p["view"], "chat");
        d.choice.agent = "vibe".into();
        assert!(params(&d).is_err());
        Mode::Chat.choose(&mut d);
        assert_eq!(params(&d).unwrap()["access"], "ask");
        Mode::Terminal.choose(&mut d);
        let p = params(&d).unwrap();
        assert_eq!(p["view"], "terminal");
        assert_eq!(p["agent"], "demo-cli");
        assert_eq!(method(&d), "compose.start");
        d.choice.access = 2;
        assert!(params(&d).is_err());
        d.choice.agent = "vibe".into();
        assert!(params(&d).is_err());
    }
    #[test]
    fn command_preview_never_shows_text_from_a_different_prompt_or_view() {
        let mut d = dialog();
        Mode::Terminal.choose(&mut d);
        d.body = TextEdit::new("check");
        let preview = Preview {
            params: json!({"agent":"codex","prompt":"check","access":"auto","model":"custom-model","attachments":[]}),
            ..Default::default()
        };
        assert!(preview.matches(&d));
        d.summary=Some(saturn_base::protocol::Attachment{
            kind:saturn_base::protocol::AttachmentKind::File,
            label:"Settled".into(),value:"summary.md".into(),
        });
        assert!(!preview.matches(&d));
        d.summary=None;
        d.body.insert(" more");
        assert!(!preview.matches(&d));
        d.body = TextEdit::new("check");
        Mode::Chat.choose(&mut d);
        assert!(!preview.matches(&d));
    }
}
