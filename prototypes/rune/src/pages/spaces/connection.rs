//! Hub administration uses the local desktop's machine connection. Member
//! credentials are entered only here, never in the package action context.
use super::*;

#[derive(Default, Deserialize)]
struct Config {
    joined: Option<String>,
    enabled: bool,
    organization: String,
    #[serde(default)]
    members: Vec<String>,
}

#[derive(Default)]
pub(super) struct Connection {
    settings: Option<Config>,
    busy: bool,
    error: Option<String>,
    name: TextEdit,
    address: TextEdit,
    secret: Option<TextEdit>,
    member: TextEdit,
    invitation: Option<String>,
    confirm: Option<String>,
}

fn update(s: &mut State, config: Config) {
    let source = if config.joined.is_some() || config.enabled {
        Some(Scope::Shared(config.joined.clone()))
    } else {
        None
    };
    let spaces = &mut s.pages.spaces;
    if spaces.source != source {
        spaces.source = source;
        spaces.team = Workspace::default();
        spaces.mode = Mode::Local;
        s.pages.docs.clear_team();
        spaces.providers.reset_team();
    }
    let connection = &mut spaces.connection;
    if !config.enabled || config.joined.is_some() {
        connection.invitation = None;
    }
    connection.name = TextEdit::new(&config.organization);
    connection.secret = Some(TextEdit::new("").secure());
    connection.settings = Some(config);
    connection.member.clear();
    connection.confirm = None;
}

fn request(s: &mut State, method: &'static str, params: Value, tx: &mut Tx) {
    let c = &mut s.pages.spaces.connection;
    if c.busy {
        return;
    }
    c.busy = true;
    c.error = None;
    c.confirm = None;
    let done = move |s: &mut State, result: Result<Value, String>, tx: &mut Tx| {
        let c = &mut s.pages.spaces.connection;
        c.busy = false;
        let result = result.map_err(anyhow::Error::msg).and_then(|value| {
            if method == "hub.invite" {
                let key = value
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Missing member key"))?;
                s.pages.spaces.connection.invitation = Some(key.to_owned());
                load_spaces(s, tx);
            } else {
                let settings = serde_json::from_value(value)?;
                update(s, settings);
            }
            Ok(())
        });
        if let Err(error) = result {
            s.pages.spaces.connection.error = Some(format!("{error:#}"));
        }
    };
    if s.sample {
        let reply = demo::respond(s, method, &params).map_err(|e| e.to_string());
        done(s, reply, tx);
    } else {
        s.request("", method, params, done);
    }
    tx.request_poll();
}

pub(crate) fn load_spaces(s: &mut State, tx: &mut Tx) {
    request(s, "hub.settings", json!({}), tx);
}

fn join(s: &mut State, tx: &mut Tx) {
    let c = &mut s.pages.spaces.connection;
    let Some(token) = c.secret.take() else { return };
    c.secret = Some(TextEdit::new("").secure());
    let token = token.text.trim();
    if token.len() != 68 || !token.starts_with("sat_") {
        c.error = Some("Enter your Spaces member key. Keep your machine token private.".into());
        return;
    }
    let params = json!({"url":c.address.text.trim(),"token":token});
    request(s, "hub.join", params, tx)
}

fn configure(s: &mut State, enabled: bool, tx: &mut Tx) {
    let params =
        json!({"enabled":enabled,"organization":s.pages.spaces.connection.name.text.trim()});
    request(s, "hub.configure", params, tx)
}

fn invite(s: &mut State, tx: &mut Tx) {
    let c = &s.pages.spaces.connection;
    if c.invitation.is_none() {
        request(s, "hub.invite", json!({"name":c.member.text.trim()}), tx)
    }
}

fn destructive(s: &mut State, target: &str, tx: &mut Tx) {
    let c = &mut s.pages.spaces.connection;
    if c.confirm.as_deref() != Some(target) {
        c.confirm = Some(target.to_owned());
        return;
    }
    match target {
        "leave" => request(s, "hub.leave", json!({}), tx),
        "stop" => configure(s, false, tx),
        _ if target.starts_with("remove:") => {
            request(s, "hub.revoke", json!({"name":&target[7..]}), tx)
        }
        _ => {}
    }
}

