//! Server-side eligibility keeps reviews independent of clock skew. Old
//! daemons still support preferences but never receive an unbounded cleanup.
use super::*;
use controls::{group, pill, section};

#[derive(Default)]
pub(super) struct Manager {
    machine: String,
    snapshot: Option<Snapshot>,
    confirming: bool,
    outcome: Option<String>,
}

struct Snapshot {
    all: Worktrees,
    review: Option<Worktrees>,
}

fn decode(data: Value) -> Result<Snapshot, String> {
    let parse = |v| serde_json::from_value::<Worktrees>(v).map_err(|e| e.to_string());
    let review = data.get("review").cloned().map(parse).transpose()?;
    let all = parse(data)?;
    if let Some(review) = &review
        && (review.cleanup != all.cleanup
            || review.idle_days != all.idle_days
            || review
                .list
                .iter()
                .any(|w| w.sessions != 0 || w.dirty || !all.list.contains(w)))
    {
        return Err(
            "Worktree review did not match the current list. Refresh and try again.".into(),
        );
    }
    Ok(Snapshot { all, review })
}

pub(super) fn open(s: &mut State, machine: String, tx: &mut Tx) {
    s.settings.worktrees = Manager {
        machine,
        ..Default::default()
    };
    refresh(s, tx);
}

pub(crate) fn disconnected(s: &mut State, machine: &str) {
    if s.settings.tab != "worktrees" || s.settings.worktrees.machine != machine {
        return;
    }
    s.settings.request = s.settings.request.wrapping_add(1);
    s.settings.loading = false;
    s.settings.worktrees = Manager {
        machine: machine.into(),
        ..Default::default()
    };
    s.settings.error =
        Some("The connection changed. Reconnect and refresh to review this machine.".into());
}

fn current(s: &State, id: u64) -> bool {
    s.settings.request == id && s.page == "settings" && s.settings.tab == "worktrees"
}
fn available(s: &State) -> bool {
    s.sample
        || s.machines
            .iter()
            .any(|m| m.key == s.settings.worktrees.machine && m.online)
}

fn refresh(s: &mut State, tx: &mut Tx) {
    fetch(s, "worktrees.list", json!({}), tx);
}

fn update(s: &mut State, params: Value, tx: &mut Tx) {
    if !s.settings.loading && !s.settings.worktrees.confirming {
        s.settings.worktrees.outcome = None;
        fetch(s, "worktrees.set", params, tx);
    }
}

fn next(s: &mut State) -> u64 {
    s.settings.request = s.settings.request.wrapping_add(1);
    s.settings.loading = true;
    s.settings.error = None;
    s.settings.worktrees.confirming = false;
    s.settings.request
}

fn fetch(s: &mut State, method: &'static str, mut params: Value, tx: &mut Tx) {
    let machine = s.settings.worktrees.machine.clone();
    if !available(s) {
        disconnected(s, &machine);
        return;
    }
    let id = next(s);
    params["review"] = true.into();
    s.request(&machine, method, params, move |s, r, _| {
        if !current(s, id) {
            return;
        }
        s.settings.loading = false;
        match r.and_then(decode) {
            Ok(snapshot) => s.settings.worktrees.snapshot = Some(snapshot),
            Err(message) => {
                s.settings.worktrees.snapshot = None;
                s.settings.error = Some(message);
            }
        }
    });
    tx.request_poll();
}

fn review(s: &mut State, tx: &mut Tx) {
    if !s.sample
        && !s.settings.loading
        && available(s)
        && s.settings
            .worktrees
            .snapshot
            .as_ref()
            .and_then(|w| w.review.as_ref())
            .is_some_and(|r| !r.list.is_empty())
    {
        s.settings.worktrees.confirming = true;
        tx.focus_when_shown("worktree-cancel", false);
    }
}

