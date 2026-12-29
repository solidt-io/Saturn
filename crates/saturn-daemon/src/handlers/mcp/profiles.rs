//! Only owner RPC can change these selections. Repository configuration,
//! tool arguments and client-supplied role names never participate.
use super::*;
use rusqlite::{Connection as Db, OptionalExtension, params};
use sha2::{Digest, Sha256};

pub(super) fn open(core: &Core) -> R<()> {
    core.store.conn().execute_batch(
        "
        create table if not exists mcp_settings(
            kind text not null, project text not null, subject text not null,
            value text not null, installation text not null, primary key(kind,project,subject)
        );
        create table if not exists mcp_version(id integer primary key, version integer not null);
        insert or ignore into mcp_version values (1,1);
    ",
    )?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Policy {
    pub session: String,
    pub project: String,
    pub role: String,
    pub scope: String,
    pub profile: String,
    pub installation: String,
    pub access: Access,
    pub archived: bool,
    agent: Option<String>,
    cwd: String,
    repo: String,
}

fn get(db: &Db, scope: &str, project: &str, subject: &str) -> R<Option<(String, String)>> {
    Ok(db.query_row("select value, installation from mcp_settings where kind=?1 and project=?2 and subject=?3",
        params![scope,project,subject],|r|Ok((r.get(0)?,r.get(1)?))).optional()?)
}

fn role(db: &Db, session: &Session) -> R<String> {
    Ok(get(db, "assignment", &session.project_id, &session.id)?
        .map(|(name, _)| name)
        .unwrap_or_else(|| session.agent.clone().unwrap_or_else(|| "default".into())))
}

fn revision(db: &Db, packages: u64) -> R<u64> {
    let version: u64 = db.query_row("select version from mcp_version where id=1", [], |r| {
        r.get(0)
    })?;
    let digest = Sha256::digest(serde_json::to_vec(&(packages, version))?);
    let mut bytes = [0; 8];
    bytes[2..].copy_from_slice(&digest[..6]);
    Ok(u64::from_be_bytes(bytes))
}

fn selected(db: &Db, session: Session) -> R<Policy> {
    select(db, session, None)
}

struct Proposed<'a> {
    scope: &'a str,
    choice: Option<(String, String)>,
}

fn select(db: &Db, session: Session, proposed: Option<Proposed<'_>>) -> R<Policy> {
    let role = role(db, &session)?;
    let mut choice = ("default", "standard".to_owned(), String::new());
    for (scope, key) in [
        ("session", session.id.as_str()),
        ("role", &role),
        ("project", ""),
    ] {
        let setting = match &proposed {
            Some(change) if change.scope == scope => change.choice.clone(),
            _ => get(db, scope, &session.project_id, key)?,
        };
        if let Some((profile, installation)) = setting {
            choice = (scope, profile, installation);
            break;
        }
    }
    Ok(Policy {
        session: session.id,
        project: session.project_id,
        role,
        scope: choice.0.to_owned(),
        profile: choice.1,
        installation: choice.2,
        access: session.access,
        archived: session.archived,
        agent: session.agent,
        cwd: session.cwd,
        repo: session.repo,
    })
}

