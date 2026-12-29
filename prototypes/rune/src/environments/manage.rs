//! Credentials stay in Rune's secure editor until an explicit, named action.
use super::*;
use rune_ui::{SecretInput, secret_input};
use saturn_client::Pairing;

#[derive(Default)]
pub(super) struct Manage {
    intent: Option<Intent>,
    name: TextEdit,
    address: TextEdit,
    token: SecretInput,
    busy: bool,
}
enum Intent {
    Add,
    Remove(String),
    Reverse(String),
}

fn show(s: &mut State, intent: Intent, tx: &mut Tx) {
    let ui = &mut s.environments;
    ui.errors.clear();
    ui.editing = None;
    ui.manage = Manage {
        intent: Some(intent),
        ..Default::default()
    };
    tx.focus_when_shown(
        if matches!(ui.manage.intent, Some(Intent::Add)) {
            "machines-new-name"
        } else {
            "environments-dialog"
        },
        false,
    );
}
pub(super) fn dismiss(s: &mut State, tx: &mut Tx) -> bool {
    if s.environments.manage.intent.is_none() {
        return false;
    }
    if !s.environments.manage.busy {
        s.environments.manage = Manage::default();
        s.environments.errors.clear();
        tx.focus_when_shown("environments-dialog", false);
    }
    true
}

fn fail(s: &mut State, error: impl Into<String>) {
    s.environments.manage.busy = false;
    s.environments.errors.insert("manage".into(), error.into());
}

fn payload(name: &str, address: &str, token: &str) -> Result<Value, String> {
    let name = name.trim().to_ascii_lowercase();
    if !saturn_tools::plugins::valid_id(&name) {
        return Err("Use lowercase letters, digits and dashes for the name.".into());
    }
    let pair = Pairing::new(address.trim(), token.trim(), None)
        .map_err(|_| "Enter a ws:// or wss:// address and a separate token.")?;
    Ok(json!({"name":name,"url":address.trim(),"token":pair.secret_token()}))
}

fn submit(s: &mut State, tx: &mut Tx) {
    if s.sample || s.environments.manage.busy {
        return;
    }
    s.environments.errors.clear();
    let form = &mut s.environments.manage;
    form.busy = true;
    let (method, params) = match form.intent.as_ref() {
        Some(Intent::Add) => {
            let result = form
                .token
                .expose_secret(|secret| payload(&form.name.text, &form.address.text, secret));
            form.token.clear_and_hide();
            let params = match result {
                Ok(value) => value,
                Err(msg) => return fail(s, msg),
            };
            if s.machines
                .iter()
                .any(|m| params["name"] == m.key || params["name"] == m.name)
            {
                return fail(
                    s,
                    "That machine already exists. Remove it first to change its credentials.",
                );
            }
            ("machines.add", params)
        }
        Some(Intent::Remove(key)) => ("machines.remove", json!({"name":key})),
        Some(Intent::Reverse(key)) => {
            let key = key.clone();
            return reverse(s, key);
        }
        None => return,
    };
    let revision = s.client.as_ref().map(|c| c.revision);
    request(s, "", method, params, move |s, r, tx| match r {
        Err(e) => fail(s, e),
        Ok(rows) => {
            if s.client.as_ref().map(|c| c.revision) == revision {
                s.remotes(rows, tx);
            }
            s.environments.manage.busy = false;
            dismiss(s, tx);
        }
    });
    tx.request_poll();
}

fn reverse(s: &mut State, key: String) {
    let Some(name) = s
        .machines
        .iter()
        .find(|m| m.key.is_empty())
        .map(|m| m.name.clone())
    else {
        return fail(s, "No local machine.");
    };
    // Bind this request to both the currently chosen machine and the local identity.
    let index = s.environments.generation;
    request(s, "", "pair.link", json!({}), move |s, r, _| {
        let Ok(value) = r else {
            return fail(s, "Unable to read this daemon’s pairing details.");
        };
        if value["localOnly"] == true {
            return fail(
                s,
                "The local daemon only listens on this machine. Choose an address the other machine can reach.",
            );
        }
        let Some(pair) = value["link"]
            .as_str()
            .and_then(|v| Pairing::parse_link(v).ok())
        else {
            return fail(s, "Invalid pairing details.");
        };
        if index != s.environments.generation
            || !s.machines.iter().any(|m| m.key == key && m.online)
            || !s
                .machines
                .iter()
                .any(|m| m.key.is_empty() && m.name == name && m.online)
        {
            return fail(s, "Connection changed. Review the machine again.");
        }
        request(
            s,
            &key,
            "machines.add",
            json!({"name":name,"url":pair.endpoint(),"token":pair.secret_token()}),
            |s, result, tx| {
                s.environments.manage.busy = false;
                if result.is_ok() {
                    dismiss(s, tx);
                } else {
                    fail(s, "Unable to add this machine on the selected daemon.");
                }
            },
        );
    });
}

