use super::*;
mod settings;
mod summary;
use saturn_base::protocol::{Guide, WikiFile, WikiPage};
pub(super) use summary::timestamp;

#[derive(Default)]
pub(super) struct Wiki {
    status: Value,
    pages: Vec<WikiPage>,
    guide: Guide,
    files: HashMap<String, Draft>,
    selected: HashMap<String, String>,
    search: TextEdit,
    form: settings::Form,
    models: models::Catalog,
    detached: HashMap<String, SavedFolder>,
    new_name: TextEdit,
    confirm: Option<Confirm>,
    creating: bool,
}
#[derive(Default)]
struct SavedFolder {
    selected: HashMap<String, String>,
    files: HashMap<String, Draft>,
}
struct Draft {
    base: WikiFile,
    edit: TextEdit,
    preview: bool,
}
#[derive(Clone, Copy)]
enum Confirm {
    Delete,
    Reload,
}
impl Wiki {
    fn path(&self, page: &str) -> Option<&str> {
        self.selected.get(page).map(String::as_str)
    }
    fn file(&self, page: &str) -> Option<&Draft> {
        self.files.get(self.path(page)?)
    }
}

pub(crate) fn load_settings(s: &mut State, tx: &mut Tx) {
    if crate::settings::packages::native(s, "wiki") {
        open(s, tx);
        settings::load(s);
    }
}
fn configure(s: &mut State, tx: &mut Tx) {
    crate::settings::open(s, "wiki", tx);
}
fn navigate(s: &mut State, page: &str, tx: &mut Tx) {
    if available(s, page) {
        s.page = page.to_owned();
        super::open(s, tx);
    }
}
pub(crate) fn settings_form(s: &State) -> El {
    let t = &s.theme;
    let mut group = col().w_full().gap(12.);
    if !crate::settings::packages::native(s, "wiki") {
        return group
            .child(note(
                t,
                "The built-in wiki is disabled or replaced. Manage the active provider in Plugins.",
            ))
            .child(
                button(t, "wiki-plugins", "Open plugins", false)
                    .on_press(|s: &mut State, tx: &mut Tx| crate::settings::open(s, "plugins", tx)),
            );
    }
    let mut links = line();
    for (page, name) in [("wiki", "Open wiki"), ("skills", "Open skills")] {
        if available(s, page) {
            links = links.child(
                button(t, format!("settings-open-{page}"), name, false)
                    .on_press(move |s: &mut State, tx: &mut Tx| navigate(s, page, tx)),
            );
        }
    }
    if s.pages.wiki.status["path"].is_string() {
        group = group.child(summary::details(s, true));
    }
    group.child(settings::form(s)).child(links)
        .child(note(t,"Settling a thread saves its summary under projects/<project>/sessions/ unless the project has its own wiki folder."))
}

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    s.pages.wiki.confirm = None;
    call(s, "", "wiki.status", json!({}), tx, |s, v, tx| {
        status(s, v, tx);
        Ok(())
    });
}
pub(super) fn status(s: &mut State, status: Value, tx: &mut Tx) {
    // A pushed status supersedes an older outstanding status read. Keep drafts
    // keyed by the original wiki folder, even when two contain index.md.
    s.pages.requests.remove(&("wiki.status", true));
    let w = &mut s.pages.wiki;
    if w.status["path"] != status["path"] {
        s.pages.requests.retain(|(method, _), _| {
            !matches!(
                *method,
                "wiki.read"
                    | "wiki.pages"
                    | "wiki.guide"
                    | "wiki.write"
                    | "wiki.remove"
                    | "wiki.sync"
            )
        });
        if let Some(old) = w.status["path"].as_str() {
            w.files
                .retain(|_, file| file.base.updated_at == 0 || file.base.text != file.edit.text);
            if !w.files.is_empty() {
                w.detached.insert(
                    old.to_owned(),
                    SavedFolder {
                        selected: std::mem::take(&mut w.selected),
                        files: std::mem::take(&mut w.files),
                    },
                );
            }
        }
        let saved = status["path"]
            .as_str()
            .and_then(|path| w.detached.remove(path))
            .unwrap_or_default();
        w.files = saved.files;
        w.selected = saved.selected;
        w.selected.retain(|_, id| w.files.contains_key(id));
        w.pages.clear();
        w.guide = Guide::default();
        w.search.clear();
        w.new_name.clear();
        w.creating = false;
        w.confirm = None;
    }
    w.status = status;
    settings::refresh(s);
    if s.pages.wiki.status["exists"] == true {
        list(s, tx);
    } else if matches!(s.page.as_str(), "wiki" | "skills") && !s.pages.wiki.models.loaded {
        settings::load(s);
    }
}
pub(super) fn list(s: &mut State, tx: &mut Tx) {
    match s.page.as_str() {
        "wiki" => call(s, "", "wiki.pages", json!({}), tx, |s, v, _| {
            s.pages.wiki.pages = serde_json::from_value(v)?;
            Ok(())
        }),
        "skills" => call(s, "", "wiki.guide", json!({}), tx, |s, v, _| {
            s.pages.wiki.guide = serde_json::from_value(v)?;
            Ok(())
        }),
        _ => {}
    }
}

