import { For, Show, createMemo, createSignal, onCleanup } from "solid-js";
import type { CustomBinding } from "@saturn/protocol";
import { ACTIONS, CUSTOM_ACTIONS, FIXED, VIEWS, combo, conflict, keyOf, pretty, saveKeys, validKeys } from "../keys.ts";
import { activeSession, setSt, st, toast } from "../state.ts";
import { type Appearance, appearance, setAppearance } from "../theme.ts";
import { Segmented } from "../ui/Segmented.tsx";

const MOD_KEYS = new Set(["Control", "Shift", "Alt", "Meta", "AltGraph", "CapsLock"]);

function KeyCapture(p: { value: string; onKeys(keys: string): void; label: string }) {
  const [on, setOn] = createSignal(false);
  const stop = () => {
    setOn(false);
    setSt("capturing", false);
    window.removeEventListener("keydown", onKey, true);
  };
  const onKey = (e: KeyboardEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (MOD_KEYS.has(e.key)) return;
    const c = combo(e);
    if (c === "Escape") return stop();
    if (!validKeys(c)) {
      toast(`${pretty(c)} needs Ctrl, Alt or Super (or use an F-key), so it does not eat normal typing`, "error");
      return;
    }
    stop();
    p.onKeys(c);
  };
  const start = () => {
    setOn(true);
    setSt("capturing", true);
    window.addEventListener("keydown", onKey, true);
  };
  onCleanup(stop);
  return (
    <button classList={{ "key-capture": true, on: on() }} onClick={() => (on() ? stop() : start())} aria-label={`Change shortcut for ${p.label}`}>
      {on() ? "Press keys… (Esc cancels)" : p.value ? <kbd>{pretty(p.value)}</kbd> : <span class="muted">Not set</span>}
    </button>
  );
}

