pub mod migration;

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use saturn_base::config::PluginsConfig;
use saturn_base::protocol::{PluginCode, PluginInfo, PluginKind, PluginState};

const MANIFEST: &str = "plugin.toml";
const CSS: &str = "style.css";
const JS: &str = "main.js";
const MAX_FILE: u64 = 2 << 20;

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,63}$").unwrap());

struct Builtin {
    id: &'static str,
    manifest: &'static str,
    css: &'static str,
}

const BUILTIN: &[Builtin] = &[
    Builtin {
        id: "nord",
        manifest: include_str!("../plugins/nord/plugin.toml"),
        css: include_str!("../plugins/nord/style.css"),
    },
    Builtin {
        id: "paper",
        manifest: include_str!("../plugins/paper/plugin.toml"),
        css: include_str!("../plugins/paper/style.css"),
    },
];

/// Colors for a theme card before the user activates it. A folder with the
/// same ID always takes precedence over the copy shipped with the client.
pub fn bundled_theme_css(plugin: &PluginInfo) -> Option<&'static str> {
    if !plugin.builtin || plugin.kind != PluginKind::Theme {
        return None;
    }
    BUILTIN
        .iter()
        .find(|item| item.id == plugin.id)
        .map(|item| item.css)
}

pub fn plugins_dir(config: &Path) -> PathBuf {
    config.join("plugins")
}

pub fn valid_id(id: &str) -> bool {
    ID.is_match(id)
}

struct Manifest {
    name: String,
    description: String,
    version: String,
    kind: PluginKind,
}

fn manifest(id: &str, text: &str) -> anyhow::Result<Manifest> {
    let t: toml::Table = text.parse()?;
    let s = |k: &str| {
        t.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let kind = match s("kind").as_str() {
        "" | "plugin" => PluginKind::Plugin,
        "theme" => PluginKind::Theme,
        k => anyhow::bail!("kind is \"theme\" or \"plugin\", not {k:?}"),
    };
    let name = s("name");
    Ok(Manifest {
        name: if name.is_empty() {
            id.to_string()
        } else {
            name
        },
        description: s("description"),
        version: s("version"),
        kind,
    })
}

/// Where a plugin's files come from: a folder on disk, or the copy compiled into Saturn.
enum Source {
    Dir(PathBuf),
    Builtin(&'static Builtin),
}

impl Source {
    fn manifest(&self) -> anyhow::Result<String> {
        match self {
            Source::Dir(d) => Ok(std::fs::read_to_string(d.join(MANIFEST))?),
            Source::Builtin(b) => Ok(b.manifest.to_string()),
        }
    }

    fn file(&self, name: &str) -> anyhow::Result<Option<String>> {
        match self {
            Source::Builtin(b) => Ok((name == CSS).then(|| b.css.to_string())),
            Source::Dir(d) => {
                let p = d.join(name);
                let Ok(meta) = std::fs::metadata(&p) else {
                    return Ok(None);
                };
                if meta.len() > MAX_FILE {
                    anyhow::bail!("{name} is over 2 MB");
                }
                Ok(Some(std::fs::read_to_string(p)?))
            }
        }
    }

    fn has(&self, name: &str) -> bool {
        match self {
            Source::Builtin(_) => name == CSS,
            Source::Dir(d) => d.join(name).is_file(),
        }
    }
}

fn sources(dir: &Path) -> Vec<(String, Source)> {
    let mut out: Vec<(String, Source)> = BUILTIN
        .iter()
        .map(|b| (b.id.to_string(), Source::Builtin(b)))
        .collect();
    let mut own: Vec<(String, Source)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(MANIFEST).is_file())
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            valid_id(&id).then(|| (id, Source::Dir(e.path())))
        })
        .collect();
    out.retain(|(id, _)| !own.iter().any(|(o, _)| o == id));
    out.append(&mut own);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Every plugin Saturn can find, and the code of the active ones: the theme first, then the enabled plugins in the