fn clean(s: &mut State, tx: &mut Tx) {
    let manager = &s.settings.worktrees;
    if s.sample
        || !current(s, s.settings.request)
        || s.settings.loading
        || !manager.confirming
        || !available(s)
    {
        return;
    }
    let Some(review) = manager
        .snapshot
        .as_ref()
        .and_then(|w| w.review.as_ref())
        .filter(|r| !r.list.is_empty())
    else {
        return;
    };
    let params = json!({"review":review});
    let count = review.list.len();
    let machine = manager.machine.clone();
    let id = next(s);
    s.settings.worktrees.snapshot = None;
    s.settings.worktrees.outcome = None;
    s.request(&machine, "worktrees.clean", params, move |s, r, tx| {
        if !current(s, id) {
            return;
        }
        s.settings.loading = false;
        match r {
            Ok(data) if data["removed"].is_array() => {
                let removed = data["removed"].as_array().unwrap().len();
                s.settings.worktrees.outcome =
                    Some(format!("Removed {removed} of {count} reviewed worktrees."));
                refresh(s, tx);
            }
            Ok(_) => {
                s.settings.error =
                    Some("The result is unknown. Refresh before trying again.".into())
            }
            Err(message) => s.settings.error = Some(message),
        }
    });
    tx.request_poll();
}

