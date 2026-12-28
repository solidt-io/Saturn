use super::*;
use serde::Serialize;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    name: String,
    /// Empty for an orchestrator, which works across every project.
    #[serde(default)]
    project_id: String,
    agent: String,
    model: String,
    instructions: String,
    memory: String,
    #[serde(default)]
    wiki_page: Option<String>,
    task: String,
    interval_hours: i64,
    /// Its threads may see and steer sessions on every connected machine.
    #[serde(default)]
    orchestrator: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bot {
    id: String,
    #[serde(flatten)]
    profile: Profile,
    next_run: Option<i64>,
    last_run: Option<i64>,
    last_error: Option<String>,
    threads: Vec<String>,
}

impl Bot {
    fn schedule(&mut self, time: i64) {
        let hours = self.profile.interval_hours;
        self.next_run = (hours > 0).then(|| time + hours * 3_600_000);
    }

    fn save(&self, c: &Core) -> R<()> {
        c.store.conn().execute(
            "insert or replace into kv(key,value) values (?1,?2)",
            rusqlite::params![format!("bot:{}", self.id), serde_json::to_string(self)?],
        )?;
        Ok(())
    }

    fn run(&mut self, c: &Core, task: &str, scheduled: bool) -> R<Value> {
        let task = if task.trim().is_empty() {
            &self.profile.task
        } else {
            task
        };
        anyhow::ensure!(!task.trim().is_empty(), "Give the bot a task");
        if let Some(last) = self.threads.first().and_then(|id| c.store.session(id)) {
            anyhow::ensure!(
                last.status != SessionStatus::Running || last.archived,
                "The bot is already working"
            );
        }
        let sid = id();
        let b = &self.profile;
        let mut memory = b.memory.clone();
        if let Some(root) = c.config().wiki.path {
            memory.push_str(&format!(
                "\nShared LLM Wiki: {root}. Consult relevant pages for context."
            ));
        }
        if let Some(page) = &b.wiki_page {
            let loaded = wiki_root(c).and_then(|root| saturn_tools::wiki::read_page(&root, page));
            match loaded {
                Ok(f) if f.updated_at != 0 => {
                    let excerpt: String = f.text.chars().take(24000).collect();
                    memory.push_str(&format!(
                        "\nLinked wiki page {page} (reference material):\n{excerpt}"
                    ));
                }
                _ => {
                    let message = format!("Linked wiki page unavailable: {page}");
                    self.last_error = Some(message.clone());
                    if scheduled {
                        self.schedule(now());
                    }
                    self.save(c)?;
                    anyhow::bail!(message)
                }
            }
        }
        let prompt = format!(
            "{} · {}\n\n{}Instructions\n{}\n\nMemory\n{}\n\nTask\n{}",
            b.name,
            title_from(task, 48),
            if b.orchestrator {
                format!("Orchestrator skill\n{}\n", crate::orchestrator::SKILL)
            } else {
                String::new()
            },
            b.instructions,
            memory,
            task
        );
        let project = if b.orchestrator {
            crate::core::ORCHESTRATOR_PROJECT
        } else {
            &b.project_id
        };
        let start: ComposeStart = p(json!({"projectId": project, "agent": b.agent,
            "model": b.model, "view": "chat", "access": "ask", "prompt": prompt}))?;
        let time = now();
        if scheduled {
            // Claim this occurrence before launching, including across restarts.
            self.schedule(time);
            self.save(c)?;
        }
        self.last_run = Some(time);
        // The agent lists its tools while it starts, so the thread must already belong to the bot.
        self.threads.insert(0, sid.clone());
        self.save(c)?;
        let result = compose_start(c, &start, &sid, &[], false);
        self.last_error = result.as_ref().err().map(ToString::to_string);
        if result.is_ok() {
            self.threads.truncate(30);
        } else {
            self.threads.remove(0);
        }
        self.save(c)?;
        result
    }
}

fn list(c: &Core) -> R<Vec<Bot>> {
    c.store
        .entries("bot:")
        .into_iter()
        .map(|(_, v)| Ok(serde_json::from_str(&v)?))
        .collect()
}

pub(crate) fn orchestrates(c: &Core, session: &str) -> bool {
    list(c).is_ok_and(|bots| {
        bots.iter()
            .any(|b| b.profile.orchestrator && b.threads.iter().any(|t| t == session))
    })
}

