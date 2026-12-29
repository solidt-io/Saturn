//! Two explicit actions. The first prepares a reviewable source snapshot.
//! The second copies its exact bytes and starts the frozen prompt at its tip.
use super::*;

const LIMIT: u64 = 512 * 1024 * 1024;
const CHUNK: u64 = 3 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
struct Route {
    source: String,
    session: String,
    dest: Destination,
    branch: String,
}

impl Route {
    fn current(s: &State) -> Option<Self> {
        let state = &s.environments.transfer;
        let source = state.source.as_ref()?;
        let dest = state.choice.as_ref()?;
        if !dest.same
            || !destinations(s).contains(dest)
            || !s.machines.iter().any(|m| m.key == state.from && m.online)
            || !s.sessions.iter().any(|row| {
                row.id == source.id
                    && row.project_id == source.project_id
                    && row.repo == source.repo
                    && row.cwd == source.cwd
            })
        {
            return None;
        }
        Some(Self {
            source: state.from.clone(),
            session: source.id.clone(),
            dest: dest.clone(),
            branch: state.branches.get(state.branch)?.clone(),
        })
    }
    fn matches(&self, s: &State) -> bool {
        Self::current(s).as_ref() == Some(self)
    }
}

#[derive(serde::Deserialize)]
struct Snapshot {
    token: String,
    tip: String,
    size: u64,
    count: usize,
    files: Vec<String>,
    dirty: bool,
    common: Option<String>,
}
fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}
impl Snapshot {
    fn valid(&self) -> bool {
        !self.token.is_empty()
            && self.token.len() <= 128
            && oid(&self.tip)
            && self.common.as_deref().is_none_or(oid)
            && (1..=LIMIT).contains(&self.size)
            && self.files.len() <= 500
            && self.files.len() <= self.count
    }
}
pub(super) struct Prepared {
    route: Route,
    snapshot: Snapshot,
    incoming: Option<String>,
}

fn discard(s: &mut State, machine: &str, token: &str) {
    if !s.sample && s.machines.iter().any(|m| m.key == machine && m.online) {
        s.request(
            machine,
            "workspace.transfer",
            json!({"op":"drop","token":token}),
            |_, _, _| {},
        );
    }
}
pub(in crate::environments) fn release(s: &mut State) {
    let Some(prepared) = s.environments.transfer.prepared.take() else {
        return;
    };
    discard(s, &prepared.route.source, &prepared.snapshot.token);
    if let Some(incoming) = prepared.incoming {
        discard(s, &prepared.route.dest.machine, &incoming);
    }
}
fn abort(s: &mut State, error: impl Into<String>) {
    release(s);
    fail(s, error);
}

pub(super) fn submit(s: &mut State, payload: Value) {
    let Some(route) = Route::current(s) else {
        return abort(
            s,
            "Source or destination changed. Review the transfer again.",
        );
    };
    if let Some(prepared) = &s.environments.transfer.prepared {
        if prepared.route != route {
            return abort(s, "The reviewed destination changed.");
        }
        let op = Copy {
            source: prepared.snapshot.token.clone(),
            size: prepared.snapshot.size,
            tip: prepared.snapshot.tip.clone(),
            route,
            payload,
        };
        op.begin(s);
    } else {
        prepare(s, route);
    }
}

