//! Compile a trusted local `ui.rn` to an owned layout. The VM runs only when
//! the script changes. The renderer keeps its own state for each named slot.

mod components;
pub(crate) use components::validate_fallbacks;
pub use components::{Component, Widget, Surface, SURFACES, compile_package, view_surface};

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use anyhow::{Context as _, Result, bail, ensure};
use rune::{
    Context, Diagnostics, Module, Source, Sources, Vm,
    runtime::{VmResult, budget},
    termcolor::Buffer,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub root: Node,
    pub components: BTreeMap<String,Component>,
    pub fallbacks: Vec<String>,
    pub nav: Vec<Control>,
    pub tools: Vec<Control>,
    pub bindings: BTreeMap<String, String>,
    pub colors: BTreeMap<String, u32>,
    pub labels: BTreeMap<String, String>,
    pub sizes: BTreeMap<String, u32>,
}

/// (icon name, display label, command). The host resolves the bundled vector paths.
pub type Control = (String, String, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Widget(Widget),
    Row(Vec<Node>),
    Column(Vec<Node>),
    Width(u32, Box<Node>),
    Slot(Slot),
    Button {
        label: String,
        action: Action,
    },
    Text(String),
    Icon(String),
    Value(Field),
    StatusItem {
        icon: String,
        field: Field,
        min_width: u32,
    },
    Spacer,
}

impl Node {
    fn any(&self, matches: &impl Fn(&Node) -> bool) -> bool {
        matches(self)
            || match self {
                Self::Row(children) | Self::Column(children) => {
                    children.iter().any(|n| n.any(matches))
                }
                Self::Width(_, child) => child.any(matches),
                Self::Widget(w)=>w.children().iter().any(|n|n.any(matches)),
                _ => false,
            }
    }

    pub fn has_slot(&self, target: Slot) -> bool {
        self.any(&|node| matches!(node, Self::Slot(slot) if *slot == target))
    }

    pub fn has_action(&self, target: Action) -> bool {
        self.any(&|node| matches!(node, Self::Button { action, .. } if *action == target))
    }
}

/// Window-owned values. The VM only sees field names during layout
/// compilation, never a borrowed session, command, credential or token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Project,
    Thread,
    Branch,
    Agent,
    Model,
    Access,
    View,
    Status,
    Machine,
    Connection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Sidebar,
    Chat,
    Titlebar,
    Tabs,
    Editor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Plugins,
    Composer,
    FocusInput,
    ScrollToEnd,
    ToggleSidebar,
    Reload,
    Workspace(String),
    PackageEditor { command:String, origin: crate::editor::Origin },
}

// Keep the Rust tree opaque to Rune. Each constructor takes ownership of its
// children so a script cannot create cycles or mutate a validated subtree.
#[derive(rune::Any)]
#[rune(item = ::ui)]
struct Element {
    node: Node,
    depth: usize,
    slots: Vec<Slot>,
}

#[derive(Default)]
struct Builder {
    editor:Option<crate::editor::Origin>,
    identities:std::collections::BTreeSet<String>,
    components:BTreeMap<String,Component>,
    fallbacks:Vec<String>,
    nodes:usize,
    nav: Vec<Control>,
    tools: Vec<Control>,
    bindings: BTreeMap<String, String>,
    colors: BTreeMap<String, u32>,
    labels: BTreeMap<String, String>,
    sizes: BTreeMap<String, u32>,
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.contains(char::is_control)
}

fn command(name: &str) -> Result<&str> {
    if crate::editor::action_id(name).is_some() || crate::commands::focus_key(name).is_some() {
        return Ok(name);
    }
    if name.starts_with("user.")
        && name.len() > 5
        && name.len() <= 96
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Ok(name);
    }
    crate::commands::find(name)
        .map(|_| name)
        .with_context(|| format!("Unknown action {name:?}"))
}

