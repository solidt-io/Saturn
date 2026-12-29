use super::*;
use chrono::{DateTime, Local, NaiveTime, TimeDelta, TimeZone};

fn next_run(at: &str, last: Option<i64>, now: DateTime<Local>) -> Option<String> {
    let time = NaiveTime::parse_from_str(at, "%H:%M").ok()?;
    let slot = now.date_naive().and_time(time);
    let mut slot = if slot > now.naive_local() {
        slot - TimeDelta::days(1)
    } else {
        slot
    };
    // Mirror saturnd's local schedule and its twelve-hour catch-up window.
    let latest = Local.from_local_datetime(&slot).earliest()?;
    if last.unwrap_or(0) < latest.timestamp_millis() && now - latest < TimeDelta::hours(12) {
        return Some("Due now".into());
    }
    slot += TimeDelta::days(1);
    Some(slot.format("%a %H:%M").to_string())
}

pub(in crate::pages) fn timestamp(ms: &Value) -> String {
    ms.as_i64()
        .and_then(|ms| Local.timestamp_millis_opt(ms).earliest())
        .map_or_else(
            || "Never".into(),
            |date| date.format("%d %b %Y %H:%M").to_string(),
        )
}

pub(super) fn details(s: &State, full: bool) -> El {
    let t = &s.theme;
    let v = &s.pages.wiki.status;
    let m = &v["maintainer"];
    let mut lines = col()
        .key("wiki-details")
        .w_full()
        .gap(5.)
        .py(9.)
        .px(14.)
        .fill(c(t.panel).alpha(0.55));
    let run = m["run"].as_str().filter(|cmd| !cmd.is_empty());
    let mut status = match (run, m["at"].as_str()) {
        (None, _) => "Off".to_owned(),
        (_, Some(at)) => {
            let mut label = format!("Daily at {at}");
            if let Some(next) = next_run(at, m["lastRun"].as_i64(), Local::now()) {
                label.push_str(&format!("  ·  Next run  {next}"));
            }
            label
        }
        _ => "Manual".to_owned(),
    };
    if m["prAuto"] == true && run.is_some() {
        status.push_str("  ·  PR Auto");
    }
    let mut head = line()
        .w_full()
        .child(label("Wiki bot", 13., 600., t.text))
        .child(flex(hint(t, &status)));
    if let Some(id) = m["lastSession"].as_str().filter(|id| {
        s.sessions
            .iter()
            .any(|session| session.id == *id && s.machine(id).is_empty())
    }) {
        let id = id.to_owned();
        head = head.child(
            button(
                t,
                "wiki-last-run",
                &format!("Last run  ·  {}", timestamp(&m["lastRun"])),
                false,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| s.open(&id, tx)),
        );
    } else if full {
        head = head.child(hint(
            t,
            &format!("Last run  ·  {}", timestamp(&m["lastRun"])),
        ));
    } else if run.is_none() {
        head = head.child(
            button(t, "wiki-configure", "Set up maintenance", false).on_press(super::configure),
        );
    }
    lines = lines.child(head);
    if let Some(run) = run {
        lines = lines.child(hint(
            t,
            &format!(
                "{}  ·  {}",
                run,
                m["model"].as_str().unwrap_or("Default model")
            ),
        ));
    }
    let repo = if v["isGit"] == true {
        format!(
            "Git  ·  {} commits",
            v["commits"].as_u64().unwrap_or_default()
        )
    } else {
        "No Git repository".into()
    };
    let path = v["path"].as_str().unwrap_or_default();
    let result = v["sync"]["lastResult"].as_str().unwrap_or("No sync yet");
    let sync = timestamp(&v["sync"]["lastRun"]);
    lines
        .child(hint(
            t,
            &format!("{repo}  ·  {path}  ·  {}", settings::origin(v)),
        ))
        .child(hint(t, &format!("Last sync  ·  {sync}  ·  {result}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upcoming_slot_matches_the_daemons_daily_catch_up_window() {
        let now = Local
            .with_ymd_and_hms(2026, 1, 16, 16, 0, 0)
            .earliest()
            .unwrap();
        assert_eq!(next_run("05:00", None, now).as_deref(), Some("Due now"));
        assert_ne!(next_run("04:00", None, now).as_deref(), Some("Due now"));
        assert_ne!(
            next_run("05:00", Some(now.timestamp_millis()), now).as_deref(),
            Some("Due now")
        );
        assert!(next_run("broken", None, now).is_none());
    }
}