pub(super) fn render(s: &State) -> El {
    let t = &s.theme;
    let ui = &s.settings.worktrees;
    let mut body=col().w_full().gap(12.).child(section(t,"Worktree cleanup",
        "Open sessions and uncommitted changes protect a checkout. Cleanup removes merged checkouts and branches. Idle checkouts keep their unmerged branches."));
    let mut hosts = row().w_full().gap(6.).center_y().flex_wrap();
    for (i, m) in s.machines.iter().enumerate() {
        let key = m.key.clone();
        let host = pill(
            t,
            &format!("worktree-host-{i}"),
            &m.name,
            m.key == ui.machine,
        )
        .on_press(move |s: &mut State, tx: &mut Tx| open(s, key.clone(), tx));
        hosts = hosts.child(if m.online {
            host
        } else {
            host.inert().group_opacity(0., 0.4)
        });
    }
    let refresh = pill(t, "worktree-refresh", "Refresh", false).on_press(refresh);
    hosts = hosts.child(if available(s) && !s.settings.loading {
        refresh
    } else {
        refresh.inert()
    });
    body = body.child(hosts);
    if let Some(text) = &ui.outcome {
        body = body.child(label(text, 13., 500., t.muted).wrap());
    }
    let Some(snapshot) = &ui.snapshot else {
        return body;
    };
    let all = &snapshot.all;
    let cleanup = all.cleanup;
    let review = snapshot.review.as_ref();
    let candidates = review.map_or(&[][..], |r| r.list.as_slice());
    let entries = if ui.confirming { candidates } else { &all.list };
    if !ui.confirming {
        let controls = group(t)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(12.)
                    .child(label("Automatic cleanup", 14., 500., t.text).grow(1.))
                    .child(
                        pill(
                            t,
                            "worktree-toggle",
                            if cleanup { "On" } else { "Off" },
                            cleanup,
                        )
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            update(s, json!({"cleanup":!cleanup}), tx)
                        }),
                    ),
            )
            .child(
                label(
                    "Remove unmerged checkouts after this many idle days",
                    13.,
                    400.,
                    t.muted,
                )
                .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.)
                    .flex_wrap()
                    .children([0, 1, 3, 7, 14, 30].map(|days| {
                        let title = if days == 0 {
                            "Never".into()
                        } else {
                            days.to_string()
                        };
                        pill(
                            t,
                            &format!("worktree-days-{days}"),
                            &title,
                            all.idle_days == days,
                        )
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            update(s, json!({"idleDays":days}), tx)
                        })
                    })),
            );
        body = body.child(if s.settings.loading {
            controls.inert()
        } else {
            controls
        });
        if !s.sample && review.is_none() {
            body = body.child(
                label(
                    "Update this daemon to review and clean worktrees manually.",
                    13.,
                    400.,
                    t.muted,
                )
                .wrap(),
            );
        } else if !s.sample && !candidates.is_empty() {
            let btn = pill(
                t,
                "worktree-review",
                &format!("Review cleanup ({})", candidates.len()),
                true,
            )
            .on_press(self::review);
            body = body.child(row().child(if s.settings.loading { btn.inert() } else { btn }));
        }
    } else {
        let name = s
            .machines
            .iter()
            .find(|m| m.key == ui.machine)
            .map_or(ui.machine.as_str(), |m| &m.name);
        body=body.child(group(t)
            .child(label(format!("Remove the {} worktrees below from {name}?",entries.len()),15.,600.,t.text).wrap())
            .child(label("Review the paths and branch actions below. Manual cleanup runs even when automatic cleanup is off.",13.,400.,t.muted).wrap())
            .child(row().w_full().gap(8.).flex_wrap()
                .child(pill(t,"worktree-cancel","Cancel",false).on_press(|s:&mut State|s.settings.worktrees.confirming=false))
                .child(pill(t,"worktree-confirm","Remove worktrees",true).on_press(clean))));
    }
    for (i, entry) in entries.iter().enumerate() {
        let (state, color) = if entry.sessions > 0 {
            ("Open session", t.muted)
        } else if entry.dirty {
            ("Uncommitted changes", t.muted)
        } else if candidates.contains(entry) {
            if entry.merged {
                ("Merged · remove checkout and branch", t.waiting)
            } else {
                ("Idle · remove checkout and keep branch", t.waiting)
            }
        } else if entry.merged {
            ("Merged", t.muted)
        } else {
            ("Unmerged", t.muted)
        };
        body = body.child(
            group(t)
                .key(format!("worktree-row-{i}"))
                .child(
                    label(
                        entry.branch.as_ref().unwrap_or(&entry.repo),
                        14.,
                        550.,
                        t.text,
                    )
                    .wrap(),
                )
                .child(mono(&entry.path, 12., t.muted).wrap())
                .child(
                    label(
                        format!("{} sessions · {state}", entry.sessions),
                        12.,
                        400.,
                        color,
                    )
                    .wrap(),
                ),
        );
    }
    if entries.is_empty() {
        body = body.child(label("No worktrees.", 13., 400., t.dim));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    fn list() -> Value {
        json!({"cleanup":false,"idleDays":0,"list":[{"projectId":"@1:p","repo":"demo","path":"/tmp/merged","branch":"merged","sessions":0,"dirty":false,"merged":true,"lastActivity":1}]})
    }
    fn window() -> State {
        let mut s = State::from_options(Options {
            bundled: true,
            ..Default::default()
        });
        s.page = "settings".into();
        s.settings.tab = "worktrees".into();
        s.memory = None;
        s.sample = false;
        s.machines.push(Machine {
            key: "peer".into(),
            name: "peer".into(),
            online: true,
        });
        s.settings.worktrees.machine = "peer".into();
        s
    }
    #[test]
    fn old_servers_and_malformed_reviews_never_trigger_unbounded_manual_cleanup() {
        let mut s = window();
        let mut tx = Tx::default();
        let mut data = list();
        s.settings.worktrees.snapshot = Some(decode(data.clone()).unwrap());
        review(&mut s, &mut tx);
        assert!(!s.settings.worktrees.confirming);
        data["review"] = list();
        data["review"]["list"][0]["dirty"] = true.into();
        assert!(decode(data).is_err());
        let seq = s.sequence;
        s.settings.worktrees.confirming = true;
        clean(&mut s, &mut tx);
        assert_eq!(s.sequence, seq);
    }
    #[test]
    fn switching_machines_and_disconnect_drop_both_consent_and_pending_snapshots() {
        let mut s = window();
        let mut tx = Tx::default();
        let mut data = list();
        data["review"] = list();
        s.settings.worktrees.snapshot = Some(decode(data.clone()).unwrap());
        review(&mut s, &mut tx);
        assert!(s.settings.worktrees.confirming);
        disconnected(&mut s, "other");
        assert!(s.settings.worktrees.confirming);
        disconnected(&mut s, "peer");
        assert!(!s.settings.worktrees.confirming);
        assert!(s.settings.worktrees.snapshot.is_none());
        refresh(&mut s, &mut tx);
        let seq = s.sequence;
        open(&mut s, "other".into(), &mut tx);
        s.pending.remove(&seq).unwrap()(&mut s, Ok(data), &mut tx);
        assert!(s.settings.worktrees.snapshot.is_none());
        assert_eq!(s.settings.worktrees.machine, "other");
    }
}
