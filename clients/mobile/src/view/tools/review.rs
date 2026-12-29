use super::*;

pub(super) fn list(s: &State, t: Ink, mut view: El) -> El {
    view = view
        .child(search(s, t, "Repository, author or pull request"))
        .child(filter(
            s,
            t,
            "category",
            vec![
                ("".into(), "All".into()),
                ("review".into(), "Needs review".into()),
                ("pr".into(), "Mine".into()),
            ],
        ));
    for account in rows(&s.tools.data["accounts"]) {
        if let Some(e) = account["error"].as_str() {
            view = view.child(line(
                format!("{} · {e}", field(account, "host")),
                14.,
                t.amber,
            ));
        }
    }
    let category = s.tools.filter("category");
    let query = s.tools.query.text.trim().to_lowercase();
    let mut count = 0;
    for row in rows(&s.tools.data["items"]) {
        if row["kind"] == "issue" || !category.is_empty() && row["kind"] != category {
            continue;
        }
        let description = format!(
            "{} #{} · {} · {}",
            field(row, "repo"),
            row["number"],
            field(row, "author"),
            field(row, "branch")
        );
        if !query.is_empty()
            && !format!("{} {}", field(row, "title"), description)
                .to_lowercase()
                .contains(&query)
        {
            continue;
        }
        count += 1;
        if count <= s.tools.limit {
            let item = row.clone();
            view = view.child(entry(
                &format!("pull-{count}"),
                field(row, "title"),
                &description,
                t,
                move |s, tx| {
                    tx.blur();
                    s.pull_request(item.clone());
                },
            ));
        }
    }
    if s.tools.data["loading"] == true {
        return view.child(muted("Checking linked accounts…", t));
    }
    more(s, t, count, view)
}

fn patch(s: &State, t: Ink, mut view: El) -> El {
    let Some(text) = s.tools.extras.as_str() else {
        return view;
    };
    let files = text.split("\ndiff --git ").collect::<Vec<_>>();
    let mut paths = choices("patch-files");
    for (i, file) in files.iter().enumerate() {
        let path = file
            .lines()
            .next()
            .unwrap_or("")
            .rsplit_once(" b/")
            .map_or("Patch", |(_, v)| v);
        paths = paths.child(button(
            &format!("patch-file-{i}"),
            path,
            t,
            i == s.tools.patch_file,
            move |s, _| {
                s.tools.patch_file = i;
                s.tools.limit = 80;
            },
        ));
    }
    view = view.child(paths);
    let Some(file) = files.get(s.tools.patch_file) else {
        return view;
    };
    let mut before = 0u32;
    let mut after = 0u32;
    let mut diff = col().w_full().radius(10.).padding(8.).fill(t.code);
    for row in file.lines().take(s.tools.limit) {
        let parse = |word: Option<&str>| {
            word.and_then(|v| v.get(1..)?.split(',').next()?.parse::<u32>().ok())
                .unwrap_or_default()
        };
        let (num, color) = if row.starts_with("@@ ") {
            let mut numbers = row.split_whitespace().skip(1);
            before = parse(numbers.next());
            after = parse(numbers.next());
            (String::new(), t.accent)
        } else if row.starts_with('+') && !row.starts_with("+++") {
            after = after.saturating_add(1);
            (format!("    {:4}", after - 1), t.green)
        } else if row.starts_with('-') && !row.starts_with("---") {
            before = before.saturating_add(1);
            (format!("{:4}    ", before - 1), t.red)
        } else if row.starts_with(' ') {
            let label = format!("{before:4}{after:4}");
            before = before.saturating_add(1);
            after = after.saturating_add(1);
            (label, t.text)
        } else {
            (String::new(), t.muted)
        };
        let body = row.chars().take(4096).collect::<String>();
        diff = diff.child(
            label(format!("{num} {body}"), 13., 400., color)
                .font(TextStyle::new(13., 400.).mono())
                .wrap()
                .wrap_anywhere()
                .selectable(true),
        );
    }
    more(s, t, file.lines().count(), view.child(diff))
}

