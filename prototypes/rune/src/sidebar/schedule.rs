//! Group and snooze sheets only edit local presentation. Capture persistent
//! identities and check eligibility again after the user picks a time.
use super::*;
use chrono::{DateTime, Datelike, Days, Local, NaiveDateTime, TimeZone};
use organize::Folder;

pub(super) struct Dialog {
    ids: Vec<String>,
    editing: Option<String>,
    wake: bool,
    name: TextEdit,
    icon: TextEdit,
    error: Option<String>,
    times: Vec<(&'static str, i64)>,
}

pub(crate) fn modal_open(s: &State) -> bool {
    s.sidebar.dialog.is_some() || s.sidebar.row_editor
}

fn local_date(date: NaiveDateTime, now: i64) -> Option<i64> {
    let value = Local.from_local_datetime(&date);
    [value.earliest(), value.latest()]
        .into_iter()
        .flatten()
        .map(|d| d.timestamp_millis())
        .find(|at| *at > now)
}

fn choices(now: DateTime<Local>) -> Vec<(&'static str, i64)> {
    let stamp = now.timestamp_millis();
    let mut list = vec![("In an hour", stamp + 3_600_000)];
    let monday = 7 - u64::from(now.weekday().num_days_from_monday());
    for (name, days, hour) in [
        ("This evening", 0, 18),
        ("Tomorrow morning", 1, 9),
        ("Next Monday", monday, 9),
    ] {
        if let Some(at) = now
            .date_naive()
            .checked_add_days(Days::new(days))
            .and_then(|d| d.and_hms_opt(hour, 0, 0))
            .and_then(|d| local_date(d, stamp))
            && !list.iter().any(|(_, v)| *v == at)
        {
            list.push((name, at));
        }
    }
    list
}

pub(super) fn open(
    s: &mut State,
    ids: Vec<String>,
    folder: Option<&Folder>,
    wake: bool,
    tx: &mut Tx,
) {
    let name = folder.map_or("", |g| g.name.as_str());
    let icon = folder.map_or("", |g| g.icon.as_str());
    s.sidebar.dialog = Some(Dialog {
        ids,
        editing: folder.map(|g| g.id.clone()),
        wake,
        name: TextEdit::new(name),
        icon: TextEdit::new(icon),
        error: None,
        times: choices(Local::now()),
    });
    tx.focus_when_shown("rail-dialog-input", true);
}

pub(super) fn close(s: &mut State, tx: &mut Tx) {
    s.sidebar.dialog = None;
    tx.focus_when_shown("rail-display", false);
}

fn submit(s: &mut State, chosen: Option<Folder>, time: Option<i64>, tx: &mut Tx) {
    let Some(mut d) = s.sidebar.dialog.take() else {
        return;
    };
    let result = (|| -> Result<(), &'static str> {
        if d.wake {
            let at = time
                .or_else(|| {
                    NaiveDateTime::parse_from_str(d.name.text.trim(), "%Y-%m-%d %H:%M")
                        .ok()
                        .and_then(|t| local_date(t, now()))
                })
                .filter(|t| *t > now())
                .ok_or("Choose a local time in the future.")?;
            for key in &d.ids {
                let row = s
                    .sessions
                    .iter()
                    .find(|row| !row.archived && organize::key(s, row) == *key)
                    .ok_or("Review the current threads again.")?;
                if organize::needs_response(s, row) {
                    return Err("A thread needs your attention and cannot be snoozed.");
                }
            }
            organize::schedule(s, &d.ids, Some(at), tx);
        } else {
            let folder = chosen.unwrap_or_else(|| Folder {
                name: d.name.text.trim().to_owned(),
                icon: d.icon.text.trim().to_owned(),
                id: d
                    .editing
                    .clone()
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            });
            if folder.name.is_empty()
                || folder.name.chars().count() > 80
                || folder.icon.chars().count() > 8
                || folder
                    .name
                    .chars()
                    .chain(folder.icon.chars())
                    .any(char::is_control)
            {
                return Err("Use a name of 1–80 characters and an icon of up to 8 characters.");
            }
            organize::assign(s, &d.ids, Some(folder), tx);
        }
        Ok(())
    })();
    match result {
        Ok(()) => close(s, tx),
        Err(message) => {
            d.error = Some(message.to_owned());
            s.sidebar.dialog = Some(d);
        }
    }
}

