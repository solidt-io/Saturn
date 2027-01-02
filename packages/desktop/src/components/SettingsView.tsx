import { setReportOpen } from "./BugReport.tsx";
import { EditorSettings } from "./EditorSettings.tsx";
import { SkillsView } from "./SkillsView.tsx";
import {keyboard,setVimMode} from "../vimMode.ts";
import { For, type JSX, Match, Show, Switch, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import type { CustomBinding, ProviderAuthStatus } from "@saturn/protocol";
import { ACTIONS, CUSTOM_ACTIONS, FIXED, VIEWS, combo, conflict, keyOf, pretty, saveKeys, validKeys } from "../keys.ts";
import { activeSession, call, refreshUsage, setSt, st, toast } from "../state.ts";
import { Segmented } from "../ui/Segmented.tsx";
import { Icon, PageTitle, type IconName } from "../ui/Icon.tsx";
import { agoText, shortPath } from "../format.ts";
import { EnvironmentsPane } from "./Machines.tsx";
import { Plans } from "./UsageView.tsx";
import { WikiForm } from "./WikiView.tsx";
import { PluginsPane } from "./PluginsPane.tsx";
import { Row, ThreadPane, Toggle, set } from "./ThreadPane.tsx";
import { type SidebarOrder, prefs } from "../prefs.ts";
import { play } from "../sound.ts";
import { BrowserSettings } from "./BrowserSettings.tsx";
import { DeviceSettings } from "./DeviceSettings.tsx";
import { SnapshotsPane } from "./SnapshotsPane.tsx";
import { PhonePane } from "./PhonePane.tsx";
import { WorktreesPane } from "./WorktreesPane.tsx";
import { AppearanceSettings } from "./AppearanceSettings.tsx";
import { VoiceSettings } from "./VoiceSettings.tsx";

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

function Keyboard() {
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
    <>
      <h2 class="label">Editor</h2>
      <div class="group">
        <Row label="Vim mode" hint="Use Vim in the editor, Skills, Wiki and Code review. Press Space in normal mode for commands.">
          <Toggle label="Vim mode" checked={keyboard()} onChange={setVimMode}/>
        </Row>
      </div>
      <Show when={st.keys?.error}>
        <div class="notice bad">{st.keys!.error}</div>
      </Show>
      <div class="section-head">
        <h2 class="label">Shortcuts</h2>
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
    </>
  );
}

function Fact(p: { label: string; value: JSX.Element }) {
  return (
    <div class="group-row fact-row">
      <span>{p.label}</span>
      <span class="fact-v">{p.value}</span>
    </div>
  );
}

function General() {
  return (
    <>
      <h2 class="label">Sidebar</h2>
      <div class="group">
        <Row
          label="Boring sidebar (group by project)"
          hint={
            prefs().sidebar_order === "project"
              ? "Chats sit under their project folder."
              : "Sorted by what matters: Needs you, Groups, Working, then Idle."
          }
        >
          <Segmented<SidebarOrder>
            label="Sessions"
            value={prefs().sidebar_order}
            onChange={(v) => set({ sidebar_order: v })}
            options={[
              { id: "status", label: "By status" },
              { id: "project", label: "By project" },
            ]}
          />
        </Row>
        <Show when={prefs().sidebar_order === "project"}>
          <Row
            label="Keep Needs you and Working on top"
            hint="Pin waiting and working chats above project folders."
          >
            <Toggle
              label="Keep Needs you and Working on top"
              checked={prefs().sidebar_pin_active}
              onChange={(on) => set({ sidebar_pin_active: on })}
            />
          </Row>
        </Show>
        <Row
          label="Your GitHub year"
          hint="Show your GitHub contribution graph at the bottom of the sidebar (uses local `gh` CLI)."
        >
          <Toggle
            label="Your GitHub year"
            checked={prefs().sidebar_github}
            onChange={(on) => set({ sidebar_github: on })}
          />
        </Row>
      </div>
      <h2 class="label">Sounds</h2>
      <div class="group">
        <Row label="When an agent needs you" hint="It asks for an approval or has a question.">
          <button class="btn small" onClick={() => play("input")}>
            Play
          </button>
          <Toggle label="Play a sound when an agent needs you" checked={prefs().sound_input} onChange={(on) => set({ sound_input: on })} />
        </Row>
        <Row label="When an agent is done" hint="Not for the session in front of you.">
          <button class="btn small" onClick={() => play("done")}>
            Play
          </button>
          <Toggle label="Play a sound when an agent is done" checked={prefs().sound_done} onChange={(on) => set({ sound_done: on })} />
        </Row>
      </div>
      <h2 class="label">This machine</h2>
      <div class="group">
        <Fact label="Name" value={st.hello?.machine ?? "…"} />
        <Fact label="Saturn" value={st.hello?.version ?? "…"} />
        <Fact label="Editor" value={<span class="mono">{st.hello?.editor ?? "…"}</span>} />
        <Fact label="Home" value={<span class="mono">{st.hello?.home ?? "…"}</span>} />
      </div>
      <p class="hint">
        The rest lives in <span class="mono">config.toml</span> next to <span class="mono">{shortPath(st.keys?.path ?? "keys.toml", st.hello?.home)}</span>, and
        saturnd reads it again when it changes.
      </p>
    </>
  );
}

