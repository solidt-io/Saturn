# Plugins, themes and keys

This page describes the classic desktop. For the native desktop, see [Rune UI plugins and themes](rune-plugins.md). Settings → Plugins in Rune UI lists both kinds of package and indicates which client runs each one.

## Plugins

A plugin is a folder in `~/.config/saturn/plugins/<id>/` with a `plugin.toml` and a `style.css`, a `main.js` or both. The id is the folder name: lowercase letters, digits, `-` and `_`. **Settings › Plugins** lists them, makes new ones from a template and reloads them after you edit the files.

```toml
# plugin.toml
name = "Zen"
description = "Hides the sidebar"
version = "0.1.0"
kind = "plugin"   # or "theme"
```

**Themes** are plugins with `kind = "theme"` and only a `style.css`. One theme is active at a time, picked under Settings › General or Settings › Plugins. Nord and Paper are built in. A folder with the same id replaces the built-in one. A theme sets Saturn's colour tokens, the dark ones on `:root` and the light ones on `:root[data-theme="light"]`. `packages/desktop/src/styles.css` lists every token. The terminal reads `--term` for its background and `--term-foreground`, `--term-cursor`, `--term-selection-background` and `--term-<colour>` (`black`, `red` … `bright-white`) for the rest.

**Plugins** with a `main.js` run inside the app. Their code gets the same access as Saturn itself, so each one is turned on separately and asks first. Their `style.css`, if any, loads after the theme. `config.toml` keeps the choice:

```toml
[plugins]
theme = "nord"
enabled = ["zen"]   # in load order; later plugins win
```

`main.js` is an ES module whose default export gets the API:

```js
export default function activate(saturn) {
  saturn.layout({ sidebar: "right", tabs: "top" });
  saturn.slot("statusbar", (el) => saturn.effect(() => (el.textContent = `${saturn.state.projects.length} projects`)));
  saturn.view({ id: "notes", title: "Notes", icon: "wiki", mount: (el) => (el.innerHTML = "<h1>Notes</h1>") });
  saturn.pane({
    id: "scratch",
    title: "Scratchpad",
    mount(el, sessionId) {
      const field = document.createElement("textarea");
      field.placeholder = "Notes for " + sessionId;
      el.append(field);
    }
  });
  saturn.command({ id: "hi", title: "Say hi", run: () => saturn.toast("hi") });
}
```

| Call | Does |
| --- | --- |
| `css(text)` | Adds a stylesheet. |
| `layout({ sidebar, inspector, tabs })` | Moves or hides parts of the window: `sidebar` is `left`, `right` or `hidden`, `inspector` `right` or `left`, `tabs` `bottom` or `top`. |
| `slot(name, mount)` | Mounts an element in `sidebar.top`, `sidebar.bottom`, `titlebar` or `statusbar`. |
| `view({ id, title, icon, mount })` | Adds a page with a link in the sidebar. `icon` is one of Saturn's icon names. |
| `pane({ id, title, mount })` | Adds a panel to Session actions and the command palette. Each open session gets its own `mount(element, sessionId)`. |
| `command({ id, title, run })` | Adds a command to the palette. |
| `effect(fn)` | Runs `fn` again whenever the parts of `state` it read change. |
| `on(event, fn)` | Listens to a saturnd event, for example `session.changed` or `wiki.pages`. |
| `call(method, params)` | Calls saturnd, the same RPC the app uses (`packages/protocol`). |
| `open({ view })` / `open({ session })` | Shows a page (`board`, `wiki`, `<plugin>/<view>` …) or a session. |
| `toast(text, kind)` | Shows a message. |
| `state`, `id` | The app's live state, read-only, and the plugin's id. |

Open **Scratchpad** from Session actions or the command palette. Panes keep their DOM while you switch between open sessions. Closing the pane or its session tab, disabling the plugin or reloading it runs any cleanup returned by `mount`. Session layouts remember pane positions. Plugins handle persistence of their own content.

Each registration returns a function that undoes it. Everything a plugin registered is also undone when it is turned off or reloaded, and so is a function `activate` returns. A `mount` may return a cleanup function too. Errors show next to the plugin in Settings.

## Keys

**Ctrl+Shift+/** shows every shortcut, including your own, with a filter. The app shortcuts use Ctrl+Shift or Alt, so plain Ctrl+letter still reaches the terminal (Ctrl+C, Ctrl+R, Ctrl+W in a shell or in nvim).

| Keys | Action |
| --- | --- |
| Ctrl+Shift+P | Palette: sessions, commands, tests, actions |
| Ctrl+Shift+N | New agent session |
| Ctrl+Shift+/ | Keyboard shortcuts |
| Ctrl+, | Settings |
| Ctrl+` | New shell in the current project |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab in the current session, or switch sessions when only one tab is visible |
| Alt+1…9 | Jump to tab |
| Ctrl+Shift+W | Close tab (the session keeps running) |
| Ctrl+Shift+M | Switch a session between chat and terminal |
| Ctrl+Shift+T | Run the first test of the current session |
| Ctrl+Shift+S | Search threads and archives |
| Ctrl+Shift+E | Settle the current session |
| Ctrl+Alt+S | Snapshots: capture a window for the session |
| Ctrl+Shift+O | Browser: open or close |
| Ctrl+Alt+D | Emulator: open or close |
| Ctrl+Shift+B | Tasks |
| Ctrl+Shift+G | Code review and assigned issues |
| Ctrl+Shift+D | Docker Compose for the current checkout |
| Ctrl+Alt+U | Usage |
| Ctrl+Shift+C / Ctrl+Shift+V | Copy / paste in the terminal |
| Ctrl+Enter | Start, in the composer |
| Esc | Close a dialog or return to the current session |
| F12 | Developer tools |

**Settings** (Ctrl+,) lets you change or clear any of them and add your own: a key that runs a repo command or a test in the active checkout, a shell command, an agent prompt, or opens a page. A key needs Ctrl, Alt or Super (or is an F-key), so it never swallows normal typing, and a key that is already taken is refused. Everything is saved in `~/.config/saturn/keys.toml`, which you can edit by hand:

```toml
[bindings]
"view.wiki" = "Ctrl+Shift+K"
"tab.close" = ""                    # unbind

[[custom]]
keys = "Ctrl+Alt+G"
label = "Pull"
action = "shell"                     # command, test, shell, prompt or view
value = "git pull --rebase"
```

