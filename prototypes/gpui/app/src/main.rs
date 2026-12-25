mod bench;
mod conn;
mod core;
mod plugins;
mod sample;

use std::{env, path::PathBuf};

use anyhow::{Result, bail};
use saturn_sdk::{
    CHAT, LAYOUT, Parts, SIDEBAR, ShowPlugins,
    gpui::{prelude::*, *},
    gpui_component::{Root, Theme, ThemeMode},
    gpui_platform,
    gpui_plug::{Plugins, SlotView},
    store::Store,
};
use serde_json::json;

use crate::{
    core::CORE,
    plugins::{Close, List},
};

const KEY: &str = if cfg!(target_os = "macos") { "cmd-," } else { "ctrl-," };
const KEY_NAME: &str = if cfg!(target_os = "macos") { "⌘," } else { "Ctrl+," };

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x16161a))
    }
}

struct Saturn {
    store: Entity<Store>,
    plugins: Entity<Plugins>,
    parts: Parts,
    layout: Entity<SlotView<Parts>>,
    list: Option<Entity<List>>,
    /// What had the keyboard before the list was opened.
    before: Option<FocusHandle>,
}

impl Saturn {
    fn new(store: Entity<Store>, measure: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let plugins = cx.new(|cx| Plugins::new(dir(), &CORE, cx));
        let sidebar = SlotView::new(&SIDEBAR, store.clone(), &plugins, window, cx);
        let chat = SlotView::new(&CHAT, store.clone(), &plugins, window, cx);
        let parts = Parts {
            store: store.clone(),
            sidebar,
            chat,
        };
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let layout = SlotView::new(&LAYOUT, parts.clone(), &plugins, window, cx);
        cx.observe_in(&plugins, window, move |_, _, window, cx| {
            cx.notify();
            if measure {
                let window = window.window_handle();
                cx.spawn(async move |_, cx| {
                    bench::frame(window, cx).await?;
                    bench::frame(window, cx).await?;
                    bench::report("replaced", json!({}));
                    anyhow::Ok(())
                })
                .detach();
            }
        })
        .detach();
        Self {
            store,
            plugins,
            parts,
            layout,
            list: None,
            before: None,
        }
    }

    fn toggle_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.list.take().is_some() {
            if let Some(f) = self.before.take() {
                window.focus(&f, cx);
            }
            return;
        }
        self.before = window.focused(cx);
        let list = cx.new(|cx| List::new(self.plugins.clone(), cx));
        window.focus(&list.focus_handle(cx), cx);
        cx.subscribe_in(&list, window, |this, _, _: &Close, window, cx| {
            if this.list.is_some() {
                this.toggle_list(window, cx);
            }
        })
        .detach();
        self.list = Some(list);
    }
}

impl Render for Saturn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let offer = self.plugins.read(cx).offer().map(|o| plugins::offer(o, &self.plugins));
        // The sidebar has the button for the list. Without it the app keeps one of its own.
        let bare = self.parts.sidebar.read(cx).view().is_none();
        let errors: Vec<_> = self.plugins.read(cx).errors().map(|(name, why)| format!("{name}: {why}")).collect();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x16161a))
            .text_color(rgb(0xe6e6ea))
            .child(div().flex_1().min_h_0().child(self.layout.clone()))
            .when(bare, |d| {
                d.child(
                    div()
                        .id("plugins-bar")
                        .role(Role::Button)
                        .aria_label("Plugins")
                        .px_4()
                        .py_1()
                        .border_t_1()
                        .border_color(rgb(0x2a2a32))
                        .text_size(px(12.))
                        .text_color(rgb(0x8b8b96))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_list(window, cx)))
                        .child(format!("Plugins  {KEY_NAME}")),
                )
            })
            .children(offer)
            .children(self.store.read(cx).problem.clone().map(|p| {
                div()
                    .id("problem")
                    .role(Role::Button)
                    .aria_label(format!("{p} Press to dismiss."))
                    .px_4()
                    .py_2()
                    .text_size(px(13.))
                    .bg(rgb(0x5a2020))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.dismiss(cx))))
                    .child(p)
            }))
            .children(
                errors
                    .into_iter()
                    .map(|e| div().px_4().py_2().text_size(px(13.)).bg(rgb(0x5a2020)).child(e)),
            )
            .children(self.list.clone())
    }
}

fn options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1440.), px(900.)), cx))),
        ..Default::default()
    }
}

/// `--sample [transcript]` shows made-up chats instead of the ones saturnd has.
fn store(cx: &mut App) -> Result<Entity<Store>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => conn::store(cx),
        [flag] if flag == "--sample" => sample::store(None, cx),
        [flag, path] if flag == "--sample" => sample::store(Some(path.as_ref()), cx),
        _ => bail!("usage: saturn-gpui [--sample [transcript.jsonl]]"),
    }
}

fn dir() -> PathBuf {
    env::var_os("SATURN_GPUI_PLUGINS").map_or_else(
        || PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config/saturn-gpui/plugins"),
        PathBuf::from,
    )
}

fn main() {
    let blank = env::var("SATURN_GPUI_MODE").is_ok_and(|m| m == "blank");
    let measure = env::var_os("SATURN_GPUI_BENCH").is_some();
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).run(move |cx| {
        if blank {
            let opening = cx.open_window(options(cx), |_, cx| cx.new(|_| Blank));
            cx.spawn(async move |cx| bench::run(opening.await?.into(), None, cx).await)
                .detach_and_log_err(cx);
            return;
        }
        saturn_sdk::gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        cx.bind_keys([KeyBinding::new(KEY, ShowPlugins, None)]);
        let store = store(cx).unwrap_or_else(|e| {
            eprintln!("{e:#}");
            std::process::exit(1)
        });
        let s = store.clone();
        let opening = cx.open_window(options(cx), move |window, cx| {
            let saturn = cx.new(|cx| Saturn::new(s, measure, window, cx));
            let (this, handle) = (saturn.downgrade(), window.window_handle());
            // An action on the app is heard whatever has the keyboard.
            cx.on_action(move |_: &ShowPlugins, cx| {
                let this = this.clone();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| this.update(cx, |s, cx| s.toggle_list(window, cx)));
                });
            });
            cx.new(|cx| Root::new(saturn, window, cx))
        });
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.spawn(async move |cx| {
            let window = opening.await?.into();
            if measure {
                bench::run(window, Some(store), cx).await?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    });
}
