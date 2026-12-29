//! The primary daemon is authoritative for plugin configuration. Never
//! execute web extensions or keep their JS in the window state.
use super::*;
use saturn_base::protocol::{PluginInfo, PluginKind, PluginState};

mod source;
#[cfg(test)]
mod tests;
mod view;

pub(super) fn render(s: &State, width: f32, height: f32) -> El {
    if let Some(editor) = &s.settings.plugins.source {
        source::render(s, editor, width, height)
    } else {
        packages::render(s, width, || scripts::commands(s, view::render(s, width)))
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) base: Appearance,
    pub(super) installed: Option<PluginState>,
    migration: HashMap<String, Vec<&'static saturn_tools::plugins::migration::Hint>>,
    palettes: HashMap<String, Appearance>,
    source: Option<source::Editor>,
    pub(super) query: TextEdit,
    confirm: Option<String>,
    new_id: TextEdit,
    reload_review: bool,
    loading: bool,
    serial: u64,
    revision: u64,
    pub(super) error: Option<String>,
}

impl Catalog {
    pub(super) fn new(theme: &Appearance) -> Self {
        Self {
            base: theme.clone(),
            ..Self::default()
        }
    }

    fn item(&self, id: &str) -> Option<&PluginInfo> {
        self.installed.as_ref()?.plugins.iter().find(|p| p.id == id)
    }
}

/// Compute each swatch once per layout or registry change. Applying a plugin
/// twice, or turning it off after a hot edit, always starts with ui.rn.
pub(super) fn retheme(s: &mut State) {
    let light = preferences::light(s);
    let p = &mut s.settings.plugins;
    p.palettes.clear();
    let system=light.then(||theme::light(&p.base)).flatten();
    let mut current = system.as_ref().unwrap_or(&p.base);
    if let Some(state) = &p.installed {
        for entry in &state.plugins {
            if entry.kind != PluginKind::Theme || entry.error.is_some() {
                continue;
            }
            // Use current active code first. Inactive previews are display
            // data only and cannot affect the workspace until activation.
            let css = state
                .code
                .iter()
                .find(|c| c.id == entry.id)
                .and_then(|c| c.css.as_deref())
                .or_else(|| saturn_tools::plugins::bundled_theme_css(entry))
                .or_else(|| {
                    if entry.active || entry.builtin {
                        return None;
                    }
                    state
                        .theme_previews
                        .as_ref()?
                        .get(&entry.id)
                        .map(String::as_str)
                });
            if let Some(palette) = css.and_then(|css| theme::apply(&p.base, css, light)) {
                p.palettes.insert(entry.id.clone(), palette);
            }
        }
        if let Some(theme) = state.theme.as_ref().and_then(|id| p.palettes.get(id)) {
            current = theme;
        }
    }
    s.theme = current.clone();
    s.apply_width();
    crate::terminal::reconfigure(s);
}

pub(crate) fn changed(s: &mut State, data: Value) {
    let p = &mut s.settings.plugins;
    match serde_json::from_value::<PluginState>(data) {
        Ok(mut state) => {
            // Retain only fixed API names and advice. Never store or evaluate
            // the classic scripts delivered in the existing registry reply.
            p.migration=state.code.iter().take(256).filter_map(|c|{
                let hints=saturn_tools::plugins::migration::hints(c.js.as_deref()?);
                (!hints.is_empty()).then(||(c.id.clone(),hints))
            }).collect();
            state
                .code
                .retain(|c| state.theme.as_ref() == Some(&c.id) && c.css.is_some());
            for code in &mut state.code {
                code.js = None;
            }
            // Ordinary change events omit preview data. Keep the swatches
            // until the next scan only for unchanged local packages.
            if state.theme_previews.is_none()
                && let Some(previous) = &mut p.installed
                && previous.dir == state.dir
                && let Some(mut previews) = previous.theme_previews.take()
            {
                previews.retain(|id, _| {
                    let eligible = |entry: &&PluginInfo| {
                        entry.id == *id
                            && !entry.builtin
                            && entry.kind == PluginKind::Theme
                            && entry.css
                            && entry.error.is_none()
                    };
                    let prior = previous.plugins.iter().find(eligible);
                    let new = state.plugins.iter().find(eligible);
                    matches!((prior,new), (Some(a), Some(b)) if a.version == b.version)
                });
                state.theme_previews = Some(previews);
            }
            p.revision = p.revision.wrapping_add(1);
            p.installed = Some(state);
            p.confirm = None;
            p.error = None;
            retheme(s);
        }
        Err(e) => p.error = Some(format!("Couldn’t read the plugin list. {e}")),
    }
}