fn prepare(s: &mut State, route: Route) {
    s.environments.transfer.busy = Some("Preparing the Git snapshot…".into());
    let machine = route.dest.machine.clone();
    let have = json!({"op":"have","project":route.dest.project,"repo":route.dest.repo,"branch":route.branch});
    request(s, &machine, "workspace.transfer", have, move |s, r, _| {
        let commits = match r {
            Ok(data)
                if data.as_array().is_some_and(|rows| {
                    rows.len() <= 2048 && rows.iter().all(|v| v.as_str().is_some_and(oid))
                }) =>
            {
                data
            }
            Ok(_) => return abort(s, "Invalid destination commit list."),
            Err(e) => return abort(s, e),
        };
        if !route.matches(s) {
            return abort(s, "The destination changed.");
        }
        let source = route.source.clone();
        let prepare = json!({"op":"prepare","id":route.session,"have":commits});
        request(s, &source, "workspace.transfer", prepare, move |s, r, _| {
            let value = match r {
                Ok(data) => data,
                Err(e) => return abort(s, e),
            };
            let token = value["token"].as_str().map(str::to_owned);
            let result = serde_json::from_value::<Snapshot>(value);
            let snapshot = match result {
                Ok(snapshot) if snapshot.valid() && route.matches(s) => snapshot,
                _ => {
                    if let Some(token) = token {
                        discard(s, &route.source, &token);
                    }
                    return abort(s, "Invalid Git snapshot or changed destination.");
                }
            };
            let state = &mut s.environments.transfer;
            state.prepared = Some(Prepared {
                route,
                snapshot,
                incoming: None,
            });
            state.busy = None;
        });
    });
}

fn chunk(value: &Value, offset: u64, total: u64) -> Result<(&str, u64), String> {
    let Some(size) = value["size"].as_u64().filter(|n| (1..=CHUNK).contains(n)) else {
        return Err("Invalid Git chunk length.".into());
    };
    let Some(end) = offset.checked_add(size).filter(|n| *n <= total) else {
        return Err("Git chunk exceeds the reviewed snapshot.".into());
    };
    let Some(data) = value["data"]
        .as_str()
        .filter(|v| v.len() as u64 == size.div_ceil(3) * 4)
    else {
        return Err("Invalid Git chunk payload.".into());
    };
    Ok((data, end))
}

struct Copy {
    route: Route,
    source: String,
    tip: String,
    size: u64,
    payload: Value,
}
impl Copy {
    fn begin(self, s: &mut State) {
        s.environments.transfer.busy = Some("Starting Git transfer…".into());
        let target = self.route.dest.machine.clone();
        request(
            s,
            &target,
            "workspace.transfer",
            json!({"op":"begin"}),
            move |s, result, _| {
                let token = match result {
                    Ok(Value::String(value)) if !value.is_empty() && value.len() <= 128 => value,
                    Err(e) => return abort(s, e),
                    _ => return abort(s, "Invalid Git transfer handle."),
                };
                if let Some(p) = &mut s.environments.transfer.prepared {
                    p.incoming = Some(token.clone());
                }
                self.read(s, token, 0);
            },
        );
    }

    fn read(self, s: &mut State, token: String, offset: u64) {
        if !self.route.matches(s) {
            return abort(s, "Transfer target changed.");
        }
        if offset == self.size {
            return self.import(s, token);
        }
        let from = self.route.source.clone();
        let read = json!({"op":"read","token":self.source,"offset":offset});
        s.environments.transfer.busy = Some(format!(
            "Sending Git objects · {}%",
            offset * 100 / self.size
        ));
        request(s, &from, "workspace.transfer", read, move |s, r, _| {
            let value = match r {
                Ok(v) => v,
                Err(e) => return abort(s, e),
            };
            let (data, end) = match chunk(&value, offset, self.size) {
                Ok(pair) => pair,
                Err(e) => return abort(s, e),
            };
            if !self.route.matches(s) {
                return abort(s, "Transfer target changed.");
            }
            let target = self.route.dest.machine.clone();
            let append = json!({"op":"append","token":token,"offset":offset,"data":data});
            request(
                s,
                &target,
                "workspace.transfer",
                append,
                move |s, r, _| match r {
                    Ok(Value::Bool(true)) => self.read(s, token, end),
                    Ok(_) => abort(s, "Destination rejected a Git chunk."),
                    Err(e) => abort(s, e),
                },
            );
        });
    }