fn control(list: &mut Vec<Control>, icon: &str, label: &str, action: &str) -> Result<()> {
    ensure!(
        valid_text(icon, 64) && valid_text(label, 128),
        "Invalid control icon or label"
    );
    let action = command(action)?;
    ensure!(
        !list.iter().any(|c| c.2 == action),
        "Duplicate control {action:?}"
    );
    list.push((icon.into(), label.into(), action.into()));
    Ok(())
}

impl Builder {
    fn element(&mut self, node: Node, depth: usize, slots: Vec<Slot>) -> Result<Element> {
        self.nodes += 1;
        ensure!(self.nodes <= 256, "ui.rn exceeds 256 nodes");
        ensure!(depth <= 16, "ui.rn exceeds 16 levels of nesting");
        Ok(Element { node, depth, slots })
    }

    fn group(&mut self, children: Vec<Element>, make: fn(Vec<Node>) -> Node) -> Result<Element> {
        ensure!(
            !children.is_empty(),
            "A row or column needs at least one child"
        );
        let mut depth = 1;
        let mut nodes = Vec::with_capacity(children.len());
        let mut slots = Vec::new();
        for child in children {
            for slot in child.slots {
                ensure!(!slots.contains(&slot), "Duplicate {slot:?} slot");
                slots.push(slot);
            }
            depth = depth.max(child.depth + 1);
            nodes.push(child.node);
        }
        self.element(make(nodes), depth, slots)
    }

    fn row(&mut self, children: Vec<Element>) -> Result<Element> {
        self.group(children, Node::Row)
    }

    fn column(&mut self, children: Vec<Element>) -> Result<Element> {
        self.group(children, Node::Column)
    }

    fn width(&mut self, width: i64, child: Element) -> Result<Element> {
        ensure!((1..=4096).contains(&width), "Width must be 1–4096 px");
        self.element(
            Node::Width(width as u32, Box::new(child.node)),
            child.depth + 1,
            child.slots,
        )
    }

    fn slot(&mut self, name: &str) -> Result<Element> {
        let slot = match name {
            "sidebar" => Slot::Sidebar,
            "chat" => Slot::Chat,
            "editor" => Slot::Editor,
            "titlebar" => Slot::Titlebar,
            "tabs" => Slot::Tabs,
            _ => bail!("Unknown slot {name:?}"),
        };
        self.element(Node::Slot(slot), 1, vec![slot])
    }

    fn bind(&mut self, keys: &str, action: &str) -> Result<()> {
        ensure!(
            valid_text(keys, 64) && self.bindings.len() < 128,
            "Invalid UI shortcut"
        );
        let action = command(action)?;
        ensure!(
            self.bindings
                .insert(keys.to_ascii_lowercase(), action.into())
                .is_none(),
            "Duplicate shortcut {keys}"
        );
        Ok(())
    }

    fn nav(&mut self, icon: &str, label: &str, action: &str) -> Result<()> {
        control(&mut self.nav, icon, label, action)
    }

    fn tool(&mut self, icon: &str, label: &str, action: &str) -> Result<()> {
        control(&mut self.tools, icon, label, action)
    }

    fn button(&mut self, label: &str, action: &str) -> Result<Element> {
        ensure!(valid_text(label, 128), "Invalid button label");
        let action = match action {
            "plugins" => Action::Plugins,
            "composer" => Action::Composer,
            "focus_input" => Action::FocusInput,
            "scroll_to_end" => Action::ScrollToEnd,
            "toggle_sidebar" => Action::ToggleSidebar,
            "reload" => Action::Reload,
            _ => {
                let name=command(action)?;
                if let Some(origin)=&self.editor && let Some(id)=crate::editor::action_id(name) {
                    Action::PackageEditor{ command:id.into(),origin:origin.clone() }
                } else {
                    Action::Workspace(name.into())
                }
            }
        };
        self.element(
            Node::Button {
                label: label.into(),
                action,
            },
            1,
            vec![],
        )
    }

    fn text(&mut self, text: &str) -> Result<Element> {
        ensure!(valid_text(text, 1024), "Invalid UI text");
        self.element(Node::Text(text.into()), 1, vec![])
    }