function Providers() {
  const [busy, setBusy] = createSignal<Record<string, boolean>>({});
  const [codes, setCodes] = createSignal<Record<string, string>>({});
  const [newBase, setNewBase] = createSignal<"antigravity" | "claude" | "codex" | "pi">("antigravity");
  const [newName, setNewName] = createSignal("");
  const [adding, setAdding] = createSignal(false);

  const loadProviders = async () => {
    try {
      const list = await call("providers.list", {});
      setSt("providers", list);
    } catch {
      // ignore if daemon doesn't expose providers.list yet
    }
  };

  onMount(() => {
    if (!st.usage) void refreshUsage(false);
    void loadProviders();
  });

  const statusMap = createMemo(() => {
    const map = new Map<string, ProviderAuthStatus>();
    for (const p of st.providers) map.set(p.name, p);
    return map;
  });

  const agents = () =>
    [...st.agents].sort((a, b) => Number(b.installed !== false) - Number(a.installed !== false) || a.name.localeCompare(b.name));

  const setLoading = (name: string, on: boolean) => setBusy((prev) => ({ ...prev, [name]: on }));

  const openUrl = (url: string) => {
    if (window.saturnHost) void window.saturnHost.openExternal(url);
    else window.open(url, "_blank", "noopener");
  };

  const signIn = async (name: string) => {
    setLoading(name, true);
    try {
      const res = await call("providers.login", { name, isolated: true });
      if (res.login?.url) {
        openUrl(res.login.url);
        toast(res.login.needsCode ? `Opened sign-in link for ${name}. Paste the code or callback URL below.` : `Opened sign-in link for ${name}.`);
      } else if (res.signedIn) {
        toast(`Signed in to ${name}`);
      } else {
        toast(`Started sign-in for ${name}`);
      }
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setLoading(name, false);
    }
  };

  const submitCode = async (name: string) => {
    const code = (codes()[name] ?? "").trim();
    if (!code) return;
    setLoading(name, true);
    try {
      const res = await call("providers.submitCode", { name, code });
      setCodes((prev) => ({ ...prev, [name]: "" }));
      if (res.signedIn) toast(`Signed in to ${name}`);
      else toast(`Submitted code for ${name}`);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setLoading(name, false);
    }
  };

  const cancelLogin = async (name: string) => {
    setLoading(name, true);
    try {
      await call("providers.cancelLogin", { name });
      setCodes((prev) => ({ ...prev, [name]: "" }));
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setLoading(name, false);
    }
  };

  const signOut = async (name: string) => {
    setLoading(name, true);
    try {
      await call("providers.logout", { name });
      toast(`Signed out of ${name}`);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), "error");
    } finally {
      setLoading(name, false);
    }
  };

  const addAccount = async (e: Event) => {
    e.preventDefault();
    const name = newName().trim();
    if (!name) return;
    setAdding(true);
    try {
      await call("providers.add", { base: newBase(), name });
      setNewName("");
      toast(`Added isolated ${newBase()} account "${name}"`);
    } catch (err) {
      toast(err instanceof Error ? err.message : String(err), "error");
    } finally {
      setAdding(false);
    }
  };

  const removeAccount = async (name: string) => {
    setLoading(name, true);
    try {
      await call("providers.remove", { name });
      toast(`Removed account "${name}"`);
    } catch (err) {
      toast(err instanceof Error ? err.message : String(err), "error");
    } finally {
      setLoading(name, false);
    }
  };

  return (
    <>
      <h2 class="label">Agents</h2>
      <div class="group">
        <For each={agents()} fallback={<div class="group-row muted">No agents configured.</div>}>
          {(a) => {
            const p = () => statusMap().get(a.name);
            const canAuth = () => {
              const k = p()?.kind;
              return k === "antigravity" || k === "claude" || k === "codex" || k === "pi";
            };
            const dotClass = () => {
              if (a.installed === false) return "dot-off";
              if (canAuth() && p() && !p()!.signedIn) return "dot-warn";
              return "dot-ok";
            };
            return (
              <div class="group-row" style={{ "flex-direction": "column", "align-items": "stretch", gap: "8px" }}>
                <div class="provider-row" style={{ display: "flex", "align-items": "center", gap: "10px", width: "100%" }}>
                  <span class={`dot ${dotClass()}`} aria-hidden="true" />
                  <div class="grow">
                    <div class="provider-name">{a.name}</div>
                    <div class="provider-sub mono" title={p()?.home ?? a.run}>
                      <Show when={p()?.signedIn} fallback={a.run}>
                        {p()!.account || "Signed in"}
                        <Show when={p()?.home}> · {shortPath(p()!.home!, st.hello?.home ?? "")}</Show>
                      </Show>
                    </div>
                  </div>
                  <span class="provider-tags" style={{ display: "flex", "align-items": "center", gap: "6px", "flex-wrap": "wrap" }}>
                    <Show when={a.installed === false}>
                      <span class="muted">Not installed</span>
                    </Show>
                    <Show when={p()?.isolated || a.home}>
                      <span class="chip mono" title={`Isolated Saturn provider folder: ${p()?.home ?? a.home}`}>
                        isolated
                      </span>
                    </Show>
                    <Show when={a.chat}>
                      <span class="chip">chat · {a.chat}</span>
                    </Show>
                    <Show when={a.models.length}>
                      <span class="chip" title={a.models.join(", ")}>
                        {a.models.length} {a.models.length === 1 ? "model" : "models"}
                      </span>
                    </Show>
                    <Show when={a.installed !== false && canAuth()}>
                      <Show
                        when={p()?.signedIn}
                        fallback={
                          <button
                            type="button"
                            class="btn small primary"
                            disabled={!!busy()[a.name]}
                            onClick={() => void signIn(a.name)}
                          >
                            {p()?.login ? "Restart sign-in" : "Sign in"}
                          </button>
                        }
                      >
                        <button
                          type="button"
                          class="btn small"
                          disabled={!!busy()[a.name]}
                          onClick={() => void signOut(a.name)}
                        >
                          Sign out
                        </button>
                      </Show>
                    </Show>
                    <Show when={p() && !p()!.builtin}>
                      <button
                        type="button"
                        class="btn small"
                        disabled={!!busy()[a.name]}
                        onClick={() => void removeAccount(a.name)}
                      >
                        Remove
                      </button>
                    </Show>
                  </span>
                </div>
                <Show when={p()?.login}>
                  {(login) => (
                    <div
                      style={{
                        display: "flex",
                        "flex-direction": "column",
                        gap: "6px",
                        padding: "8px 10px",
                        "border-radius": "8px",
                        background: "var(--surface-2, rgba(255,255,255,0.04))",
                      }}
                    >
                      <div style={{ display: "flex", "align-items": "center", gap: "8px", "flex-wrap": "wrap" }}>
                        <span class="muted" style={{ "font-size": "12px" }}>
                          {login().needsCode
                            ? "Sign in in your browser, then paste the authorization code or callback URL:"
                            : "Complete sign-in in your browser…"}
                        </span>
                        <Show when={login().url}>
                          {(url) => (
                            <button type="button" class="btn small" onClick={() => openUrl(url())}>
                              Open sign-in link
                            </button>
                          )}
                        </Show>
                        <button type="button" class="btn small" onClick={() => void cancelLogin(a.name)}>
                          Cancel
                        </button>
                      </div>
                      <Show when={login().needsCode}>
                        <div style={{ display: "flex", gap: "6px" }}>
                          <input
                            type="text"
                            class="input grow mono"
                            placeholder="Paste code or https://antigravity.google/oauth-callback?code=..."
                            value={codes()[a.name] ?? ""}
                            onInput={(e) => setCodes((prev) => ({ ...prev, [a.name]: e.currentTarget.value }))}
                            onKeyDown={(e) => {
                              if (e.key === "Enter") void submitCode(a.name);
                            }}
                          />
                          <button
                            type="button"
                            class="btn small primary"
                            disabled={!!busy()[a.name] || !(codes()[a.name] ?? "").trim()}
                            onClick={() => void submitCode(a.name)}
                          >
                            Complete sign-in
                          </button>
                        </div>
                      </Show>
                    </div>
                  )}
                </Show>
              </div>
            );
          }}
        </For>
      </div>
      <form
        class="group"
        style={{ padding: "10px 12px", display: "flex", gap: "8px", "align-items": "center", "flex-wrap": "wrap" }}
        onSubmit={(e) => void addAccount(e)}
      >
        <span class="muted" style={{ "font-size": "12px" }}>Add isolated account:</span>
        <select
          class="select"
          value={newBase()}
          onChange={(e) => setNewBase(e.currentTarget.value as "antigravity" | "claude" | "codex" | "pi")}
        >
          <option value="antigravity">Antigravity</option>
          <option value="claude">Claude</option>
          <option value="codex">Codex</option>
          <option value="pi">Pi</option>
        </select>
        <input
          type="text"
          class="input grow mono"
          placeholder="e.g. antigravity-work or claude-privat"
          value={newName()}
          onInput={(e) => setNewName(e.currentTarget.value)}
        />
        <button type="submit" class="btn small primary" disabled={adding() || !newName().trim()}>
          Add account
        </button>
      </form>
      <p class="hint">
        Signing in from Saturn gives each provider its own isolated data folder under Saturn's data directory, separate from your terminal CLI.
      </p>
      <Plans />
      <h2 class="label">Forge accounts</h2>
      <div class="group">
        <For
          each={st.forge?.accounts ?? []}
          fallback={<div class="group-row muted">None. Add a GitHub or Forgejo account under [forge.&lt;name&gt;] in config.toml.</div>}
        >
          {(f) => (
            <div class="group-row provider-row">
              <span class={`dot ${f.error ? "dot-bad" : "dot-ok"}`} aria-hidden="true" />
              <div class="grow">
                <div class="provider-name">{f.host}</div>
                <div class="provider-sub">{f.error ?? (f.user ? `Signed in as ${f.user}` : "Not signed in")}</div>
              </div>
              <span class="chip">{f.kind === "github" ? "GitHub" : "Forgejo"}</span>
            </div>
          )}
        </For>
      </div>
    </>
  );
}

