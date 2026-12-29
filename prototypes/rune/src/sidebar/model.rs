use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub(super) enum Mode {
    #[default]
    Projects,
    Status,
    Flat,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Activity {
    Waiting,
    Working,
    Idle,
}

// Prefer a blocked conversation over activity in a different split.
// Equal phases keep the root ahead of its tabs.
pub(super) fn pressing<'a>(s: &'a State, root: &'a Session) -> &'a Session {
    fn priority(s: &State, r: &Session) -> u8 {
        if r.status == SessionStatus::Exited {
            return 6;
        }
        if s.sidebar.org.questions.contains(&r.id) {
            return 1;
        }
        if s.waiting.contains(&r.id) || crate::settings::packages::mcp::waiting(s, &r.id) > 0 {
            return 0;
        }
        if s.sidebar.org.busy.contains(&r.id) || r.status == SessionStatus::Running {
            return 4;
        }
        if crate::chat::limited(s, &r.id) {
            return 3;
        }
        if !organize::seen(s, r) {
            return 2;
        }
        if s.sidebar.org.background.get(&r.id).is_some_and(|n| *n > 0) {
            return 5;
        }
        6
    }
    let members = crate::view::members(s, root);
    if members.is_empty() {
        return root;
    }
    std::iter::once(root)
        .chain(members)
        .min_by_key(|r| priority(s, r))
        .unwrap_or(root)
}

impl Activity {
    pub fn of(s: &State, session: &Session) -> Self {
        Self::of_tab(s, pressing(s, session))
    }

    pub(super) fn of_tab(s: &State, session: &Session) -> Self {
        match session.status {
            _ if s.waiting.contains(&session.id)
                || s.sidebar.org.questions.contains(&session.id)
                || crate::settings::packages::mcp::waiting(s, &session.id) > 0 =>
            {
                Self::Waiting
            }
            _ if s.sidebar.org.busy.contains(&session.id) => Self::Working,
            SessionStatus::Running => Self::Working,
            _ if crate::chat::limited(s, &session.id) => Self::Waiting,
            SessionStatus::Idle if !organize::seen(s, session) => Self::Waiting,
            _ => Self::Idle,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Needs you",
            Self::Working => "Working",
            Self::Idle => "Idle",
        }
    }

    pub fn color(self, t: &Appearance) -> u32 {
        match self {
            Self::Waiting => t.waiting,
            Self::Working => t.working,
            Self::Idle => t.muted,
        }
    }
}

#[derive(Default)]
pub(super) struct Group<'a> {
    pub key: String,
    pub name: String,
    pub projects: Vec<&'a str>,
    pub hosts: BTreeSet<&'a str>,
    pub sessions: Vec<&'a Session>,
}

// Match SSH and HTTPS spellings of a repository on separate machines. A project
// without a known origin keeps its own identity, even when its name is common.
pub(crate) fn origin(project: &Project) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    for repo in &project.repos {
        keys.push(repo_origin(repo.remote.as_deref()?)?);
    }
    keys.sort();
    (!keys.is_empty()).then_some(keys)
}

pub(crate) fn repo_origin(url: &str) -> Option<String> {
    let url = url.trim().to_lowercase();
    let rest = url.split_once("://").map_or(url.as_str(), |(_, r)| r);
    let rest = match rest.split_once('@') {
        Some((user, r)) if !user.contains('/') => r,
        _ => rest,
    };
    let (host, path) = rest.split_once(['/', ':'])?;
    let path = match path.split_once('/') {
        Some((port, p))
            if rest[host.len()..].starts_with(':')
                && !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            p
        }
        _ => path,
    };
    let path = path.trim_end_matches('/');
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!(
        "{host}/{}",
        path.strip_suffix(".git").unwrap_or(path)
    ))
}

pub(super) fn mode(s: &State) -> Mode {
    let prefs = &s.sidebar.saved;
    if !prefs.mode_set && prefs.mode == Mode::Projects && s.preference("sidebar_order") == "status"
    {
        Mode::Status
    } else {
        prefs.mode
    }
}

pub(super) fn host<'a>(s: &'a State, project: &str) -> &'a str {
    if s.sample {
        return sample::host(project);
    }
    let machine = s.machine(project);
    s.machines
        .iter()
        .find(|m| m.key == machine)
        .map_or("", |m| m.name.as_str())
}

fn sort(s: &State, rows: &mut Vec<&Session>) {
    rows.sort_by_key(|r| {
        std::cmp::Reverse(if s.sidebar.saved.by_created {
            r.created_at
        } else {
            r.last_activity
        })
    });
}

