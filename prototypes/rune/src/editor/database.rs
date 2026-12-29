//! Session-local read-only SQLite workbench. Only an explicit click on the
//! native grant button opens a database. No source path is supplied by Rune.
mod runtime;
use super::*;
use runtime::{Grid, Link, Relation, Response};
use std::{collections::BTreeSet, ops::Range, sync::Arc};

const INPUT: &str = "editor-db-path";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Provider {
    Personal,
    Package { id: String, checksum: String },
}

impl Provider {
    fn label(&self) -> &str {
        match self {
            Self::Personal => "your editor.rn",
            Self::Package { id, .. } => id,
        }
    }
}

pub(super) type Providers = HashMap<String, Provider>;

#[derive(Default)]
pub(super) struct Browser {
    pub visible: bool,
    path: TextEdit,
    provider: Option<Provider>,
    link: Option<Link>,
    loading: bool,
    schema: Vec<Relation>,
    expanded: BTreeSet<usize>,
    error: Option<String>,
    grid: Option<Arc<Grid>>,
    revision: u64,
}

impl Browser {
    pub fn revoke_removed(&mut self, sources: &Providers) {
        if let Some(provider) = &self.provider
            && !sources.values().any(|source| source == provider)
        {
            *self = Self::default();
        }
    }

    pub(super) fn request(&mut self, provider: Provider) -> bool {
        self.visible = true;
        if self.link.is_some() && self.provider.as_ref() != Some(&provider) {
            self.error = Some(format!(
                "Disconnect the current database before granting access to {}.",
                provider.label()
            ));
            return false;
        }
        self.provider = Some(provider);
        true
    }
}

pub(super) fn show(s: &mut State, tx: &mut Tx) {
    let Some(provider) = s
        .editor
        .scripts
        .as_ref()
        .and_then(|host| host.providers.get("sql.run"))
        .cloned()
    else {
        return;
    };
    let pane = &mut s.editor.pane;
    if !pane.database.request(provider) {
        return;
    }
    if pane.database.link.is_none() {
        tx.focus(INPUT, false);
    } else {
        pane.focus(tx);
    }
}

fn browse(s: &mut State, tx: &mut Tx) {
    let owner = s.editor.owner.clone();
    let provider = s.editor.pane.database.provider.clone();
    let options = rune_ui::FileDialogOptions {
        title: "Choose a local SQLite database".into(),
        ..Default::default()
    }
    .filter("SQLite", &["db", "sqlite", "sqlite3", "db3"])
    .filter("All files", &["*"])
    .add_to_recent(false);
    tx.open_file(options, move |s: &mut State, result, tx| {
        let db = &mut s.editor.pane.database;
        if s.editor.owner != owner || db.provider != provider || !db.visible || db.link.is_some() {
            return;
        }
        match result {
            Ok(Some(path)) => {
                if let Some(value) = path.to_str() {
                    db.path.replace_text(value.to_string());
                    db.error = None;
                } else {
                    db.error = Some("Choose a path with a UTF-8 name.".into());
                }
            }
            Ok(None) => {}
            Err(error) => db.error = Some(format!("Enter the database path manually. {error}")),
        }
        tx.focus(INPUT, false);
    });
}

fn connect(s: &mut State, tx: &mut Tx) {
    let Some(wake) = s.editor.wake.clone() else {
        return;
    };
    let db = &mut s.editor.pane.database;
    let allowed = s.editor.scripts.as_ref().is_some_and(|host| {
        host.providers
            .values()
            .any(|provider| db.provider.as_ref() == Some(provider))
    });
    if db.link.is_some() || db.loading || !allowed {
        return;
    }
    db.error = None;
    match Link::connect(db.path.text.trim().into(), wake) {
        Ok(link) => {
            db.loading = true;
            db.link = Some(link);
            s.editor.pane.focus(tx);
        }
        Err(e) => db.error = Some(format!("{e:#}")),
    }
}

pub(super) fn run(s: &mut State, provider: Provider, range: Range<usize>, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    let Some(buffer) = pane.tabs.get(pane.selected) else {
        return;
    };
    let db = &mut pane.database;
    if !db.request(provider) {
        return;
    }
    let Some(link) = &db.link else {
        // Granting access never implicitly replays the requesting command.
        tx.focus(INPUT, false);
        return;
    };
    if db.loading {
        return;
    }
    let Some(sql) = buffer
        .text
        .text
        .get(range)
        .filter(|sql| !sql.trim().is_empty() && sql.len() <= runtime::MAX_SQL)
    else {
        db.error = Some("Select a SQL statement up to 256 KiB".into());
        return;
    };
    db.error = None;
    db.grid = None;
    match link.execute(sql.to_string()) {
        Ok(()) => db.loading = true,
        Err(e) => db.error = Some(format!("{e:#}")),
    }
}

pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let db = &mut s.editor.pane.database;
    let Some(response) = db.link.as_ref().and_then(Link::poll) else {
        return false;
    };
    db.loading = false;
    match response {
        Response::Ready(Ok(schema)) => db.schema = schema,
        Response::Ready(Err(error)) => {
            db.error = Some(error);
            db.link = None;
        }
        Response::Results(Ok(grid)) => {
            db.revision += 1;
            db.grid = Some(Arc::new(grid));
            tx.scroll_to_instant("editor-sql-rows", 0., 0.);
        }
        Response::Results(Err(error)) => db.error = Some(error),
    }
    true
}

fn control(key: &str, title: &str, t: &Appearance) -> El {
    view::button(key, title, t)
        .h(26.)
        .px(10.)
        .child(label(title, 12., 600., t.text))
}

fn schema_tree(db: &Browser, t: &Appearance) -> El {
    let mut list = col()
        .key("editor-schema")
        .label("Database schema")
        .role("tree")
        .w(178.)
        .min_w(96.)
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .fill(c(t.side))
        .padding(5.)
        .border_sides([0., 1., 0., 0.], c(t.divider));
    if db.schema.is_empty() {
        return list.child(
            label(
                if db.loading {
                    "Opening…"
                } else {
                    "No tables"
                },
                12.,
                500.,
                t.muted,
            )
            .padding(8.),
        );
    }
    for (i, relation) in db.schema.iter().enumerate() {
        let expanded = db.expanded.contains(&i);
        list = list.child(
            row()
                .key(format!("editor-relation-{i}"))
                .label(format!("{} {}", relation.kind, relation.name))
                .role("treeitem")
                .w_full()
                .h(25.)
                .gap(5.)
                .px(4.)
                .radius(4.)
                .center_y()
                .focusable(true)
                .hover(c(t.hover))
                .child(icon(
                    if expanded { "chev-d" } else { "chev-r" },
                    12.,
                    t.muted,
                ))
                .child(
                    label(&relation.name, 12., 600., t.text)
                        .shrink()
                        .ellipsis("…"),
                )
                .child(spring())
                .child(mono(
                    if relation.kind == "view" { "V" } else { "T" },
                    10.,
                    t.dim,
                ))
                .on_press(move |s: &mut State| {
                    let expanded = &mut s.editor.pane.database.expanded;
                    if !expanded.remove(&i) {
                        expanded.insert(i);
                    }
                }),
        );
        if expanded {
            for (name, ty) in &relation.fields {
                list = list.child(
                    row()
                        .w_full()
                        .h(22.)
                        .center_y()
                        .pl(23.)
                        .pr(5.)
                        .gap(5.)
                        .child(label(name, 12., 400., t.muted).shrink().ellipsis("…"))
                        .child(spring())
                        .child(mono(ty, 10., t.dim).shrink().ellipsis("…")),
                );
            }
        }
    }
    list
}

fn result_row(grid: &Grid, index: Option<usize>, t: &Appearance) -> El {
    let frame = |v: El| {
        v.w(138.)
            .h_full()
            .px(9.)
            .center_y()
            .border_sides([0., 1., 0., 0.], c(t.divider))
    };
    let mut item = row()
        .role("row")
        .h(25.)
        .center_y()
        .w_full()
        .border_sides([0., 0., 1., 0.], c(t.divider));
    if let Some(i) = index {
        item = item
            .hover(c(t.hover))
            .child(mono((i + 1).to_string(), 11., t.dim).w(55.).pl(8.));
        for value in &grid.rows[i] {
            item = item.child(
                frame(row()).role("cell").child(
                    mono(
                        value.as_deref().unwrap_or("NULL"),
                        12.,
                        if value.is_some() { t.text } else { t.dim },
                    )
                    .shrink()
                    .ellipsis("…"),
                ),
            );
        }
    } else {
        item = item
            .fill(c(t.elevated))
            .child(mono("#", 11., t.dim).w(55.).pl(8.));
        for name in &grid.names {
            item = item.child(
                frame(row())
                    .role("columnheader")
                    .child(label(name, 12., 600., t.muted).shrink().ellipsis("…")),
            );
        }
    }
    item
}

fn grid(db: &Browser, t: &Appearance) -> El {
    let mut body = col().grow(1.).shrink().min_w(0.).min_h(0.).h_full();
    if let Some(error) = &db.error {
        return body.child(label(error, 12., 500., t.error).padding(14.).wrap());
    }
    let Some(grid) = db.grid.clone() else {
        return body.center().child(
            label(
                if db.loading {
                    "Running…"
                } else {
                    "Select SQL or place the cursor in a statement"
                },
                12.,
                500.,
                t.muted,
            )
            .wrap()
            .padding(10.),
        );
    };
    let width = grid.names.len() as f32 * 138. + 55.;
    let visible = grid.clone();
    let version = db.revision;
    body = body
        .key("editor-sql-grid")
        .label("SQL results")
        .role("table")
        .scroll_x();
    body.child(
        col()
            .w(width)
            .h_full()
            .child(result_row(&grid, None, t))
            .child(
                col()
                    .key("editor-sql-rows")
                    .w_full()
                    .grow(1.)
                    .shrink()
                    .min_h(0.)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        col()
                            .w_full()
                            .virtual_rows(
                                grid.rows.len(),
                                25.,
                                move |_: &State, i| format!("{version}-{i}").into(),
                                move |s: &State, i| result_row(&visible, Some(i), &s.theme),
                            )
                            .virtual_rows_version(version),
                    ),
            ),
    )
}

