//! The first-run and Settings forms share a draft. Reading status never
//! writes a file or starts a CLI. Every change goes through the same review.
use super::*;
use saturn_base::protocol::AgentDef;

const COMMANDS: &[(&str, &str)] = &[
    (
        "claude",
        "claude -p --permission-mode acceptEdits --model {model} {prompt}",
    ),
    (
        "codex",
        "codex exec --sandbox workspace-write -m {model} {prompt}",
    ),
    ("pi", "pi -p --model {model} {prompt}"),
    (
        "gemini",
        "gemini --approval-mode auto_edit -m {model} -p {prompt}",
    ),
    ("opencode", "opencode run --model {model} {prompt}"),
    ("cursor", "cursor-agent -p --model {model} {prompt}"),
];
const PLAIN: &[(&str, &str)] = &[
    ("codex", "codex exec --sandbox workspace-write {prompt}"),
    ("claude", "claude -p --permission-mode acceptEdits {prompt}"),
];

fn preferred(agents: &[AgentDef]) -> Option<&'static str> {
    PLAIN
        .iter()
        .find(|(name, _)| {
            agents
                .iter()
                .any(|a| a.name == *name && a.chat.is_some() && a.installed != Some(false))
        })
        .map(|(_, cmd)| *cmd)
}
fn catalog(s: &mut State) -> &mut models::Catalog {
    &mut s.pages.wiki.models
}

pub(super) fn load(s: &mut State) {
    models::Catalog::load(
        s,
        "",
        catalog,
        |a| COMMANDS.iter().any(|(name, _)| a.name == *name),
        refresh,
    );
}

fn optional(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn settings(value: &Value) -> Value {
    let m = &value["maintainer"];
    json!([
        value["path"],
        value["exists"],
        value["remote"],
        value["sync"]["at"],
        m["run"],
        m["model"],
        m["at"],
        m["prAuto"]
    ])
}

fn valid_time(value: &str) -> bool {
    let Some(value) = optional(value) else {
        return true;
    };
    let Some((hour, minute)) = value.split_once(':') else {
        return false;
    };
    (1..=2).contains(&hour.len())
        && minute.len() == 2
        && hour
            .bytes()
            .chain(minute.bytes())
            .all(|b| b.is_ascii_digit())
        && hour.parse::<u8>().is_ok_and(|v| v < 24)
        && minute.parse::<u8>().is_ok_and(|v| v < 60)
}

#[derive(Default)]
pub(super) struct Form {
    source: Value,
    initial: Value,
    review: Option<Value>,
    path: TextEdit,
    remote: TextEdit,
    unlink: bool,
    sync_at: TextEdit,
    enabled: bool,
    pr_auto: bool,
    run: TextEdit,
    model: TextEdit,
    at: TextEdit,
}

impl Form {
    fn new(v: &Value, agents: &[AgentDef]) -> Self {
        let first = v["path"].as_str().is_none();
        let m = &v["maintainer"];
        let initial = first.then(|| preferred(agents)).flatten();
        let run = m["run"].as_str().or(initial).unwrap_or_default();
        let at = m["at"]
            .as_str()
            .unwrap_or(if initial.is_some() { "03:00" } else { "" });
        let mut form = Self {
            source: v.clone(),
            path: TextEdit::new(v["path"].as_str().unwrap_or("~/wiki")),
            sync_at: TextEdit::new(v["sync"]["at"].as_str().unwrap_or_default()),
            enabled: !run.is_empty(),
            pr_auto: m["prAuto"] == true,
            run: TextEdit::new(run),
            model: TextEdit::new(m["model"].as_str().unwrap_or_default()),
            at: TextEdit::new(at),
            ..Default::default()
        };
        form.initial = form.params();
        form
    }
    fn agent(&self) -> &str {
        PLAIN
            .iter()
            .chain(COMMANDS)
            .find(|(_, cmd)| *cmd == self.run.text.trim())
            .map_or("", |(name, _)| *name)
    }
    fn problem(&self) -> Option<&'static str> {
        if self.path.text.trim().is_empty() {
            return Some("Choose a wiki folder.");
        }
        if !valid_time(&self.sync_at.text) || self.enabled && !valid_time(&self.at.text) {
            return Some("Use HH:MM for local times, or leave them blank for manual runs.");
        }
        if self.enabled && !self.run.text.contains("{prompt}") {
            return Some("The command needs a {prompt} placeholder.");
        }
        if self.unlink && self.source["path"].as_str() != Some(self.path.text.trim()) {
            return Some("Disconnect the current origin before changing the folder.");
        }
        None
    }
    fn params(&self) -> Value {
        let run = self.enabled.then(|| self.run.text.trim());
        json!({
            "path":self.path.text.trim(),
            "remote":if self.unlink{None}else{optional(&self.remote.text)},
            "removeRemote":self.unlink,
            "syncAt":optional(&self.sync_at.text),
            "prAuto":self.enabled && self.pr_auto,
            "maintainerModel":run.filter(|cmd|cmd.contains("{model}")).and_then(|_|optional(&self.model.text)),
            "maintainerRun":run,
            "maintainerAt":run.and_then(|_|optional(&self.at.text)),
        })
    }
    fn stale(&self, status: &Value) -> bool {
        settings(&self.source) != settings(status)
    }
}

