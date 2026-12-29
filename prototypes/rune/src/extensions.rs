//! Optional Rune UI providers. Discovery, consent and code stay on the
//! computer drawing this window, independently of the connected daemon.
mod catalog;
mod mount;
mod profile;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
pub(crate) use catalog::{Package, Slot};
use mount::Mount;
pub(crate) use mount::compile_bar;
use profile::{Grant, Profile};
use rune_ui::Waker;
use saturn_base::paths;
use saturn_rune::ui::Node;
use std::path::{Path, PathBuf};

const BUNDLED: &[(&str, &str, &str)] = &[(
    "session-status",
    include_str!("../extensions/session-status/plugin.toml"),
    include_str!("../extensions/session-status/ui.rn"),
)];

impl Slot {
    pub fn label(self) -> &'static str {
        match self {
            Self::Toolbar => "Toolbar",
            Self::Statusbar => "Status bar",
        }
    }
}

pub struct Host {
    pub root: PathBuf,
    pub bundled_only: bool,
    pub packages: Vec<Package>,
    pub pending: Option<Package>,
    pub error: Option<String>,
    profile_path: PathBuf,
    persist_profile: bool,
    profile: Profile,
    mounted: Vec<Mount>,
    wake: Option<Waker>,
}

impl Host {
    pub fn new(live: bool, bundled_only: bool) -> Self {
        let paths = paths::paths();
        Self {
            root: paths.config.join("extensions"),
            bundled_only,
            packages: Vec::new(),
            pending: None,
            error: None,
            profile_path: paths.state.join("rune/desktop-extensions.toml"),
            persist_profile: live && !bundled_only,
            profile: Profile::default(),
            mounted: vec![],
            wake: None,
        }
    }

    pub fn trusts_layout(&self, local_path: &Path) -> bool {
        self.persist_profile
            && Profile::load(&self.profile_path)
                .is_ok_and(|p| p.layout.as_deref() == Some(local_path))
    }

    pub fn prefer_layout(&mut self, path: Option<&Path>) -> Result<()> {
        ensure!(
            self.persist_profile,
            "Desktop preferences are disabled in this window."
        );
        let mut next = self.profile.clone();
        next.layout = path.map(Path::to_owned);
        self.commit(next)
    }

    pub fn setup(&mut self, wake: Waker) {
        self.wake = Some(wake);
        if self.persist_profile {
            self.refresh();
        }
    }

    pub fn refresh(&mut self) {
        self.pending = None;
        self.error = self.discover().err().map(|e| format!("{e:#}"));
    }

    fn discover(&mut self) -> Result<()> {
        self.packages = if self.bundled_only {
            catalog::bundled(BUNDLED)
        } else {
            catalog::scan(&self.root, BUNDLED)?
        };
        if self.persist_profile {
            self.profile = Profile::load(&self.profile_path)?;
        }
        let grants = &self.profile.enabled;
        self.mounted.retain(|m| {
            self.packages.contains(&m.package)
                && grants.contains(&Grant::new(&m.package, &self.root))
        });
        for pkg in &self.packages {
            if self.enabled(pkg) && !self.mounted.iter().any(|m| m.package.id == pkg.id) {
                self.mounted
                    .push(Mount::new(pkg, &self.root, self.wake.as_ref())?);
            }
        }
        Ok(())
    }

    pub fn source(&self, pkg: &Package) -> Result<String> {
        if pkg.builtin {
            return Ok(BUNDLED
                .iter()
                .find(|(id, _, _)| *id == pkg.id)
                .context("Missing bundled plugin")?
                .2
                .to_owned());
        }
        ensure!(
            !self.bundled_only,
            "Local plugins are disabled in recovery mode."
        );
        catalog::source(&self.root, BUNDLED, pkg)
    }

