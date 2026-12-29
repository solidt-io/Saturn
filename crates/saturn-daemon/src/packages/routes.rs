//! Public action catalogue. The owner chooses which provider receives an alias.
//! A script cannot turn an ordinary string into a call to a private RPC.
use super::*;
use saturn_rune::package::Manifest;

#[derive(Clone)]
pub(super) struct Route {
    pub provider: String,
    pub target: String,
}

const READ_DOCUMENTS: &[&str] = &["documents.read"];
const WRITE_DOCUMENTS: &[&str] = &["documents.read", "documents.write"];

/// Native operation, grant set and legacy endpoint are one contract. A provider
/// can bind an alias to a Rune handler and call the native operation with the
/// same grants. Core methods such as sessions.stop cannot be intercepted.
fn permissions(method: &str, args: Option<&Value>) -> Option<&'static [&'static str]> {
    Some(match method {
        "board.list" | "board.history" | "board.get" => READ_DOCUMENTS,
        "board.create" | "board.update" | "board.remove" | "board.subtask" | "board.review" => {
            WRITE_DOCUMENTS
        }
        "board.send" => &["documents.read", "documents.write", "agents.delegate"],
        "board.docs"
            if args.is_some_and(|p| {
                matches!(p["request"]["action"].as_str(), Some("list" | "read"))
            }) =>
        {
            READ_DOCUMENTS
        }
        "board.docs" => WRITE_DOCUMENTS,
        "hub.docs" | "hub.issues"
            if args.is_some_and(|p| {
                matches!(
                    p["action"].as_str(),
                    Some("list" | "read" | "poll" | "thread")
                )
            }) =>
        {
            &["issues.read"]
        }
        "hub.docs" | "hub.issues" => &["issues.read", "issues.write"],
        "forge.get" | "forge.detail" | "forge.patch" | "forge.reviewerCandidates" => {
            &["forge.read"]
        }
        // Inspecting a patch is read-only. Creating a review workspace fetches Git
        // refs, writes a worktree and starts a shell.
        "forge.approve" | "forge.open" | "forge.clone" | "forge.setReviewers"
        | "forge.workspace" => &["forge.read", "forge.write"],
        "services.get" | "services.logs" => &["services.read"],
        "services.shell" | "services.action" => &["services.manage"],
        "bots.run" | "bots.save" => &["bots.manage", "agents.delegate"],
        "bots.list" | "bots.delete" => &["bots.manage"],
        "wiki.setup" | "wiki.maintain" => &["wiki.write", "agents.delegate"],
        "wiki.sync" | "wiki.write" | "wiki.remove" => &["wiki.write"],
        "wiki.skill" | "wiki.pages" | "wiki.guide" | "wiki.status" | "wiki.read" => &["wiki.read"],
        "design.history" | "design.read" | "design.save" | "design.propose"
        | "design.proposals" | "design.preview" | "design.dismiss" => &["design.manage"],
        _ => return None,
    })
}

fn method(action: &str) -> String {
    if let Some(name) = action.strip_prefix("documents.markdown.") {
        format!("board.{name}")
    } else if let Some(name) = action.strip_prefix("team.") {
        format!("hub.{name}")
    } else {
        action.into()
    }
}

fn authorize(m: &Manifest, method: &str, params: Option<&Value>) -> Result<()> {
    for grant in permissions(method, params).context("Not an extensible operation")? {
        ensure!(m.can(grant), "{} requires {grant} for {method}", m.id);
    }
    Ok(())
}

pub(super) fn resolve(generation: &mut Generation) -> Result<()> {
    let mut candidates: BTreeMap<&str, Vec<(&Manifest, &str)>> = BTreeMap::new();
    for p in &generation.active {
        let m = &p.release.manifest;
        for (alias, target) in &m.aliases {
            ensure!(
                permissions(alias, None).is_some()
                    || alias.starts_with(&format!("extensions.{}.", m.id)),
                "Cannot replace reserved method {alias}"
            );
            if permissions(alias, None).is_some() {
                authorize(m, alias, None)?;
            }
            if let Some(command) = target.strip_prefix("command:") {
                ensure!(
                    generation
                        .commands
                        .get(&m.id)
                        .is_some_and(|list| list.list().any(|(id, _)| id == command)),
                    "Unknown command {target} for {alias}"
                );
            } else {
                let native = method(target);
                ensure!(
                    alias == &native || alias.starts_with("extensions."),
                    "An alias cannot redirect to an unrelated native operation"
                );
                authorize(m, &native, None)?;
            }
            candidates.entry(alias).or_default().push((m, target));
        }
    }
    for (alias, providers) in candidates {
        let winners: Vec<_> = providers
            .iter()
            .filter(|(candidate, _)| {
                providers.iter().all(|(other, _)| {
                    candidate.id == other.id || candidate.replaces.contains(&other.id)
                })
            })
            .collect();
        ensure!(
            winners.len() == 1,
            "Conflicting providers for {alias}. Select one explicitly or disable the other."
        );
        let (m, target) = winners[0];
        generation.routes.insert(
            alias.to_string(),
            Route {
                provider: m.id.clone(),
                target: target.to_string(),
            },
        );
    }
    Ok(())
}

impl Core {
    pub(crate) fn has_provider(&self, alias: &str) -> bool {
        self.packages
            .current()
            .generation
            .routes
            .contains_key(alias)
    }

    pub(crate) async fn dispatch_alias(
        self: Arc<Self>,
        alias: &str,
        params: Value,
    ) -> Result<Value> {
        let state = self.packages.current();
        let Some(route) = state.generation.routes.get(alias) else {
            if permissions(alias, None).is_some() {
                anyhow::bail!("No enabled provider for {alias}");
            }
            anyhow::bail!("unknown method {alias}");
        };
        let provider = state
            .generation
            .active
            .iter()
            .find(|p| p.id() == route.provider)
            .context("Provider disabled")?;
        if let Some(command) = route.target.strip_prefix("command:") {
            return self
                .run_package(json!({"id":provider.id(),"revision":state.lock.revision,
                "command":command,"args":params}))
                .await;
        }
        self.invoke_provider(provider, &route.target, params).await
    }

    pub(super) async fn invoke_provider(
        &self,
        provider: &Provider,
        action: &str,
        params: Value,
    ) -> Result<Value> {
        let method = method(action);
        authorize(&provider.release.manifest, &method, Some(&params))?;
        crate::handlers::providers::invoke(self, &method, params).await
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_write_grant_can_materialize_a_forge_workspace() {
        assert_eq!(
            super::permissions("forge.patch", None),
            Some(&["forge.read"][..])
        );
        assert_eq!(
            super::permissions("forge.workspace", None),
            Some(&["forge.read", "forge.write"][..])
        );
    }
}
