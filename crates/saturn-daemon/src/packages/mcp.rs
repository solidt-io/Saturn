//! MCP is a projection of the same installed generation as commands and
//! workflows. Never fetch a script from disk while accepting an agent call.
use super::*;
use saturn_rune::mcp::{Registry, Source};

/// Only the MCP host can install an agent authorization callback. This is
/// never derived from JSON in a command's arguments.
pub(crate) type AgentCheck = Arc<dyn Fn(&Core, Option<(&str, &Value)>) -> Result<()> + Send + Sync>;

pub(super) fn compile(
    active: &[Provider],
    commands: &BTreeMap<String, Arc<saturn_rune::actions::Commands>>,
) -> Result<Arc<Registry>> {
    let mut sources = Vec::new();
    for item in active {
        let release = &item.release;
        let m = &release.manifest;
        if let Some(file) = &m.entry.mcp {
            sources.push(Source {
                package: &m.id,
                identity: &item.identity,
                version: &m.version,
                checksum: &release.checksum,
                grants: &m.grants,
                file,
                code: release.file(file)?,
            });
        }
    }
    let registry = Registry::compile(&sources)?;
    for (provider, id) in registry.commands() {
        ensure!(
            commands
                .get(provider)
                .is_some_and(|list| list.list().any(|(name, _)| name == id)),
            "MCP references unknown command {provider}/{id}"
        );
    }
    Ok(Arc::new(registry))
}

impl Core {
    pub(crate) fn mcp_registry(&self) -> (u64, Arc<Registry>, Option<String>) {
        let state = self.packages.current();
        (
            state.lock.revision,
            state.generation.mcp.clone(),
            state.diagnostic(),
        )
    }

    /// Invoke this particular publisher's operation. A replacement of a
    /// legacy alias in a different package must never redirect an MCP call.
    pub(crate) async fn mcp_provider(
        self: Arc<Self>,
        revision: u64,
        session: &str,
        id: &str,
        action: &str,
        params: Value,
        caller: AgentCheck,
    ) -> Result<Value> {
        let state = self.packages.current();
        ensure!(
            state.lock.revision == revision,
            "Provider changed before MCP dispatch"
        );
        let provider = state
            .generation
            .active
            .iter()
            .find(|p| p.id() == id)
            .context("MCP package disabled")?;
        if let Some(command) = action.strip_prefix("command:") {
            return self.invoke_package(json!({"id":id,"command":command,"revision":revision,"sessionId":session,"args":params}),false,Some(caller)).await;
        }
        self.invoke_provider(provider, action, params).await
    }
}