function Wiki() {
  const w = () => st.wiki;
  return (
    <>
      <Show when={w()?.path}>
        <div class="group">
          <Fact label="Last sync" value={w()!.sync.lastRun ? `${agoText(w()!.sync.lastRun!)} · ${w()!.sync.lastResult}` : "Never"} />
          <Fact label="Maintainer" value={w()!.maintainer.lastRun ? agoText(w()!.maintainer.lastRun!) : "Never run"} />
        </div>
      </Show>
      <WikiForm />
      <p class="hint">
        Settle writes session summaries to <code>projects/&lt;project&gt;/sessions/</code> in this wiki, unless a project has its own wiki folder.
      </p>
    </>
  );
}

export type Pane =
  "appearance" | "general" | "voice" | "thread" | "browser" | "device" | "snapshots" | "providers" | "environments" | "worktrees" | "phone" | "skills" | "wiki" | "plugins" | "editor" | "keyboard";

const PANES: { id: Pane; label: string; icon: IconName }[] = [
  { id: "appearance", label: "Appearance", icon: "palette" },
  { id: "general", label: "General", icon: "gear" },
  { id: "voice", label: "Voice", icon: "microphone" },
  { id: "thread", label: "Thread", icon: "chat" },
  { id: "browser", label: "Browser", icon: "globe" },
  { id: "device", label: "Emulator", icon: "device" },
  { id: "snapshots", label: "Snapshots", icon: "camera" },
  { id: "providers", label: "Providers", icon: "sparkle" },
  { id: "environments", label: "Environments", icon: "laptop" },
  { id: "worktrees", label: "Worktrees", icon: "branch" },
  { id: "phone", label: "Phone", icon: "phone" },
  { id: "skills", label: "Skills", icon: "skills" },
  { id: "wiki", label: "LLM Wiki", icon: "wiki" },
  { id: "plugins", label: "Plugins", icon: "bolt" },
  { id: "editor", label: "Editor", icon: "pencil" },
  { id: "keyboard", label: "Keyboard", icon: "keyboard" },
];