pub(crate) fn space_settings(s: &State) -> El {
    let c = &s.pages.spaces.connection;
    let t = &s.theme;
    let mut group = col().w_full().gap(10.).pt(12.).child(rule(t)).child(
        line()
            .w_full()
            .child(label("Hub and Spaces", 15., 600., t.text))
            .child(spring())
            .child(tool(t, "spaces-reload", "refresh", "Refresh membership").on_press(load_spaces)),
    );
    if let Some(message) = &c.error {
        group = group.child(label(message, 12., 500., t.error).wrap());
    }
    let Some(settings) = &c.settings else {
        return group.child(note(
            t,
            "Connect to your primary daemon to manage shared tasks.",
        ));
    };
    let confirm = |key: &str, target: String, title: &str| {
        let on = c.confirm.as_ref() == Some(&target);
        button(t, key, if on { "Confirm" } else { title }, on)
            .on_press(move |s: &mut State, tx: &mut Tx| destructive(s, &target, tx))
    };
    if c.confirm.is_some() {
        let warning = if c
            .confirm
            .as_ref()
            .is_some_and(|id| id.starts_with("remove:"))
        {
            "This removes the member’s access and clears their assignments."
        } else {
            "This closes the shared workspace and discards local unsaved team drafts. Saved pages and issues stay on the server."
        };
        let cancel = button(t, "spaces-cancel", "Cancel", false)
            .on_press(|s: &mut State| s.pages.spaces.connection.confirm = None);
        group = group.child(line().w_full().child(flex(note(t, warning))).child(cancel));
    }
    if s.pages.spaces.available() && available(s, "tasks") {
        group = group.child(
            primary(t, "spaces-open", "globe", "Open shared tasks")
                .self_start()
                .on_press(show),
        );
    }
    if s.sample {
        return group.child(note(
            t,
            "This sample uses an in-memory organization. Join a real server from a live window.",
        ));
    }
    if let Some(address) = &settings.joined {
        group = group.child(
            line()
                .w_full()
                .child(flex(label(address, 13., 500., t.text).wrap()))
                .child(confirm("spaces-leave", "leave".into(), "Disconnect")),
        );
    } else {
        if !settings.enabled {
            let address = input(
                t,
                "spaces-address",
                "https://spaces.example.org",
                &c.address,
                |s| &mut s.pages.spaces.connection.address,
            );
            let intro = "Use the server origin and your own member key. Each member can read and edit all shared tasks and pages. Your private documents stay on this machine.";
            group = group
                .child(label("Join a Hub or Spaces server", 14., 600., t.text))
                .child(note(t, intro))
                .child(address.w_full());
            if let Some(secret) = &c.secret {
                group = group.child(
                    line()
                        .w_full()
                        .child(flex(
                            input(t, "spaces-key", "Member key", secret, |s| {
                                s.pages.spaces.connection.secret.as_mut().unwrap()
                            })
                            .on_submit(join),
                        ))
                        .child(primary(t, "spaces-join", "globe", "Join").on_press(join)),
                );
            }
        }
        let title = if settings.enabled {
            "Organization"
        } else {
            "Host on this machine"
        };
        let organization = input(
            t,
            "spaces-organization",
            "Organization name",
            &c.name,
            |s| &mut s.pages.spaces.connection.name,
        );
        let action = if settings.enabled {
            "Rename"
        } else {
            "Enable hosting"
        };
        let save = primary(t, "spaces-host", "check", action)
            .on_press(|s: &mut State, tx: &mut Tx| configure(s, true, tx));
        let intro = "Hosting makes the team board available to members and enables Hub relay for configured machines. A member key only opens shared issues and pages.";
        group = group
            .child(label(title, 14., 600., t.text).mt(7.))
            .child(note(t, intro))
            .child(line().w_full().child(flex(organization)).child(save));
        if settings.enabled {
            group =
                group.child(confirm("spaces-stop", "stop".into(), "Disable hosting").self_start());
            for (i, name) in settings.members.iter().enumerate() {
                group = group.child(
                    line()
                        .w_full()
                        .child(flex(label(name, 13., 500., t.text).truncate()))
                        .child(confirm(
                            &format!("spaces-revoke-{i}"),
                            format!("remove:{name}"),
                            "Revoke access",
                        )),
                );
            }
            if let Some(invitation) = &c.invitation {
                let key = invitation.clone();
                let copy = primary(t, "spaces-copy", "copy", "Copy member key")
                    .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(&key));
                let done = button(t, "spaces-done", "Done", false)
                    .on_press(|s: &mut State| s.pages.spaces.connection.invitation = None);
                let message =
                    "Copy the new member key now and send it privately. It cannot be shown again.";
                group = group
                    .child(note(t, message))
                    .child(line().w_full().child(copy).child(done));
            } else {
                group = group.child(
                    line()
                        .w_full()
                        .child(flex(
                            input(t, "spaces-member", "Member name", &c.member, |s| {
                                &mut s.pages.spaces.connection.member
                            })
                            .on_submit(invite),
                        ))
                        .child(primary(t, "spaces-invite", "plus", "Create key").on_press(invite)),
                );
            }
        }
    }
    if c.busy {
        group.inert().opacity(0.7)
    } else {
        group
    }
}