pub(super) fn refresh(s: &mut State) {
    let w = &mut s.pages.wiki;
    if w.status.is_null() || !w.models.loaded {
        return;
    }
    let f = &w.form;
    if f.source.is_null() || (f.review.is_none() && f.params() == f.initial && f.stale(&w.status)) {
        w.form = Form::new(&w.status, &w.models.agents);
    }
}

fn reload(s: &mut State, tx: &mut Tx) {
    let w = &mut s.pages.wiki;
    w.form = Form::default();
    w.models.close();
    open(s, tx);
}

fn pick(s: &mut State, agent: &str, model: &str) {
    let form = &mut s.pages.wiki.form;
    if let Some((_, run)) = COMMANDS.iter().find(|(name, _)| *name == agent) {
        form.run = TextEdit::new(*run);
        form.model = TextEdit::new(model);
    }
}

fn review(s: &mut State, tx: &mut Tx) {
    let w = &mut s.pages.wiki;
    let f = &mut w.form;
    if let Some(problem) = f.problem() {
        s.error = Some(problem.into());
        return;
    }
    if f.stale(&w.status) {
        return;
    }
    w.models.close();
    f.review = Some(f.params());
    tx.scroll_to("settings-content", 0., 0.);
    tx.scroll_to("wiki-first", 0., 0.);
}

fn submit(s: &mut State, tx: &mut Tx) {
    if !crate::settings::packages::native(s, "wiki") {
        return;
    }
    let w = &s.pages.wiki;
    let f = &w.form;
    let Some(mut params) = f.review.clone() else {
        return;
    };
    if f.stale(&w.status) || f.problem().is_some() || params != f.params() {
        s.error = Some("The wiki settings have changed. Review them again.".into());
        return;
    }
    params["expected"] = f.source.clone();
    call(s, "", "wiki.setup", params, tx, |s, v, tx| {
        // A pre-upgrade daemon leaves origin untouched on null. Never say
        // removal succeeded if it did not actually apply the new protocol.
        let w = &mut s.pages.wiki;
        if w.form.unlink && v["remote"].is_string() {
            w.status = v;
            bail!("The wiki origin was kept. Update the daemon before disconnecting it.")
        }
        w.form = Form::new(&v, &w.models.agents);
        status(s, v, tx);
        Ok(())
    });
}

fn toggle(s: &mut State) {
    let w = &mut s.pages.wiki;
    let f = &mut w.form;
    f.enabled = !f.enabled;
    if f.enabled
        && f.run.text.is_empty()
        && let Some(run) = preferred(&w.models.agents)
    {
        f.run = TextEdit::new(run);
        if f.at.text.is_empty() {
            f.at = TextEdit::new("03:00");
        }
    }
    w.models.close();
}

