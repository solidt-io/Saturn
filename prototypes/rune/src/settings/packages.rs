//! Daemon features, grants and data are managed separately from the local UI.
//! All decisions are tied to the primary daemon's reviewed revision. Inspecting
//! package text can never load it in this process.
use super::*;

mod catalog;
mod overview;
pub(crate) mod mcp;
mod storage;
mod workflows;
pub(crate) use workflows::review_failure;
pub(crate) fn catalog(s: &State) -> &Value {
    &s.settings.packages.catalog
}
pub(crate) fn supported(s: &State) -> bool {
    s.settings.packages.supported
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Installed,
    Desktop,
    Local,
    Features,
    Storage,
    Workflows,
    Mcp,
}

#[derive(Default)]
pub(super) struct Manager {
    supported: bool,
    catalog: Value,
    stores: Value,
    tab: Tab,
    overview:overview::View,
    selected: Option<String>,
    workspace: Option<String>,
    source: Option<Value>,
    filter: TextEdit,
    command: Option<String>,
    input: TextEdit,
    result: Option<String>,
    workflow: workflows::Workbench,
    mcp: mcp::Workbench,
    error: Option<String>,
    pending: Option<Review>,
    busy: bool,
    epoch: u64,
    catalog_serial: u64,
    store_serial: u64,
}

struct Review {
    title: String,
    detail: String,
    method: &'static str,
    params: Value,
    destructive: bool,
}

fn entries(data: &Value) -> impl Iterator<Item = &Value> {
    data.as_array().into_iter().flatten()
}
fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn names(list: &Value) -> String {
    entries(list).map(text).collect::<Vec<_>>().join(", ")
}

/// A complete local replacement needs no daemon feature. A wrapper
/// containing the original widget still needs the original data source.
pub(crate) fn visible(s: &State, action: &str) -> bool {
    use crate::view::components;
    let action=saturn_rune::commands::target(action);
    if let Some(spec)=saturn_rune::ui::view_surface(action) {
        if components::disabled(s,spec.id){return false;}
        if !components::wraps(s,spec.id) || s.desktop.page_panel(action).is_some(){return true;}
        if !components::active(s,spec.id) && s.desktop.has_view_registration(action){return false;}
    }
    let manager = &s.settings.packages;
    if !manager.supported || !manager.catalog["packages"].is_array() {
        return true;
    }
    let mut declared = entries(&manager.catalog["bundledViews"]).any(|item|item==action);
    for package in entries(&manager.catalog["packages"]) {
        if package["installed"] == true
            && entries(&package["manifest"]["views"]).any(|item| item == action)
        {
            if package["enabled"] == true {
                let requirement=saturn_rune::ui::view_surface(action).and_then(|spec|spec.service());
                if requirement.is_none_or(|method|entries(&manager.catalog["packages"]).any(|entry|
                    entry["enabled"]==true && entry["manifest"]["aliases"][method].is_string())) {
                    return true;
                }
            }
            declared = true;
        }
    }
    !declared
}

pub(crate) fn native(s:&State,action:&str)->bool{
    visible(s,action) && s.desktop.page_panel(action).is_none()
        && saturn_rune::ui::view_surface(action).is_none_or(|spec|crate::view::components::wraps(s,spec.id))
}

pub(crate) fn commands(s: &State) -> Vec<(String, String)> {
    let m = &s.settings.packages;
    let mut entries_out = Vec::new();
    if !m.supported {
        return entries_out;
    }
    for (title, name) in [
        ("Installed plugins","installed"),
        ("Installed features", "features"),
        ("Local panels and editor extensions","local"),
        ("Plugin storage", "storage"),
        ("Agent workflows", "workflows"),
    ] {
        entries_out.push((title.to_owned(), format!("package:{name}")));
    }
    if m.mcp.supported {
        entries_out.push(("Agent tools, approvals and MCP profiles".to_owned(), "package:mcp".to_owned()));
    }
    for p in entries(&m.catalog["packages"]).filter(|p| p["enabled"] == true) {
        for cmd in entries(&p["commands"]) {
            entries_out.push((
                format!("{} · {}", text(&p["manifest"]["name"]), text(&cmd["label"])),
                format!("package:run:{}:{}", text(&p["id"]), text(&cmd["id"])),
            ));
        }
    }
    entries_out
}

pub(crate) fn open(s: &mut State, target: &str, tx: &mut Tx) {
    if !s.settings.packages.supported && !(s.desktop.interactive() && matches!(target,"installed"|"local")) {
        return;
    }
    super::open(s, "plugins", tx);
    let mut parts = target.split(':');
    let tab = match parts.next() {
        Some("installed")=>Tab::Installed,
        Some("storage") => Tab::Storage,
        Some("local")=>Tab::Local,
        Some("workflows") => Tab::Workflows,
        Some("mcp") if s.settings.packages.mcp.supported => Tab::Mcp,
        _ => Tab::Features,
    };
    select(s, tab, tx);
    if let (Some(id), Some(command)) = (parts.next(), parts.next()) {
        let m = &mut s.settings.packages;
        m.selected = Some(id.into());
        m.command = Some(command.into());
        m.input = TextEdit::new("{}".to_string());
    }
}