    fn import(mut self, s: &mut State, token: String) {
        s.environments.transfer.busy = Some("Checking Git objects…".into());
        let target = self.route.dest.machine.clone();
        let import = json!({"op":"import","token":token,"project":self.route.dest.project,"repo":self.route.dest.repo,"tip":self.tip});
        request(
            s,
            &target,
            "workspace.transfer",
            import,
            move |s, r, _| match r {
                Ok(Value::Bool(true)) if self.route.matches(s) => {
                    release(s);
                    self.payload["base"] = self.tip.into();
                    compose(s, self.route.dest.machine, self.payload);
                }
                Ok(_) => abort(s, "Destination changed or did not confirm the Git import."),
                Err(e) => abort(s, e),
            },
        );
    }
}
pub(super) fn panel(s: &State) -> El {
    let t = &s.theme;
    let state = &s.environments.transfer;
    if Route::current(s).is_none() && !state.include {
        return intro(
            "Text only. Git transfer needs an online source with the same repository origin.",
            t,
        );
    }
    let mut body = col().w_full().gap(6.).child(
        pill(
            "send-git",
            if state.include {
                "Include Git history and working files · On"
            } else {
                "Include Git history and working files · Off"
            },
            t,
            state.include,
            true,
        )
        .on_press(|s: &mut State| {
            release(s);
            let state = &mut s.environments.transfer;
            state.include = !state.include;
        }),
    );
    if !state.include {
        return body;
    }
    body=body.child(label("Includes local edits and non-ignored new files, even in shared checkouts. Check for secrets. Ignored untracked files and submodule contents stay behind.",12.,400.,t.waiting).wrap());
    if let Some(p) = &state.prepared {
        let snap = &p.snapshot;
        let kind = if snap.dirty {
            "Work in progress"
        } else {
            "Clean checkout"
        };
        let diff = snap
            .common
            .as_ref()
            .map(|base| format!("Changes since {}", &base[..10]))
            .unwrap_or_else(|| {
                "No common base · sends full history · only working changes shown".into()
            });
        let count = if snap.count > snap.files.len() {
            format!("{} of {} paths", snap.files.len(), snap.count)
        } else {
            format!("{} paths", snap.count)
        };
        let mut review = col()
            .w_full()
            .padding(10.)
            .gap(5.)
            .fill(c(t.background))
            .radius(9.)
            .child(label(
                format!(
                    "{kind} · {} · {:.2} MiB",
                    &snap.tip[..10],
                    snap.size as f64 / 1048576.
                ),
                13.,
                600.,
                t.text,
            ))
            .child(label(format!("{diff} · {count}"), 12., 400., t.muted).wrap());
        if !snap.files.is_empty() {
            review = review.child(
                col()
                    .w_full()
                    .max_h(125.)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(mono(snap.files.join("\n"), 11.5, t.text).wrap()),
            );
        }
        body = body.child(
            review
                .child(pill("send-discard", "Discard snapshot", t, false, true).on_press(release)),
        );
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_or_oversized_snapshot_and_chunks() {
        let mut snapshot = Snapshot {
            token: "opaque".into(),
            tip: "a".repeat(40),
            size: 32,
            count: 0,
            files: vec![],
            dirty: false,
            common: None,
        };
        assert!(snapshot.valid());
        snapshot.size = LIMIT + 1;
        assert!(!snapshot.valid());
        snapshot.size = 1;
        snapshot.tip = "--option".into();
        assert!(!snapshot.valid());
        assert_eq!(
            chunk(&json!({"size":2,"data":"aGk="}), 3, 5).unwrap(),
            ("aGk=", 5)
        );
        assert!(chunk(&json!({"size":0,"data":""}), 0, 1).is_err());
        assert!(chunk(&json!({"size":2,"data":"aGk="}), 1, 2).is_err());
        assert!(chunk(&json!({"size":CHUNK+1,"data":"AA=="}), 0, LIMIT).is_err());
        assert!(chunk(&json!({"size":1,"data":"too long"}), 0, LIMIT).is_err());
        assert!(chunk(&json!({"size":1,"data":"AA=="}), u64::MAX, u64::MAX).is_err());
    }
}