/// order config.toml lists them. A plugin your own folder defines replaces a built-in one with the same id.
pub fn state(config: &Path, cfg: &PluginsConfig) -> PluginState {
    let dir = plugins_dir(config);
    let mut plugins = Vec::new();
    let mut code: Vec<(usize, PluginCode)> = Vec::new();
    for (id, src) in sources(&dir) {
        let m = src.manifest().and_then(|t| manifest(&id, &t));
        let (css, js) = (src.has(CSS), src.has(JS));
        let mut error = match &m {
            Err(e) => Some(format!("{MANIFEST}: {e}")),
            Ok(_) if !css && !js => Some(format!("no {CSS} or {JS}")),
            Ok(_) => None,
        };
        let m = m.unwrap_or(Manifest {
            name: id.clone(),
            description: String::new(),
            version: String::new(),
            kind: PluginKind::Plugin,
        });
        let rank = match m.kind {
            PluginKind::Theme => (cfg.theme.as_deref() == Some(id.as_str())).then_some(0),
            PluginKind::Plugin => cfg.enabled.iter().position(|e| *e == id).map(|i| i + 1),
        };
        if let (Some(rank), None) = (rank, &error) {
            match src.file(CSS).and_then(|c| Ok((c, src.file(JS)?))) {
                Ok((css, js)) => code.push((
                    rank,
                    PluginCode {
                        id: id.clone(),
                        css,
                        js,
                    },
                )),
                Err(e) => error = Some(e.to_string()),
            }
        }
        plugins.push(PluginInfo {
            builtin: matches!(src, Source::Builtin(_)),
            active: rank.is_some(),
            id,
            name: m.name,
            description: m.description,
            version: m.version,
            kind: m.kind,
            css,
            js,
            error,
        });
    }
    code.sort_by_key(|(rank, _)| *rank);
    PluginState {
        dir: dir.to_string_lossy().into_owned(),
        theme: cfg.theme.clone(),
        plugins,
        code: code.into_iter().map(|(_, c)| c).collect(),
        theme_previews: None,
    }
}

/// Opt in when opening the theme picker. Ordinary clients, activation and
/// change broadcasts retain the active-only payload. Only read fixed CSS
/// files belonging to themes discovered under this computer's config.
pub fn with_theme_previews(config: &Path, mut state: PluginState) -> PluginState {
    use std::collections::BTreeMap;
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    const LIMIT: usize = 64 * 1024;
    let mut budget = 512 * 1024;
    let mut previews = BTreeMap::new();
    let dir = plugins_dir(config);
    for entry in &state.plugins {
        if entry.builtin
            || !entry.css
            || entry.error.is_some()
            || entry.kind != PluginKind::Theme
            || !valid_id(&entry.id)
        {
            continue;
        }
        let folder = dir.join(&entry.id);
        let path = folder.join(CSS);
        if !folder.symlink_metadata().is_ok_and(|m| m.is_dir())
            || !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= LIMIT.min(budget) as u64)
        {
            continue;
        }
        let Ok(file) = std::fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
        else {
            continue;
        };
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        let mut css = String::new();
        if file
            .take((LIMIT.min(budget) + 1) as u64)
            .read_to_string(&mut css)
            .is_ok()
            && !css.is_empty()
            && css.len() <= LIMIT.min(budget)
        {
            budget -= css.len();
            previews.insert(entry.id.clone(), css);
        }
    }
    state.theme_previews = Some(previews);
    state
}

const PLUGIN_JS: &str = r#"// Saturn runs this module when the plugin is turned on, and again on "Reload plugins".
// Everything registered through `saturn` is undone when the plugin is turned off or reloaded.
// The API is described in docs/plugins.md.

export default function activate(saturn) {
  saturn.command({
    id: "hello",
    title: "Say hello",
    run: () => saturn.toast(`Hello from ${saturn.id}`),
  });
}
"#;

const THEME_CSS: &str = r#"/* The dark colours go on :root, the light ones on :root[data-theme="light"].
   Every token Saturn uses is in its styles.css; these are the ones that change the most. */
:root {
  --win: #1f1f21;
  --side: #28282b;
  --content: #1c1c1e;
  --text: #f5f5f7;
  --acc: #0a84ff;
  --term: #161618;
  --term-foreground: #f5f5f7;
}
:root[data-theme="light"] {
  --win: #fbfbfc;
  --side: #eeeef0;
  --content: #ffffff;
  --text: #1d1d1f;
  --acc: #007aff;
  --term: #fdfdfd;
  --term-foreground: #1d1d1f;
}
"#;