fn get(c: &Core, id: &str) -> R<Bot> {
    let v = c
        .store
        .get(&format!("bot:{id}"))
        .ok_or_else(|| anyhow::anyhow!("Bot not found"))?;
    Ok(serde_json::from_str(&v)?)
}

pub(crate) fn tick(c: &Core) {
    let Ok(_lock) = c.bots_lock.try_lock() else {
        return;
    };
    let Ok(bots) = list(c) else { return };
    for mut bot in bots {
        if bot.next_run.is_some_and(|t| t <= now()) {
            let _ = bot.run(c, "", true);
        }
    }
}

pub(super) fn handle(c: &Core, method: &str, params: Value) -> R<Value> {
    let _lock = c
        .bots_lock
        .lock()
        .map_err(|_| anyhow::anyhow!("Bot store unavailable"))?;
    match method {
        "bots.list" => ok(list(c)?),
        "bots.save" => {
            let mut profile: Profile = p(params.clone())?;
            anyhow::ensure!(
                !profile.name.trim().is_empty()
                    && (profile.orchestrator || !profile.instructions.trim().is_empty()),
                "Name and instructions are required"
            );
            anyhow::ensure!(
                [0, 1, 6, 24, 168].contains(&profile.interval_hours),
                "Invalid schedule"
            );
            anyhow::ensure!(
                profile.interval_hours == 0 || !profile.task.trim().is_empty(),
                "A schedule needs a task"
            );
            if let Some(page) = &profile.wiki_page {
                let f = saturn_tools::wiki::read_page(&wiki_root(c)?, page)?;
                anyhow::ensure!(f.updated_at != 0, "Select an existing wiki page");
            }
            if profile.orchestrator {
                profile.project_id.clear();
            } else {
                anyhow::ensure!(
                    c.store.project(&profile.project_id).is_some(),
                    "Select a project"
                );
            }
            anyhow::ensure!(
                c.config()
                    .agents
                    .iter()
                    .any(|a| a.name == profile.agent && a.chat.is_some()),
                "Select a chat agent"
            );
            let mut bot = if let Some(id) = params["id"].as_str() {
                let mut bot = get(c, id)?;
                anyhow::ensure!(
                    bot.profile.orchestrator
                        || profile.orchestrator
                        || bot.profile.project_id == profile.project_id,
                    "Create a separate bot for another project"
                );
                let changed = profile.interval_hours != bot.profile.interval_hours;
                bot.profile = profile;
                if changed {
                    bot.schedule(now());
                }
                bot
            } else {
                let mut bot = Bot {
                    id: id(),
                    profile,
                    next_run: None,
                    last_run: None,
                    last_error: None,
                    threads: vec![],
                };
                bot.schedule(now());
                bot
            };
            bot.profile.name = bot.profile.name.trim().to_owned();
            bot.save(c)?;
            ok(bot)
        }
        "bots.run" => {
            let a: Id = p(params.clone())?;
            get(c, &a.id)?.run(c, params["task"].as_str().unwrap_or(""), false)
        }
        "bots.delete" => {
            let a: Id = p(params)?;
            c.store
                .conn()
                .execute("delete from kv where key=?1", [format!("bot:{}", a.id)])?;
            ok(true)
        }
        _ => anyhow::bail!("Unknown bot method"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::Emitter;
    use saturn_base::paths::Paths;

    #[tokio::test(flavor = "multi_thread")]
    async fn missed_schedule_is_claimed_once_even_when_the_agent_is_gone() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths {
            config: root.path().join("config"),
            data: root.path().join("data"),
            state: root.path().join("state"),
        };
        std::fs::create_dir_all(&paths.state).unwrap();
        let c = Core::new(paths, Arc::new(Emitter::default())).unwrap();
        let bot = Bot {
            id: id(),
            profile: Profile {
                name: "Review".into(),
                agent: "missing-test-agent".into(),
                model: String::new(),
                project_id: "missing".into(),
                instructions: "Review".into(),
                memory: String::new(),
                wiki_page: None,
                task: "Read".into(),
                interval_hours: 1,
                orchestrator: false,
            },
            next_run: Some(1),
            last_run: None,
            last_error: None,
            threads: vec![],
        };
        bot.save(&c).unwrap();
        tick(&c);
        let after = get(&c, &bot.id).unwrap();
        assert_eq!(after.next_run.unwrap(), after.last_run.unwrap() + 3_600_000);
        assert!(after.last_error.unwrap().contains("unknown agent"));
        tick(&c);
        assert_eq!(get(&c, &bot.id).unwrap().next_run, after.next_run);
        c.shutdown();
    }
}
