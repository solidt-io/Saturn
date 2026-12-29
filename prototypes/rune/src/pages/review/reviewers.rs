//! Reviewer edits are deltas. A retry applies only batches the forge has
//! not yet acknowledged, so it never rewrites another user's whole list.
use super::*;

#[derive(Clone, Debug)]
struct Person {
    login: String,
    team: bool,
    name: String,
    requested: bool,
    selected: bool,
}
impl Person {
    fn key(&self) -> (bool, String) {
        (self.team, self.login.to_lowercase())
    }
    fn parse(value: &Value, requested: bool) -> Option<Self> {
        let login = value["login"].as_str()?.trim();
        if login.is_empty() {
            return None;
        }
        Some(Self {
            login: login.into(),
            team: value["team"].as_bool().unwrap_or(false),
            name: value["name"].as_str().unwrap_or_default().into(),
            requested,
            selected: requested,
        })
    }
    fn wire(&self) -> Value {
        json!({"login":self.login,"team":self.team})
    }
}

#[derive(Default)]
pub(super) struct Picker {
    id: Value,
    author: String,
    search: TextEdit,
    people: BTreeMap<(bool, String), Person>,
    warnings: Vec<String>,
}

impl Picker {
    fn add(&mut self, candidate: Person) {
        if candidate.team || !candidate.login.eq_ignore_ascii_case(&self.author) {
            self.people.entry(candidate.key()).or_insert(candidate);
        }
    }

    fn extend(&mut self, values: &Value, requested: bool) {
        for person in values
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| Person::parse(v, requested))
        {
            self.add(person);
        }
    }
    fn matching(&self) -> Vec<Person> {
        let query = self
            .search
            .text
            .trim()
            .trim_start_matches('@')
            .to_lowercase();
        let mut rows = self
            .people
            .values()
            .filter(|p| {
                query.is_empty()
                    || p.login.to_lowercase().contains(&query)
                    || p.name.to_lowercase().contains(&query)
            })
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| !r.requested);
        if !query.is_empty()
            && query.len() <= 255
            && query
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.'))
            && !query.eq_ignore_ascii_case(&self.author)
            && !rows.iter().any(|r| r.login.eq_ignore_ascii_case(&query))
        {
            rows.push(Person {
                login: query,
                team: false,
                name: "Request by username".into(),
                selected: false,
                requested: false,
            });
        }
        rows
    }
    fn batch(&self) -> Option<(bool, Vec<Person>)> {
        for requested in [true, false] {
            let people = self
                .people
                .values()
                .filter(|p| p.selected == requested && p.requested != requested)
                .take(15)
                .cloned()
                .collect::<Vec<_>>();
            if !people.is_empty() {
                return Some((requested, people));
            }
        }
        None
    }

    fn acknowledged(&mut self, people: &[Person]) {
        for person in people {
            if let Some(item) = self.people.get_mut(&person.key()) {
                item.requested = person.selected;
            }
        }
    }
}

