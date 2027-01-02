import type { HubBoard } from "@saturn/protocol";
import { render } from "solid-js/web";
import { createSignal, For, Show } from "solid-js";
import { TeamWorkspace } from "./TeamTasks.tsx";
import { ConfirmHost, confirmSheet } from "../ui/Confirm.tsx";
import { Icon } from "../ui/Icon.tsx";
import "../styles.css";
import "../workspace.css";
import "../components/taskSpace.css";
import "./spaces.css";
import "../palettes.css";
import { THEME_PRESETS, themePreset } from "../palettes.ts";
import planetUrl from "../assets/horizon-planet-smooth.webp?inline";

const desktop = location.protocol === "file:";
function Spaces() {
  const [server, setServer] = createSignal(
    desktop ? (localStorage.getItem("spaces.server") ?? "http://127.0.0.1:7490") : location.origin,
  );
  const [key, setKey] = createSignal("");
  let start: { board: HubBoard; page: number } | undefined;
  const [connected, setConnected] = createSignal(false);
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [light, setLight] = createSignal(localStorage.getItem("spaces.theme") === "light");
  function theme(value: boolean) {
    setLight(value);
    document.documentElement.dataset.theme = value ? "light" : "dark";
    localStorage.setItem("spaces.theme", document.documentElement.dataset.theme);
  }
  theme(light());
  const [preset, setPreset] = createSignal(themePreset(localStorage.getItem("spaces.preset")));
  document.documentElement.style.setProperty("--planet-bg", 'url("' + planetUrl + '")');
  document.documentElement.dataset.themePreset = preset();
  async function request<T>(resource: "issues" | "docs", body: unknown): Promise<T> {
    const url = new URL(server());
    if (
      url.pathname !== "/" ||
      url.search ||
      url.hash ||
      url.username ||
      url.password ||
      (url.protocol !== "https:" && !(url.protocol === "http:" && ["127.0.0.1", "localhost"].includes(url.hostname)))
    )
      throw new Error("Use an HTTPS server address or a local loopback address.");
    const response = await fetch(url.origin + "/hub/" + resource, {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: "Bearer " + key() },
      credentials: "omit",
      redirect: "error",
      cache: "no-store",
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(15000),
    });
    if (response.status === 401) throw new Error("Access denied. Check your member key.");
    if (response.status === 409)
      throw new Error("Changes could not be saved or loaded. Check your fields and the latest version.");
    if (!response.ok) throw new Error("Server returned " + response.status);
    return response.json();
  }
  async function connect() {
    setBusy(true);
    setError("");
    try {
      if (!/^sat_[\da-f]{64}$/.test(key())) throw new Error("Enter a Spaces member key.");
      const board = await request<HubBoard>("issues", { action: "list" });
      const page = Number(location.hash.match(/^#page-(\d+)$/)?.[1]);
      start = page ? { board, page } : undefined;
      if (desktop) localStorage.setItem("spaces.server", server());
      setConnected(true);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  async function logout() {
    if (!(await confirmSheet({ title: "Sign out?", body: "Unsaved changes will be discarded.", ok: "Sign out" }))) return;
    setConnected(false);
    setKey("");
  }
  return (
    <div class="spaces-shell">
      <header class="spaces-bar">
        <Icon name="wiki" size={20} />
        <strong>Saturn Spaces</strong>
        <span class="grow" />
        <select aria-label="Theme preset" onChange={e => {
          const next = themePreset(e.currentTarget.value);
          setPreset(next);
          document.documentElement.dataset.themePreset = next;
          localStorage.setItem("spaces.preset", next);
        }}>
          <For each={THEME_PRESETS}>{t => <option value={t.id} selected={preset() === t.id}>{t.name}</option>}</For>
        </select>
        <button class="btn" onClick={() => theme(!light())}>
          {light() ? "Dark" : "Light"} theme
        </button>
        <Show when={connected()}>
          <button class="btn" onClick={logout}>
            Sign out
          </button>
        </Show>
      </header>
      <Show
        when={connected()}
        fallback={
          <form
            class="spaces-login"
            onSubmit={(e) => {
              e.preventDefault();
              void connect();
            }}
          >
            <Icon name="wiki" size={32} />
            <h1>Join your team</h1>
            <p>Open your team's tasks and docs with the key from your workspace administrator.</p>
            <label class="field">
              Server
              <input
                type="url"
                required
                disabled={busy() || !desktop}
                value={server()}
                onInput={(e) => setServer(e.currentTarget.value.trim())}
              />
            </label>
            <label class="field">
              Member key
              <input
                type="password"
                required
                autocomplete="off"
                disabled={busy()}
                value={key()}
                onInput={(e) => setKey(e.currentTarget.value.trim())}
              />
            </label>
            <Show when={error()}>
              <div role="alert">{error()}</div>
            </Show>
            <button class="btn primary" disabled={busy()}>
              {busy() ? "Connecting…" : "Connect"}
            </button>
          </form>
        }
      >
        <TeamWorkspace
          webOrigin={new URL(server()).origin}
          start={start}
          issues={(r) => request("issues", r)}
          documents={(r) => request("docs", r)}
        />
      </Show>
      <ConfirmHost />
    </div>
  );
}
render(() => <Spaces />, document.getElementById("root")!);
