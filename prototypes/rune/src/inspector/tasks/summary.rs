//! Delegations remain reachable even when their full chat cards are hidden.
use super::*;

fn waiting(s: &State, row: &Session) -> bool {
    s.inspector
        .tasks
        .items
        .get(&row.id)
        .is_some_and(|t| t.status == TaskStatus::Waiting)
        || crate::sidebar::attention(s, row).0
}

pub(crate) fn show_card(s: &State, session: &Session) -> bool {
    s.preference("agent_cards") != "hidden" || waiting(s, session)
}

pub(crate) fn summary(s: &State) -> Option<El> {
    let active = s.active.as_ref()?;
    let owner = s.machine(active);
    let list = s
        .sessions
        .iter()
        .filter(|r| {
            !r.archived && r.parent_id.as_ref() == Some(active) && s.machine(&r.id) == owner
        })
        .collect::<Vec<_>>();
    if list.is_empty() {
        return None;
    }
    let ui = &s.inspector.tasks;
    let mut done = 0;
    let mut asking = 0;
    let mut working = 0;
    let mut failed = 0;
    for session in &list {
        if waiting(s, session) {
            asking += 1;
            continue;
        }
        match ui.items.get(&session.id).map(|t| t.status) {
            Some(TaskStatus::Done | TaskStatus::Stopped) => done += 1,
            Some(TaskStatus::Failed) => {
                done += 1;
                failed += 1;
            }
            Some(TaskStatus::Running) => working += 1,
            _ => {}
        }
    }
    let mut details = vec![];
    if working > 0 {
        details.push(format!("{working} working"));
    }
    if asking > 0 {
        details.push(format!("{asking} waiting for you"));
    }
    if failed > 0 {
        details.push(format!("{failed} failed"));
    }
    if details.is_empty() {
        details.push(
            if done == list.len() {
                "All done"
            } else {
                "Checking…"
            }
            .into(),
        );
    }
    let t = &s.theme;
    let title = format!("Agents {done}/{} finished", list.len());
    let owner = active.clone();
    let hidden = s.preference("agent_cards") == "hidden";
    let header = row()
        .key("chat-agents")
        .role("button")
        .label(&title)
        .center_y()
        .gap(8.)
        .min_w(0.)
        .grow(1.)
        .focusable(true)
        .h(30.)
        .child(icon(
            if ui.expanded { "chev-d" } else { "chev-r" },
            12.,
            t.muted,
        ))
        .child(label(&title, 12., 550., t.text))
        .child(
            label(
                details.join(" · "),
                12.,
                400.,
                if asking > 0 { t.waiting } else { t.muted },
            )
            .min_w(0.)
            .grow(1.)
            .truncate(),
        )
        .on_press(move |s: &mut State, _: &mut Tx| {
            if s.active.as_ref() == Some(&owner) {
                s.inspector.tasks.expanded = !s.inspector.tasks.expanded;
            }
        });
    let toggle = view::link(
        "chat-agent-cards",
        if hidden { "Show cards" } else { "Hide cards" },
        t,
    )
    .on_press(move |s: &mut State, tx: &mut Tx| {
        crate::settings::patch(
            s,
            "agent_cards",
            json!(if hidden { "shown" } else { "hidden" }),
            tx,
        )
    });
    let mut panel = col().w_full().gap(6.).child(
        row()
            .w_full()
            .gap(8.)
            .center_y()
            .child(header)
            .child(toggle),
    );
    if ui.expanded {
        let mut rows = col()
            .key("chat-agent-list")
            .w_full()
            .gap(6.)
            .max_h(206.)
            .scroll(ScrollSpec::default());
        for session in list {
            rows = rows.child(body(s, session, "agents", &session.id));
        }
        panel = panel.child(rows);
    }
    Some(panel)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_cards_keep_blocked_agents_and_the_parent_summary_within_their_machine() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        s.drain(&mut Tx::default());
        let mut child = s.active().unwrap().clone();
        s.sessions = vec![child.clone()];
        child.parent_id = Some(child.id.clone());
        child.id = "delegate".into();
        s.put_session("other", child.clone());
        assert!(summary(&s).is_none());
        s.put_session("", child.clone());
        assert!(summary(&s).is_some());
        assert!(show_card(&s, &child));
        crate::settings::apply(&mut s, &json!({"agent_cards":"hidden"}));
        assert!(!show_card(&s, &child));
        assert!(summary(&s).is_some());
        s.waiting.insert(child.id.clone());
        assert!(show_card(&s, &child));
    }
}
