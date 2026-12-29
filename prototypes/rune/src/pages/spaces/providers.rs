//! Public commands turn a user-selected set of visible references into an
//! ordered board view, or propose text for the current page. Commands never
//! execute during render, refresh, layout changes or workspace switches.
use super::*;
use std::collections::{BTreeSet, HashSet};

const MAX_ITEMS: usize = 1024;
const MAX_INPUT: usize = 240 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Command {
    id: String,
    name: String,
    label: String,
    checksum: String,
    revision: u64,
}

fn commands(catalog: &Value, scope: &Scope, document: bool) -> Vec<Command> {
    let Some(revision) = catalog["revision"].as_u64() else {
        return vec![];
    };
    let grant = if scope.shared() {
        "issues.read"
    } else {
        "documents.read"
    };
    let prefix = if document {
        "document.action."
    } else {
        "board.view."
    };
    let mut list = vec![];
    for package in catalog["packages"].as_array().into_iter().flatten() {
        if package["enabled"] != true || package["installed"] != true {
            continue;
        }
        let Some(id) = package["id"].as_str() else {
            continue;
        };
        let Some(checksum) = package["checksum"].as_str() else {
            continue;
        };
        let Some(grants) = package["manifest"]["grants"].as_array() else {
            continue;
        };
        if !["commands.publish", "ui.views", grant]
            .iter()
            .all(|required| grants.iter().any(|g| g == required))
        {
            continue;
        }
        for command in package["commands"].as_array().into_iter().flatten() {
            let Some(name) = command["id"]
                .as_str()
                .filter(|name| name.starts_with(prefix) && name.len() > prefix.len())
            else {
                continue;
            };
            let Some(label) = command["label"].as_str() else {
                continue;
            };
            list.push(Command {
                id: id.into(),
                name: name.into(),
                label: label.into(),
                checksum: checksum.into(),
                revision,
            });
        }
    }
    list
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    items: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Groups {
    groups: Vec<Group>,
}
impl Groups {
    fn parse(value: Value, allowed: &BTreeSet<String>) -> Result<Self> {
        let data: Self = serde_json::from_value(value)?;
        ensure!(
            !data.groups.is_empty() && data.groups.len() <= 32,
            "Return one to 32 groups."
        );
        let mut seen = HashSet::new();
        for group in &data.groups {
            ensure!(
                !group.name.trim().is_empty()
                    && group.name.len() <= 128
                    && !group.name.contains(char::is_control),
                "Invalid group label."
            );
            for key in &group.items {
                ensure!(
                    allowed.contains(key) && seen.insert(key),
                    "Unknown or repeated task reference."
                );
            }
        }
        Ok(data)
    }
}

struct View {
    command: Command,
    data: Groups,
}

#[derive(Default)]
pub(in crate::pages) struct Extensions {
    views: HashMap<Scope, View>,
    pending: Option<u64>,
}

impl Extensions {
    pub fn reset_team(&mut self) {
        self.views.retain(|source, _| !source.shared());
        self.pending = None;
    }

    fn view<'a>(&'a self, scope: &Scope, commands: &[Command]) -> Option<&'a View> {
        self.views
            .get(scope)
            .filter(|v| commands.contains(&v.command))
    }
}

fn display_title(title: &str) -> &str {
    &title[..title.floor_char_boundary(512)]
}

fn visible_items(s: &State, scope: &Scope) -> Result<Vec<Value>> {
    let rows: Vec<Value> = if scope.shared() {
        s.pages.spaces.team.visible().take(MAX_ITEMS+1)
            .map(|r|json!({"id":r.id.to_string(),"title":display_title(&r.title),"status":r.stage,"priority":r.priority})).collect()
    } else {
        s.pages.board.rows(s).into_iter().take(MAX_ITEMS+1)
            .map(|r|json!({"id":r.ref_,"title":display_title(&r.title),"status":r.column,"priority":r.priority.as_deref().unwrap_or("none")})).collect()
    };
    ensure!(
        rows.len() <= MAX_ITEMS,
        "Narrow the board to at most 1,024 visible items."
    );
    Ok(rows)
}

fn invoke(s: &mut State, command: Command, document: bool, tx: &mut Tx) -> Result<()> {
    ensure!(
        s.pages.spaces.providers.pending.is_none(),
        "A view command is running."
    );
    let scope = Scope::current(s);
    ensure!(
        commands(crate::settings::packages::catalog(s), &scope, document).contains(&command),
        "The package changed. Refresh first."
    );
    let mut args = scope.args();
    let mut allowed = BTreeSet::new();
    let mut base = None;
    if document {
        let page =
            docs::for_action(s).ok_or_else(|| anyhow::anyhow!("Open the current page first."))?;
        args["page"] = json!(page);
        base = Some(page);
    } else {
        let rows = visible_items(s, &scope)?;
        allowed.extend(
            rows.iter()
                .filter_map(|row| row["id"].as_str().map(str::to_owned)),
        );
        args["items"] = Value::Array(rows);
    }
    ensure!(
        serde_json::to_vec(&args)?.len() <= MAX_INPUT,
        "This command accepts up to 240 KiB. Reduce the input and try again."
    );
    let params = json!({"id":command.id,"command":command.name,"workspace":scope.workspace(),"revision":command.revision,"args":args});
    s.pages.next += 1;
    let token = s.pages.next;
    s.pages.spaces.providers.pending = Some(token);
    s.request("", "packages.run", params, move |s, result, _| {
        if s.pages.spaces.providers.pending != Some(token) {
            return;
        }
        s.pages.spaces.providers.pending = None;
        if s.page != "tasks"
            || !enabled(s)
            || docs::active(s) != document
            || Scope::current(s) != scope
            || !commands(crate::settings::packages::catalog(s), &scope, document).contains(&command)
        {
            return;
        }
        let result = result.map_err(anyhow::Error::msg).and_then(|value| {
            if let Some(page) = base {
                docs::propose(s, command.label, page, value)
            } else {
                let data = Groups::parse(value, &allowed)?;
                s.pages
                    .spaces
                    .providers
                    .views
                    .insert(scope, View { command, data });
                Ok(())
            }
        });
        if let Err(error) = result {
            s.error = Some(format!("Workspace command · {error:#}"));
        }
    });
    tx.request_poll();
    Ok(())
}