fn read(s: &mut State, path: &str, initial: Option<String>, force: bool, tx: &mut Tx) {
    let page = s.page.clone();
    if !force && s.pages.wiki.files.contains_key(path) {
        // A slower, outstanding disk read must not replace this selection.
        s.pages.requests.remove(&("wiki.read", true));
        s.pages.wiki.selected.insert(page, path.to_owned());
        tx.instant();
        return;
    }
    call(
        s,
        "",
        "wiki.read",
        json!({"path":path}),
        tx,
        move |s, v, tx| {
            let base: WikiFile = serde_json::from_value(v)?;
            let text = if base.updated_at == 0 {
                initial.unwrap_or_else(|| base.text.clone())
            } else {
                base.text.clone()
            };
            let preview = base.updated_at != 0;
            let w = &mut s.pages.wiki;
            w.selected.insert(page.clone(), base.path.clone());
            w.files.insert(
                base.path.clone(),
                Draft {
                    base,
                    edit: TextEdit::new(text),
                    preview,
                },
            );
            tx.instant();
            if !preview && s.page == page {
                tx.focus("wiki-text", false);
            }
            Ok(())
        },
    );
}
fn create(s: &mut State, tx: &mut Tx) {
    let value = s.pages.wiki.new_name.text.trim();
    if value.is_empty() {
        s.error = Some("Enter a name.".into());
        return;
    }
    let (path, text) = if s.page == "skills" {
        if value.starts_with('-')
            || !value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            s.error = Some("Use lowercase letters, digits and dashes for a skill name.".into());
            return;
        }
        (
            format!("skills/{value}/SKILL.md"),
            format!("---\nname: {value}\ndescription: \n---\n\n"),
        )
    } else {
        let name = value.trim_end_matches(".md");
        if name.split('/').any(|p| p.is_empty() || p.starts_with('.')) || name.contains('\\') {
            s.error = Some("Enter a relative Markdown path inside the wiki.".into());
            return;
        }
        (
            format!("{name}.md"),
            format!("# {}\n\n", name.rsplit('/').next().unwrap_or(name)),
        )
    };
    s.pages.wiki.creating = false;
    s.pages.wiki.new_name.clear();
    read(s, &path, Some(text), false, tx);
}