/// Makes a starting point in the plugins folder: a theme gets a style.css with the main colours, a plugin a main.js.
pub fn create(config: &Path, id: &str, kind: PluginKind) -> anyhow::Result<PathBuf> {
    if !valid_id(id) {
        anyhow::bail!("a plugin id is lowercase letters, digits, - and _");
    }
    let (kind_name, entry, source) = match kind {
        PluginKind::Theme => ("theme", CSS, THEME_CSS),
        PluginKind::Plugin => ("plugin", JS, PLUGIN_JS),
    };
    let manifest = format!(
        "name = \"{id}\"\ndescription = \"\"\nversion = \"0.1.0\"\nkind = \"{kind_name}\"\n"
    );
    crate::starter::write_new(
        config,
        "plugins",
        id,
        vec![(entry, source.to_string()), (MANIFEST, manifest)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(enabled: &[&str], theme: Option<&str>) -> PluginsConfig {
        PluginsConfig {
            enabled: enabled.iter().map(|s| s.to_string()).collect(),
            theme: theme.map(Into::into),
        }
    }

    #[test]
    fn lists_built_in_and_own_plugins_and_runs_the_active_ones_in_order() {
        let d = tempfile::tempdir().unwrap();
        create(d.path(), "zen", PluginKind::Plugin).unwrap();
        create(d.path(), "dusk", PluginKind::Theme).unwrap();
        let p = plugins_dir(d.path());
        std::fs::write(p.join("zen/style.css"), ".sidebar{display:none}").unwrap();
        std::fs::create_dir_all(p.join("broken")).unwrap();
        std::fs::write(p.join("broken/plugin.toml"), "kind = \"skin\"\n").unwrap();
        std::fs::create_dir_all(p.join("empty")).unwrap();
        std::fs::write(p.join("empty/plugin.toml"), "").unwrap();
        std::fs::create_dir_all(p.join("Bad Id")).unwrap();
        std::fs::write(p.join("Bad Id/plugin.toml"), "").unwrap();

        let s = state(d.path(), &cfg(&["zen", "broken", "missing"], Some("dusk")));
        let ids: Vec<&str> = s.plugins.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["broken", "dusk", "empty", "nord", "paper", "zen"]);
        let by = |id: &str| s.plugins.iter().find(|x| x.id == id).unwrap();
        assert!(by("nord").builtin && by("nord").kind == PluginKind::Theme && !by("nord").active);
        assert!(by("zen").active && by("zen").css && by("zen").js);
        assert!(by("broken").error.as_deref().unwrap().contains("kind is"));
        assert_eq!(
            by("empty").error.as_deref(),
            Some("no style.css or main.js")
        );
        let code: Vec<&str> = s.code.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(code, ["dusk", "zen"]);
        assert!(
            s.code[1]
                .js
                .as_deref()
                .unwrap()
                .contains("export default function activate")
        );

        assert!(create(d.path(), "zen", PluginKind::Plugin).is_err());
        assert!(create(d.path(), "../x", PluginKind::Plugin).is_err());
    }

    #[test]
    fn picker_reads_only_small_local_theme_styles_without_activation() -> anyhow::Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path();
        let cfg = cfg(&[], None);
        let theme = create(root, "dusk", PluginKind::Theme)?;
        std::fs::write(theme.join(JS), "unused")?;
        let regular = create(root, "other", PluginKind::Plugin)?;
        std::fs::write(regular.join(CSS), "unused")?;
        let large = create(root, "large", PluginKind::Theme)?;
        std::fs::write(large.join(CSS), "x".repeat(65537))?;
        let linked = create(root, "link", PluginKind::Theme)?;
        std::fs::remove_file(linked.join(CSS))?;
        std::os::unix::fs::symlink(regular.join(CSS), linked.join(CSS))?;
        let normal = state(root, &cfg);
        assert!(
            serde_json::to_value(&normal)?
                .get("themePreviews")
                .is_none()
        );
        let picker = with_theme_previews(root, normal);
        assert!(picker.code.is_empty() && picker.theme.is_none());
        assert!(!picker.plugins.iter().any(|e| e.active));
        let previews = picker.theme_previews.unwrap();
        assert_eq!(previews.len(), 1);
        assert_eq!(previews["dusk"], THEME_CSS);
        Ok(())
    }

    #[test]
    fn an_own_folder_replaces_a_built_in_theme() {
        let d = tempfile::tempdir().unwrap();
        let s = state(d.path(), &cfg(&[], Some("nord")));
        assert_eq!(s.code.len(), 1);
        assert!(s.code[0].css.as_deref().unwrap().contains("#2e3440"));
        create(d.path(), "nord", PluginKind::Theme).unwrap();
        let s = state(d.path(), &cfg(&[], Some("nord")));
        let nord = s.plugins.iter().find(|x| x.id == "nord").unwrap();
        assert!(!nord.builtin);
        assert!(!s.code[0].css.as_deref().unwrap().contains("#2e3440"));
    }
}
