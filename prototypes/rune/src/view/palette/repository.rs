//! Active checkout entries are loaded once for each palette opening. Never
//! use a shell command string from the palette to run a task. The daemon
//! resolves the selected name against the current checkout's configuration.
use super::*;
use saturn_base::protocol::RepoConfig;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Checkout {
    pub(super) machine: String,
    pub(super) session: String,
    project: String,
    repo: String,
    branch: Option<String>,
    created: i64,
}

impl Checkout {
    pub(super) fn active(s: &State) -> Option<Self> {
        let row = s.active().filter(|r| !r.archived)?;
        let machine = s.machine(&row.id);
        (s.machine(&row.project_id) == machine
            && s.machines.iter().any(|m| m.key == machine && m.online))
        .then(|| Self {
            machine: machine.into(),
            session: row.id.clone(),
            project: row.project_id.clone(),
            repo: row.repo.clone(),
            branch: row.branch.clone(),
            created: row.created_at,
        })
    }
}

#[derive(Default)]
pub(super) struct Repository {
    ticket: u64,
    checkout: Option<Checkout>,
    pub rows: Vec<Run>,
}

#[derive(Clone)]
pub(super) struct Run {
    pub kind: &'static str,
    pub name: String,
    pub detail: String,
}

pub(super) fn load(s: &mut State, tx: &mut Tx) {
    if s.sample || view::components::disabled(s, "inspector") {
        return;
    }
    let Some(checkout) = Checkout::active(s) else {
        return;
    };
    let params =
        json!({"projectId":checkout.project,"repo":checkout.repo,"branch":checkout.branch});
    let ticket = s.sequence.wrapping_add(1);
    s.ui.palette.repository.ticket = ticket;
    s.request(
        &checkout.machine.clone(),
        "config.repo",
        params,
        move |s, result, _| {
            if !s.ui.palette.open
                || s.ui.palette.repository.ticket != ticket
                || Checkout::active(s).as_ref() != Some(&checkout)
            {
                return;
            }
            let Ok(value) = result else {
                return;
            };
            let Ok(repo) = serde_json::from_value::<RepoConfig>(value) else {
                return;
            };
            let rows = &mut s.ui.palette.repository;
            rows.checkout = Some(checkout);
            rows.rows = repo
                .tests
                .into_iter()
                .map(|test| Run {
                    kind: "test",
                    name: test.name,
                    detail: test.run,
                })
                .chain(repo.commands.into_iter().map(|cmd| Run {
                    kind: "command",
                    name: cmd.name,
                    detail: cmd.run,
                }))
                .take(1024)
                .collect();
        },
    );
    tx.request_poll();
}

pub(super) fn run(s: &mut State, index: usize, tx: &mut Tx) {
    let repo = &s.ui.palette.repository;
    if repo.checkout.is_none()
        || repo.checkout != Checkout::active(s)
        || view::components::disabled(s, "inspector")
    {
        s.error =
            Some("The checkout changed. Reopen the palette and choose the action again.".into());
        return;
    }
    let Some(item) = repo.rows.get(index).cloned() else {
        return;
    };
    s.dispatch("test.results", tx);
    if s.ui.inspector {
        inspector::run(s, item.kind, &item.name, tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_actions_recheck_the_project_and_branch_before_dispatch() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let scope = Checkout::active(&s).unwrap();
        s.ui.palette.repository.checkout = Some(scope.clone());
        s.ui.palette.repository.rows.push(Run {
            kind: "test",
            name: "unit".into(),
            detail: "cargo test".into(),
        });
        s.sessions
            .iter_mut()
            .find(|r| r.id == scope.session)
            .unwrap()
            .branch = Some("another-branch".into());
        let seq = s.sequence;
        run(&mut s, 0, &mut tx);
        assert!(s.error.as_ref().unwrap().contains("checkout changed"));
        assert_eq!(s.sequence, seq);
    }
}