pub(super) fn panel(p: &Pane, t: &Appearance) -> El {
    let db = &p.database;
    let mut root = col()
        .key("editor-database")
        .label("SQLite workbench")
        .role("region")
        .w_full()
        .min_h(0.)
        .shrink()
        .fill(c(t.background))
        .border_sides([1., 0., 0., 0.], c(t.divider));
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(7.)
        .px(10.)
        .py(7.)
        .child(label("SQLite", 12., 700., t.text));
    let close = tool("editor-db-hide", "x", "Hide database", 14., t)
        .size(22., 22.)
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.editor.pane.database.visible = false;
            s.editor.pane.focus(tx);
        });
    let Some(link) = &db.link else {
        root = root
            .child(bar.child(spring()).child(close))
            .child(
                label(
                    format!("Allow {} to query a local development database read-only for this session.",
                        db.provider.as_ref().map(Provider::label).unwrap_or("this command")),
                    12.,
                    400.,
                    t.muted,
                )
                .px(10.)
                .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .gap(7.)
                    .center_y()
                    .padding(10.)
                    .child(
                        field(
                            &db.path,
                            INPUT,
                            "SQLite database path",
                            "/path/to/development.sqlite",
                            t,
                        )
                        .on_edit(|s: &mut State| &mut s.editor.pane.database.path),
                    )
                    .child(tool("editor-db-browse","folder","Choose database",15.,t).on_press(browse))
                    .child(control("editor-db-connect", "Connect read-only", t).on_press(connect)),
            );
        if let Some(error) = &db.error {
            root = root.child(label(error, 12., 500., t.error).px(10.).pb(8.).wrap());
        }
        return root;
    };
    let name = std::path::Path::new(&link.name)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&link.name);
    bar = bar.child(
        row()
            .key("editor-db-name")
            .role("button")
            .label(format!("Show database path · {}", link.name))
            .focusable(true)
            .w(0.)
            .grow(1.)
            .clip_rounded(0.)
            .child(label(name, 12., 500., t.muted).w_full().truncate())
            .on_press(|s: &mut State| {
                if let Some(link) = &s.editor.pane.database.link {
                    s.notice = Some(format!("Read-only SQLite · {}", link.name));
                }
            }),
    );
    if let Some(grid) = &db.grid {
        bar = bar.child(mono(
            format!(
                "{}{} {} · {} ms",
                grid.rows.len(),
                if grid.truncated { "+" } else { "" },
                if grid.rows.len() == 1 && !grid.truncated {
                    "row"
                } else {
                    "rows"
                },
                grid.elapsed.as_millis()
            ),
            11.,
            t.dim,
        ));
    }
    if db.loading {
        bar = bar.child(
            control("editor-db-cancel", "Cancel", t).on_press(|s: &mut State| {
                if let Some(link) = &s.editor.pane.database.link {
                    link.cancel();
                }
            }),
        );
    }
    bar = bar
        .child(control("editor-db-revoke", "Disconnect", t).on_press(
            |s: &mut State, tx: &mut Tx| {
                s.editor.pane.database = Browser::default();
                s.editor.pane.focus(tx);
            },
        ))
        .child(close);
    root.h(245.).child(bar).child(
        row()
            .w_full()
            .min_h(0.)
            .shrink()
            .grow(1.)
            .child(schema_tree(db, t))
            .child(grid(db, t)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_ui::{Env, FileDialogKind, Runtime};

    #[test]
    fn picker_is_not_a_grant_and_ignores_replaced_provider() {
        let state = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut rt = Runtime::new(
            state,
            crate::view::render,
            (1440., 900.),
            Env {
                system_dark: true,
                scale: 1.,
            },
        );
        let external = Provider::Package {
            id: "another".into(),
            checksum: "new".into(),
        };
        rt.update(|s, tx| {
            assert!(s.editor.pane.database.request(Provider::Personal));
            browse(s, tx);
        });
        assert_eq!(rt.file_dialog().unwrap().0, FileDialogKind::Open);
        rt.resolve_file_dialog(Some("/tmp/local.db".into()))
            .unwrap();
        rt.frame(0.02);
        let db = &rt.state.editor.pane.database;
        assert_eq!(db.path.text, "/tmp/local.db");
        assert!(db.link.is_none());
        rt.update(|s, tx| {
            browse(s, tx);
            assert!(s.editor.pane.database.request(external));
        });
        rt.resolve_file_dialog(Some("/tmp/stale.db".into()))
            .unwrap();
        rt.frame(0.02);
        let db = &rt.state.editor.pane.database;
        assert_eq!(db.path.text, "/tmp/local.db");
        assert!(db.link.is_none());
    }
}
