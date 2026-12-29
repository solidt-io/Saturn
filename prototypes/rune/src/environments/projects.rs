//! Project removal is distinct from deleting files. The daemon stops its
//! processes and archives sessions, so show the exact machine and paths.
use super::*;
use saturn_base::protocol::Project;

pub(super) struct Removal {
    pub(super) machine: String,
    name: String,
    project: Project,
    busy: bool,
}

impl Removal {
    fn valid(&self, s: &State) -> bool {
        !s.sample
            && self.project.id != "wiki"
            && s.machines
                .iter()
                .any(|m| m.key == self.machine && m.online && m.name == self.name)
            && s.machine(&self.project.id) == self.machine
            && s.projects.iter().any(|p| p == &self.project)
    }
}

pub(crate) fn remove_project(s: &mut State, id: &str, tx: &mut Tx) {
    if s.sample || id == "wiki" || !transfer::can_close(s) {
        return;
    }
    let Some(project) = s.projects.iter().find(|p| p.id == id).cloned() else {
        return;
    };
    let Some(m) = s
        .machines
        .iter()
        .find(|m| m.key == s.machine(id) && m.online)
    else {
        s.error = Some("Reconnect this machine before removing its project.".into());
        return;
    };
    let removal = Removal {
        machine: m.key.clone(),
        name: m.name.clone(),
        project,
        busy: false,
    };
    terminal::close_via(s, tx);
    transfer::release(s);
    s.environments.reset(Some(Dialog::Remove));
    s.environments.remove = Some(removal);
    tx.focus_when_shown("remove-cancel", false);
}
fn submit(s: &mut State, tx: &mut Tx) {
    let Some(target) = s.environments.remove.as_ref() else {
        return;
    };
    if target.busy || !target.valid(s) {
        return;
    }
    let machine = target.machine.clone();
    let id = target.project.id.clone();
    let title = target.project.name.clone();
    let pending = s.sessions.iter().filter(|row| row.project_id == id)
        .map(|r| r.id.clone()).collect::<Vec<_>>();
    for session in pending {
        crate::chat::pause_queue(s, &session);
    }
    if let Some(target) = &mut s.environments.remove {
        target.busy = true;
    }
    request(
        s,
        &machine,
        "projects.remove",
        json!({"id":id}),
        move |s, result, tx| {
            if let Some(target) = &mut s.environments.remove {
                target.busy = false;
            }
            match result {
                Ok(_) => {
                    s.projects.retain(|p| p.id != id);
                    if s.ui.project.as_deref() == Some(&id) {
                        s.ui.project = None;
                    }
                    close(s, tx);
                    s.notice = Some(format!("Removed {title} from Saturn"));
                }
                Err(error) => {
                    s.environments
                        .errors
                        .insert("projects.remove".into(), error);
                }
            }
        },
    );
    tx.request_poll();
}

pub(super) fn view(s: &State) -> El {
    let t = &s.theme;
    let Some(target) = &s.environments.remove else {
        return done(t);
    };
    let count = s
        .sessions
        .iter()
        .filter(|r| r.project_id == target.project.id)
        .count();
    let mut body=col().w_full().gap(10.)
        .child(title(&format!("Remove {} from {}?",target.project.name,target.name),t))
        .child(intro(&format!("Saturn will stop this project’s processes and archive its open sessions ({count}). Repository files stay on disk.",),t));
    for repo in &target.project.repos {
        body = body.child(mono(&repo.path, 12., t.muted).wrap());
    }
    let mut actions = row().w_full().gap(8.).center_y().child(spring());
    if target.busy {
        actions = actions.child(intro("Removing…", t));
    } else {
        actions = actions.child(pill("remove-cancel", "Cancel", t, false, false).on_press(close));
        if target.valid(s) {
            actions = actions
                .child(pill("remove-confirm", "Remove project", t, false, false).on_press(submit));
        } else {
            body = body.child(
                label(
                    "Project or machine changed. Reopen this action to review the current target.",
                    12.,
                    500.,
                    t.error,
                )
                .wrap(),
            );
        }
    }
    body.child(actions)
}
pub(super) fn busy(s: &State) -> bool {
    s.environments
        .remove
        .as_ref()
        .is_some_and(|target| target.busy)
}
