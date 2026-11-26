import { Show, createSignal } from "solid-js";
import { type LinkTarget, type SearchEngine, prefs } from "../prefs.ts";
import { keyOf, pretty } from "../keys.ts";
import { canBrowse, clearSiteData } from "../browser.ts";
import { Segmented } from "../ui/Segmented.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { Row, set } from "./ThreadPane.tsx";

export function BrowserSettings() {
  const [home, setHome] = createSignal<string | null>(null);
  const saveHome = () => {
    const v = home();
    if (v === null) return;
    setHome(null);
    if (v.trim() !== prefs().browser_home) set({ browser_home: v.trim() });
  };
  const clear = () =>
    void confirmSheet({
      title: "Clear site data?",
      body: "Every site in Saturn's browser forgets its cookies, storage and cache, so you are signed out everywhere.",
      ok: "Clear",
      danger: true,
    }).then((yes) => {
      if (yes) void clearSiteData();
    });
  return (
    <>
      <Show when={!canBrowse()}>
        <div class="group">
          <p class="group-note">The browser works in the Saturn desktop app. Here, links open in a new tab.</p>
        </div>
      </Show>
      <h2 class="label">Links</h2>
      <div class="group">
        <Row label="Open links" hint="From chats, terminals and Forge. Local means localhost and private network addresses, like a dev server.">
          <Segmented<LinkTarget>
            label="Open links"
            value={prefs().browser_links}
            onChange={(v) => set({ browser_links: v })}
            options={[
              { id: "local", label: "Local in Saturn" },
              { id: "all", label: "All in Saturn" },
              { id: "system", label: "In your browser" },
            ]}
          />
        </Row>
      </div>
      <h2 class="label">Pages</h2>
      <div class="group">
        <Row label="Home page" hint="Opens with the browser. Empty starts on a blank page.">
          <input
            type="text"
            spellcheck={false}
            placeholder="localhost:3000"
            aria-label="Home page"
            value={home() ?? prefs().browser_home}
            onInput={(e) => setHome(e.currentTarget.value)}
            onBlur={saveHome}
            onKeyDown={(e) => e.key === "Enter" && saveHome()}
          />
        </Row>
        <Row label="Search with">
          <Segmented<SearchEngine>
            label="Search with"
            value={prefs().browser_search}
            onChange={(v) => set({ browser_search: v })}
            options={[
              { id: "duckduckgo", label: "DuckDuckGo" },
              { id: "google", label: "Google" },
              { id: "kagi", label: "Kagi" },
              { id: "startpage", label: "Startpage" },
            ]}
          />
        </Row>
        <Row label="Zoom" hint="Where a new browser starts.">
          <Segmented<string>
            label="Zoom"
            value={String(prefs().browser_zoom)}
            onChange={(v) => set({ browser_zoom: Number(v) })}
            options={["80", "90", "100", "110", "125"].map((z) => ({ id: z, label: `${z}%` }))}
          />
        </Row>
      </div>
      <h2 class="label">Privacy</h2>
      <div class="group">
        <Row label="Site data" hint="Saturn's browser keeps its own cookies and storage, apart from your other browser and from Saturn itself.">
          <button class="btn small danger" disabled={!canBrowse()} onClick={clear}>
            Clear site data
          </button>
        </Row>
      </div>
      <p class="hint">
        Open the browser with the globe in a session's title bar or {pretty(keyOf("browser"))}. Pick an element on a page and it goes to the session in front of
        you: a chat gets a picture of it with its selector and HTML, a terminal gets the picture's path. The picture is kept with the session's snapshots.
      </p>
    </>
  );
}
