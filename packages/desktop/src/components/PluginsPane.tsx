import { For, Show, createSignal } from "solid-js";
import type { PluginInfo, PluginKind } from "@saturn/protocol";
import { attempt, call, setSt, st, toast } from "../state.ts";
import { shortPath } from "../format.ts";
import { confirmSheet } from "../ui/Confirm.tsx";
import { pluginErrors } from "../plugins.ts";

const ID = /^[a-z0-9][a-z0-9_-]*$/;

const themes = () => (st.plugins?.plugins ?? []).filter((p) => p.kind === "theme");
const plugins = () => (st.plugins?.plugins ?? []).filter((p) => p.kind === "plugin");

async function set(id: string, active: boolean): Promise<boolean> {
  const r = await attempt(call("plugins.set", { id, active }));
  if (r) setSt("plugins", r);
  return !!r;
}

export function setTheme(id: string | null): Promise<boolean> {
  return id ? set(id, true) : st.plugins?.theme ? set(st.plugins.theme, false) : Promise.resolve(true);
}

/** The theme picker in General: Saturn's own colours or one of the theme plugins. */
export function ThemeSelect() {
  return (
    <select aria-label="Theme" value={st.plugins?.theme ?? ""} onChange={(e) => void setTheme(e.currentTarget.value || null)}>
      <option value="">Saturn</option>
      <For each={themes()}>{(t) => <option value={t.id}>{t.name}</option>}</For>
    </select>
  );
}

function Tags(p: { x: PluginInfo }) {
  return (
    <span class="provider-tags">
      <Show when={p.x.builtin}>
        <span class="chip">Built in</span>
      </Show>
      <Show when={p.x.js}>
        <span class="chip">Code</span>
      </Show>
      <Show when={p.x.css && p.x.kind === "plugin"}>
        <span class="chip">CSS</span>
      </Show>
      <Show when={p.x.version}>
        <span class="muted">{p.x.version}</span>
      </Show>
    </span>
  );
}

function Info(p: { x: PluginInfo }) {
  const error = () => p.x.error ?? (p.x.active ? pluginErrors()[p.x.id] : undefined);
  return (
    <div class="grow">
      <div class="provider-name">{p.x.name}</div>
      <Show when={p.x.description}>
        <div class="provider-sub">{p.x.description}</div>
      </Show>
      <Show when={error()}>
        <div class="error-text plugin-error">{error()}</div>
      </Show>
    </div>
  );
}

async function toggle(x: PluginInfo, on: boolean, el: HTMLInputElement): Promise<void> {
  if (on && x.js && !x.builtin) {
    const ok = await confirmSheet({
      title: `Run ${x.name}?`,
      body: "Its code runs inside Saturn with the same access as the app: it can read your sessions and send commands to saturnd. Only turn on plugins you trust.",
      ok: "Turn on",
    });
    if (!ok) {
      el.checked = false;
      return;
    }
  }
  if (!(await set(x.id, on))) el.checked = !on;
}

function NewPlugin() {
  const [id, setId] = createSignal("");
  const bad = () => !!id() && !ID.test(id());
  const make = async (kind: PluginKind) => {
    const r = await attempt(call("plugins.create", { id: id(), kind }));
    if (!r) return;
    setSt("plugins", r);
    toast(`Made ${shortPath(`${r.dir}/${id()}`, st.hello?.home)}`);
    setId("");
  };
  return (
    <div class="group">
      <div class="form-row">
        <span class="form-label">
          New
          <small>Makes a folder to start from: a theme gets a style.css with the main colours, a plugin a main.js.</small>
        </span>
        <span class="form-ctl">
          <input aria-label="New plugin id" placeholder="my-theme" value={id()} spellcheck={false} onInput={(e) => setId(e.currentTarget.value.trim())} />
          <button class="btn" disabled={!id() || bad()} onClick={() => void make("theme")}>
            Theme
          </button>
          <button class="btn" disabled={!id() || bad()} onClick={() => void make("plugin")}>
            Plugin
          </button>
        </span>
      </div>
      <Show when={bad()}>
        <div class="group-row error-text">Use lowercase letters, digits, - and _.</div>
      </Show>
    </div>
  );
}

export function PluginsPane() {
  return (
    <>
      <h2 class="label">Theme</h2>
      <div class="group" role="radiogroup" aria-label="Theme">
        <label class="group-row provider-row">
          <input type="radio" name="theme" checked={!st.plugins?.theme} onChange={() => void setTheme(null)} />
          <div class="grow">
            <div class="provider-name">Saturn</div>
            <div class="provider-sub">The built-in colours.</div>
          </div>
        </label>
        <For each={themes()}>
          {(t) => (
            <label class="group-row provider-row">
              <input type="radio" name="theme" checked={t.active} disabled={!!t.error} onChange={() => void setTheme(t.id)} />
              <Info x={t} />
              <Tags x={t} />
            </label>
          )}
        </For>
      </div>
      <h2 class="label">Plugins</h2>
      <div class="group">
        <For each={plugins()} fallback={<div class="group-row muted">No plugins yet. Make one below, or put a folder in the plugins folder.</div>}>
          {(x) => (
            <div class="group-row provider-row">
              <Info x={x} />
              <Tags x={x} />
              <input
                type="checkbox"
                role="switch"
                class="switch"
                aria-label={`Turn on ${x.name}`}
                checked={x.active}
                disabled={!!x.error && !x.active}
                onChange={(e) => void toggle(x, e.currentTarget.checked, e.currentTarget)}
              />
            </div>
          )}
        </For>
      </div>
      <NewPlugin />
      <div class="settings-actions">
        <button
          class="btn"
          onClick={async () => {
            const r = await attempt(call("plugins.reload", {}));
            if (r) toast("Plugins reloaded");
          }}
        >
          Reload plugins
        </button>
      </div>
      <p class="hint">
        Plugins live in <span class="mono">{shortPath(st.plugins?.dir ?? "~/.config/saturn/plugins", st.hello?.home)}</span>, one folder each with a{" "}
        <span class="mono">plugin.toml</span> and a <span class="mono">style.css</span>, a <span class="mono">main.js</span> or both. Edit them and press Reload
        plugins. A theme recolours Saturn; a plugin can restyle it, move or hide the sidebar, inspector and tabs, add pages, palette commands and panels. README
        › Plugins has the API.
      </p>
    </>
  );
}
