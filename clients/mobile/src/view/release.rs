//! Android update preferences on the same screen as paired machines.
use super::*;
use crate::updates::Source;

pub(super) fn controls(s: &State, t: Ink, mut list: El) -> El {
    let flow = &s.updates;
    let selected = s.saved.preferences.updates.as_ref();
    list=list.child(rule(t)).child(label("Android updates",18.,650.,t.text))
        .child(line("Check once, or follow a trusted source to check and download hourly while Saturn is open.",14.,t.muted));
    if let Some(source) = selected {
        list = list.child(line(
            format!("Following {}", source.name(&s.saved)),
            15.,
            t.text,
        ));
        if source.automatic {
            list = list.child(button(
                "release-manual",
                "Turn off automatic installation",
                t,
                false,
                |s, _| s.consent_updates(false),
            ));
        } else if flow.consent {
            list=list.child(line(format!("Allow Android to restart Saturn after you leave the app to install a verified update from {}? This stays on until you disable it or change the source.",source.name(&s.saved)),14.,t.amber))
                .child(button("release-consent","Enable automatic installation",t,true,|s,_|s.consent_updates(true)))
                .child(button("release-cancel","Cancel",t,false,|s,_|s.updates.consent=false));
        } else if !flow.busy {
            list = list.child(button(
                "release-auto",
                "Set up automatic installation…",
                t,
                false,
                |s, _| s.updates.consent = true,
            ));
        }
        list = list.child(button(
            "release-off",
            "Stop following this source",
            t,
            false,
            |s, _| s.follow_updates(None),
        ));
    }
    if !flow.status.is_empty() {
        list = list.child(line(&flow.status, 14., t.text));
    }
    if flow.busy || flow.consent {
        return list;
    }
    if flow.ready {
        list = list.child(button("install-release", "Install", t, true, |s, _| {
            s.updates.install()
        }));
    } else if flow.offered() {
        list = list.child(button(
            "get-release",
            "Download and verify",
            t,
            true,
            |s, _| s.updates.download(),
        ));
    }

    let mut sources = vec![];
    if let Some(machine) = &s.machine {
        sources.push((
            "machine",
            Source {
                pairing: Some(machine.pairing.clone()),
                ..Default::default()
            },
        ));
    }
    sources.push(("stable", Source::default()));
    sources.push((
        "nightly",
        Source {
            nightly: true,
            ..Default::default()
        },
    ));
    for (key, source) in sources {
        let following = selected.is_some_and(|watch| watch.same(&source.pairing, source.nightly));
        let machine = source.pairing.clone();
        let nightly = source.nightly;
        let mut choices = row().w_full().gap(8.).child(button(
            &format!("{key}-release"),
            "Check now",
            t,
            false,
            move |s, _| s.update_check(machine.clone(), nightly),
        ));
        if !following {
            choices = choices.child(button(&format!("follow-{key}"), "Follow", t, false, {
                let source = source.clone();
                move |s, _| s.follow_updates(Some(source.clone()))
            }));
        }
        list = list.child(
            col()
                .key(format!("source-{key}"))
                .gap(6.)
                .padding(10.)
                .fill(t.panel)
                .radius(12.)
                .child(line(source.name(&s.saved), 15., t.text))
                .child(choices),
        );
    }
    list
}