    fn icon(&mut self, name: &str) -> Result<Element> {
        ensure!(valid_text(name, 64), "Invalid icon name");
        self.element(Node::Icon(name.into()), 1, vec![])
    }

    fn field(field: &str) -> Result<Field> {
        Ok(match field {
            "project" => Field::Project,
            "thread" => Field::Thread,
            "branch" => Field::Branch,
            "agent" => Field::Agent,
            "model" => Field::Model,
            "access" => Field::Access,
            "view" => Field::View,
            "status" => Field::Status,
            "machine" => Field::Machine,
            "connection" => Field::Connection,
            _ => bail!("Unknown workspace value {field:?}"),
        })
    }

    fn value(&mut self, field: &str) -> Result<Element> {
        self.element(Node::Value(Self::field(field)?), 1, vec![])
    }

    fn status_item(&mut self, icon: &str, field: &str, min_width: i64) -> Result<Element> {
        ensure!(icon.is_empty() || valid_text(icon, 64), "Invalid icon name");
        ensure!(
            (0..=8192).contains(&min_width),
            "Minimum window width must be 0–8192 px"
        );
        self.element(
            Node::StatusItem {
                icon: icon.to_owned(),
                field: Self::field(field)?,
                min_width: min_width as u32,
            },
            1,
            vec![],
        )
    }

    fn spacer(&mut self) -> Result<Element> {
        self.element(Node::Spacer, 1, vec![])
    }

    fn check_key(&self, key: &str) -> Result<()> {
        ensure!(
            self.colors.len() + self.labels.len() + self.sizes.len() < 256,
            "Too many UI overrides"
        );
        ensure!(
            !key.is_empty()
                && key.len() <= 96
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "Invalid UI key"
        );
        Ok(())
    }

    fn color(&mut self, key: &str, rgb: i64) -> Result<()> {
        self.check_key(key)?;
        ensure!((0..=0xffffff).contains(&rgb), "Invalid RGB color for {key}");
        ensure!(
            self.colors.insert(key.into(), rgb as u32).is_none(),
            "Duplicate color {key}"
        );
        Ok(())
    }

    fn size(&mut self, key: &str, px: i64) -> Result<()> {
        self.check_key(key)?;
        ensure!((0..=4096).contains(&px), "Invalid size for {key}");
        ensure!(
            self.sizes.insert(key.into(), px as u32).is_none(),
            "Duplicate size {key}"
        );
        Ok(())
    }

    fn label(&mut self, key: &str, value: &str) -> Result<()> {
        self.check_key(key)?;
        ensure!(valid_text(value, 1024), "Invalid label for {key}");
        ensure!(
            self.labels.insert(key.into(), value.into()).is_none(),
            "Duplicate label {key}"
        );
        Ok(())
    }
}