pub(super) fn detached(s: &mut State, key: &str) {
    if matches!(&s.environments.manage.intent,Some(Intent::Reverse(name)) if name==key) {
        s.environments.manage = Manage::default();
        s.environments.generation = s.environments.generation.wrapping_add(1);
        s.environments.pending = 0;
        fail(s, "Destination changed. Review the machine again.");
    }
}

pub(super) fn actions(mut line: El, h: &Host, index: usize, t: &Appearance) -> El {
    if h.online {
        let key = h.key.clone();
        line = line.child(
            button(
                format!("machine-reverse-{index}"),
                &format!("Add this machine on {}", h.name),
                t,
            )
            .size(25., 25.)
            .child(icon("sync", 14., t.muted))
            .on_press(move |s: &mut State, tx: &mut Tx| show(s, Intent::Reverse(key.clone()), tx)),
        );
    }
    let key = h.key.clone();
    line.child(
        button(
            format!("machine-delete-{index}"),
            &format!("Remove {}", h.name),
            t,
        )
        .size(25., 25.)
        .child(icon("trash", 14., t.muted))
        .on_press(move |s: &mut State, tx: &mut Tx| show(s, Intent::Remove(key.clone()), tx)),
    )
}

pub(super) fn links(s: &State) -> El {
    let t = &s.theme;
    if s.sample {
        return intro("Live mode enables machine management and pairing.", t);
    }
    row()
        .w_full()
        .gap(7.)
        .center_y()
        .flex_wrap()
        .child(
            pill("machines-add", "Add machine", t, true, false)
                .on_press(|s: &mut State, tx: &mut Tx| show(s, Intent::Add, tx)),
        )
        .child(
            pill("machines-pair", "Pair phone", t, false, false)
                .on_press(|s: &mut State, tx: &mut Tx| open(s, "pair", tx)),
        )
        .child(
            pill("machines-sync", "Sync settings", t, false, false)
                .on_press(|s: &mut State, tx: &mut Tx| open(s, "sync", tx)),
        )
}

pub(super) fn dialog(s: &State) -> Option<El> {
    let form = &s.environments.manage;
    let t = &s.theme;
    let mut body = col().w_full().gap(10.);
    let action = match form.intent.as_ref()? {
        Intent::Remove(key) => {
            body=body.child(title(&format!("Remove {key}?"),t)).child(intro("Removes the connection and the token saved by Saturn. The remote daemon and its sessions keep running.",t));
            "Remove"
        }
        Intent::Reverse(key) => {
            body=body.child(title(&format!("Give {key} access to this machine?"),t))
                .child(intro("This sends your local daemon token to the selected machine. It can control your sessions and files. Any connection with the same name there will be replaced.",t));
            "Allow access"
        }
        Intent::Add => {
            body=body.child(title("Add a machine",t)).child(intro("Use the address and token of a trusted Saturn daemon. Run `saturn token` there to get the token.",t))
                .child(field(t,"machines-new-name","Machine name",&form.name,"Machine name").w_full().on_edit(|s:&mut State|&mut s.environments.manage.name))
                .child(field(t,"machines-new-url","Address",&form.address,"wss://host:7318").w_full().on_edit(|s:&mut State|&mut s.environments.manage.address))
                .child(secret_input(&form.token,TextStyle::new(12.,400.).lh(18.)).key("machines-new-token").label("Token")
                    .placeholder("Daemon token",c(t.dim)).w_full().h(30.).px(8.).py(5.).radius(8.).single_line()
                    .color(c(t.text)).fill(c(t.background)).border(1.,c(t.border)).caret(c(t.text),c(t.working).alpha(0.35))
                    .on_secret_edit(|s:&mut State|&mut s.environments.manage.token))
                .child(intro("Saturn stores the token privately alongside your configuration. You can grant reverse access separately.",t));
            "Add machine"
        }
    };
    let actions = if form.busy {
        row().child(intro("Saving…", t))
    } else {
        row()
            .w_full()
            .gap(8.)
            .child(spring())
            .child(pill("machine-cancel", "Cancel", t, false, false).on_press(
                |s: &mut State, tx: &mut Tx| {
                    dismiss(s, tx);
                },
            ))
            .child(pill("machine-confirm", action, t, true, false).on_press(submit))
    };
    Some(body.child(actions))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_validated_separately_and_never_appear_in_errors() {
        let value = payload(" Odin ", " wss://example.test/socket ", " private ").unwrap();
        assert_eq!(
            value,
            json!({"name":"odin","url":"wss://example.test/socket","token":"private"})
        );
        for url in [
            "https://example.test",
            "wss://user:private@example.test",
            "ws://host?token=private",
        ] {
            let error = payload("name", url, "private").unwrap_err();
            assert!(!error.contains("private"));
        }
        assert!(payload("../outside", "ws://host", "token").is_err());
    }
}
