# Browser and static HTML on the Rune desktop

Press **Ctrl+Shift+O** in a session, choose **Open browser** in the session menu or **Add pane**, or search for **Browser** in the command palette. The panel sits beside the active conversation or terminal. Drag its left edge to resize it. Double-click the divider to reset it. Closing the panel stops the browser process. Cookies and local storage survive a reopen.

The desktop runs in Anomaly Rune UI. [The panel](../prototypes/rune/src/browser/panel.rs) owns focus, buttons, permissions and feedback. [A Chromium worker](../prototypes/rune/src/browser/engine.rs) draws sites into a Rune pixel surface using the [DevTools Page API](https://chromedevtools.github.io/devtools-protocol/tot/Page/). It runs only for interactive pages. The [transport](../prototypes/rune/src/browser/engine/wire.rs) uses inherited pipes and a [separate user data directory](https://developer.chrome.com/blog/remote-debugging-port). Saturn opens no debugging port and injects no desktop bridge into the website.

## Open a site

Install Chromium or Google Chrome on Linux. Saturn looks for `chromium`, `chromium-browser`, `google-chrome-stable` and `google-chrome` on the executable search path. To choose another installation, set `SATURN_BROWSER_BIN` to its absolute path. Chromium must be able to start with its sandbox. The website process uses a private home and a small set of system variables. It never inherits the desktop's daemon token or its ordinary browser profile.

Use **Ctrl+L** to select the address, **Alt+Left** and **Alt+Right** for history, **Ctrl+R** to reload, **Ctrl+F** to search and **F12** or **Ctrl+Shift+I** to open developer tools. **Ctrl++**, **Ctrl+−** and **Ctrl+0** control zoom. The **More** menu also offers copying the address and sending the current HTTP(S) link to your system browser.

**Settings → Browser** controls the home page, initial zoom, search engine and link routing. The default opens loopback, private network, `.localhost` and `.local` links inside Saturn. Other destinations open in your system browser. The preference applies to Markdown links, **Ctrl+click** on a terminal URL and links in code review. Direct address entry accepts HTTP(S), a bare host, a search or `about:blank`.

| Setting in `[app]` | Default | Other choices |
| --- | --- | --- |
| `browser_links` | `"local"` | `"all"`, `"system"` |
| `browser_home` | `""` | A web address or search |
| `browser_search` | `"duckduckgo"` | `"google"`, `"kagi"`, `"startpage"` |
| `browser_zoom` | `100` | 30 through 300 percent |
| `browser_width` | `560` | At least 320 pixels when space allows |

The site icon in the footer controls camera, microphone, location and notification permissions for the active origin. They start blocked and expire on close. Availability depends on Chromium, the operating system and hardware. File uploads require a confirmation and a native file selection. Downloads are staged privately up to 512 MiB each. **Save** installs a new file under `~/Downloads`, choosing a numbered name if needed. **Discard** removes it. A popup can be opened in the current pane or dismissed.

Saturn keeps this profile under `$SATURN_HOME/data/browser-rune` or the normal Saturn data directory. One active browser holds a lease on the profile. **Clear site data** asks for confirmation, then removes browser cookies, storage and cache. Saved downloads remain. The previous GTK browser's data directory is left untouched.

## Inspect and share

**Developer tools** provides an element picker, computed CSS, a bounded console log and a list of network requests. Open the tools before reloading for load-time events. The network view omits headers, bodies and URL query strings. Inspection uses an isolated document world. No arbitrary JavaScript evaluation or remote control endpoint is exposed.

* **Pick** places the selected element's cropped image, selector, bounded markup and computed CSS into a chat draft. It omits address query strings, hashes, event handlers and form values. Check the content before sending.
* **Annotate** selects up to twelve elements. Click an element again to remove it. Choose **Draw and review** for a marked viewport, general feedback and a note for each selected element.
* **Screenshot** starts review without any selected elements. Pen, arrow, box and black-out tools support undo and redo. Blacking out permanently changes exported pixels. Turn off **Include page details** to omit HTML, CSS and address text as well.
* **Add to draft** stages a PNG and notes locally. The message stays unsent. Changing session, machine or page cancels an outstanding selection. Terminal review saves the image through the owning daemon and pastes a quoted path without pressing Enter.

These tools cover inspection and feedback in a session. They expose a subset of full Chromium DevTools. The current backend is Linux-oriented, has one active page, dismisses script dialogs, and does not migrate WebKit cookies. Do not rely on headless Chromium for desktop screen sharing, protected media, hardware permissions or the complete system-browser extension experience.

## Static HTML preview

Choose **Preview** on an HTML code fence in chat, **Preview local HTML** in the browser menu, or **Preview local HTML** in the command palette. The [preview](../prototypes/rune/src/browser/static_html.rs) uses the same inert HTML parser as Design and mobile. It uses no web process, makes no network requests and executes no scripts. It supports a restricted set of HTML elements and inline CSS. Unsupported content is omitted with a notice. The input limit is 512 KiB. **Escape** closes the preview.

## Replace or customize the browser

The optional [Browser package](../packages/rune/browser/plugin.toml) registers a `browser` view with `ui.views` and `browser.open`. Disabling it closes the live panel and withdraws its published agent tool. A provider with another package ID can register the same view and grants. The desktop also supports complete replacements of the `browser` component, plus independent `browser.toolbar` and `browser.status` providers. A full replacement without `ui::native()` does not keep an invisible Chromium process alive.

Try [Browser review tools](../examples/rune/extensions/browser-tools/ui.rn) as a local desktop extension. Install the example directory in `config/extensions`, then review and enable it under **Plugins → Local**. It requests `ui.replace` for its component providers and `browser.open` for its commands and state. Alternatively, place one of these statements inside your own `ui.rn` layout.

```rust
ui::tool("globe", "Open browser", "browser");
ui::bind("ctrl+alt+j", "browser.annotate");
ui::provide("browser.toolbar", ui::column([
    ui::native(),
    ui::style("bar", ui::row([
        ui::button("Inspect", "browser.inspect"),
        ui::button("Capture", "browser.screenshot"),
        ui::style("pill", ui::read("browser.zoom")),
    ])),
]));
```

A valid layout edit updates the toolbar without reloading the current site. `ui::disable("browser")` removes the panel. Disabling just the toolbar or footer leaves the command palette available.

| Purpose | Command addresses |
| --- | --- |
| Panel | `browser`, `browser.address`, `browser.settings`, `browser.preview` |
| Page | `browser.back`, `browser.forward`, `browser.reload`, `browser.stop`, `browser.find` |
| Zoom | `browser.zoomIn`, `browser.zoomOut`, `browser.zoomReset` |
| Site | `browser.permissions`, `browser.devtools`, `browser.inspect` |
| Draft | `browser.pick`, `browser.annotate`, `browser.review`, `browser.cancel`, `browser.screenshot` |

Scripts can use `ui::read` or `ui::when` with `browser.active`, `browser.hasPage`, `browser.back`, `browser.forward`, `browser.loading`, `browser.zoom` and `browser.picking`. This grant does not expose a URL, clipboard, cookies, page contents, log output or screenshot bytes to scripts.

### MCP handoff

The [ordinary Rune publisher](../packages/rune/browser/mcp.rn) binds `browser_open` to `browser.open` with the public [MCP SDK](rune-mcp.md). It requires `mcp.publish`, `mcp.standard` and `browser.open`. Every navigation requires fresh approval of the final URL. The owning daemon validates the URL and checks the caller's role and active grants. An authenticated local desktop with the matching session open can claim the approved navigation exactly once. If no desktop claims it within eight seconds the request expires. The agent learns only whether the handoff was accepted. Feedback and screenshots remain under user control.

## Verification

From the repository root, build the test daemon and desktop and run the suites.

```sh
cargo build --locked -p saturn-daemon
cargo test --locked -p saturn-daemon --test mcp browser_handoff
cargo test --locked -p saturn-rune browser_toolbar
cd prototypes/rune
cargo build --locked --bin saturn-rune-demo
cargo test --locked --bin saturn-rune-demo browser:: -- --include-ignored
python3 -B -u bench/browser.py
```

[The native test](../prototypes/rune/bench/browser.py) requires Xvfb, xdotool, ImageMagick, Python websockets and a working sandboxed Chromium. It creates private temporary profiles, a loopback fixture and authenticated X11 windows. Use `--only desktop`, `--only html` or `--only agent` to isolate a scenario. Its screenshots are written under `prototypes/rune/target/main-parity`.