fn reviewers(s: &State, t: Ink, mut view: El) -> El {
    view = view.child(search(s, t, "Search names or teams"));
    let query = s.tools.query.text.trim().to_lowercase();
    let current = rows(&s.tools.detail["reviewers"]);
    let mut seen = BTreeSet::new();
    let mut count = 0;
    for person in current
        .iter()
        .chain(rows(&s.tools.candidates["candidates"]))
    {
        let team = person["team"] == true;
        let login = field(person, "login");
        if login.is_empty() || !seen.insert((team, login)) {
            continue;
        }
        let name = field(person, "name");
        if !format!("{name} {login}").to_lowercase().contains(&query) {
            continue;
        }
        let request = !current
            .iter()
            .any(|r| r["login"] == login && (r["team"] == true) == team);
        let label = format!("{} {login}", if team { "Team" } else { "@" });
        let action = if request {
            "Request review"
        } else {
            "Remove reviewer"
        };
        let login = login.to_string();
        count += 1;
        if count <= s.tools.limit {
            view = view.child(entry(
                &format!("reviewer-{count}"),
                &label,
                &format!("{name} · {action}"),
                t,
                move |s, _| {
                    s.tools.confirm = Some(Confirm::Reviewer {
                        login: login.clone(),
                        team,
                        request,
                    });
                },
            ));
        }
    }
    more(s, t, count, view)
}

pub(super) fn detail(s: &State, t: Ink, mut view: El) -> El {
    let w = &s.tools;
    let item = &w.selection;
    let pr = &w.detail;
    view = view.child(title(field(item, "title"), t)).child(hint(
        format!(
            "{} #{} · {}",
            field(item, "repo"),
            item["number"],
            field(item, "author")
        ),
        t,
    ));
    let mut tabs = choices("review-tabs");
    for (i, label) in ["Overview", "Patch", "Discussion", "Commits", "Reviewers"]
        .iter()
        .enumerate()
    {
        tabs = tabs.child(button(
            &format!("review-tab-{i}"),
            label,
            t,
            w.tab == i,
            move |s, _| {
                s.tools.tab = i;
                s.tools.limit = 80;
                if i == 4 && s.tools.job.is_none() {
                    s.candidates();
                }
            },
        ));
    }
    view = view.child(tabs);
    for warning in rows(&pr["warnings"])
        .iter()
        .chain(rows(&w.candidates["warnings"]))
        .filter_map(Value::as_str)
    {
        view = view.child(line(warning, 14., t.amber));
    }
    if pr.is_null() {
        return view;
    }
    match w.tab {
        1 => patch(s, t, view),
        2 | 3 => {
            let list = rows(&pr[if w.tab == 2 { "comments" } else { "commits" }]);
            for r in list.iter().take(w.limit) {
                let context = [
                    field(r, "author"),
                    field(r, "state"),
                    field(r, "path"),
                    field(r, "at"),
                ]
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                view = view.child(
                    card(t).child(hint(context, t)).child(
                        line(
                            field(r, if w.tab == 2 { "body" } else { "message" }),
                            15.,
                            t.text,
                        )
                        .selectable(true)
                        .wrap_anywhere(),
                    ),
                );
            }
            more(s, t, list.len(), view)
        }
        4 => reviewers(s, t, view),
        _ => {
            let head = field(pr, "head").to_string();
            view = view.child(muted(
                format!(
                    "{} → {} · {}",
                    field(item, "branch"),
                    field(item, "base"),
                    head.chars().take(12).collect::<String>()
                ),
                t,
            ));
            if item["kind"] == "review" && !head.is_empty() {
                view = view.child(button(
                    "pull-approve",
                    "Approve this revision",
                    t,
                    true,
                    move |s, _| s.tools.confirm = Some(Confirm::Approve(head.clone())),
                ));
            }
            view = view.child(
                line(field(pr, "body"), 16., t.text)
                    .wrap_anywhere()
                    .selectable(true),
            );
            for r in rows(&pr["reviewers"]) {
                view = view.child(muted(format!("Requested · {}", field(r, "login")), t));
            }
            view
        }
    }
}