export function SettingsView() {
  const overrides = (): Record<string, string> => ({ ...(st.keys?.bindings ?? {}) });
  const custom = (): CustomBinding[] => (st.keys?.custom ?? []).map((c) => ({ ...c }));

  const setBuiltin = async (id: string, keys: string) => {
    const other = conflict(keys, { id });
    if (other) return toast(`${pretty(keys)} is already used by “${other}”. Change that one first.`, "error");
    const def = ACTIONS.find((a) => a.id === id)!.keys;
    const b = overrides();
    if (keys === def) delete b[id];
    else b[id] = keys;
    await saveKeys(b, custom());
  };

  const reset = async (id: string) => {
    const b = overrides();
    delete b[id];
    const def = ACTIONS.find((a) => a.id === id)!.keys;
    const other = conflict(def, { id });
    if (other) return toast(`The default ${pretty(def)} is now used by “${other}”.`, "error");
    await saveKeys(b, custom());
  };

  const [label, setLabel] = createSignal("");
  const [action, setAction] = createSignal<CustomBinding["action"]>("command");
  const [value, setValue] = createSignal("");
  const [keys, setKeys] = createSignal("");

  const suggestions = createMemo(() => {
    const s = activeSession();
    const cfg = s ? st.repoCfg[s.id] : undefined;
    if (action() === "command") return cfg?.commands.map((c) => c.name) ?? [];
    if (action() === "test") return cfg?.tests.map((t) => t.name) ?? [];
    if (action() === "view") return VIEWS.map((v) => v.id);
    return [];
  });

  const add = async () => {
    if (!value().trim()) return toast("Say what the shortcut should do", "error");
    if (!keys()) return toast("Press the keys for the shortcut first", "error");
    const other = conflict(keys(), {});
    if (other) return toast(`${pretty(keys())} is already used by “${other}”.`, "error");
    const b: CustomBinding = { keys: keys(), label: label().trim() || value().trim(), action: action(), value: value().trim() };
    if (await saveKeys(overrides(), [...custom(), b])) {
      setLabel("");
      setValue("");
      setKeys("");
    }
  };

  const setCustomKeys = async (i: number, k: string) => {
    const other = conflict(k, { index: i });
    if (other) return toast(`${pretty(k)} is already used by “${other}”.`, "error");
    const list = custom();
    list[i].keys = k;
    await saveKeys(overrides(), list);
  };

  const remove = async (i: number) => {
    const list = custom();
    list.splice(i, 1);
    await saveKeys(overrides(), list);
  };

  const groups = createMemo(() => [...new Set(ACTIONS.map((a) => a.group))]);
  const changed = () => Object.keys(st.keys?.bindings ?? {}).length;

  return (
    <div class="page settings">
      <div class="page-head">
        <h1>Settings</h1>
        <span class="muted small">
          Saved in <span class="mono">{st.keys?.path ?? "keys.toml"}</span>, which you can also edit by hand.
        </span>
      </div>
      <Show when={st.keys?.error}>
        <div class="error-text">{st.keys!.error}</div>
      </Show>

      <section class="settings-section">
        <div class="section-head">
          <h2>Appearance</h2>
        </div>
        <Segmented<Appearance>
          label="Appearance"
          value={appearance()}
          onChange={setAppearance}
          options={[
            { id: "system", label: "System" },
            { id: "light", label: "Light" },
            { id: "dark", label: "Dark" },
          ]}
        />
      </section>

      <section class="settings-section">
        <div class="section-head">
          <h2>Keyboard shortcuts</h2>
          <Show when={changed()}>
            <button class="linkish small" onClick={() => void saveKeys({}, custom())}>
              Reset all {changed()} changed
            </button>
          </Show>
        </div>
        <For each={groups()}>
          {(g) => (
            <div class="keys-table">
              <h3>{g}</h3>
              <For each={ACTIONS.filter((a) => a.group === g)}>
                {(a) => (
                  <div class="keys-edit-row">
                    <span>{a.label}</span>
                    <KeyCapture value={keyOf(a.id)} label={a.label} onKeys={(k) => void setBuiltin(a.id, k)} />
                    <span class="keys-row-actions">
                      <Show when={keyOf(a.id)}>
                        <button class="linkish small" onClick={() => void setBuiltin(a.id, "")}>
                          Clear
                        </button>
                      </Show>
                      <Show when={st.keys?.bindings[a.id] !== undefined}>
                        <button class="linkish small" onClick={() => void reset(a.id)} title={a.keys ? `Default: ${a.keys}` : "Default: not set"}>
                          Reset
                        </button>
                      </Show>
                    </span>
                  </div>
                )}
              </For>
              <For each={FIXED.filter((f) => f.group === g)}>
                {(f) => (
                  <div class="keys-edit-row fixed">
                    <span>{f.label}</span>
                    <kbd>{pretty(f.keys)}</kbd>
                    <span class="muted small">fixed</span>
                  </div>
                )}
              </For>
            </div>
          )}
        </For>
      </section>

      <section class="settings-section">
        <div class="section-head">
          <h2>Your own shortcuts</h2>
        </div>
        <p class="hint">Bind keys to a repo command, a test, a shell command, an agent prompt or a page. Commands and tests run in the checkout of the active tab.</p>
        <div class="keys-table">
          <For each={st.keys?.custom ?? []} fallback={<div class="hint">None yet.</div>}>
            {(c, i) => (
              <div class="keys-edit-row">
                <span>
                  {c.label}
                  <span class="muted small"> · {CUSTOM_ACTIONS.find((x) => x.id === c.action)?.label.toLowerCase()}: </span>
                  <span class="mono small">{c.value}</span>
                </span>
                <KeyCapture value={c.keys} label={c.label} onKeys={(k) => void setCustomKeys(i(), k)} />
                <span class="keys-row-actions">
                  <button class="linkish small" onClick={() => void remove(i())}>
                    Delete
                  </button>
                </span>
              </div>
            )}
          </For>
        </div>
        <div class="custom-form">
          <label class="field">
            <span>Does</span>
            <select value={action()} onChange={(e) => setAction(e.currentTarget.value as CustomBinding["action"])}>
              <For each={CUSTOM_ACTIONS}>{(a) => <option value={a.id}>{a.label}</option>}</For>
            </select>
          </label>
          <label class="field grow">
            <span>{action() === "prompt" ? "Prompt" : action() === "shell" ? "Command" : "Name"}</span>
            <input
              value={value()}
              onInput={(e) => setValue(e.currentTarget.value)}
              placeholder={CUSTOM_ACTIONS.find((a) => a.id === action())?.hint}
              list="custom-suggest"
              spellcheck={false}
            />
            <datalist id="custom-suggest">
              <For each={suggestions()}>{(s) => <option value={s} />}</For>
            </datalist>
          </label>
          <label class="field">
            <span>Label</span>
            <input value={label()} onInput={(e) => setLabel(e.currentTarget.value)} placeholder="Optional" />
          </label>
          <div class="field">
            <span>Keys</span>
            <KeyCapture value={keys()} label="the new shortcut" onKeys={setKeys} />
          </div>
          <button class="btn primary" onClick={() => void add()}>
            Add
          </button>
        </div>
      </section>
    </div>
  );
}