pub(in crate::pages) fn bar(s: &State, document: bool) -> Option<El> {
    if !crate::settings::packages::supported(s) || document && !docs::can_propose(s) {
        return None;
    }
    let scope = Scope::current(s);
    let list = commands(crate::settings::packages::catalog(s), &scope, document);
    if list.is_empty() {
        return None;
    }
    let ext = &s.pages.spaces.providers;
    let view = ext.view(&scope, &list);
    let t = &s.theme;
    let mut bar = line()
        .w_full()
        .h(39.)
        .px(10.)
        .gap(6.)
        .scroll_x()
        .key(if document {
            "doc-extensions"
        } else {
            "task-extensions"
        })
        .child(hint(t, if document { "Page actions" } else { "Views" }));
    if view.is_some() {
        bar = bar.child(button(t, "tasks-default-view", "Default", false).on_press(
            |s: &mut State| {
                let scope = Scope::current(s);
                s.pages.spaces.providers.views.remove(&scope);
            },
        ));
    }
    for command in list {
        let active = view.is_some_and(|view| view.command == command);
        let id = format!("tasks-command-{}-{}", command.id, command.name);
        let title = format!("{} · {}", command.id, command.label);
        bar = bar.child(button(t, id, &title, active).on_press(
            move |s: &mut State, tx: &mut Tx| {
                if let Err(error) = invoke(s, command.clone(), document, tx) {
                    s.error = Some(format!("{error:#}"));
                }
            },
        ));
    }
    if ext.pending.is_some() {
        bar = bar.inert().opacity(0.65);
    }
    Some(bar)
}

pub(in crate::pages) fn custom_board(s:&State)->bool {
    let ext=&s.pages.spaces.providers;
    if ext.views.is_empty() || !crate::settings::packages::supported(s) {return false;}
    let scope=Scope::current(s);
    ext.view(&scope,&commands(crate::settings::packages::catalog(s),&scope,false)).is_some()
}

pub(in crate::pages) fn board(s: &State) -> Option<El> {
    let ext = &s.pages.spaces.providers;
    if ext.views.is_empty() || !crate::settings::packages::supported(s) {
        return None;
    }
    let scope = Scope::current(s);
    let list = commands(crate::settings::packages::catalog(s), &scope, false);
    let groups = &ext.view(&scope, &list)?.data.groups;
    let t = &s.theme;
    let local = if scope.shared() {
        HashMap::new()
    } else {
        s.pages
            .board
            .rows(s)
            .into_iter()
            .map(|row| (row.ref_.as_str(), row))
            .collect()
    };
    let team = if scope.shared() {
        s.pages
            .spaces
            .team
            .visible()
            .map(|row| (row.id.to_string(), row))
            .collect::<HashMap<_, _>>()
    } else {
        HashMap::new()
    };
    let mut list = scroll("tasks-extension-view")
        .padding(12.)
        .gap(6.)
        .child(note(
            t,
            "This view uses the selected snapshot. Run the command again to regroup current items.",
        ));
    for group in groups {
        list = list.child(label(&group.name, 14., 600., t.text).mt(8.));
        for id in &group.items {
            if let Some(item) = team.get(id) {
                list = list.child(issues::ui::card(s, item, true));
            } else if let Some(item) = local.get(id.as_str()) {
                list = list.child(board::card(s, item, true));
            }
        }
    }
    Some(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_enabled_installed_view_commands_with_scope_grants_receive_data() {
        let mut catalog = json!({"revision":4,"packages":[{
            "id":"mine","installed":true,"enabled":true,"checksum":"sha",
            "manifest":{"grants":["commands.publish","ui.views","documents.read"]},
            "commands":[{"id":"board.view.mine","label":"Board"},{"id":"document.action.review","label":"Document"},{"id":"hidden","label":"Other"}]
        }]});
        let local = Scope::Private("proj".into());
        let team = Scope::Shared(None);
        assert_eq!(commands(&catalog, &local, false).len(), 1);
        assert_eq!(commands(&catalog, &local, true)[0].label, "Document");
        assert!(commands(&catalog, &team, true).is_empty());
        catalog["packages"][0]["enabled"] = json!(false);
        assert!(commands(&catalog, &local, false).is_empty());
    }

    #[test]
    fn provider_cannot_target_another_workspace_or_repeat_a_card() {
        let allowed = BTreeSet::from(["proj/1".into()]);
        let request = |items: Value| {
            Groups::parse(json!({"groups":[{"name":"Now","items":items}]}), &allowed)
        };
        assert!(request(json!(["proj/1"])).is_ok());
        assert!(request(json!(["1"])).is_err());
        assert!(request(json!(["proj/1", "proj/1"])).is_err());
        assert!(request(json!(["other/1"])).is_err());
    }
}