fn busy(s: &State) -> bool {
    s.pages
        .requests
        .contains_key(&("forge.setReviewers", false))
}
pub(super) fn open(s: &mut State, tx: &mut Tx) {
    let Some(item) = current(s).filter(|i| i.kind != ForgeItemKind::Issue) else {
        return;
    };
    let id = reference(item);
    let mut picker = Picker {
        id: id.clone(),
        author: item.author.clone().unwrap_or_default(),
        ..Default::default()
    };
    picker.extend(&s.pages.review.detail["reviewers"], true);
    s.pages.review.people = Some(picker);
    tx.focus_when_shown("reviewer-search", false);
    call(
        s,
        "",
        "forge.reviewerCandidates",
        id.clone(),
        tx,
        move |s, data, _| {
            if let Some(p) = s.pages.review.people.as_mut().filter(|p| p.id == id) {
                p.extend(&data["candidates"], false);
                p.warnings = data["warnings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
            }
            Ok(())
        },
    );
}

fn close_picker(s: &mut State) {
    if !busy(s) {
        s.pages.review.people = None;
    }
}
fn toggle(s: &mut State, candidate: &Person) {
    if busy(s) {
        return;
    }
    let Some(p) = &mut s.pages.review.people else {
        return;
    };
    p.add(candidate.clone());
    if let Some(person) = p.people.get_mut(&candidate.key()) {
        person.selected = !person.selected;
    }
}

fn save(s: &mut State, tx: &mut Tx) {
    if busy(s) || s.page != "review" || !enabled(s) {
        return;
    }
    let Some(p) = s.pages.review.people.as_ref() else {
        return;
    };
    let id = p.id.clone();
    if current(s).map(reference).as_ref() != Some(&id) {
        return;
    }
    let Some((requested, batch)) = p.batch() else {
        s.pages.review.people = None;
        s.notice = Some("Updated reviewers.".into());
        select(s, id, tx);
        return;
    };
    let mut params = id.clone();
    params["requested"] = json!(requested);
    params["reviewers"] = json!(batch.iter().map(Person::wire).collect::<Vec<_>>());
    call(s, "", "forge.setReviewers", params, tx, move |s, _, tx| {
        if let Some(p) = s.pages.review.people.as_mut().filter(|p| p.id == id) {
            p.acknowledged(&batch);
            s.pages.review.detail["reviewers"] = json!(
                p.people
                    .values()
                    .filter(|r| r.requested)
                    .map(Person::wire)
                    .collect::<Vec<_>>()
            );
            save(s, tx);
        }
        Ok(())
    });
}

pub(super) fn summary(s: &State) -> El {
    let t = &s.theme;
    let review = &s.pages.review;
    let rows = review.detail["reviewers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| Person::parse(item, true))
        .map(|r| format!("{}{}", if r.team { "Team · " } else { "@" }, r.login))
        .collect::<Vec<_>>();
    let mut bar = line()
        .w_full()
        .child(label("Reviewers", 12., 550., t.muted))
        .child(flex(
            label(
                if rows.is_empty() {
                    "None requested".to_owned()
                } else {
                    rows.join(", ")
                },
                12.5,
                450.,
                t.text,
            )
            .wrap(),
        ));
    if review.detail.is_object() {
        bar = bar.child(button(t, "review-manage", "Manage reviewers", false).on_press(open));
    }
    bar
}

pub(super) fn render(s: &State) -> Option<El> {
    let p = s.pages.review.people.as_ref()?;
    let t = &s.theme;
    let mut body = col()
        .gap(8.)
        .child(hint(
            t,
            &format!(
                "{} #{}",
                p.id["repo"].as_str().unwrap_or_default(),
                p.id["number"]
            ),
        ))
        .child(
            text_input(&p.search, TextStyle::new(t.sidebar_font, 400.))
                .key("reviewer-search")
                .label("Find reviewers")
                .placeholder("Find people or teams, or enter a username", c(t.dim))
                .fill(c(t.side))
                .color(c(t.text))
                .radius(8.)
                .padding(8.)
                .h(34.)
                .single_line()
                .w_full()
                .on_edit_opt(|s: &mut State| s.pages.review.people.as_mut().map(|p| &mut p.search)),
        );
    for warning in &p.warnings {
        body = body.child(label(warning, 12., 400., t.waiting).wrap());
    }
    if s.pages
        .requests
        .contains_key(&("forge.reviewerCandidates", true))
    {
        body = body.child(note(t, "Loading people and teams…"));
    }
    let candidates = p.matching();
    if candidates.is_empty() {
        body = body.child(note(t, "No matching reviewers."));
    }
    for (i, candidate) in candidates.into_iter().enumerate() {
        let text = if candidate.team {
            format!("Team · {}", candidate.login)
        } else {
            format!("@{}", candidate.login)
        };
        let mut item = btn(t, format!("reviewer-item-{i}"), &text)
            .h(38.)
            .w_full()
            .child(icon(
                if candidate.selected { "check" } else { "plus" },
                14.,
                if candidate.selected { t.working } else { t.dim },
            ))
            .child(label(text, 13., 500., t.text))
            .child(flex(hint(t, &candidate.name)));
        if candidate.selected != candidate.requested {
            item = item.child(chip(
                t,
                if candidate.selected {
                    "Request"
                } else {
                    "Remove"
                },
                if candidate.selected {
                    t.idle
                } else {
                    t.waiting
                },
            ));
        }
        body = body.child(item.on_press(move |s: &mut State| toggle(s, &candidate)));
    }
    let mut buttons = line().w_full().child(spring());
    if busy(s) {
        buttons = buttons.child(note(t, "Updating reviewers…"));
    } else {
        buttons =
            buttons.child(button(t, "reviewers-cancel", "Cancel", false).on_press(close_picker));
        if p.batch().is_some() {
            buttons = buttons
                .child(primary(t, "reviewers-save", "check", "Apply changes").on_press(save));
        }
    }
    Some(dialog(
        t,
        "reviewer-dialog",
        "Reviewers",
        body,
        buttons,
        close_picker,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewer_delta_keeps_team_names_separate_and_retries_unacknowledged_batches() {
        let mut p = Picker {
            author: "Owner".into(),
            ..Default::default()
        };
        p.extend(
            &json!([{"login":"owner"},{"login":"team","team":true}]),
            true,
        );
        p.extend(
            &json!([{"login":"TEAM","team":true},{"login":"team"}]),
            false,
        );
        assert_eq!(p.people.len(), 2);
        for i in 0..15 {
            p.add(Person::parse(&json!({"login":format!("u{i}")}), false).unwrap());
        }
        for item in p.people.values_mut() {
            item.selected = !item.requested;
        }
        let (add, batch) = p.batch().unwrap();
        assert!(add);
        assert_eq!(batch.len(), 15);
        p.acknowledged(&batch);
        let (add, batch) = p.batch().unwrap();
        assert!(add);
        assert_eq!(batch.len(), 1);
        p.acknowledged(&batch);
        let (add, batch) = p.batch().unwrap();
        assert!(!add);
        assert_eq!(batch.len(), 1);
        assert!(batch[0].team);
        p.acknowledged(&batch);
        assert!(p.batch().is_none());
    }
}