fn context(builder: &Arc<Mutex<Builder>>) -> Result<Context> {
    let mut context = Context::with_config(false)?;
    let mut ui = Module::with_crate("ui")?;
    ui.ty::<Element>()?;
    // Return validation errors through the VM so diagnostics point to the
    // offending call in ui.rn, even when the script discards its result.
    macro_rules! bind {
        ($name:ident($($arg:ident: $ty:ty),*)) => {{
            let builder = builder.clone();
            ui.function(stringify!($name), move |$($arg: $ty),*| {
                match builder.lock().unwrap().$name($($arg),*) {
                    Ok(value) => VmResult::Ok(value),
                    Err(error) => VmResult::panic(error),
                }
            }).build()?;
        }};
    }
    bind!(row(children: Vec<Element>));
    bind!(column(children: Vec<Element>));
    bind!(width(px: i64, child: Element));
    bind!(slot(name: &str));
    bind!(button(label: &str, action: &str));
    bind!(bind(keys: &str, action: &str));
    bind!(nav(icon: &str, label: &str, action: &str));
    bind!(tool(icon: &str, label: &str, action: &str));
    bind!(text(text: &str));
    bind!(icon(name: &str));
    bind!(value(field: &str));
    bind!(status_item(icon: &str, field: &str, min_width: i64));
    bind!(spacer());
    bind!(native());
    bind!(style(name:&str,child:Element));
    bind!(markdown(key:&str));
    bind!(provide(id:&str,child:Element));
    bind!(disable(id:&str));
    bind!(optional(name:&str,fallback:Element));
    bind!(named(id:&str,name:&str,child:Element));
    bind!(input(id:&str,placeholder:&str));
    bind!(read(key:&str));
    bind!(when(key:&str,child:Element));
    bind!(selected(action:&str,child:Element));
    bind!(menu(id:&str,title:&str,items:Element));
    bind!(list(id:&str,selector:&str,item:Element));
    bind!(stack(id:&str,children:Vec<Element>));
    bind!(tabs(id:&str,titles:Vec<String>,children:Vec<Element>));
    bind!(panel(id:&str,name:&str,icon:&str,query:&str,body:Element));
    bind!(submit(label:&str,cmd:&str,args:crate::actions::Data));
    bind!(color(key: &str, rgb: i64));
    bind!(size(key: &str, px: i64));
    bind!(label(key: &str, text: &str));
    context.install(ui)?;
    Ok(context)
}

/// Run `pub fn layout()` once. The caller validates renderer-specific theme
/// keys and installs the complete result only after all checks succeed.
pub fn compile(code: &str) -> Result<Layout> {
    compile_with(code,&mut crate::Modules::default())
}

pub fn compile_with(code:&str, modules:&mut crate::Modules)->Result<Layout>{
    let layout = evaluate(code,modules)?;
    components::validate(&layout,false)?;
    ensure!(
        [Slot::Sidebar, Slot::Chat, Slot::Editor]
            .iter()
            .any(|slot| layout.root.has_slot(*slot)),
        "ui.rn must contain a sidebar, chat or editor slot"
    );
    Ok(layout)
}

/// A v1 UI extension can draw a single bar. It cannot replace workspace
/// slots, register global shortcuts, change theme values or start agent work.
pub fn compile_bar(code: &str) -> Result<Node> {
    let layout = evaluate(code,&mut crate::Modules::default())?;
    ensure!(
        layout.components.is_empty() && layout.fallbacks.is_empty() && layout.bindings.is_empty()
            && layout.nav.is_empty()
            && layout.tools.is_empty()
            && layout.colors.is_empty()
            && layout.labels.is_empty()
            && layout.sizes.is_empty(),
        "A bar cannot override workspace settings"
    );
    let Node::Row(children) = &layout.root else {
        bail!("A bar must return one ui::row")
    };
    ensure!(children.len() <= 16, "A bar supports at most 16 items");
    for child in children {
        let allowed = match child {
            Node::Text(value) => value.chars().count() <= 96,
            Node::Value(_) | Node::Icon(_) | Node::StatusItem { .. } | Node::Spacer => true,
            Node::Button { label, action } if label.chars().count() <= 48 => match action {
                Action::Plugins
                | Action::FocusInput
                | Action::ScrollToEnd
                | Action::ToggleSidebar => true,
                Action::Workspace(name) => matches!(
                    name.as_str(),
                    "settings"
                        | "settings:layout"
                        | "search"
                        | "focus_editor"
                        | "focus_chat"
                        | "usage"
                        | "machines"
                        | "tabs"
                        | "zoom"
                ),
                _ => false,
            },
            _ => false,
        };
        ensure!(
            allowed,
            "Unsupported bar item or action. Use short text, icons, values, spacers and local navigation buttons."
        );
    }
    Ok(layout.root)
}

fn evaluate(code: &str,modules:&mut crate::Modules) -> Result<Layout> {
    evaluate_owned(code,modules,None)
}