    pub fn create(&mut self, id: &str, slot: Slot, code: &str) -> Result<()> {
        ensure!(
            !self.bundled_only,
            "Local plugins are disabled in recovery mode."
        );
        self.discover()?;
        ensure!(
            !self.packages.iter().any(|pkg| pkg.id == id),
            "That plugin ID is already in use."
        );
        ensure!(
            !self.profile.enabled.iter().any(|grant| grant.id == id),
            "Forget the previous approval before reusing this ID."
        );
        // The sample writes real files. Do not let a new package inherit an
        // old live grant for a directory the user previously removed.
        if !self.persist_profile {
            ensure!(
                !Profile::load(&self.profile_path)?
                    .enabled
                    .iter()
                    .any(|grant| grant.id == id),
                "Forget the previous approval in the live window before reusing this ID."
            );
        }
        catalog::create(&self.root, id, slot, code)?;
        self.refresh();
        Ok(())
    }

    pub fn save(&self, pkg: &Package, original: &str, code: &str) -> Result<()> {
        ensure!(
            !self.bundled_only && !pkg.builtin,
            "This plugin is read-only."
        );
        catalog::save(&self.root, pkg, original, code)
    }

    pub fn enabled(&self, pkg: &Package) -> bool {
        pkg.error.is_none() && self.profile.enabled.contains(&Grant::new(pkg, &self.root))
    }

    pub fn issue(&self, pkg: &Package) -> Option<&str> {
        self.mounted
            .iter()
            .find(|m| m.package.id == pkg.id)?
            .issue
            .as_deref()
    }

    pub fn current(&self, slot: Slot) -> Option<&str> {
        self.profile
            .enabled
            .iter()
            .find(|g| g.slot == slot)
            .map(|g| g.id.as_str())
    }

    pub fn unmounted(&self) -> impl Iterator<Item = &str> {
        self.profile
            .enabled
            .iter()
            .filter(|g| {
                !self
                    .packages
                    .iter()
                    .any(|p| p.id == g.id && self.enabled(p))
            })
            .map(|g| g.id.as_str())
    }

    fn commit(&mut self, profile: Profile) -> Result<()> {
        if self.persist_profile {
            profile.save(&self.profile_path, &self.profile)?;
        }
        self.mounted.retain(|m| {
            profile
                .enabled
                .contains(&Grant::new(&m.package, &self.root))
        });
        self.profile = profile;
        self.pending = None;
        Ok(())
    }

    pub fn forget(&mut self, id: &str) {
        let mut next = self.profile.clone();
        next.enabled.retain(|g| g.id != id);
        self.error = self.commit(next).err().map(|e| format!("{e:#}"));
    }

    pub fn toggle(&mut self, id: &str, confirmed: bool) {
        self.error = self.select(id, confirmed).err().map(|e| format!("{e:#}"));
    }

    fn select(&mut self, id: &str, confirmed: bool) -> Result<()> {
        let pkg = self
            .packages
            .iter()
            .find(|p| p.id == id)
            .context("Plugin missing. Refresh the list.")?;
        let mut next = self.profile.clone();
        next.enabled.retain(|g| g.id != id && g.slot != pkg.slot);
        if self.enabled(pkg) {
            return self.commit(next);
        }
        ensure!(
            pkg.error.is_none(),
            "Fix the plugin manifest before enabling it."
        );
        if !pkg.builtin || self.current(pkg.slot).is_some() {
            if !confirmed {
                self.pending = Some(pkg.clone());
                return Ok(());
            }
            ensure!(
                self.pending.as_ref() == Some(pkg),
                "The plugin changed. Confirm again."
            );
        }
        // Validate before replacing a live provider or recording permission.
        let mount = Mount::new(pkg, &self.root, self.wake.as_ref())?;
        if let Some(message) = mount.issue {
            anyhow::bail!("{} · {message}", pkg.name);
        }
        next.enabled.push(Grant::new(pkg, &self.root));
        self.commit(next)?;
        self.mounted.push(mount);
        Ok(())
    }

    pub fn node(&self, slot: Slot) -> Option<(&str, &Node)> {
        let m = self.mounted.iter().find(|m| m.package.slot == slot)?;
        Some((&m.package.id, m.node.as_ref()?))
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for mount in &mut self.mounted {
            changed |= mount.poll();
        }
        changed
    }
}