pub(crate) fn details(s:&mut State,id:&str,tx:&mut Tx){
    if !supported(s) || s.settings.packages.busy{return;}
    open(s,"features",tx);
    s.settings.packages.selected=Some(id.to_owned());
}

fn select(s: &mut State, tab: Tab, tx: &mut Tx) {
    let m = &mut s.settings.packages;
    if m.busy {
        return;
    }
    m.tab = tab;
    if tab==Tab::Local{s.desktop.refresh();}
    m.selected = None;
    m.command = None;
    m.pending = None;
    m.source = None;
    m.error = None;
    m.result = None;
    refresh(s);
    tx.scroll_to("settings-content", 0., 0.);
    tx.request_poll();
}

pub(crate) fn connect(s: &mut State, supported: bool, mcp: bool) {
    if !supported {
        s.settings.packages = Manager::default();
        return;
    }
    s.settings.packages.supported = true;
    s.settings.packages.error=None;
    s.settings.packages.mcp.supported = mcp;
    if !mcp && s.settings.packages.tab==Tab::Mcp {s.settings.packages.tab=Tab::Desktop;}
    if s.settings.packages.tab!=Tab::Mcp {mcp::load(s);}
    refresh(s);
}

const CONNECTION_LOST:&str="Connection lost. Check the current state before retrying.";

pub(super) fn disconnect(s: &mut State) {
    s.settings.provider_check=None;
    let m = &mut s.settings.packages;
    m.epoch = m.epoch.wrapping_add(1);
    m.mcp = mcp::Workbench::default();
    m.busy = false;
    m.pending = None;
    m.error = Some(CONNECTION_LOST.into());
}

pub(crate) fn event(s: &mut State, name: &str, data: &Value) {
    if !s.settings.packages.supported {
        return;
    }
    match name {
        "workflows.changed" | "workflows.runChanged" => workflows::event(s, name, data),
        "storage.changed" => {
            s.desktop.invalidate(data["id"].as_str());
            if s.settings.packages.tab == Tab::Storage && s.page=="settings"{storage::load(s);}
        }
        "mcp.changed" => mcp::event(s,data),
        "packages.changed" => refresh(s),
        _ => {}
    }
}

pub(crate) fn refresh(s: &mut State) {
    let m = &mut s.settings.packages;
    if !m.supported {
        return;
    }
    m.catalog_serial += 1;
    let (serial, epoch, tab) = (m.catalog_serial, m.epoch, m.tab);
    s.request("", "packages.list", json!({}), move |s, reply, tx| {
        let m = &mut s.settings.packages;
        if serial != m.catalog_serial || epoch != m.epoch {
            return;
        }
        match reply {
            Ok(data) if data["packages"].is_array() => {
                let changed=m.catalog["revision"]!=data["revision"];
                m.catalog = data;
                if m.error.as_deref()==Some(CONNECTION_LOST){m.error=None;}
                if changed {
                    s.settings.provider_check=None;
                    if s.page=="settings" && s.settings.tab=="providers" {fetch_providers(s,tx,false);}
                    s.desktop.invalidate(None);
                    tx.request_poll();
                }
                if !visible(s, &s.page) {
                    s.page.clear();
                }
            }
            Err(e) => m.error = Some(e),
            _ => m.error = Some("Invalid package catalog".into()),
        }
    });
    if tab == Tab::Mcp { mcp::load(s); }
    if tab == Tab::Storage {
        storage::load(s);
    }
    if tab == Tab::Workflows {
        workflows::load(s);
    }
}

fn request(
    s: &mut State,
    tx: &mut Tx,
    method: &'static str,
    params: Value,
    ok: impl FnOnce(&mut State, Value, &mut Tx) + 'static,
) {
    let m = &mut s.settings.packages;
    if m.busy || !m.supported {
        return;
    }
    m.busy = true;
    m.error = None;
    m.pending = None;
    let epoch = m.epoch;
    s.request("", method, params, move |s, r, tx| {
        let m = &mut s.settings.packages;
        if epoch != m.epoch {
            return;
        }
        m.busy = false;
        match r {
            Ok(data) => ok(s, data, tx),
            Err(error) => m.error = Some(error),
        }
    });
    tx.request_poll();
}

fn apply(s: &mut State, tx: &mut Tx) {
    let Some(review) = s.settings.packages.pending.take() else {
        return;
    };
    if review.method.starts_with("mcp.") && !mcp::bound(s,&review.params) {
        s.settings.packages.error=Some("The thread or policy changed. Review it again.".into());
        return;
    }
    request(s, tx, review.method, review.params, move |s, data, tx| {
        if review.method == "workflows.run" {
            workflows::started(s, data);
        } else {
            let m = &mut s.settings.packages;
            m.source = None;
            m.selected = None;
            m.command = None;
            m.result = None;
            s.notice = Some("Changes saved on this machine".into());
        }
        refresh(s);
        tx.scroll_to("settings-content", 0., 0.);
    });
}