pub(crate) fn modal(s: &State, cx: &Cx<State>) -> Option<El> {
    if s.sidebar.row_editor {
        return Some(layout::editor(s, cx));
    }
    let d = s.sidebar.dialog.as_ref()?;
    let t = &s.theme;
    let title = if d.wake {
        "Snooze on this device"
    } else if d.editing.is_some() {
        "Edit group"
    } else {
        "Group threads"
    };
    let field = |key: &str, text: &str, edit: &TextEdit| {
        text_input(edit, TextStyle::new(14., 400.))
            .key(key)
            .label(text)
            .single_line()
            .h(36.)
            .px(10.)
            .radius(8.)
            .fill(c(t.background))
            .border(1., c(t.border))
            .color(c(t.text))
            .placeholder(text, c(t.dim))
            .on_submit(|s: &mut State, tx: &mut Tx| submit(s, None, None, tx))
    };
    let mut body = col()
        .key("rail-dialog")
        .role("dialog")
        .label(title)
        .modal_tx(true, close)
        .max_h((cx.window_height() - 48.).max(200.))
        .w(420.)
        .max_w_frac(0.94)
        .gap(12.)
        .padding(18.)
        .radius(15.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .child(label(title, 17., 600., t.text));
    let item = |k: String, name: &str| {
        button(k, name)
            .h(32.)
            .px(10.)
            .child(label(name, 13., 500., t.text).truncate())
    };
    let mut list = col()
        .key("rail-dialog-choices")
        .w_full()
        .min_h(0.)
        .shrink()
        .scroll(ScrollSpec::default());
    if d.wake {
        body = body.child(
            label(
                "Work continues. Approvals, questions and errors bring the thread back.",
                13.,
                400.,
                t.muted,
            )
            .wrap(),
        );
        for (i, &(name, at)) in d.times.iter().enumerate() {
            let when = Local
                .timestamp_millis_opt(at)
                .single()?
                .format("%a %H:%M")
                .to_string();
            list = list.child(
                item(format!("rail-wake-{i}"), name)
                    .w_full()
                    .child(spring())
                    .child(label(when, 12., 400., t.muted))
                    .on_press(move |s: &mut State, tx: &mut Tx| submit(s, None, Some(at), tx)),
            );
        }
        body = body.child(list);
    }
    let mut input = row().w_full().gap(8.);
    if !d.wake {
        input = input.child(
            field("rail-group-icon", "Icon", &d.icon)
                .w(56.)
                .on_edit(|s: &mut State| &mut s.sidebar.dialog.as_mut().unwrap().icon),
        );
    }
    body = body.child(
        input.child(
            field(
                "rail-dialog-input",
                if d.wake {
                    "YYYY-MM-DD HH:MM"
                } else {
                    "Group name"
                },
                &d.name,
            )
            .grow(1.)
            .min_w(0.)
            .on_edit(|s: &mut State| &mut s.sidebar.dialog.as_mut().unwrap().name),
        ),
    );
    if !d.wake && d.editing.is_none() {
        let mut choices = std::collections::BTreeMap::new();
        for f in s.sidebar.saved.groups.values().filter(|f| {
            f.name
                .to_lowercase()
                .contains(&d.name.text.trim().to_lowercase())
        }) {
            choices.insert((&f.name, &f.id), f.clone());
        }
        let mut list = col()
            .key("rail-group-choices")
            .w_full()
            .min_h(0.)
            .shrink()
            .scroll(ScrollSpec::default());
        for f in choices.into_values() {
            list = list.child(
                item(
                    format!("rail-use-{}", f.id),
                    &format!("{} {}", f.icon, f.name),
                )
                .w_full()
                .on_press(move |s: &mut State, tx: &mut Tx| submit(s, Some(f.clone()), None, tx)),
            );
        }
        body = body.child(list);
    }
    if let Some(error) = &d.error {
        body = body.child(label(error, 12., 500., t.error).wrap());
    }
    let accept = if d.wake {
        "Set wake time"
    } else if d.editing.is_some() {
        "Save"
    } else {
        "Create group"
    };
    body = body.child(
        row()
            .w_full()
            .gap(6.)
            .child(spring())
            .child(item("rail-dialog-cancel".into(), "Cancel").on_press(close))
            .child(
                item("rail-dialog-ok".into(), accept)
                    .fill(c(t.selected))
                    .on_press(|s: &mut State, tx: &mut Tx| submit(s, None, None, tx)),
            ),
    );
    Some(
        col()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(c(0x000000).alpha(0.5))
            .on_key(|s: &mut State, event, tx| {
                if event.key == Key::Escape {
                    close(s, tx);
                    true
                } else {
                    false
                }
            })
            .child(body),
    )
}