fn evaluate_owned(code:&str,modules:&mut crate::Modules,editor:Option<crate::editor::Origin>)->Result<Layout>{
    ensure!(code.len() <= 65536, "ui.rn exceeds 64 KiB");
    let builder = Arc::new(Mutex::new(Builder{editor,..Builder::default()}));
    let context = context(&builder)?;
    let mut sources = Sources::new();
    sources.insert(Source::with_path("ui.rn", code, "ui.rn")?)?;
    let mut diagnostics = Diagnostics::new();
    let unit = rune::prepare(&mut sources)
        .with_context(&context)
        .with_source_loader(modules)
        .with_diagnostics(&mut diagnostics)
        .build();
    let mut out = Buffer::no_color();
    let detail = |out: &Buffer| {
        String::from_utf8_lossy(out.as_slice())
            .trim()
            .chars()
            .take(4096)
            .collect::<String>()
    };
    if diagnostics.has_error() {
        diagnostics.emit(&mut out, &sources)?;
        bail!("{}", detail(&out));
    }
    let mut vm = Vm::new(Arc::new(context.runtime()?), Arc::new(unit?));
    let value = budget::with(
        50_000,
        rune::alloc::limit::with(1 << 20, || vm.call(["layout"], ())),
    )
    .call();
    let value = match value {
        Ok(value) => value,
        Err(error) => {
            error.emit(&mut out, &sources)?;
            bail!("ui.rn layout(): {}", detail(&out));
        }
    };
    let root =
        rune::from_value::<Element>(value).context("ui.rn: layout() must return a UI element")?;
    let mut overrides = std::mem::take(&mut *builder.lock().unwrap());
    for (name,component) in &mut overrides.components {
        let registration=if component.content.is_some(){"provide"}else{"disable"};
        component.source=modules.location("ui.rn",code,&format!("ui::{registration}(\"{name}\""))
            .or_else(||modules.location("ui.rn",code,&format!("\"{name}\"")))
            .unwrap_or_else(||"ui.rn".to_owned());
    }
    Ok(Layout {
        root: root.node,
        components:overrides.components,
        fallbacks:overrides.fallbacks,
        nav: overrides.nav,
        tools: overrides.tools,
        bindings: overrides.bindings,
        colors: overrides.colors,
        labels: overrides.labels,
        sizes: overrides.sizes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_bars_do_not_inherit_the_full_layout_api() -> Result<()> {
        let valid = r#"pub fn layout() {
            ui::row([ui::value("agent"), ui::spacer(), ui::button("Plugins", "plugins")])
        }"#;
        assert!(matches!(compile_bar(valid)?, Node::Row(_)));
        assert!(compile(valid).is_err());
        for body in [
            r#"ui::row([ui::slot("chat")])"#,
            r#"ui::row([ui::button("Run", "user.run")])"#,
            r#"ui::row([ui::button("Close", "settle")])"#,
            r#"ui::bind("mod+b", "settings"); ui::row([ui::text("Status")])"#,
            r#"ui::color("ink", 0); ui::row([ui::text("Status")])"#,
            r#"ui::column([ui::text("Status")])"#,
            r#"ui::row([ui::status_item("laptop", "machine", -1)])"#,
            r#"ui::row([ui::status_item("laptop", "unknown", 0)])"#,
        ] {
            let code = format!("pub fn layout() {{ {body} }}");
            assert!(compile_bar(&code).is_err(), "{body}");
        }
        Ok(())
    }

    fn layout(body: &str) -> Result<Layout> {
        compile(&format!("pub fn layout() {{\n{body}\n}}"))
    }

    #[test]
    fn planned_layout_returns_an_owned_tree() -> Result<()> {
        let view = layout(
            r#"
            ui::row([
                ui::slot("chat"),
                ui::width(300, ui::column([
                    ui::button("New session", "composer"),
                    ui::slot("sidebar"),
                ])),
            ])
        "#,
        )?;
        assert_eq!(
            view.root,
            Node::Row(vec![
                Node::Slot(Slot::Chat),
                Node::Width(
                    300,
                    Box::new(Node::Column(vec![
                        Node::Button {
                            label: "New session".into(),
                            action: Action::Composer
                        },
                        Node::Slot(Slot::Sidebar),
                    ]))
                ),
            ])
        );
        Ok(())
    }

    #[test]
    fn theme_and_slot_changes_do_not_leak_between_compiles() -> Result<()> {
        let view = layout(
            r#"
            let key = "chat.header";
            ui::color(key, 0x123456);
            ui::label(key, "Saturn 🪐");
            ui::size(key, 0);
            ui::column([ui::text("One"), ui::spacer(), ui::slot("chat")])
        "#,
        )?;
        assert_eq!(view.colors["chat.header"], 0x123456);
        assert_eq!(view.labels["chat.header"], "Saturn 🪐");
        assert_eq!(view.sizes["chat.header"], 0);
        assert_eq!(
            view.root,
            Node::Column(vec![
                Node::Text("One".into()),
                Node::Spacer,
                Node::Slot(Slot::Chat)
            ])
        );
        let next = layout(r#"ui::slot("sidebar")"#)?;
        assert_eq!(next.root, Node::Slot(Slot::Sidebar));
        assert!(next.colors.is_empty() && next.sizes.is_empty() && next.labels.is_empty());
        Ok(())
    }

    #[test]
    fn editor_actions_accept_only_a_namespaced_id() -> Result<()> {
        let view = layout(
            r#"ui::tool("code", "Toggle", "editor.command.my.toggle");
            ui::bind("Alt+Shift+R", "editor.command.my.toggle");
            ui::row([ui::slot("editor"), ui::button("Toggle", "editor.command.my.toggle")])"#,
        )?;
        assert_eq!(view.bindings["alt+shift+r"], "editor.command.my.toggle");
        assert!(view.root.has_action(Action::Workspace("editor.command.my.toggle".into())));
        for id in ["", "not a command", "file:///tmp", "slash/path", &"a".repeat(97)] {
            assert!(layout(&format!(
                r#"ui::bind("Alt+Shift+R", "editor.command.{id}"); ui::slot("editor")"#
            )).is_err());
        }
        Ok(())
    }

    #[test]
    fn buttons_and_mappings_reference_validated_command_names() -> Result<()> {
        let view = layout(
            r#"ui::bind("Alt+Shift+R", "user.retry");
            ui::nav("tasks", "Run", "user.retry");
            ui::row([ui::slot("chat"), ui::button("Retry", "user.retry")])"#,
        )?;
        assert_eq!(view.bindings["alt+shift+r"], "user.retry");
        assert!(view.root.has_action(Action::Workspace("user.retry".into())));
        assert!(
            layout(r#"ui::bind("mod+p", "search");ui::bind("Mod+P", "editor");ui::slot("chat")"#)
                .is_err()
        );
        assert!(layout(r#"ui::bind("mod+d", "sessions.delete");ui::slot("chat")"#).is_err());
        Ok(())
    }

    #[test]
    fn rejects_bad_or_ambiguous_trees() {
        for (code, expected) in [
            ("42", "UI element"),
            ("ui::row([])", "at least one child"),
            ("ui::spacer()", "must contain"),
            (r#"ui::slot("unknown")"#, "Unknown slot"),
            (r#"ui::value("token")"#, "Unknown workspace value"),
            (
                r#"ui::row([ui::slot("chat"), ui::width(200, ui::slot("chat"))])"#,
                "Duplicate Chat",
            ),
            (r#"ui::width(-1, ui::slot("chat"))"#, "Width must"),
            (r#"ui::width(4097, ui::slot("chat"))"#, "Width must"),
            (r#"ui::button("test", "run")"#, "Unknown action"),
            (r#"ui::button("\n", "plugins")"#, "Invalid button"),
            (r#"ui::text("a\tvalue")"#, "Invalid UI text"),
        ] {
            let err = layout(code).unwrap_err().to_string();
            assert!(
                err.contains(expected) && err.contains("ui.rn"),
                "{code}: {err}"
            );
        }
    }

    #[test]
    fn rejects_bad_overrides_and_discarded_nodes_at_their_source() {
        for (code, expected) in [
            (r#"ui::color("a", 0x1000000);"#, "Invalid RGB"),
            (r#"ui::color("a", -1);"#, "Invalid RGB"),
            (r#"ui::size("b", 4097);"#, "Invalid size"),
            (
                r#"ui::label("a", "x"); ui::label("a", "z");"#,
                "Duplicate label",
            ),
            (
                r#"ui::color("b", 0); ui::color("b", 1);"#,
                "Duplicate color",
            ),
            (r#"ui::size("c", 1); ui::size("c", 2);"#, "Duplicate size"),
            (r#"ui::label("a\nb", "value");"#, "Invalid UI key"),
            (r#"ui::label("a", "line\nbreak");"#, "Invalid label"),
            (r#"ui::slot("oops");"#, "Unknown slot"),
        ] {
            let err = layout(&format!(r#"{code} ui::slot("chat")"#))
                .unwrap_err()
                .to_string();
            assert!(
                err.contains(expected) && err.contains("ui.rn:2:"),
                "{code}: {err}"
            );
        }
    }

    #[test]
    fn limits_input_execution_and_construction() {
        assert!(
            compile(&" ".repeat(65537))
                .unwrap_err()
                .to_string()
                .contains("64 KiB")
        );
        for (code, expected) in [
            ("loop {}", "limited"),
            (
                r#"for _ in 0..256 { ui::spacer(); } ui::slot("chat")"#,
                "256 nodes",
            ),
            (
                r#"let x = ui::slot("chat"); for _ in 0..16 { x = ui::width(1, x); } x"#,
                "16 levels",
            ),
        ] {
            let err = layout(code).unwrap_err().to_string();
            assert!(err.contains(expected), "{code}: {err}");
        }
        let huge = "x".repeat(1025);
        let err = layout(&format!(r#"ui::text("{huge}"); ui::slot("chat")"#)).unwrap_err();
        assert!(err.to_string().contains("Invalid UI text"));
    }

    #[test]
    fn accepts_the_maximum_depth_and_rejects_even_discarded_deeper_literals() -> Result<()> {
        let nested = |n| {
            format!(
                r#"{}ui::slot("sidebar"){}"#,
                "ui::width(16, ".repeat(n),
                ")".repeat(n)
            )
        };
        layout(&nested(15))?;
        let err = layout(&format!(r#"{}; ui::slot("chat")"#, nested(16))).unwrap_err();
        assert!(err.to_string().contains("16 levels"), "{err}");
        Ok(())
    }

    #[test]
    fn actions_are_stable_across_reordered_slots() -> Result<()> {
        let actions = [
            ("plugins", Action::Plugins),
            (
                "settings:layout",
                Action::Workspace("settings:layout".into()),
            ),
            ("composer", Action::Composer),
            ("focus_input", Action::FocusInput),
            ("scroll_to_end", Action::ScrollToEnd),
            ("toggle_sidebar", Action::ToggleSidebar),
            ("reload", Action::Reload),
        ];
        let buttons = actions
            .iter()
            .map(|(name, _)| format!(r#"ui::button("{name}", "{name}")"#))
            .collect::<Vec<_>>()
            .join(",");
        let expected = actions.map(|(label, action)| Node::Button {
            label: label.to_string(),
            action,
        });
        for (first, last) in [("sidebar", "chat"), ("chat", "sidebar")] {
            let code = format!(r#"ui::row([ui::slot("{first}"),{buttons},ui::slot("{last}")])"#);
            let Node::Row(nodes) = layout(&code)?.root else {
                panic!("expected row")
            };
            assert_eq!(nodes[1..1 + expected.len()], expected);
        }
        Ok(())
    }

    #[test]
    fn syntax_errors_and_script_panics_include_source_locations() {
        for code in ["let = ;", r#"panic!("invalid state")"#] {
            let err = layout(code).unwrap_err().to_string();
            assert!(err.contains("ui.rn:2:"), "{err}");
        }
    }
}