fn review_panel(s: &State, params: &Value) -> El {
    let w = &s.pages.wiki;
    let t = &s.theme;
    let value = |key: &str, fallback: &str| params[key].as_str().unwrap_or(fallback).to_owned();
    let old = w.form.source["path"].as_str().unwrap_or("No wiki");
    let new = value("path", "");
    let remote = if params["removeRemote"] == true {
        format!("Disconnect {} from this folder", origin(&w.form.source))
    } else if params["remote"].is_string() {
        format!("Set origin to {}", origin(params))
    } else if new != old {
        "Keep the selected folder’s origin, if it has one".into()
    } else {
        format!("Keep {}", origin(&w.form.source))
    };
    let mut panel = panel(t)
        .w_full()
        .key("wiki-review")
        .child(label("Review wiki settings", 16., 600., t.text))
        .child(note(
            t,
            &if old == new {
                format!("Wiki folder  ·  {new}")
            } else {
                format!("{old}  →  {new}")
            },
        ))
        .child(note(t, &remote))
        .child(note(
            t,
            &format!("Commit changes and sync  ·  {}", value("syncAt", "Manual")),
        ));
    if params["maintainerRun"].is_string() {
        panel=panel
            .child(note(t,&format!("Maintainer  ·  {}  ·  {}",value("maintainerAt","Manual"),value("maintainerModel","Default model"))))
            .child(label(value("maintainerRun",""),13.,500.,t.text).wrap())
            .child(note(t,if params["prAuto"]==true{"Include pull requests from all Forge accounts in the synced wiki."}else{"Do not include Forge pull requests."}))
            .child(label("Scheduled runs use your signed-in CLI. Saving a due schedule can start a run immediately.",12.,500.,t.waiting).wrap());
    } else {
        panel = panel.child(note(t, "Maintenance and PR Auto are off."));
    }
    let busy = s.pages.requests.contains_key(&("wiki.setup", false));
    if busy {
        return panel.child(note(t, "Saving wiki settings…"));
    }
    panel.child(
        line()
            .child(
                button(t, "wiki-back", "Edit settings", false)
                    .on_press(|s: &mut State| s.pages.wiki.form.review = None),
            )
            .child(spring())
            .child(primary(t, "wiki-apply", "check", "Save settings").on_press(submit)),
    )
}

/// URLs may carry embedded credentials. They stay out of labels and inspection
/// dumps. A replacement is entered in a separate, initially empty field.
pub(super) fn origin(v: &Value) -> String {
    let Some(url) = v["remote"].as_str() else {
        return "local only".into();
    };
    let raw = url.split(['?', '#']).next().unwrap_or_default();
    if let Some((scheme, body)) = raw.split_once("://") {
        return format!("{scheme}://{}", body.rsplit('@').next().unwrap_or_default());
    }
    raw.to_owned()
}

