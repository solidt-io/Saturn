//! Stop, restart and archive require a reviewed action on a specific machine
//! and session. Closing a tab only detaches a view.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Stop,
    Restart,
    Archive,
}

impl Action {
    fn method(self) -> &'static str {
        match self {
            Self::Stop => "sessions.kill",
            Self::Restart => "sessions.restart",
            Self::Archive => "sessions.archive",
        }
    }

    fn caption(self) -> &'static str {
        match self {
            Self::Stop => "Stop thread",
            Self::Restart => "Restart",
            Self::Archive => "Archive",
        }
    }

    fn allowed(self, row: &Session) -> bool {
        !row.archived
            && match self {
                Self::Stop => row.status != SessionStatus::Exited,
                Self::Restart => row.status == SessionStatus::Exited,
                Self::Archive => true,
            }
    }
}

pub(super) struct Target {
    action: Action,
    machine: String,
    host: String,
    id: String,
    created: i64,
    view: SessionView,
    title: String,
    cwd: String,
    valid: bool,
    busy: bool,
}

impl Target {
    fn valid(&self, s: &State) -> bool {
        !s.sample
            && self.valid
            && self.machine == s.machine(&self.id)
            && s.machines
                .iter()
                .any(|m| m.key == self.machine && m.online && m.name == self.host)
            && s.sessions.iter().any(|r| {
                r.id == self.id
                    && r.created_at == self.created
                    && r.view == self.view
                    && r.title == self.title
                    && r.cwd == self.cwd
                    && self.action.allowed(r)
            })
    }
}

pub(super) fn busy(s: &State) -> bool {
    s.environments
        .process
        .as_ref()
        .is_some_and(|target| target.busy)
}

pub(super) fn disconnected(s: &mut State, machine: &str) {
    if let Some(target) = &mut s.environments.process
        && target.machine == machine
    {
        target.valid = false;
    }
}

pub(super) fn changed(s: &mut State, machine: &str, id: &str) {
    if let Some(target) = &s.environments.process
        && target.machine == machine
        && target.id == id
        && !target.valid(s)
    {
        disconnected(s, machine);
    }
}

pub(crate) fn confirm(s: &mut State, id: &str, action: Action, tx: &mut Tx) {
    if visible(s) || s.sample || !transfer::can_close(s) {
        s.error = Some("Choose a live session before managing its process.".into());
        return;
    }
    let Some(row) = s.sessions.iter().find(|r| r.id == id && action.allowed(r)) else {
        s.error = Some("This action is unavailable for the current session state.".into());
        return;
    };
    let Some(machine) = s
        .machines
        .iter()
        .find(|m| m.key == s.machine(id) && m.online)
    else {
        s.error = Some("Reconnect this machine and review its session again.".into());
        return;
    };
    let target = Target {
        action,
        machine: machine.key.clone(),
        host: machine.name.clone(),
        id: id.to_owned(),
        created: row.created_at,
        view: row.view,
        title: row.title.clone(),
        cwd: row.cwd.clone(),
        valid: true,
        busy: false,
    };
    let (waiting, running) = crate::sidebar::attention(s, row);
    let review = action != Action::Archive || (waiting || running) && s.flag("confirm_archive");
    s.environments.reset(Some(Dialog::Process));
    s.environments.process = Some(target);
    if review {
        tx.focus_when_shown("process-cancel", false);
    } else {
        submit(s, tx);
    }
}

fn submit(s: &mut State, tx: &mut Tx) {
    let Some(target) = s
        .environments
        .process
        .as_ref()
        .filter(|target| !target.busy && target.valid(s))
    else {
        return;
    };
    let (machine, id, action) = (target.machine.clone(), target.id.clone(), target.action);
    let created = target.created;
    let params = if action == Action::Archive {
        json!({"id":id,"archived":true})
    } else {
        json!({"id":id})
    };
    if let Some(target) = &mut s.environments.process {
        target.busy = true;
    }
    if matches!(action, Action::Stop | Action::Archive) {
        crate::chat::pause_queue(s, &id);
    }
    request(
        s,
        &machine.clone(),
        action.method(),
        params,
        move |s, result, tx| {
            if let Some(target) = &mut s.environments.process {
                target.busy = false;
                target.valid = false;
            }
            let result = result.and_then(|data| {
                if action == Action::Stop {
                    return Ok(());
                }
                let row: Session = serde_json::from_value(data).map_err(|e| e.to_string())?;
                if row.id != id
                    || row.created_at != created
                    || row.archived != (action == Action::Archive)
                {
                    return Err("Refresh the session after an unexpected daemon response.".into());
                }
                Ok(())
            });
            match result {
                Ok(()) => {
                    close(s, tx);
                    if action == Action::Archive {
                        crate::sidebar::archived(s, machine, id, created, tx);
                        return;
                    }
                    s.notice = Some(
                        match action {
                            Action::Stop => "Stop requested",
                            Action::Restart => "Restart requested",
                            Action::Archive => "Thread archived",
                        }
                        .into(),
                    );
                }
                Err(error) => {
                    s.environments.errors.insert(action.method().into(), error);
                }
            }
            tx.request_poll();
        },
    );
    tx.request_poll();
}