pub(super) fn groups(s: &State) -> (Vec<Group<'_>>, [usize; 2]) {
    let ui = &s.sidebar;
    let query = ui.input.text.trim().to_lowercase();
    let searching = !query.is_empty() || ui.filter.is_some();
    let mut groups: Vec<Group<'_>> = Vec::new();
    let mut indexes = HashMap::new();
    let mut origins = HashMap::new();
    let mut pinned = Group {
        key: "status:pinned".into(),
        name: "Pinned".into(),
        ..Group::default()
    };
    let mut asleep = Group {
        key: "status:snoozed".into(),
        name: "Snoozed".into(),
        ..Default::default()
    };
    let mut counts = [0; 2];
    for project in &s.projects {
        let machine = host(s, &project.id);
        if ui.host.as_ref().is_some_and(|h| h != machine) {
            continue;
        }
        let index = origin(project).map_or(groups.len(), |key| {
            *origins.entry(key).or_insert(groups.len())
        });
        if index == groups.len() {
            groups.push(Group {
                key: project.id.clone(),
                name: project.name.clone(),
                ..Group::default()
            });
        }
        groups[index].projects.push(&project.id);
        groups[index].hosts.insert(machine);
        indexes.insert(project.id.as_str(), index);
    }
    for session in &s.sessions {
        if session.archived || !searching && crate::view::owner_of(s, session).is_some() {
            continue;
        }
        if session.kind != SessionKind::Agent || session.parent_id.is_some() {
            let standalone = ui.saved.show_terminals
                && session.view == SessionView::Terminal
                && (session.status != SessionStatus::Exited
                    || s.workspace_session().is_some_and(|r| r.id == session.id));
            if !standalone
                && crate::view::members(s, session).is_empty()
                && crate::settings::packages::mcp::waiting(s, &session.id) == 0
                && !ui.saved.pinned.contains(&organize::key(s, session))
                && search::snippet(s, session).is_none()
            {
                continue;
            }
        }
        let Some(&index) = indexes.get(session.project_id.as_str()) else {
            continue;
        };
        if !query.is_empty() && search::snippet(s, session).is_none() {
            let fields = [
                Some(session.title.as_str()),
                session.branch.as_deref(),
                session.agent.as_deref(),
                session.model.as_deref(),
                Some(groups[index].name.as_str()),
                Some(host(s, &session.project_id)),
            ];
            if !fields
                .into_iter()
                .flatten()
                .any(|field| field.to_lowercase().contains(&query))
            {
                continue;
            }
        }
        let phase = Activity::of(s, session);
        match phase {
            Activity::Waiting => counts[0] += 1,
            Activity::Working => counts[1] += 1,
            Activity::Idle => {}
        }
        if ui.filter.is_some_and(|f| f != phase) {
            continue;
        }
        let k = organize::key(s, session);
        if !searching && ui.saved.snoozed.contains_key(&k) && !organize::needs_response(s, session)
        {
            asleep.sessions.push(session);
        } else if !searching && ui.saved.pinned.contains(&k) {
            pinned.sessions.push(session);
        } else {
            groups[index].sessions.push(session);
        }
    }
    if searching || mode(s) != Mode::Projects {
        let sessions: Vec<_> = groups.into_iter().flat_map(|g| g.sessions).collect();
        groups = if searching || mode(s) == Mode::Flat {
            vec![Group {
                sessions,
                ..Group::default()
            }]
        } else {
            [Activity::Waiting, Activity::Working, Activity::Idle]
                .into_iter()
                .map(|phase| Group {
                    key: format!("status:{}", phase.label()),
                    name: phase.label().into(),
                    sessions: sessions
                        .iter()
                        .copied()
                        .filter(|row| Activity::of(s, row) == phase)
                        .collect(),
                    ..Group::default()
                })
                .collect()
        };
    }
    if searching || ui.saved.hide_empty || mode(s) != Mode::Projects {
        groups.retain(|g| !g.sessions.is_empty());
    }
    for group in &mut groups {
        sort(s, &mut group.sessions);
    }
    if !pinned.sessions.is_empty() {
        let rank = ui
            .saved
            .pinned
            .iter()
            .enumerate()
            .map(|(i, k)| (k, i))
            .collect::<HashMap<_, _>>();
        pinned
            .sessions
            .sort_by_cached_key(|r| rank.get(&organize::key(s, r)).copied());
        groups.insert(0, pinned);
    }
    if !asleep.sessions.is_empty() {
        asleep
            .sessions
            .sort_by_cached_key(|r| ui.saved.snoozed.get(&organize::key(s, r)).copied());
        groups.push(asleep);
    }
    (groups, counts)
}

pub(super) fn review_count(s: &State) -> usize {
    if s.sample {
        return sample::REVIEWS.len();
    }
    s.sidebar
        .forge
        .items
        .iter()
        .filter(|i| {
            i.kind == ForgeItemKind::Review
                || i.kind == ForgeItemKind::Pr
                    && (i.ci == Some(CiState::Failure) || i.review == Some(ReviewState::Changes))
        })
        .count()
}