const [pane, setPane] = createSignal<Pane>("appearance");

export function openSettings(p: Pane): void {
  setPane(p);
  setSt("view", "settings");
}

export function SettingsView() {
  const current = () => PANES.find((p) => p.id === pane())!;
  return (
    <div class="settings-split">
      <nav class="settings-nav" aria-label="Settings">
        <For each={PANES}>
          {(p) => (
            <button classList={{ "settings-tab": true, on: pane() === p.id }} aria-current={pane() === p.id ? "page" : undefined} onClick={() => setPane(p.id)}>
              <Icon name={p.icon} size={15} />
              {p.label}
            </button>
          )}
        </For>
        <button class="settings-tab" onClick={() => setReportOpen(true)}>
          <Icon name="chat" size={15} />Report a bug
        </button>
      </nav>
      <div class="page settings narrow-page">
        <div class="page-head">
          <PageTitle icon={current().icon}>{current().label}</PageTitle>
          <button class="icon-btn" title="Close settings (Esc)" aria-label="Close settings" onClick={() => setSt("view", "terminal")}>
            <Icon name="x" />
          </button>
        </div>
        <Switch>
          <Match when={pane() === "appearance"}>
            <AppearanceSettings />
          </Match>
          <Match when={pane() === "general"}>
            <General />
          </Match>
          <Match when={pane() === "voice"}>
            <VoiceSettings />
          </Match>
          <Match when={pane() === "thread"}>
            <ThreadPane />
          </Match>
          <Match when={pane() === "browser"}>
            <BrowserSettings />
          </Match>
          <Match when={pane() === "device"}>
            <DeviceSettings />
          </Match>
          <Match when={pane() === "snapshots"}>
            <SnapshotsPane />
          </Match>
          <Match when={pane() === "providers"}>
            <Providers />
          </Match>
          <Match when={pane() === "environments"}>
            <EnvironmentsPane />
          </Match>
          <Match when={pane() === "worktrees"}>
            <WorktreesPane />
          </Match>
          <Match when={pane() === "phone"}>
            <PhonePane />
          </Match>
          <Match when={pane() === "skills"}><SkillsView /></Match>
          <Match when={pane() === "wiki"}>
            <Wiki />
          </Match>
          <Match when={pane() === "plugins"}>
            <PluginsPane />
          </Match>
          <Match when={pane() === "editor"}><EditorSettings /></Match>
          <Match when={pane() === "keyboard"}>
            <Keyboard />
          </Match>
        </Switch>
      </div>
    </div>
  );
}