pub(super) fn form(s: &State) -> El {
    let t = &s.theme;
    let w = &s.pages.wiki;
    let f = &w.form;
    if f.source.is_null() {
        return note(t, "Loading wiki settings…");
    }
    if f.stale(&w.status) {
        return panel(t).w_full().child(label("Wiki settings changed elsewhere",15.,600.,t.waiting))
            .child(note(t,"Your draft has not been applied. Reload to discard it and use the latest settings."))
            .child(button(t,"wiki-discard","Reload settings",true).on_press(reload));
    }
    if let Some(params) = &f.review {
        return review_panel(s, params);
    }
    let mut body = panel(t)
        .w_full()
        .key("wiki-form")
        .child(label("Folder and Git sync", 15., 600., t.text))
        .child(input(t, "wiki-folder", "Wiki folder", &f.path, |s| {
            &mut s.pages.wiki.form.path
        }))
        .child(note(
            t,
            "Sync commits local files, then pulls and pushes when this folder has a Git origin.",
        ));
    if f.source["remote"].is_string() {
        body = body.child(
            line()
                .w_full()
                .child(flex(hint(t, &origin(&f.source))))
                .child(
                    button(
                        t,
                        "wiki-disconnect",
                        if f.unlink {
                            "Keep origin"
                        } else {
                            "Disconnect origin"
                        },
                        f.unlink,
                    )
                    .on_press(|s: &mut State| s.pages.wiki.form.unlink ^= true),
                ),
        );
    }
    if !f.unlink {
        body = body.child(input(
            t,
            "wiki-remote",
            if f.source["remote"].is_string() {
                "New origin URL (blank keeps the current one)"
            } else {
                "Optional Git origin URL"
            },
            &f.remote,
            |s| &mut s.pages.wiki.form.remote,
        ));
    }
    body = body
        .child(
            line()
                .w_full()
                .child(flex(hint(t, "Daily sync  ·  Blank for manual only")))
                .child(
                    input(t, "wiki-sync-at", "HH:MM", &f.sync_at, |s| {
                        &mut s.pages.wiki.form.sync_at
                    })
                    .w(100.),
                ),
        )
        .child(rule(t))
        .child(
            line()
                .w_full()
                .child(flex(label("Wiki maintainer", 15., 600., t.text)))
                .child(
                    button(
                        t,
                        "wiki-enabled",
                        if f.enabled { "Enabled" } else { "Off" },
                        f.enabled,
                    )
                    .on_press(toggle),
                ),
        );
    if f.enabled {
        let model = f.run.text.contains("{model}");
        body=body
            .child(note(t,"Each run starts a CLI in this folder with the wiki prompt. Saturn syncs changes when the thread finishes."))
            .child(line().w_full()
                .child(button(t,"wiki-pr-auto","PR Auto",f.pr_auto).on_press(|s:&mut State|s.pages.wiki.form.pr_auto^=true))
                .child(flex(note(t,"Include pull requests from all Forge accounts in the synced wiki."))))
            .child(w.models.menu(t,"wiki",f.agent(),if model{&f.model.text}else{""},catalog,pick))
            .child(input(t,"wiki-command","CLI command with {prompt} and optional {model}",&f.run,|s|&mut s.pages.wiki.form.run));
        if model {
            body = body.child(input(
                t,
                "wiki-model",
                "Custom model ID (optional)",
                &f.model,
                |s| &mut s.pages.wiki.form.model,
            ));
        }
        body = body.child(
            line()
                .w_full()
                .child(flex(hint(t, "Daily run  ·  Blank for manual only")))
                .child(input(t, "wiki-at", "HH:MM", &f.at, |s| &mut s.pages.wiki.form.at).w(100.)),
        );
    } else {
        body = body.child(note(
            t,
            "Enable to choose a CLI, model, schedule and optional PR Auto.",
        ));
    }
    if let Some(problem) = f.problem() {
        body = body.child(label(problem, 12., 400., t.error).wrap());
    }
    let mut actions = line()
        .w_full()
        .child(button(t, "wiki-discard", "Reload settings", false).on_press(reload))
        .child(spring());
    if f.problem().is_none() {
        actions =
            actions.child(primary(t, "wiki-setup", "check", "Review changes").on_press(review));
    }
    body.child(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_manual_settings_preserve_command_model_schedule_and_clear_disabled_fields() {
        let mut f = Form::new(
            &json!({"path":"/old","sync":{"at":"10:20"},"maintainer":{"run":"custom {model} {prompt}","model":"small","prAuto":true}}),
            &[],
        );
        assert!(f.enabled && f.problem().is_none());
        assert_eq!(f.params()["maintainerModel"], "small");
        assert!(f.params()["maintainerAt"].is_null());
        f.run = TextEdit::new("other {prompt}");
        assert_eq!(f.params()["maintainerModel"], Value::Null);
        f.at = TextEdit::new("25:10");
        assert!(f.problem().is_some());
        f.enabled = false;
        assert!(f.problem().is_none());
        for key in ["maintainerAt", "maintainerModel", "maintainerRun"] {
            assert!(f.params()[key].is_null());
        }
        assert_eq!(f.params()["prAuto"], false);
        assert_eq!(f.params()["syncAt"], "10:20");
        for bad in [
            "12:60", "99:00", "24:00", "3:0", "3.04", "-0:01", "001:32", "x:10",
        ] {
            assert!(!valid_time(bad));
        }
        for good in ["", "  ", "0:00", "03:01", "23:59"] {
            assert!(valid_time(good));
        }
    }
    #[test]
    fn work_notifications_do_not_invalidate_review_or_show_origin_secrets() {
        let mut v = json!({"path":"/folder","remote":"https://name:secret@example.invalid/folder.git?token=private","maintainer":{}});
        let mut f = Form::new(&v, &[]);
        assert_eq!(origin(&v), "https://example.invalid/folder.git");
        assert!(f.params()["remote"].is_null() && f.params()["removeRemote"] == false);
        v["maintainer"]["lastSession"] = "x".into();
        assert!(!f.stale(&v));
        v["maintainer"]["run"] = "run {prompt}".into();
        assert!(f.stale(&v));
        f.unlink = true;
        f.path = TextEdit::new("/another");
        assert!(f.problem().is_some());
    }
}
