//! Resolve explicitly approved *local* releases. A desktop never turns a
//! daemon's discovery metadata into executable code. Every extension, including
//! a default provider, is checked against the manifest and the actual grants.
use super::*;
use crate::package::{MAX_PACKAGES, Release};

pub type Approved = (Release, Vec<String>);

struct Program {
    source: Release,
    script: Script,
    write: bool,
    query: bool,
}

impl Program {
    fn run(&self, call: &Call, snapshot: Snapshot) -> Result<Effect> {
        let effect = self.script.run(call, snapshot)?;
        ensure!(
            !matches!(effect, Effect::Edit(_)) || self.write,
            "{} needs editor.write",
            self.source.manifest.id
        );
        ensure!(
            !matches!(effect, Effect::Query(_)) || self.query,
            "{} needs editor.query",
            self.source.manifest.id
        );
        Ok(effect)
    }
}

#[derive(Default)]
pub struct Programs {
    active: BTreeMap<String, Program>,
    registry: Registry,
}

impl Programs {
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Only commands whose active package can request a query may ask the
    /// user for an additional connection grant. Bind it to this exact release.
    pub fn query_provider(&self, command: &str) -> Option<&Release> {
        self.active
            .values()
            .find(|program| {
                program.query && program.script.registry().commands.contains_key(command)
            })
            .map(|program| &program.source)
    }

    /// The caller resolves dependencies, replacements and consent before
    /// passing the active releases. Omitting a package revokes it immediately.
    /// Invalid development edits can retain the previous generation only
    /// while the manifest, installation selection and grants remain compatible.
    pub fn replace(&mut self, approved: Vec<Approved>) -> Vec<String> {
        let mut old = std::mem::take(self);
        let mut diagnostics = Vec::new();
        if approved.len() > MAX_PACKAGES {
            return vec!["Too many editor packages".into()];
        }
        let mut seen = BTreeSet::new();
        for (release, grants) in approved {
            let id = release.manifest.id.clone();
            let result = (|| -> Result<()> {
                ensure!(seen.insert(id.clone()), "Duplicate editor package");
                let Some(entry) = release.manifest.entry.editor.as_ref() else {
                    return Ok(());
                };
                let verified = release.snapshot.release()?;
                ensure!(
                    verified.checksum == release.checksum && verified.manifest == release.manifest,
                    "Editor release does not match the approved snapshot"
                );
                let allowed = |permission: &str| {
                    release.manifest.can(permission) && grants.iter().any(|g| g == permission)
                };
                ensure!(allowed("editor.read"), "Missing editor.read");
                let write = allowed("editor.write");
                let query = allowed("editor.query");
                // Keybindings may target a direct, already resolved dependency.
                // Keep its implementation and permissions with its own program.
                let mut dependencies = Registry::default();
                for id in release.manifest.dependencies.keys() {
                    if let Some(provider) = self.active.get(id) {
                        dependencies
                            .commands
                            .extend(provider.script.registry().commands.clone());
                    }
                }
                let previous = old
                    .active
                    .remove(&id)
                    .filter(|p| p.source.editable_with(&release));
                let (script, source) = if previous
                    .as_ref()
                    .is_some_and(|p| p.source.checksum == release.checksum)
                {
                    (previous.unwrap().script, release)
                } else {
                    match Script::compile_for(release.file(entry)?, &dependencies) {
                        Ok(script) => (script, release),
                        Err(error) => {
                            let Some(previous) = previous else {
                                return Err(error);
                            };
                            diagnostics.push(format!("{id} · {error:#}"));
                            (previous.script, previous.source)
                        }
                    }
                };
                let base = &self.registry;
                let additions = script.registry();
                // Recheck even a cached script. Different dependency versions
                // can remove a command while a similarly named one still exists.
                dependencies.with_overrides(additions)?;
                ensure!(
                    base.commands
                        .keys()
                        .all(|id| !additions.commands.contains_key(id))
                        && base.objects.is_disjoint(&additions.objects)
                        && base.operators.is_disjoint(&additions.operators)
                        && base.motions.is_disjoint(&additions.motions)
                        && base
                            .bindings
                            .keys()
                            .all(|key| !additions.bindings.contains_key(key)),
                    "Conflicting editor registration. Select one provider or declare a replacement."
                );
                self.registry = base.with_overrides(additions)?;
                let origin = Origin::new(&source);
                self.registry.origins.extend(
                    additions
                        .commands
                        .keys()
                        .map(|name| (name.clone(), origin.clone())),
                );
                self.active.insert(
                    id.clone(),
                    Program {
                        source,
                        script,
                        write,
                        query,
                    },
                );
                Ok(())
            })();
            if let Err(error) = result {
                diagnostics.push(format!("{id} · {error:#}"))
            }
        }
        diagnostics
    }

