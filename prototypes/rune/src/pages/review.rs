mod repositories;
mod reviewers;
mod workspace;
pub(crate) use workspace::available as review_available;

use super::*;
use saturn_base::protocol::{CiState, ForgeItem, ForgeItemKind, ReviewState};

#[derive(Default)]
pub(super) struct Review {
    selected: Option<Value>,
    detail: Value,
    patch: Option<String>,
    tab: &'static str,
    search: TextEdit,
    confirm: bool,
    browse: bool,
    repos_search: TextEdit,
    people: Option<reviewers::Picker>,
    workspace: bool,
    checkouts: std::collections::VecDeque<workspace::Checkout>,
}

pub(super) fn remove(s: &mut State, id: &str) {
    workspace::remove(s, id);
}

pub(crate) fn command(s: &mut State, name: &str, tx: &mut Tx) {
    if !crate::settings::packages::native(s,"review"){return;}
    match name {
        "review.repositories" => repositories::open(s, tx),
        "review.workspace" => workspace::show(s),
        _ => {}
    }
}
fn reference(row: &ForgeItem) -> Value {
    json!({"forge":row.forge,"repo":row.repo,"number":row.number})
}
fn current(s: &State) -> Option<&ForgeItem> {
    let id = s.pages.review.selected.as_ref()?;
    s.sidebar
        .forge
        .items
        .iter()
        .find(|row| reference(row) == *id)
}
pub(super) fn set(s: &mut State, state: ForgeState) {
    s.sidebar.forge = state;
    if current(s).is_none() {
        s.pages.review.selected = None;
        s.pages.review.confirm = false;
        s.pages.review.people = None;
    }
}
pub(super) fn load(s: &mut State, refresh: bool, tx: &mut Tx) {
    s.pages.review.workspace = false;
    call(
        s,
        "",
        "forge.get",
        json!({"refresh":refresh}),
        tx,
        |s, v, tx| {
            set(s, serde_json::from_value(v)?);
            if s.page == "review"
                && let Some(id) = s
                    .pages
                    .review
                    .selected
                    .clone()
                    .or_else(|| s.sidebar.forge.items.first().map(reference))
            {
                select(s, id, tx);
            }
            Ok(())
        },
    );
}
fn select(s: &mut State, id: Value, tx: &mut Tx) {
    let review = &mut s.pages.review;
    review.selected = Some(id.clone());
    review.tab = "Summary";
    review.detail = Value::Null;
    review.patch = None;
    review.confirm = false;
    review.people = None;
    call(s, "", "forge.detail", id.clone(), tx, move |s, v, _| {
        if s.pages.review.selected.as_ref() == Some(&id) {
            s.pages.review.detail = v;
        }
        Ok(())
    });
}
fn tab(s: &mut State, name: &'static str, tx: &mut Tx) {
    let r = &mut s.pages.review;
    r.tab = name;
    if name == "Code"
        && r.patch.is_none()
        && let Some(id) = r.selected.clone()
    {
        call(s, "", "forge.patch", id.clone(), tx, move |s, v, _| {
            if s.pages.review.selected.as_ref() == Some(&id) {
                s.pages.review.patch = Some(serde_json::from_value(v)?);
            }
            Ok(())
        });
    }
}
fn start(s: &mut State, tx: &mut Tx) {
    let Some(mut item) = s.pages.review.selected.clone() else {
        return;
    };
    item["mode"] = json!("review");
    call(s, "", "forge.open", item, tx, |s, mut v, tx| {
        open_session(s, "", v["session"].take(), tx)
    });
}
fn approve(s: &mut State, tx: &mut Tx) {
    let Some(item) = s.pages.review.selected.clone() else {
        return;
    };
    s.pages.review.confirm = false;
    call(s, "", "forge.approve", item.clone(), tx, move |s, _, tx| {
        if s.page == "review" && s.pages.review.selected.as_ref() == Some(&item) {
            load(s, true, tx);
        }
        Ok(())
    });
}
fn status(t: &Appearance, row: &ForgeItem) -> El {
    let (text, color) = match row.ci {
        Some(CiState::Success) => ("CI passed", t.idle),
        Some(CiState::Failure) => ("CI failed", t.error),
        Some(CiState::Pending) => ("CI running", t.waiting),
        None if row.draft => ("Draft", t.dim),
        None => ("Open", t.accent),
    };
    chip(t, text, color)
}
fn index(s: &State) -> El {
    let t = &s.theme;
    let r = &s.pages.review;
    let query = r.search.text.trim().to_lowercase();
    let mut list = scroll("review-list").gap(6.).padding(10.);
    for (kind, name, empty) in [
        (
            ForgeItemKind::Review,
            "Review requested",
            "No reviews waiting on you",
        ),
        (
            ForgeItemKind::Pr,
            "Your pull requests",
            "No open pull requests",
        ),
        (
            ForgeItemKind::Issue,
            "Issues assigned",
            "Nothing assigned to you",
        ),
    ] {
        list = list.child(label(name, 13., 600., t.text).ml(8.).mt(12.).mb(4.));
        let mut found = false;
        for (i, item) in s
            .sidebar
            .forge
            .items
            .iter()
            .enumerate()
            .filter(|(_, r)| r.kind == kind)
        {
            if !query.is_empty()
                && !format!(
                    "{} #{} {} {}",
                    item.repo,
                    item.number,
                    item.title,
                    item.author.as_deref().unwrap_or_default()
                )
                .to_lowercase()
                .contains(&query)
            {
                continue;
            }
            found = true;
            let id = reference(item);
            let on = r.selected.as_ref() == Some(&id);
            list = list.child(
                col()
                    .w_full()
                    .key(format!("review-item-{i}"))
                    .padding(10.)
                    .gap(6.)
                    .radius(8.)
                    .role("button")
                    .label(&item.title)
                    .focusable(true)
                    .hover(c(t.hover))
                    .fill(if on {
                        c(t.selected)
                    } else {
                        Color::TRANSPARENT
                    })
                    .child(
                        line()
                            .w_full()
                            .child(flex(hint(t, &format!("{} #{}", item.repo, item.number))))
                            .child(status(t, item)),
                    )
                    .child(label(&item.title, 13., 500., t.text).wrap())
                    .on_press(move |s: &mut State, tx: &mut Tx| select(s, id.clone(), tx)),
            );
        }
        if !found {
            list = list.child(label(empty, 12., 400., t.dim).ml(8.));
        }
    }
    let mut index = col().key("review-index").h_full().gap(2.).pt(12.);
    for account in &s.sidebar.forge.accounts {
        if let Some(error) = &account.error {
            index = index.child(
                label(format!("{} · {error}", account.host), 12., 400., t.error)
                    .wrap()
                    .px(10.),
            );
        }
    }
    index
        .child(
            input(
                t,
                "review-search",
                "Filter by repository, author or title",
                &r.search,
                |s| &mut s.pages.review.search,
            )
            .mx(12.),
        )
        .child(list)
}
fn detail(s: &State, item: &ForgeItem, narrow: bool) -> El {
    let r = &s.pages.review;
    let t = &s.theme;
    let mut heading = line()
        .w_full()
        .child(status(t, item))
        .child(hint(t, &format!("{} #{}", item.repo, item.number)))
        .child(spring());
    let link = item.url.clone();
    if link.starts_with("https://") || link.starts_with("http://") {
        heading =
            heading
                .child(tool(t, "review-open-url", "globe", "Open link").on_press(
                    move |s: &mut State, tx: &mut Tx| crate::browser::link(s, &link, tx),
                ));
    }
    let url = item.url.clone();
    heading = heading.child(
        tool(t, "review-copy", "copy", "Copy URL")
            .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(&url)),
    );
    if narrow {
        heading = heading.child(
            tool(t, "review-list-back", "back", "Back to list")
                .on_press(|s: &mut State| s.pages.review.selected = None),
        );
    }
    let mut tabs = line().w_full().scroll_x().key("review-tabs").gap(4.);
    for name in ["Summary", "Code", "Timeline", "Commits"] {
        if item.kind == ForgeItemKind::Issue && matches!(name, "Code" | "Commits") {
            continue;
        }
        tabs = tabs.child(
            button(t, format!("review-{name}"), name, r.tab == name)
                .on_press(move |s: &mut State, tx: &mut Tx| tab(s, name, tx)),
        );
    }
    let mut body = flex(col().key("review-detail").h_full().padding(18.).gap(10.))
        .child(heading)
        .child(label(&item.title, 19., 600., t.text).wrap());
    if let Some(branch) = &item.branch {
        body = body.child(
            line()
                .w_full()
                .child(icon("branch", 14., t.dim))
                .child(flex(
                    mono(
                        format!("{} ← {branch}", item.base.as_deref().unwrap_or("main")),
                        12.,
                        t.muted,
                    )
                    .truncate(),
                ))
                .child(chip(
                    t,
                    format!("+{}", item.additions.unwrap_or_default()),
                    t.idle,
                ))
                .child(chip(
                    t,
                    format!("−{}", item.deletions.unwrap_or_default()),
                    t.error,
                )),
        );
    }
    body = body.child(tabs).child(rule(t));
    let mut content = scroll("review-content").gap(8.);
    let detail = &r.detail;
    let repo = s
        .sidebar
        .forge
        .repos
        .iter()
        .find(|repo| repo.forge == item.forge && repo.name == item.repo);
    let cloned = repo.is_none_or(|r| r.project_id.is_some());
    match r.tab {
        "Code" => {
            let patch = r.patch.as_deref().unwrap_or("Loading diff…");
            // Grouping the diff into one selectable text block keeps large patches cheap.
            content = content.child(mono(patch, t.code_font, t.text).wrap().selectable(true));
        }
        "Timeline" | "Commits" => {
            let commits = r.tab == "Commits";
            let key = if commits { "commits" } else { "comments" };
            let rows = detail[key].as_array().map_or(&[][..], |a| a.as_slice());
            if rows.is_empty() {
                content = content.child(note(
                    t,
                    if commits {
                        "No commits to show"
                    } else {
                        "No comments yet"
                    },
                ));
            }
            for (index, row) in rows.iter().enumerate() {
                let name = row["author"].as_str().unwrap_or("Unknown author");
                let title = row[if commits { "message" } else { "body" }]
                    .as_str()
                    .unwrap_or_default();
                let mut header = line().w_full().child(label(name, 13., 600., t.text));
                if let Some(state) = row["state"].as_str().filter(|v| !v.is_empty()) {
                    header = header.child(chip(t, state, t.accent));
                }
                if let Some(at) = row["at"].as_str() {
                    header = header.child(hint(t, at));
                }
                let mut card = panel(t).child(header);
                if let Some(sha) = row["sha"].as_str() {
                    card = card.child(mono(sha, 11.5, t.muted).selectable(true));
                }
                if let Some(file) = row["path"].as_str()
                    && let Some(n) = row["line"].as_u64()
                {
                    let file = file.to_owned();
                    let location = format!("{file} · {n}");
                    if cloned && item.kind != ForgeItemKind::Issue {
                        card = card.child(
                            button(t, format!("review-line-comment-{index}"), &location, false)
                                .on_press(move |s: &mut State, tx: &mut Tx| {
                                    workspace::checkout(s, Some((file.clone(), n as usize)), tx)
                                }),
                        );
                    } else {
                        card = card.child(hint(t, &location));
                    }
                }
                content = content.child(card.child(note(t, title).selectable(true)));
            }
        }
        _ => {
            if let Some(user) = &item.author {
                content = content.child(hint(t, &format!("Opened by {user}")));
            }
            if item.kind != ForgeItemKind::Issue {
                content = content.child(reviewers::summary(s));
            }
            if let Some(warnings) = detail["warnings"].as_array() {
                for warning in warnings.iter().filter_map(Value::as_str) {
                    content = content.child(label(warning, 12., 400., t.waiting).wrap());
                }
            }
            content = content.child(crate::chat::markdown(
                detail["body"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .unwrap_or("No description"),
                "forge-description",
                s,
            ));
        }
    }
    body = body.child(content);
    if let Some(repo) = repo.filter(|repo| repo.project_id.is_none()) {
        body = body.child(
            line()
                .w_full()
                .child(flex(note(
                    t,
                    "Clone the repository to open a local review workspace.",
                )))
                .child(repositories::action(s, repo, "review-clone")),
        );
    }
    if item.kind != ForgeItemKind::Issue {
        let mut actions = line().w_full().flex_wrap().child(spring());
        if item.review == Some(ReviewState::Approved) {
            actions = actions.child(chip(t, "Approved", t.idle));
        } else if item.kind == ForgeItemKind::Review && !item.draft {
            actions = actions.child(
                button(t, "review-approve", "Approve…", false)
                    .on_press(|s: &mut State| s.pages.review.confirm = true),
            );
        }
        if cloned {
            if s.pages.requests.contains_key(&("forge.workspace", false)) {
                actions = actions.child(hint(t, "Preparing checkout…"));
            } else {
                actions = actions.child(
                    button(t, "review-checkout", "Review in editor", false)
                        .on_press(|s: &mut State, tx: &mut Tx| workspace::checkout(s, None, tx)),
                );
            }
            actions = actions
                .child(primary(t, "review-open", "chat", "Open review thread").on_press(start));
        }
        body = body.child(actions);
    }
    body
}

