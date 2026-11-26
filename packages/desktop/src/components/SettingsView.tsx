import { For, Show, createMemo, createSignal, onCleanup } from "solid-js";
import type { CustomBinding } from "@saturn/protocol";
import { ACTIONS, CUSTOM_ACTIONS, FIXED, VIEWS, combo, conflict, keyOf, pretty, saveKeys, validKeys } from "../keys.ts";
import { activeSession, setSt, st, toast } from "../state.ts";
import { type Appearance, appearance, setAppearance } from "../theme.ts";
import { Segmented } from "../ui/Segmented.tsx";
import { Icon } from "../ui/Icon.tsx";

const MOD_KEYS = new Set(["Control", "Shift", "Alt", "Meta", "AltGraph", "CapsLock"]);

function KeyCapture(p: { value: string; onKeys(keys: string): void; label: string; onClear?: () => void; onReset?: () => void; resetTitle?: string }) {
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
    <span classList={{ recorder: true, on: on() }}>
      <button class="recorder-keys" onClick={() => (on() ? stop() : start())} aria-label={`Change shortcut for ${p.label}`}>
        {on() ? "Type shortcut" : p.value ? pretty(p.value) : <span class="muted">Click to record</span>}
      </button>
      <Show when={!on() && p.onReset}>
        <button class="recorder-btn" onClick={() => p.onReset!()} title={p.resetTitle ?? "Reset to default"} aria-label={`Reset shortcut for ${p.label}`}>
          <Icon name="refresh" size={12} />
        </button>
      </Show>
      <Show when={!on() && p.value && p.onClear}>
        <button class="recorder-btn" onClick={() => p.onClear!()} title="Clear" aria-label={`Clear shortcut for ${p.label}`}>
          <Icon name="x" size={12} />
        </button>
      </Show>
    </span>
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
    <div class="page settings narrow-page">
      <div class="page-head">
        <h1>Settings</h1>
      </div>
      <Show when={st.keys?.error}>
        <div class="notice bad">{st.keys!.error}</div>
      </Show>

      <h2 class="label">General</h2>
      <div class="group">
        <div class="form-row">
          <span class="form-label">Appearance</span>
          <span class="form-ctl">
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
          </span>
        </div>
      </div>

      <div class="section-head">
        <h2 class="label">Keyboard shortcuts</h2>
        <Show when={changed()}>
          <button class="btn plain small" onClick={() => void saveKeys({}, custom())}>
            Reset {changed()} changed
          </button>
        </Show>
      </div>
      <For each={groups()}>
        {(g) => (
          <>
            <h3 class="sublabel">{g}</h3>
            <div class="group">
              <For each={ACTIONS.filter((a) => a.group === g)}>
                {(a) => (
                  <div class="form-row">
                    <span class="form-label">{a.label}</span>
                    <span class="form-ctl">
                      <KeyCapture
                        value={keyOf(a.id)}
                        label={a.label}
                        onKeys={(k) => void setBuiltin(a.id, k)}
                        onClear={() => void setBuiltin(a.id, "")}
                        onReset={st.keys?.bindings[a.id] !== undefined ? () => void reset(a.id) : undefined}
                        resetTitle={a.keys ? `Reset to ${pretty(a.keys)}` : "Reset to not set"}
                      />
                    </span>
                  </div>
                )}
              </For>
              <For each={FIXED.filter((f) => f.group === g)}>
                {(f) => (
                  <div class="form-row">
                    <span class="form-label">{f.label}</span>
                    <span class="form-ctl">
                      <span class="recorder fixed" title="Built in">
                        <span class="recorder-keys">{pretty(f.keys)}</span>
                      </span>
                    </span>
                  </div>
                )}
              </For>
            </div>
          </>
        )}
      </For>

      <h2 class="label">Your own shortcuts</h2>
      <p class="hint">
        Bind keys to a repo command, a test, a shell command, an agent prompt or a page. Commands and tests run in the checkout of the active tab.
      </p>
      <Show when={(st.keys?.custom ?? []).length}>
        <div class="group">
          <For each={st.keys?.custom ?? []}>
            {(c, i) => (
              <div class="form-row">
                <span class="form-label">
                  {c.label}
                  <small>
                    {CUSTOM_ACTIONS.find((x) => x.id === c.action)?.label}: <span class="mono">{c.value}</span>
                  </small>
                </span>
                <span class="form-ctl">
                  <KeyCapture value={c.keys} label={c.label} onKeys={(k) => void setCustomKeys(i(), k)} />
                  <button class="icon-btn small" onClick={() => void remove(i())} title="Delete shortcut" aria-label={`Delete ${c.label}`}>
                    <Icon name="trash" size={13} />
                  </button>
                </span>
              </div>
            )}
          </For>
        </div>
      </Show>
      <div class="group">
        <label class="form-row">
          <span class="form-label">Does</span>
          <select value={action()} onChange={(e) => setAction(e.currentTarget.value as CustomBinding["action"])}>
            <For each={CUSTOM_ACTIONS}>{(a) => <option value={a.id}>{a.label}</option>}</For>
          </select>
        </label>
        <label class="form-row">
          <span class="form-label">{action() === "prompt" ? "Prompt" : action() === "shell" ? "Command" : "Name"}</span>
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
        <label class="form-row">
          <span class="form-label">Label</span>
          <input value={label()} onInput={(e) => setLabel(e.currentTarget.value)} placeholder="Optional" />
        </label>
        <div class="form-row">
          <span class="form-label">Keys</span>
          <span class="form-ctl">
            <KeyCapture value={keys()} label="the new shortcut" onKeys={setKeys} onClear={() => setKeys("")} />
            <button class="btn primary" onClick={() => void add()}>
              Add
            </button>
          </span>
        </div>
      </div>

      <p class="page-foot">
        Saved in <span class="mono">{st.keys?.path ?? "keys.toml"}</span>, which you can also edit by hand.
      </p>
    </div>
  );
}