    pub fn run(&self, call: &Call, snapshot: Snapshot) -> Result<Effect> {
        let mut providers = self
            .active
            .values()
            .filter(|p| p.script.registry().contains(call));
        if call.observer() {
            let mut marks = vec![];
            for program in providers {
                if let Effect::Decorate(items) = program.run(call, snapshot.clone())? {
                    ensure!(
                        marks.len() + items.len() <= 512,
                        "Too many editor decorations"
                    );
                    marks.extend(items);
                }
            }
            return Ok(Effect::Decorate(marks));
        }
        providers
            .next()
            .context("Editor callback is no longer available")?
            .run(call, snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::Snapshot as Package;
    const CODE: &str = r#"
        pub fn setup() {
            editor::command("planner.query","Query",ask);
            editor::command("planner.edit","Edit",edit);
        }
        pub fn ask(ctx){ editor::query((0,0)) }
        pub fn edit(ctx){ editor::edit([(0,0,"new")]) }
    "#;

    fn package(id: &str, source: &str) -> Release {
        let manifest = format!(
            r#"api=1
id="{id}"
name="Planner"
version="1.0.0"
grants=["editor.read","editor.write","editor.query"]
[entry]
editor="editor.rn"
"#
        );
        Package::bundled(id, &[("plugin.toml", &manifest), ("editor.rn", source)])
            .unwrap()
            .release()
            .unwrap()
    }

    #[test]
    fn editor_add_on_can_bind_a_dependency_without_owning_connection_permissions() -> Result<()> {
        let sql = Package::bundled(
            "saturn.sql",
            &[
                (
                    "plugin.toml",
                    include_str!("../../../../packages/rune/saturn.sql/plugin.toml"),
                ),
                (
                    "editor.rn",
                    include_str!("../../../../packages/rune/saturn.sql/editor.rn"),
                ),
            ],
        )?
        .release()?;
        let source = include_str!("../../../../examples/rune/extensions/query-tools/editor.rn");
        let manifest = include_str!("../../../../examples/rune/extensions/query-tools/plugin.toml");
        let addon = Package::bundled(
            "query-tools",
            &[
                ("plugin.toml", manifest),
                ("editor.rn", source),
                (
                    "ui.rn",
                    include_str!("../../../../examples/rune/extensions/query-tools/ui.rn"),
                ),
            ],
        )?
        .release()?;
        let approve = |r: &Release| (r.clone(), r.manifest.grants.clone());
        let mut packages = Programs::default();
        let failures = packages.replace(vec![approve(&sql), approve(&addon)]);
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(
            packages.registry().bindings[&("normal".into(), " sq".into())],
            "sql.run"
        );
        assert_eq!(
            packages.query_provider("sql.run").unwrap().manifest.id,
            "saturn.sql"
        );
        assert!(packages.query_provider("query-tools.explain").is_none());
        let snapshot = Snapshot {
            path: "example.sql".into(),
            text: "SELECT 1; SELECT 2;".into(),
            cursor: 12,
            count: 1,
            ..Default::default()
        };
        let explain = Call::Command("query-tools.explain".into());
        assert_eq!(
            packages.run(&Call::Cursor, snapshot.clone())?,
            Effect::Decorate(vec![(10, 19, "note".into())])
        );
        assert_eq!(
            packages.run(&explain, snapshot.clone())?,
            Effect::Edit(vec![(10, 10, "EXPLAIN QUERY PLAN ".into())])
        );
        assert_eq!(
            packages.run(&Call::Command("sql.run".into()), snapshot.clone())?,
            Effect::Query(10..19)
        );
        assert_eq!(
            packages.run(
                &explain,
                Snapshot {
                    path: "regular.rs".into(),
                    ..snapshot.clone()
                }
            )?,
            Effect::None
        );
        // Keep the command registered under a different package. A cached
        // binding may not move automatically to this unrelated provider.
        let other = package(
            "other",
            include_str!("../../../../packages/rune/saturn.sql/editor.rn"),
        );
        assert!(
            !packages
                .replace(vec![approve(&other), approve(&addon)])
                .is_empty()
        );
        assert!(!packages.registry().contains(&explain));
        Ok(())
    }

    #[test]
    fn grant_reduction_disable_and_broken_edits_are_independent() {
        let mut packages = Programs::default();
        let package_a = package("user.planner", CODE);
        let grants = package_a.manifest.grants.clone();
        let query = Call::Command("planner.query".into());
        let edit = Call::Command("planner.edit".into());
        assert!(
            packages
                .replace(vec![(package_a.clone(), grants.clone())])
                .is_empty()
        );
        assert_eq!(
            packages.query_provider("planner.query").unwrap().checksum,
            package_a.checksum
        );
        assert!(packages.run(&query, Snapshot::default()).is_ok());
        assert!(packages.run(&edit, Snapshot::default()).is_ok());
        assert!(
            !packages
                .replace(vec![(
                    package("user.planner", "bad"),
                    vec!["editor.read".into()]
                )])
                .is_empty()
        );
        assert!(packages.registry().contains(&query));
        assert!(packages.query_provider("planner.query").is_none());
        for call in [&query, &edit] {
            assert!(packages.run(call, Snapshot::default()).is_err())
        }
        assert!(
            !packages
                .replace(vec![
                    (package_a.clone(), grants.clone()),
                    (package("second", CODE), grants)
                ])
                .is_empty()
        );
        assert_eq!(packages.active.len(), 1);
        assert!(packages.replace(vec![]).is_empty());
        assert!(!packages.registry().contains(&query));
        assert!(!packages.replace(vec![(package_a, vec![])]).is_empty());
        assert!(packages.registry().commands.is_empty());
    }
}
