# Change the running desktop

Anomaly Rune UI draws the window, text, controls and native widgets. A Rune script returns a description of the interface. Saturn evaluates it on load or reload. The renderer reads current values while drawing, so typing and streaming do not require a Rune VM call for every frame.

## Try a personal layout

In **Settings → Layout**, use the personal file or preview a draft. Try the following complete layout.

```rust
pub fn layout() {
    ui::provide("composer", ui::column([
        ui::row([
            ui::style("pill", ui::read("agent")),
            ui::spacer(),
            ui::button("Inspect", "layout.inspect"),
        ]),
        ui::native(),
    ]));
    ui::disable("inspector");
    ui::row([
        ui::column([
            ui::slot("titlebar"),
            ui::slot("tabs"),
            ui::row([ui::slot("chat"), ui::slot("editor")]),
        ]),
        ui::width(300, ui::slot("sidebar")),
    ])
}
```

The sidebar moves to the right. The composer gains an extra row and keeps its current draft. Open **Settings → Components** to see a provider, its file and line, data, actions and effective keys. Search for `composer`, an action ID or a key. **Package** takes you to the owning desktop installation.

**Preview** affects just this window. **Restore file** reads the latest selected file. **Restore default** brings back the bundled layout. The preview recovery shortcut is Ctrl+Shift+R on Linux and Cmd+Shift+R on macOS, even if a terminal has focus or the layout omits shortcuts. **Reload file** in the editor replaces the draft and keeps an undo step. Saving checks the original file first. Use `--bundled` to start without any personal layout or local desktop packages.

See the [full layout](../prototypes/rune/ui.rn), [keyboard-first profile](../examples/rune/profiles/minimal/ui.rn) and [launcher options](../prototypes/rune/README.md). Local `mod controls;` imports use `rune/controls.rn` alongside a personal `ui.rn`. Package layouts use only their own approved entry.

## Mounts and providers

A slot places a native part of the window in the personal layout. A provider changes the content wherever that component appears. Use `ui::slot(name)` at most once per slot, directly in the layout, a row or a column, optionally with a width. `ui::optional(name, fallback)` supplies a fallback element for an unavailable slot. Slots are `sidebar`, `titlebar`, `tabs`, `chat` and `editor`.

Use `ui::provide(id, node)` to replace a component, put one `ui::native()` inside that node to wrap its existing content, or use `ui::disable(id)` to hide an optional component. The trusted personal layout owns `root`. A root wrapper must keep its workspace. A personal provider takes precedence over a package. Two active packages claiming a single component fail validation. Declare the ID of an explicitly replaced package in `replaces` or disable one.

| Area | Public component IDs |
| --- | --- |
| Window | `root`, `sidebar`, `navigation`, `status`, `titlebar`, `tabs`, `splits` |
| Overlays | `palette`, `inspector`, `menu`, `notification`, `settings` |
| Workspace | `chat`, `message`, `tool`, `composer`, `terminal`, `editor`, `panel` |
| Browser | `browser`, `browser.toolbar`, `browser.status` |
| Feature pages | `view.tasks`, `view.bots`, `view.review`, `view.wiki`, `view.skills`, `view.design` |
| Dock and dialog | `view.services`, `view.workers` |

See the [catalog and validator](../crates/saturn-rune/src/ui/components.rs) and [native renderer](../prototypes/rune/src/view/components.rs). Components describe what a client can show. Hiding an approval leaves it pending. Hiding a shell does not terminate it. A native feature page still needs the corresponding daemon services.

## Widget reference

All names below use the `ui::` prefix. Give stateful controls stable, distinct IDs. Reusing an ID twice in one tree is an error.

| Call | Purpose |
| --- | --- |
| `row(children)`, `column(children)`, `width(px, child)`, `spacer()` | Arrange controls and flexible space. |
| `text(text)`, `icon(name)`, `button(label, action)` | Static content and click targets. Use [icon names](../prototypes/rune/src/icons.rs) and [public commands](../crates/saturn-rune/src/commands.rs). |
| `value(field)`, `status_item(icon, field, minimumWidth)` | Compact session details with optional responsive visibility. |
| `read(selector)`, `markdown(selector)` | Read live text or render its Markdown. |
| `named(id, label, child)`, `input(id, placeholder)` | Name a control for inspection or keep local text state. |
| `style(name, child)` | Use `heading`, `caption`, `muted`, `accent`, `mono` or `pill` for text and reads. Use `card`, `rail`, `inset`, `section` or `bar` for containers. |
| `when(selector, child)`, `selected(action, child)` | Resolve visibility or action state while drawing. |
| `menu(id, title, child)`, `tabs(id, titles, pages)`, `stack(id, children)` | Expand a menu, switch between at most 16 pages or layer up to eight children. |
| `list(id, selector, item)` | Render up to 400 rows of `sessions`, `projects`, `tests` or package `rows`. A repeated item cannot contain another stateful widget or a native mount. |
| `panel(id, title, icon, query, body)` | Return a page from a package. An empty query needs no data service. Otherwise the host runs the named read operation. |
| `submit(label, command, fields)` | Run a package command on a click with explicit `input.ID`, `row.N` or `literal.TEXT` arguments. |
| `bind`, `nav`, `tool`, `size`, `label`, `color` | Personal preferences. See [layout options and examples](../prototypes/rune/README.md#layout-api). |

Selectors include `project`, `thread`, `session`, `branch`, `machine`, `agent`, `model`, `view`, `connection`, `online`, `status`, `pending`, `usage`, `tests` and `editor.path`. Message components can read `message.role` and `message.text`. Directory rows supply `item.name`, `item.id` and, for sessions, `item.branch`. A panel sees `rows`, `empty` and zero-based columns `row.0` to `row.63`. The [browser example](../examples/rune/extensions/browser-tools) uses narrow browser state selectors.

## Share a component or page

A component-only package returns `ui::spacer()` after registering providers. A full panel can also register providers for distinct components. Packages cannot override personal preferences. Desktop components normally require `ui.replace`. A package that declares `views = ["tasks"]` with `ui.views` can register the native Tasks widget using `ui::provide("view.tasks", ui::native())`. That is how the [standard package](../packages/rune/tasks/ui.rn) works. A custom panel at the existing `tasks` destination also needs `ui.replace`. See the [replacement guide](rune-packages.md#replace-tasks-without-migrating-its-data).

Session selectors require `sessions.read`, usage requires `usage.read`, the editor path requires `editor.read`, and browser state requires `browser.open`. Packages cannot select your chat draft. Buttons are limited to permitted actions. A panel's queries and submissions target its own approved daemon commands with `commands.publish`. The host checks the active release and workspace, and ignores stale replies. The UI script receives selector names and constructs nodes. It cannot issue arbitrary RPC.

## Renderer fallbacks

For a package with `entry.ui`, set `renderers` in the manifest to constrain the UI. With no renderer list, the host attempts the entry normally. This fragment targets a different renderer and requests two simple desktop alternatives.

```toml
renderers = ["tablet"]
grants = ["ui.replace"]
fallback = { status = "native", inspector = "hidden" }
```

When desktop is absent from the list, the window uses the declared alternatives and skips both UI and editor scripts. `native` keeps a built-in component. `hidden` disables an optional component. The same ownership and replacement rules apply. Unsupported packages without a fallback fail activation. A fallback never repairs a syntax error on a supported renderer. Failed edits leave the last valid release mounted and report an error.
