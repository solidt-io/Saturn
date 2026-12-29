use super::*;
use chrono::{Days, Local};

pub fn period(days: u64) -> i64 {
    let now = Local::now();
    if days == 0 {
        return (now.timestamp_millis() / 3_600_000 - 23) * 3_600_000;
    }
    now.date_naive()
        .checked_sub_days(Days::new(days.saturating_sub(1)))
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .and_then(|date| date.and_local_timezone(Local).earliest())
        .map_or_else(
            || now.timestamp_millis() - 86_400_000,
            |start| start.timestamp_millis(),
        )
}

impl State {
    pub(super) fn fetch_usage(&mut self, force: bool) {
        let since = period(self.tools.days);
        self.route_job(
            false,
            move |w, m| async move {
                let (plans, spend) = tokio::join!(
                    w.request(&m, "usage.get", json!({"refresh":force})),
                    w.request(&m, "usage.spend", json!({"since":since}))
                );
                Ok((plans, spend))
            },
            |s, (plans, spend)| {
                s.tools.detail = Value::Null;
                s.tools.data = Value::Null;
                match plans {
                    Ok(value) => s.tools.detail = value,
                    Err(e) => s.tools.error = Some(e.to_string()),
                }
                match spend {
                    Ok(value) => s.tools.data = value,
                    Err(e) => s.tools.error = Some(e.to_string()),
                }
            },
        );
    }

    pub(super) fn fetch_history(&mut self) {
        let Some(name) = self.machine.as_ref().and_then(|m| m.environment.clone()) else {
            return;
        };
        if self.tools.screen == Screen::Replay {
            let session = text_field(&self.tools.selection, "id");
            self.request_tool(
                false,
                "hub.history.read",
                json!({"name":name,"session":session}),
                |s, value| s.tools.detail = value,
            );
        } else {
            self.request_tool(
                false,
                "hub.history.list",
                json!({"name":name,"includeExcluded":true}),
                |s, value| s.tools.data = value,
            );
        }
    }

    pub fn replay(&mut self, entry: Value) {
        self.tools.selection = entry;
        if self.tools.selection["excluded"] == true {
            self.tools.confirm = Some(Confirm::Exclude(false));
            return;
        }
        self.tools.screen = Screen::Replay;
        self.tools.detail = Value::Null;
        self.fetch_history();
    }

    pub(super) fn exclude_history(&mut self, excluded: bool) {
        let Some(name) = self.machine.as_ref().and_then(|m| m.environment.clone()) else {
            return;
        };
        let session = text_field(&self.tools.selection, "id");
        self.request_tool(
            true,
            "hub.history.exclude",
            json!({"name":name,"session":session,"excluded":excluded}),
            |s, _| s.navigate(Screen::History),
        );
    }

    pub fn continue_session(&mut self, session: &Value) {
        let Some(machine) = self.current() else {
            return;
        };
        if !machine
            .projects
            .contains_key(text_field(session, "projectId"))
            || text_field(session, "summaryPath").is_empty()
        {
            self.tools.error = Some("This project or summary is unavailable.".into());
            return;
        }
        if self.new.busy {
            return;
        }
        self.new_chat();
        self.new.project = text_field(session, "projectId").to_string();
        self.new.prompt = TextEdit::new(format!(
            "Continue from the attached summary of {}. ",
            text_field(session, "title")
        ));
        self.new.summary = Some(session.clone());
    }

    pub(super) fn settle_session(&mut self) {
        let Some(target) = self.active().cloned() else {
            return;
        };
        if target.machine.environment.is_some() {
            return;
        }
        self.request_tool(
            true,
            "sessions.settle",
            json!({"id":target.session}),
            move |s, _| {
                if s.active() == Some(&target) {
                    s.close_chat();
                }
                s.message = Some("Thread settled. Find it in Workspace → Settled.".into());
            },
        );
    }

    pub(super) fn chat_view(&mut self, id: String) {
        let Some(machine) = self.machine.clone() else {
            return;
        };
        self.request_tool(
            true,
            "sessions.view",
            json!({"id":id,"view":"chat"}),
            move |s, _| {
                s.wanted = Some(machine.session(id));
                s.refresh();
            },
        );
    }

    pub(super) fn suggestions(&mut self, enabled: bool) {
        let Some(target) = self.active().cloned() else {
            return;
        };
        self.request_tool(
            true,
            "chat.suggestions",
            json!({"id":target.session,"enabled":enabled}),
            move |s, _| {
                if s.active() == Some(&target) {
                    s.tools_back();
                    s.message = Some(
                        if enabled {
                            "Suggestions enabled."
                        } else {
                            "Suggestions disabled."
                        }
                        .into(),
                    );
                }
            },
        );
    }
}