pub(crate) fn disconnect(s: &mut State) {
    packages::disconnect(s);
    let p = &mut s.settings.plugins;
    p.serial = p.serial.wrapping_add(1);
    p.loading = false;
    p.confirm = None;
    p.reload_review=false;
    p.error = Some("Disconnected. Reconnecting to the primary daemon…".into());
}

fn request(s: &mut State, method: &str, params: Value) {
    let p = &mut s.settings.plugins;
    if p.loading {
        return;
    }
    p.serial = p.serial.wrapping_add(1);
    let (serial, revision) = (p.serial, p.revision);
    p.loading = true;
    p.error = None;
    p.confirm = None;
    p.reload_review=false;
    let creating=(method=="plugins.create").then(||params["id"].as_str().unwrap_or_default().to_owned());
    let reloading=method=="plugins.reload";
    s.request("", method, params, move |s, result, tx| {
        let p = &mut s.settings.plugins;
        if serial != p.serial {
            return;
        }
        p.loading = false;
        if result.is_ok() {
            if let Some(id)=creating {
                if p.new_id.text.trim()==id { p.new_id.clear(); }
                p.query=TextEdit::new(id.clone());
                s.notice=Some(format!("Created {id} in the plugins folder."));
                tx.scroll_to("settings-content",0.,0.);
            } else if reloading {
                s.notice=Some("Classic plugin list reloaded.".to_owned());
            }
        }
        match result {
            // A plugins.changed event may already have delivered this
            // update, or superseded a read still in flight.
            Ok(data) if revision == p.revision => changed(s, data),
            Ok(_) => {}
            Err(e) => p.error = Some(format!("Couldn’t update plugins. {e}")),
        }
    });
}

pub(super) fn open(s: &mut State) {
    let catalog = &mut s.settings.plugins;
    // Explicit navigation returns to the list. A background reconnection
    // must not take the user out of the editor or clear a draft.
    if catalog.source.as_ref().is_some_and(|e| !e.dirty()) {
        catalog.source = None;
    }
    refresh(s);
}

pub(super) fn refresh(s: &mut State) {
    // Reading the registry does not force any other open clients to rerun JS.
    s.extensions.refresh();
    if s.desktop.interactive() && s.page=="settings" && s.settings.tab=="plugins" {s.desktop.refresh();}
    packages::refresh(s);
    let previews = s.page == "settings" && s.settings.tab == "plugins";
    request(s, "plugins.get", json!({"themePreviews": previews}));
}

fn toggle(s: &mut State, id: &str, confirmed: bool, tx: &mut Tx) {
    let p = &mut s.settings.plugins;
    let Some(item) = p.item(id) else { return };
    let active = !item.active;
    if p.loading || (active && item.error.is_some()) || (s.sample && item.kind != PluginKind::Theme)
    {
        return;
    }
    if active && item.js && !s.sample && (!confirmed || p.confirm.as_deref() != Some(id)) {
        p.confirm = Some(id.to_owned());
        return;
    }
    let kind = item.kind;
    request(
        s,
        "plugins.set",
        json!({"id":id, "active":active, "kind":kind, "allowJs":confirmed}),
    );
    tx.request_poll();
}

pub(super) fn select_theme(s:&mut State,id:&str,tx:&mut Tx){
    let target=if id.is_empty(){
        let Some(active)=s.settings.plugins.installed.as_ref().and_then(|state|state.theme.clone())else{return;};
        active
    }else{
        let Some(item)=s.settings.plugins.item(id)else{return;};
        if item.kind!=PluginKind::Theme || item.active{return;}
        id.to_owned()
    };
    toggle(s,&target,false,tx);
    if s.settings.plugins.confirm.is_some(){
        s.settings.tab="plugins".into();
        tx.scroll_to("settings-content",0.,0.);
    }
}