fn installation(registry: &Registry, name: &str) -> R<String> {
    ensure!(
        registry.has_profile(name),
        "MCP profile {name} is disabled or missing"
    );
    if matches!(name, "standard" | "empty") {
        return Ok(String::new());
    }
    Ok(registry.identity(name)?.to_owned())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Configure {
    session_id: String,
    scope: String,
    profile: Value,
    revision: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Role {
    session_id: String,
    role: Value,
    revision: Option<u64>,
}

pub(super) fn configure(core: &Core, method: &str, params: Value) -> R<Value> {
    let (version, registry, error) = core.mcp_registry();
    let (sid, scope, name, expect) = if method == "mcp.role" {
        let v: Role = p(params)?;
        (v.session_id, "assignment".into(), v.role, v.revision)
    } else {
        let v: Configure = p(params)?;
        ensure!(
            matches!(v.scope.as_str(), "project" | "session" | "role"),
            "Unknown profile scope"
        );
        (v.session_id, v.scope, v.profile, v.revision)
    };
    let session = core.session(&sid)?;
    let mut db = core.store.conn();
    let txn = db.transaction()?;
    if let Some(expected) = expect {
        ensure!(
            revision(&txn, version)? == expected,
            "MCP settings changed. Inspect again."
        )
    }
    if method == "mcp.preview" {
        let choice = if name.is_null() {
            None
        } else {
            let name = name.as_str().context("Expected a profile or null")?;
            Some((name.to_owned(), installation(&registry, name)?))
        };
        let policy = select(
            &txn,
            session,
            Some(Proposed {
                scope: &scope,
                choice,
            }),
        )?;
        let revision = revision(&txn, version)?;
        drop(txn);
        drop(db);
        return core.render_mcp(Catalog::resolve(
            core, policy, revision, version, registry, error,
        )?);
    }
    let project = &session.project_id;
    let subject = match scope.as_str() {
        "role" => role(&txn, &session)?,
        "project" => String::new(),
        _ => sid.clone(),
    };
    if name.is_null() {
        txn.execute(
            "delete from mcp_settings where kind=?1 and project=?2 and subject=?3",
            params![scope, project, subject],
        )?;
    } else {
        let name = name.as_str().context("Expected a name or null")?;
        let owner = if scope == "assignment" {
            ensure!(saturn_rune::package::id(name), "Invalid agent role");
            String::new()
        } else {
            installation(&registry, name)?
        };
        txn.execute(
            "insert or replace into mcp_settings values(?1,?2,?3,?4,?5)",
            params![scope, project, subject, name, owner],
        )?;
    }
    txn.execute("update mcp_version set version=version+1 where id=1", [])?;
    txn.commit()?;
    drop(db);
    core.emit_mcp(None);
    core.render_mcp(Catalog::load(core, &sid)?)
}

fn facts(core: &Core, registry: &Registry, policy: &Policy) -> Facts {
    let mut facts = Facts {
        orchestrator: crate::handlers::bots::orchestrates(core, &policy.session),
        ..Facts::default()
    };
    let agents = saturn_base::agents::with_installed(&core.config().agents, None);
    let mut labels = vec![];
    for agent in agents
        .iter()
        .filter(|a| a.chat.is_some() && a.installed != Some(false))
    {
        facts.agents.push(agent.name.clone());
        labels.push(if agent.models.is_empty() {
            agent.name.clone()
        } else {
            format!("{} (models: {})", agent.name, agent.models.join(", "))
        });
    }
    facts.agent_summary = if labels.is_empty() {
        "none installed".into()
    } else {
        labels.join("; ")
    };
    if registry.needs_guide(&policy.profile)
        && let Ok(root) = crate::handlers::wiki_root(core)
    {
        let guide = saturn_tools::wiki::guide(&root);
        if let Some(text) = guide.agents {
            let end = text.floor_char_boundary(32_000);
            facts.guide = text[..end].trim_end().to_owned();
            if end < text.len() {
                facts.guide.push('…');
            }
        }
        let mut skills = vec![];
        let mut used = 0;
        for skill in guide.skills {
            let label = format!("{}: {}", skill.name, skill.description);
            used += label.len() + 2;
            if used > 16_000 {
                break;
            }
            facts.skills.push(skill.name);
            skills.push(label);
        }
        facts.skill_summary = skills.join("; ");
    }
    facts
}

pub(super) struct Catalog {
    pub agents: Vec<String>,
    pub registry: Arc<Registry>,
    pub policy: Policy,
    pub selection: Selection,
    pub packages: u64,
    pub revision: u64,
    pub error: Option<String>,
}

impl Catalog {
    pub fn load(core: &Core, sid: &str) -> R<Self> {
        let (packages, registry, error) = core.mcp_registry();
        let session = core.session(sid)?;
        let (policy, revision) = {
            let db = core.store.conn();
            (selected(&db, session)?, revision(&db, packages)?)
        };
        Self::resolve(core, policy, revision, packages, registry, error)
    }

    fn resolve(
        core: &Core,
        policy: Policy,
        revision: u64,
        packages: u64,
        registry: Arc<Registry>,
        mut error: Option<String>,
    ) -> R<Self> {
        let mut agents = vec![];
        let selection = (|| -> R<Selection> {
            ensure!(
                installation(&registry, &policy.profile)? == policy.installation,
                "This MCP profile belongs to another installation. Select it again."
            );
            if policy.profile == "empty" {
                return Ok(Selection::default());
            }
            let facts = facts(core, &registry, &policy);
            let mut selected = registry.select(&policy.profile, &facts)?;
            agents = facts.agents;
            if policy.access == Access::Readonly {
                // A read-only chat cannot dispatch through the endpoint.
                selected.tools.clear();
            }
            Ok(selected)
        })()
        .unwrap_or_else(|e| {
            error = Some(format!("{e:#}"));
            Selection::default()
        });
        Ok(Self {
            agents,
            registry,
            policy,
            selection,
            packages,
            revision,
            error,
        })
    }

    pub fn tool(&self, name: &str) -> R<&Binding> {
        self.selection
            .tools
            .iter()
            .find(|t| t.name == name)
            .with_context(|| format!("Unknown or hidden tool {name}"))
    }

    pub fn authority(&self) -> Authority {
        Authority {
            policy: self.policy.clone(),
            packages: self.packages,
            bindings: vec![],
        }
    }
}

/// Changes in unrelated packages must not revoke a review in another role.
/// Every provider, hook, route and visible name on this call must still match.
#[derive(Clone)]
pub(super) struct Authority {
    policy: Policy,
    packages: u64,
    pub bindings: Vec<(String, String)>,
}

impl Authority {
    pub fn check(&self, core: &Core) -> R<u64> {
        let session = core.session(&self.policy.session)?;
        let (version, _, _) = core.mcp_registry();
        ensure!(
            selected(&core.store.conn(), session)? == self.policy,
            "The MCP profile or session changed before dispatch"
        );
        if version == self.packages {
            return Ok(version);
        }
        let current = Catalog::load(core, &self.policy.session)?;
        ensure!(
            current.policy == self.policy,
            "The MCP session changed before dispatch"
        );
        for (name, expected) in &self.bindings {
            ensure!(
                current.tool(name)?.revision == *expected,
                "The provider of {name} changed before dispatch"
            );
        }
        Ok(current.packages)
    }
}

impl Core {
    pub(super) async fn inspect_mcp(&self, sid: &str) -> R<Value> {
        self.render_mcp(Catalog::load(self, sid)?)
    }

    fn render_mcp(&self, catalog: Catalog) -> R<Value> {
        let policy = &catalog.policy;
        let sid = policy.session.as_str();
        let selection = &catalog.selection;
        let profiles = catalog.registry.profile_ids().collect::<Vec<_>>();
        let mut tools = serde_json::to_value(&selection.tools)?;
        for (binding, row) in selection.tools.iter().zip(tools.as_array_mut().unwrap()) {
            let mut hooks = vec![];
            for id in &binding.hooks {
                let phase = if catalog.registry.hook_is_after(id)? {
                    "after"
                } else {
                    "before"
                };
                hooks.push(
                    json!({"provider":id,"phase":phase,"grants":catalog.registry.grants(id)?}),
                );
            }
            let ordered = hooks
                .iter()
                .filter(|h| h["phase"] == "before")
                .chain(hooks.iter().rev().filter(|h| h["phase"] == "after"))
                .collect::<Vec<_>>();
            row["hooks"] = json!(ordered.iter().map(|h| &h["provider"]).collect::<Vec<_>>());
            row["hookDetails"] = json!(ordered);
            row["formatter"] = json!(catalog.registry.formats(&binding.provider)?);
        }
        let reconnect = self
            .mcp
            .connections
            .lock()
            .unwrap()
            .values()
            .flatten()
            .any(|c| c.session == sid && c.reconnect(selection));
        let approvals = self
            .mcp
            .approvals
            .lock()
            .unwrap()
            .values()
            .filter(|a| a.session == sid && a.expires > now() && !a.answer.is_closed())
            .map(|a| a.details.clone())
            .collect::<Vec<_>>();
        Ok(
            json!({"sessionId":sid,"projectId":policy.project,"role":policy.role,"scope":policy.scope,
            "profile":policy.profile,"revision":catalog.revision,"profiles":profiles,
            "instructions":selection.instructions,"tools":tools,"resources":selection.resources,"prompts":selection.prompts,
            "approvals":approvals,"audit":audit::history(self,sid)?,"reconnect":reconnect,"error":catalog.error}),
        )
    }
}