fn close(s: &mut State) {
    s.pages.review.confirm = false;
}
pub(super) fn render(s: &State, narrow: bool) -> El {
    if s.pages.review.workspace
        && let Some(page) = workspace::render(s, narrow)
    {
        return page;
    }
    let t = &s.theme;
    let mut top = title(s);
    if !narrow {
        for a in &s.sidebar.forge.accounts {
            top = top.child(chip(
                t,
                a.user.as_ref().unwrap_or(&a.id),
                if a.error.is_some() { t.error } else { t.idle },
            ));
        }
    }
    top = top.child(button(t, "review-browse", "Repositories", false).on_press(repositories::open));
    top = top.child(
        tool(t, "review-refresh", "refresh", "Refresh")
            .on_press(|s: &mut State, tx: &mut Tx| load(s, true, tx)),
    );
    let item = current(s);
    let mut content = flex(row().w_full());
    if !narrow || item.is_none() {
        content = content
            .child(if narrow {
                flex(index(s))
            } else {
                index(s).w(330.)
            })
            .child(el().w(1.).h_full().fill(c(t.divider)));
    }
    if let Some(item) = item {
        content = content.child(detail(s, item, narrow));
    } else if !narrow {
        content =
            content.child(flex(col().center()).child(note(t, "Select a pull request or issue.")));
    }
    let mut page = pane().child(top).child(rule(t)).child(content);
    if s.pages.review.browse {
        return page.child(repositories::render(s));
    }
    if let Some(picker) = reviewers::render(s) {
        return page.child(picker);
    }
    if s.pages.review.confirm
        && let Some(item) = item
    {
        page = page.child(dialog(
            t,
            "review-confirm",
            "Approve pull request?",
            note(
                t,
                &format!(
                    "Approve {} #{} · {} on the forge?",
                    item.repo, item.number, item.title
                ),
            ),
            line()
                .w_full()
                .child(spring())
                .child(button(t, "review-cancel", "Cancel", false).on_press(close))
                .child(primary(t, "review-confirm-approve", "check", "Approve").on_press(approve)),
            close,
        ));
    }
    page
}
