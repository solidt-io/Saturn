use super::*;
use saturn_base::protocol::{ForgeRepo, Project};

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    if !available(s, "review") {
        s.notice = Some("The Code review view is disabled.".into());
        return;
    }
    s.pages.review.repos_search.clear();
    s.pages.review.browse = true;
    s.pages.review.workspace = false;
    if s.page != "review" {
        s.dispatch("review", tx);
    }
    tx.focus_when_shown("review-repo-search", false);
}
fn close(s: &mut State) {
    if !s.pages.requests.contains_key(&("forge.clone", false)) {
        s.pages.review.browse = false;
    }
}

fn clone(s: &mut State, forge: &str, name: &str, tx: &mut Tx) {
    if s.page != "review" || !enabled(s) {
        return;
    }
    let found = s
        .sidebar
        .forge
        .repos
        .iter()
        .any(|r| r.name == name && r.forge == forge && r.project_id.is_none());
    if !found {
        return;
    }
    let name = name.to_owned();
    let forge = forge.to_owned();
    call(
        s,
        "",
        "forge.clone",
        json!({"forge":forge,"repo":name}),
        tx,
        move |s, data, tx| {
            let project: Project = serde_json::from_value(data)?;
            s.notice = Some(format!(
                "Added {} · {}",
                project.name,
                project.repos.first().map_or("", |r| r.path.as_str())
            ));
            if let Some(repo) = s
                .sidebar
                .forge
                .repos
                .iter_mut()
                .find(|r| r.forge == forge && r.name == name)
            {
                repo.project_id = Some(project.id.clone());
            }
            let browse = s.pages.review.browse;
            s.pages.review.browse = false;
            let id = project.id.clone();
            s.put_project("", project);
            if browse && s.page == "review" {
                s.dispatch(&format!("project:{id}"), tx);
            } else if s.page == "review" {
                load(s, true, tx);
            }
            Ok(())
        },
    );
}

pub(super) fn action(s: &State, repo: &ForgeRepo, key: &str) -> El {
    let t = &s.theme;
    if let Some(id) = &repo.project_id {
        let id = id.clone();
        button(t, key, "Open project", false).on_press(move |s: &mut State, tx: &mut Tx| {
            close(s);
            s.dispatch(&format!("project:{id}"), tx);
        })
    } else if s.pages.requests.contains_key(&("forge.clone", false)) {
        hint(t, "Cloning…")
    } else {
        let name = repo.name.clone();
        let forge = repo.forge.clone();
        primary(t, key, "folder", "Clone")
            .on_press(move |s: &mut State, tx: &mut Tx| clone(s, &forge, &name, tx))
    }
}

pub(super) fn render(s: &State) -> El {
    let t = &s.theme;
    let r = &s.pages.review;
    let q = r.repos_search.text.trim().to_lowercase();
    let mut repos = s
        .sidebar
        .forge
        .repos
        .iter()
        .filter(|repo| q.is_empty() || repo.name.to_lowercase().contains(&q))
        .collect::<Vec<_>>();
    repos.sort_by_key(|r| (r.project_id.is_some(), std::cmp::Reverse(r.pushed_at)));
    let mut body = col().w_full().gap(8.).child(
        input(
            t,
            "review-repo-search",
            "Search repositories",
            &r.repos_search,
            |s| &mut s.pages.review.repos_search,
        )
        .w_full(),
    );
    if repos.is_empty() {
        body = body.child(note(
            t,
            if s.pages.requests.contains_key(&("forge.get", true)) {
                "Loading…"
            } else if s.sidebar.forge.accounts.is_empty() {
                "No connected accounts. Clone by URL or configure a GitHub or Forgejo account."
            } else {
                "No matching repositories."
            },
        ));
    }
    if repos.len() > 80 {
        body = body.child(note(
            t,
            "Showing the first 80 matches. Narrow the search to find other repositories.",
        ));
    }
    for (i, repo) in repos.into_iter().take(80).enumerate() {
        let caption = col()
            .w(0.)
            .min_w(0.)
            .grow(1.)
            .child(label(&repo.name, 13., 550., t.text).truncate())
            .child(hint(t, &repo.forge));
        body = body.child(line().w_full().py(5.).child(caption).child(action(
            s,
            repo,
            &format!("review-repo-clone-{i}"),
        )));
    }
    let mut actions = line().w_full().child(spring());
    if !s.pages.requests.contains_key(&("forge.clone", false)) {
        actions = actions
            .child(button(t, "review-repo-close", "Cancel", false).on_press(close))
            .child(
                primary(t, "review-repo-url", "globe", "Clone from URL").on_press(
                    |s: &mut State, tx: &mut Tx| {
                        close(s);
                        s.dispatch("clone_project", tx);
                    },
                ),
            );
    }
    dialog(
        t,
        "review-repositories",
        "Repositories",
        body,
        actions,
        close,
    )
}
