//! References use the owning project and repository. No API calls or
//! plugin-specific polling are necessary to render a thread.
use super::*;
use saturn_base::protocol::{BoardTask, ForgeItem};

pub(super) struct Pull<'a> {
    pub number: u64,
    pub title: &'a str,
    pub ci: Option<CiState>,
    pub url: Option<&'a str>,
}

#[derive(Default)]
pub(super) struct References<'a> {
    pub pull: Option<Pull<'a>>,
    pub tasks: Vec<&'a BoardTask>,
    pub issues: Vec<&'a ForgeItem>,
}

impl References<'_> {
    pub fn label(&self) -> Option<String> {
        let count = self.tasks.len() + self.issues.len();
        let mut label = self
            .tasks
            .first()
            .map(|t| t.id.clone())
            .or_else(|| self.issues.first().map(|r| format!("#{}", r.number)))?;
        if count > 1 {
            label.push_str(&format!(" +{}", count - 1));
        }
        Some(label)
    }
}

fn web(raw: &str) -> Option<&str> {
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(raw)
}

pub(super) fn lookup<'a>(s: &'a State, session: &Session) -> References<'a> {
    let mut refs = References::default();
    if s.sample {
        refs.pull = sample::REVIEWS
            .iter()
            .find(|(id, _)| session.id == *id)
            .map(|&(_, number)| Pull {
                number,
                ci: Some(CiState::Success),
                title: "Pull request",
                url: None,
            });
        return refs;
    }
    if !s.machine(&session.id).is_empty() || !s.machine(&session.project_id).is_empty() {
        return refs;
    }
    refs.tasks = crate::pages::thread_tasks(s, session);
    refs.pull = refs
        .tasks
        .iter()
        .find_map(|task| task.pr.as_ref())
        .map(|pr| Pull {
            number: pr.number,
            ci: pr.ci,
            title: &pr.title,
            url: web(&pr.url),
        });
    let forge = &s.sidebar.forge;
    if forge.items.is_empty() || !crate::pages::available(s, "review") {
        return refs;
    }
    let Some(project) = s.projects.iter().find(|p| p.id == session.project_id) else {
        return refs;
    };
    for item in &forge.items {
        if project.repos.len() > 1 && item.repo.rsplit('/').next() != Some(session.repo.as_str()) {
            continue;
        }
        if !forge.repos.iter().any(|r| {
            r.name == item.repo
                && r.forge == item.forge
                && r.project_id.as_ref() == Some(&session.project_id)
        }) {
            continue;
        }
        if item.kind == ForgeItemKind::Issue {
            if web(&item.url).is_some()
                && (session
                    .prompt
                    .as_ref()
                    .is_some_and(|p| p.contains(&format!("\n{}\n", item.url)))
                    || session
                        .branch
                        .as_ref()
                        .is_some_and(|b| b.starts_with(&format!("issue-{}-", item.number))))
            {
                refs.issues.push(item);
            }
        } else if refs.pull.is_none()
            && !item.fork
            && item.branch.as_ref().is_some_and(|b| !b.is_empty())
            && item.branch == session.branch
        {
            refs.pull = Some(Pull {
                number: item.number,
                ci: item.ci,
                title: &item.title,
                url: web(&item.url),
            });
        }
    }
    refs
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_web_links_without_credentials_are_available() {
        for value in [
            "javascript:alert(1)",
            "ftp://invalid",
            "file:///tmp/other",
            "https://user:token@host/",
            "http://host/\ncommand",
            "bad host",
        ] {
            assert!(web(value).is_none());
        }
        assert_eq!(
            web("https://host/project/1"),
            Some("https://host/project/1")
        );
    }

    #[test]
    fn foreign_repositories_and_forks_do_not_match_a_local_branch() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        s.drain(&mut Tx::default());
        let mut session = s.active().unwrap().clone();
        let mut repo = s
            .projects
            .iter()
            .find(|p| p.id == session.project_id)
            .unwrap()
            .clone();
        let mut other = repo.repos[0].clone();
        other.name = "mobile".into();
        repo.repos.push(other);
        s.put_project("", repo);
        session.repo = "saturn".into();
        session.branch = Some("issue-22-test".into());
        let repo = |repo: &str| json!({"forge":"local","name":repo,"url":"https://host","cloneUrl":"https://host","pushedAt":0,"projectId":session.project_id,"attention":0});
        let item = |kind: &str, repo: &str, number: u64, fork: bool| json!({"forge":"local","kind":kind,"repo":repo,"title":"fixture","branch":"issue-22-test","number":number,"url":format!("https://host/{number}"),"updatedAt":0,"fork":fork,"draft":false,"labels":[]});
        s.sidebar.forge=serde_json::from_value(json!({"accounts":[],"repos":[repo("org/mobile"),repo("org/saturn")],"loading":false,"items":[
           item("pr","org/saturn",2,true),item("pr","org/mobile",3,false),item("pr","org/saturn",4,false),
           item("issue","org/saturn",22,false),item("issue","org/mobile",22,false),item("issue","org/saturn",2,false)
        ]})).unwrap();
        s.sample = false;
        let refs = lookup(&s, &session);
        assert_eq!(refs.pull.unwrap().number, 4);
        assert_eq!(refs.issues.len(), 1);
        assert_eq!(refs.issues[0].number, 22);
        session.prompt = Some("Notes\nhttps://host/2\nDetails".into());
        assert_eq!(lookup(&s, &session).issues.len(), 2);
        s.owners.insert(session.id.clone(), "Mars".into());
        let refs = lookup(&s, &session);
        assert!(refs.pull.is_none() && refs.issues.is_empty());
    }
}