fn confirmation(s: &State, pending: &Review) -> El {
    let t = &s.theme;
    let tint = if pending.destructive {
        t.error
    } else {
        t.accent
    };
    let mut actions = row().gap(8.).child(
        controls::pill(t, "package-cancel", "Cancel", false)
            .on_press(|s: &mut State| s.settings.packages.pending = None),
    );
    if pending.method == "packages.apply"
        && matches!(
            text(&pending.params["op"]),
            "install" | "enable" | "upgrade" | "disable" | "rollback" | "profile"
        )
    {
        actions = actions.child(
            controls::pill(t, "package-order-preview", "Check workflows", false).on_press(
                |s: &mut State, tx: &mut Tx| {
                    let Some(mut review) = s.settings.packages.pending.take() else {
                        return;
                    };
                    request(
                        s,
                        tx,
                        "workflows.previewUpgrade",
                        review.params.clone(),
                        move |s, data, _| {
                            let changes = entries(&data["changes"])
                                .map(|change| {
                                    format!(
                                        "{}\n{}  →  {}",
                                        text(&change["id"]),
                                        names(&change["before"]),
                                        names(&change["after"])
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n");
                            review.detail.push_str("\n\n");
                            review.detail.push_str(if changes.is_empty() {
                                "The workflow order stays the same."
                            } else {
                                &changes
                            });
                            s.settings.packages.pending = Some(review);
                        },
                    );
                },
            ),
        );
    }
    controls::group(t)
        .key("package-review")
        .border(1., c(tint).alpha(0.52))
        .child(
            row()
                .w_full()
                .gap(9.)
                .center_y()
                .child(icon(
                    if pending.destructive { "warn" } else { "lock" },
                    17.,
                    tint,
                ))
                .child(label(&pending.title, 15., 600., t.text).grow(1.).wrap()),
        )
        .child(label(&pending.detail, 13., 400., t.muted).wrap_anywhere())
        .child(
            actions.child(
                controls::pill(
                    t,
                    "package-confirm",
                    if pending.destructive {
                        "Confirm removal"
                    } else {
                        "Approve"
                    },
                    true,
                )
                .on_press(apply),
            ),
        )
}

pub(super) fn render(s: &State, width: f32, desktop: impl FnOnce() -> El) -> El {
    let m = &s.settings.packages;
    if !m.supported && (!s.desktop.interactive()) {return desktop();}
    let t = &s.theme;
    let mut tabs = row()
        .w_full()
        .gap(4.)
        .padding(4.)
        .radius(10.)
        .fill(c(t.side).alpha(0.65));
    for (tab, id, title, short) in [
        (Tab::Installed,"installed","Installed","All"),
        (Tab::Desktop, "desktop", "Desktop", "UI"),
        (Tab::Local,"local","Local code","Local"),
        (Tab::Features, "features", "Features", "Features"),
        (Tab::Storage, "storage", "Storage", "Data"),
        (Tab::Workflows, "workflows", "Workflows", "Runs"),
        (Tab::Mcp,"mcp","MCP","MCP"),
    ] {
        if !m.supported && !matches!(tab,Tab::Installed|Tab::Desktop | Tab::Local){continue;}
        if tab==Tab::Mcp && !m.mcp.supported {continue;}
        let on = tab == m.tab;
        tabs = tabs.child(
            row()
                .key(format!("package-tab-{id}"))
                .role("button")
                .label(title)
                .focusable(true)
                .h(34.)
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .center()
                .radius(7.)
                .fill(c(if on { t.selected } else { t.side }).alpha(if on { 1. } else { 0. }))
                .hover(c(t.hover))
                .child(
                    label(
                        if width < 605. { short } else { title },
                        13.,
                        if on { 600. } else { 450. },
                        if on { t.text } else { t.muted },
                    )
                    .truncate(),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| select(s, tab, tx)),
        );
    }
    let mut content = col()
        .w_full()
        .gap(13.)
        .child(if m.busy { tabs.inert() } else { tabs });
    if let Some(error) = m.error.as_deref().or_else(|| m.catalog["error"].as_str()) {
        content = content.child(label(error, 13., 400., t.error).wrap_anywhere());
    }
    if let Some(pending) = &m.pending {
        content = content.child(confirmation(s, pending));
    }
    let body = match m.tab {
        Tab::Installed=>overview::render(s,width),
        Tab::Desktop => desktop(),
        Tab::Local=>crate::desktop::view::render(s),
        Tab::Features => catalog::render(s, width),
        Tab::Storage => storage::render(s, width),
        Tab::Workflows => workflows::render(s, width),
        Tab::Mcp=>mcp::render(s,width),
    };
    content.child(if m.busy || m.pending.is_some() {
        body.inert().opacity(0.60)
    } else {
        body
    })
}