fn save(s: &mut State, tx: &mut Tx) {
    let Some(file) = s.pages.wiki.file(&s.page) else {
        return;
    };
    let params =
        json!({"path":file.base.path,"text":file.edit.text,"updatedAt":file.base.updated_at});
    // A version of zero guards a new file against a concurrent create.
    call(s, "", "wiki.write", params, tx, |s, v, tx| {
        let base: WikiFile = serde_json::from_value(v)?;
        if let Some(file) = s.pages.wiki.files.get_mut(&base.path) {
            file.preview = base.text == file.edit.text;
            file.base = base;
        }
        list(s, tx);
        Ok(())
    });
}
fn close(s: &mut State) {
    s.pages.wiki.confirm = None;
}
fn confirm(s: &mut State, tx: &mut Tx) {
    let Some(mode) = s.pages.wiki.confirm.take() else {
        return;
    };
    let Some(file) = s.pages.wiki.file(&s.page) else {
        return;
    };
    let path = file.base.path.clone();
    if matches!(mode, Confirm::Reload) {
        read(s, &path, None, true, tx);
        return;
    }
    if file.base.updated_at == 0 {
        s.pages.wiki.files.remove(&path);
        s.pages.wiki.selected.retain(|_, p| p != &path);
        return;
    }
    call(
        s,
        "",
        "wiki.remove",
        json!({"path":path}),
        tx,
        move |s, _, tx| {
            s.pages.wiki.files.remove(&path);
            s.pages.wiki.selected.retain(|_, p| p != &path);
            list(s, tx);
            Ok(())
        },
    );
}
fn index(s: &State) -> El {
    let w = &s.pages.wiki;
    let skills = s.page == "skills";
    let t = &s.theme;
    let mut list = col()
        .key("wiki-index")
        .h_full()
        .scroll(ScrollSpec::default())
        .gap(4.)
        .padding(10.);
    if skills {
        list = list.child(note(t, "Every agent gets AGENTS.md and can read these skills.").mb(10.));
    } else {
        list = list.child(
            input(t, "wiki-search", "Filter pages", &w.search, |s| {
                &mut s.pages.wiki.search
            })
            .w_full()
            .mb(6.),
        );
    }
    let mut items: Vec<_> = if skills {
        std::iter::once(("AGENTS.md", "AGENTS.md", ""))
            .chain(
                w.guide
                    .skills
                    .iter()
                    .map(|x| (x.path.as_str(), x.name.as_str(), x.description.as_str())),
            )
            .collect()
    } else {
        let query = w.search.text.trim().to_lowercase();
        w.pages
            .iter()
            .filter(|x| x.path.to_lowercase().contains(&query))
            .map(|x| (x.path.as_str(), x.path.as_str(), ""))
            .collect()
    };
    for (path, draft) in &w.files {
        if draft.base.updated_at == 0
            && !items.iter().any(|e| e.0 == path)
            && (path.starts_with("skills/") || path == "AGENTS.md") == skills
        {
            items.push((path, path, "Unsaved"));
        }
    }
    for (path, name, desc) in items {
        let on = w.path(&s.page) == Some(path);
        let id = path.to_owned();
        let mut line = col()
            .w_full()
            .gap(4.)
            .padding(8.)
            .radius(8.)
            .role("button")
            .focusable(true)
            .label(name.to_owned())
            .key(format!("wiki-file-{path}"))
            .hover(c(t.hover))
            .child(label(name, 13., if on { 600. } else { 400. }, t.text).truncate());
        if !desc.is_empty() {
            line = line.child(note(t, desc));
        }
        if on {
            line = line.fill(c(t.selected));
        }
        list = list
            .child(line.on_press(move |s: &mut State, tx: &mut Tx| read(s, &id, None, false, tx)));
    }
    let kind = if skills { "New skill" } else { "New page" };
    if w.creating {
        list = list
            .child(
                input(
                    t,
                    "wiki-new-name",
                    if skills {
                        "skill-name"
                    } else {
                        "folder/page.md"
                    },
                    &w.new_name,
                    |s| &mut s.pages.wiki.new_name,
                )
                .w_full()
                .on_submit(create),
            )
            .child(
                line()
                    .w_full()
                    .child(
                        button(t, "wiki-cancel", "Cancel", false)
                            .on_press(|s: &mut State| s.pages.wiki.creating = false),
                    )
                    .child(primary(t, "wiki-create", "plus", "Create draft").on_press(create)),
            );
    } else {
        list = list.child(primary(t, "wiki-new", "plus", kind).mt(6.).on_press(
            |s: &mut State, tx: &mut Tx| {
                s.pages.wiki.creating = true;
                tx.focus("wiki-new-name", false);
            },
        ));
    }
    list
}
fn editor(s: &State, file: &Draft, narrow: bool) -> El {
    let t = &s.theme;
    let path = &file.base.path;
    let mut bar = line().w_full();
    if narrow {
        bar = bar.child(tool(t, "wiki-return", "back", "Back to pages").on_press(
            |s: &mut State| {
                s.pages.wiki.selected.remove(&s.page);
            },
        ));
    }
    bar = bar.child(flex(label(path, 13., 600., t.text).truncate()));
    let dirty = file.base.text != file.edit.text || file.base.updated_at == 0;
    if dirty && !narrow {
        bar = bar.child(chip(t, "Unsaved", t.waiting));
    }
    let mut actions = line()
        .w_full()
        .child(button(t, "wiki-write", "Write", !file.preview).on_press(
            |s: &mut State, tx: &mut Tx| {
                let page = s.page.clone();
                if let Some(id) = s.pages.wiki.selected.get(&page)
                    && let Some(file) = s.pages.wiki.files.get_mut(id)
                {
                    file.preview = false;
                    tx.focus("wiki-text", false);
                }
            },
        ))
        .child(
            button(t, "wiki-preview", "Preview", file.preview).on_press(|s: &mut State| {
                if let Some(id) = s.pages.wiki.selected.get(&s.page)
                    && let Some(file) = s.pages.wiki.files.get_mut(id)
                {
                    file.preview = true;
                }
            }),
        )
        .child(spring())
        .child(
            tool(t, "wiki-reload", "refresh", "Reload from disk")
                .on_press(|s: &mut State| s.pages.wiki.confirm = Some(Confirm::Reload)),
        );
    if path != "AGENTS.md" || file.base.updated_at != 0 {
        actions = actions.child(
            tool(t, "wiki-delete", "trash", "Delete page")
                .on_press(|s: &mut State| s.pages.wiki.confirm = Some(Confirm::Delete)),
        );
    }
    actions = actions.child(primary(t, "wiki-save", "check", "Save").on_press(save));
    let mut editor = flex(col().h_full().gap(10.).padding(14.))
        .child(bar)
        .child(actions)
        .child(rule(t));
    if file.preview {
        let content = if file.edit.text.trim().is_empty() {
            note(t, "Nothing written yet.")
        } else {
            crate::chat::markdown(&file.edit.text, "wiki-preview-body", s)
        };
        editor = editor.child(scroll("wiki-preview-scroll").child(content));
    } else {
        let id = path.clone();
        let field = area_with(
            t,
            "wiki-text",
            "Write Markdown…",
            &file.edit,
            move |s| &mut s.pages.wiki.files.get_mut(&id).expect("active wiki draft").edit,
            |field| field.on_key(|s: &mut State, event, tx| {
                if event.is_command('s') {
                    save(s, tx);
                    true
                } else {
                    false
                }
            }),
        )
        .w_full();
        editor = editor.child(flex(field));
    }
    editor
}
pub(super) fn render(s: &State, narrow: bool) -> El {
    let t = &s.theme;
    let w = &s.pages.wiki;
    let mut top = title(s);
    if w.status["exists"] == true {
        if w.status["isGit"] == true {
            top = top.child(button(t, "wiki-sync", "Sync", false).on_press(
                |s: &mut State, tx: &mut Tx| {
                    call(s, "", "wiki.sync", json!({}), tx, |s, v, tx| {
                        status(s, v, tx);
                        Ok(())
                    });
                },
            ));
        }
        if w.status["maintainer"]["run"]
            .as_str()
            .is_some_and(|x| !x.is_empty())
        {
            top = top.child(
                button(t, "wiki-maintain", "Run maintenance", false).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        call(s, "", "wiki.maintain", json!({}), tx, |s, v, tx| {
                            open_session(s, "", v, tx)
                        });
                    },
                ),
            );
        }
    }
    if crate::settings::packages::native(s, "wiki") {
        top = top.child(tool(t, "wiki-settings", "gear", "Wiki settings").on_press(configure));
    }
    top = top.child(tool(t, "wiki-refresh", "refresh", "Refresh").on_press(open));
    let mut page = pane().child(top).child(rule(t));
    if w.status.is_null() {
        return page.child(note(t, "Loading wiki…").padding(20.));
    }
    if w.status["exists"] != true {
        let mut first = scroll("wiki-first").padding(20.).gap(12.).items_center();
        first = first.child(label("Set up the LLM Wiki", 18., 600., t.text));
        if let Some(root) = w.status["path"].as_str() {
            first = first.child(
                label(
                    format!("The wiki folder {root} is missing."),
                    13.,
                    500.,
                    t.error,
                )
                .wrap(),
            );
        }
        if crate::settings::packages::native(s, "wiki") {
            first = first.child(settings::form(s).max_w(776.));
        }
        return page.child(first);
    }
    if s.page == "wiki" {
        page = page.child(summary::details(s, false)).child(rule(t));
    }
    let file = w.file(&s.page);
    let mut content = flex(row().w_full());
    if !narrow || file.is_none() {
        content = content
            .child(if narrow {
                flex(index(s))
            } else {
                index(s).w(270.)
            })
            .child(el().w(1.).h_full().fill(c(t.divider)));
    }
    if let Some(file) = file {
        content = content.child(editor(s, file, narrow));
    } else if !narrow {
        let mut empty = flex(col().center().gap(14.))
            .child(icon(
                if s.page == "wiki" { "wiki" } else { "skills" },
                29.,
                t.accent,
            ))
            .child(label(
                if s.page == "wiki" {
                    "Select a page"
                } else {
                    "Select AGENTS.md or a skill"
                },
                16.,
                600.,
                t.text,
            ));
        if let Some(path) = w.status["path"].as_str() {
            empty = empty.child(hint(t, path));
        }
        content = content.child(empty);
    }
    page = page.child(content);
    if let Some(action) = w.confirm {
        let (heading, action) = match action {
            Confirm::Delete => ("Delete page?", "Delete"),
            Confirm::Reload => ("Discard changes and reload?", "Reload"),
        };
        page = page.child(dialog(
            t,
            "wiki-confirm",
            heading,
            note(t, w.path(&s.page).unwrap_or_default()),
            line()
                .w_full()
                .child(spring())
                .child(button(t, "wiki-cancel-confirm", "Cancel", false).on_press(close))
                .child(primary(t, "wiki-accept", "check", action).on_press(confirm)),
            close,
        ));
    }
    page
}
pub(super) fn demo(d: &mut demo::Demo, method: &str, p: &Value) -> Result<Value> {
    let path = p["path"].as_str().unwrap_or_default();
    match method {
        "wiki.status" => Ok(d.wiki.clone()),
        "wiki.sync" => {
            d.wiki["sync"]["lastResult"] = "Sample sync".into();
            d.wiki["sync"]["lastRun"] = chrono::Local::now().timestamp_millis().into();
            Ok(d.wiki.clone())
        }
        "wiki.setup" => {
            d.wiki["path"] = path.into();
            if p["removeRemote"] == true || p["remote"].is_string() {
                d.wiki["remote"] = p["remote"].clone();
            }
            d.wiki["sync"]["at"] = p["syncAt"].clone();
            for (key, param) in [
                ("at", "maintainerAt"),
                ("run", "maintainerRun"),
                ("model", "maintainerModel"),
                ("prAuto", "prAuto"),
            ] {
                d.wiki["maintainer"][key] = p[param].clone();
            }
            Ok(d.wiki.clone())
        }
        "wiki.pages" => Ok(json!(
            d.files
                .values()
                .map(|f| json!({"path":f["path"],"updatedAt":f["updatedAt"]}))
                .collect::<Vec<_>>()
        )),
        "wiki.guide" => {
            let skills = d
                .files
                .iter()
                .filter_map(|(path, file)| {
                    let name = path.strip_prefix("skills/")?.strip_suffix("/SKILL.md")?;
                    let desc = file["text"]
                        .as_str()?
                        .lines()
                        .find_map(|l| l.strip_prefix("description:"))
                        .unwrap_or_default()
                        .trim();
                    Some(json!({"path":path,"name":name,"description":desc}))
                })
                .collect::<Vec<_>>();
            Ok(json!({"agents":d.files.get("AGENTS.md").map(|v|&v["text"]),"skills":skills}))
        }
        "wiki.read" => Ok(d
            .files
            .get(path)
            .cloned()
            .unwrap_or_else(|| json!({"path":path,"updatedAt":0,"text":""}))),
        "wiki.write" => {
            let before = d
                .files
                .get(path)
                .and_then(|v| v["updatedAt"].as_i64())
                .unwrap_or_default();
            ensure!(
                p["updatedAt"] == before,
                "File changed. Reload it before saving."
            );
            let next = json!({"path":path,"updatedAt":before+1,"text":p["text"]});
            d.files.insert(path.into(), next.clone());
            Ok(next)
        }
        "wiki.remove" => {
            d.files.remove(path);
            Ok(json!({}))
        }
        _ => bail!("Unknown wiki command {method}"),
    }
}