pub(super) fn view(s: &State) -> El {
    let t = &s.theme;
    let Some(target) = &s.environments.process else {
        return done(t);
    };
    let caption = target.action.caption();
    let description = match target.action {
        Action::Stop => {
            "Stop the running process. This can interrupt work in progress. The session and its history stay available."
        }
        Action::Restart if target.view == SessionView::Chat => {
            "Reopen this chat and restore its checkout if needed. The next message starts the agent."
        }
        Action::Restart => {
            "Run the original command again in this checkout. This may run the repository setup."
        }
        Action::Archive => {
            "Stop this session, archive its tasks and revoke worker grants. Automatic cleanup may remove a clean checkout. Reopen it from the project archive."
        }
    };
    let mut body = col()
        .w_full()
        .gap(10.)
        .child(title(&format!("{caption} on {}?", target.host), t))
        .child(label(&target.title, 14., 600., t.text).wrap())
        .child(mono(&target.cwd, 12., t.muted).wrap())
        .child(intro(description, t));
    let mut actions = row().w_full().gap(8.).center_y().child(spring());
    if target.busy {
        actions = actions.child(intro("Waiting for the daemon…", t));
    } else {
        actions = actions.child(pill("process-cancel", "Cancel", t, false, false).on_press(close));
        if target.valid(s) {
            actions =
                actions.child(pill("process-confirm", caption, t, false, false).on_press(submit));
        } else {
            body = body.child(
                label(
                    "Reopen the action to review the latest session state.",
                    12.,
                    500.,
                    t.error,
                )
                .wrap(),
            );
        }
    }
    body.child(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn window() -> (State, String) {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        s.drain(&mut Tx::default());
        s.sample = false;
        s.memory = None;
        s.machines = vec![crate::Machine {
            key: String::new(),
            name: "Saturn".into(),
            online: true,
        }];
        let id = s.active.clone().unwrap();
        s.sessions.iter_mut().find(|r| r.id == id).unwrap().status = SessionStatus::Running;
        (s, id)
    }

    #[test]
    fn cancellation_disconnect_and_reused_session_ids_cannot_stop_a_process() {
        let (mut s, id) = window();
        let mut tx = Tx::default();
        let initial = s.sequence;
        confirm(&mut s, &id, Action::Stop, &mut tx);
        close(&mut s, &mut tx);
        submit(&mut s, &mut tx);
        assert_eq!(s.sequence, initial);
        confirm(&mut s, &id, Action::Stop, &mut tx);
        disconnected(&mut s, "");
        submit(&mut s, &mut tx);
        assert_eq!(s.sequence, initial);
        close(&mut s, &mut tx);
        confirm(&mut s, &id, Action::Stop, &mut tx);
        s.sessions
            .iter_mut()
            .find(|r| r.id == id)
            .unwrap()
            .created_at += 1;
        submit(&mut s, &mut tx);
        assert_eq!(s.sequence, initial);
    }
    #[test]
    fn double_confirm_never_sends_twice_and_an_error_needs_a_new_review() {
        let (mut s, id) = window();
        let mut tx = Tx::default();
        let seq = s.sequence;
        confirm(&mut s, &id, Action::Restart, &mut tx);
        assert!(!visible(&s));
        confirm(&mut s, &id, Action::Archive, &mut tx);
        submit(&mut s, &mut tx);
        submit(&mut s, &mut tx);
        assert_eq!(s.sequence, seq + 1);
        let done = s.pending.remove(&s.sequence).unwrap();
        done(&mut s, Err("Unknown receipt".into()), &mut tx);
        submit(&mut s, &mut tx);
        assert_eq!(s.sequence, seq + 1);
    }
}
