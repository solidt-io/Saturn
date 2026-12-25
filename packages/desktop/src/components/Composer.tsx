import { chooseDestination, placement, recordPlacement } from "../chatPlacement.ts";
import { attach } from "../editors.ts";
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { DEFAULT_ACCESS } from "@saturn/protocol";
import type { Access, Attachment, Effort, Project, SessionView } from "@saturn/protocol";
import { activeSession, agentsOf, attempt, call, callOn, connOf, currentProject, machineName, machineOf, openSession, setSt, st, toast } from "../state.ts";
import type { ComposerSeed } from "../state.ts";
import { IMAGE_TYPES, PendingStrip, usePending } from "./Images.tsx";
import { FileChips, usePendingFiles } from "./Files.tsx";
import { Segmented } from "../ui/Segmented.tsx";
import { Popover } from "../ui/Popover.tsx";
import { prefs } from "../prefs.ts";
import { ModelPicker, effortOptions, listedModel } from "./ModelPicker.tsx";
import { groupProjects } from "../groups.ts";
import { machineIcon } from "../machines.ts";

const LAST_KEY = "saturn.composer";

export const ACCESS: { value: Access; label: string; title: string }[] = [
  {
    value: "ask",
    label: "Ask first",
    title: "Works in the checkout and asks before anything else.",
  },
  {
    value: "auto",
    label: "Auto",
    title: "The agent's own reviewer approves safe actions and blocks risky ones; you are only asked when it is unsure.",
  },
  {
    value: "full",
    label: "Full access",
    title: "Runs commands and edits files without asking.",
  },
];

/** What a new session starts with: the last selection, or the defaults fixed in Settings › Thread. */
export function remembered(): {
  agent: string;
  model: string;
  effort?: Effort | null;
  view?: SessionView;
} | null {
  const p = prefs();
  if (p.new_session === "fixed" && p.default_agent) return { agent: p.default_agent, model: p.default_model, view: p.default_view };
  try {
    return JSON.parse(localStorage.getItem(LAST_KEY) ?? "null");
  } catch {
    return null;
  }
}

function Icon(p: { d: string; size?: number }) {
  return (
    <svg
      width={p.size ?? 14}
      height={p.size ?? 14}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.9"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <path d={p.d} />
    </svg>
  );
}

const ICONS = {
  chevron: "m6 9 6 6 6-6",
  branch: "M6 3v12M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 9a9 9 0 0 1-9 9",
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z",
  attach: "m21.44 11.05-9.19 9.19a6 6 0 0 1-8.49-8.49l8.57-8.57A4 4 0 1 1 18 8.84l-8.59 8.57a2 2 0 0 1-2.83-2.83l8.49-8.48",
  image: "M3 6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2ZM9 11a2 2 0 1 0 0-4 2 2 0 0 0 0 4ZM21 16l-5.5-5.5L5 20",
  send: "M12 19V5M5 12l7-7 7 7",
  check: "m5 12 5 5 9-10",
  close: "M6 6l12 12M18 6 6 18",
  layers: "m12 3 9 5-9 5-9-5ZM3 13l9 5 9-5",
};

/** "new" gives the session a worktree and branch of its own; "branch" works on a chosen branch, in the checkout when it is the one checked out. */
type Workspace = "new" | "branch";

export function Composer() {
  const cur = activeSession();
  const last = remembered();
  const seed: ComposerSeed | null = st.seed ? JSON.parse(JSON.stringify(st.seed)) : null;
  const sideChat = !!seed?.workspaceId && st.sessions[seed.workspaceId]?.view === "chat";
  const [projectId, setProjectId] = createSignal(seed?.projectId ?? currentProject()?.id ?? "");
  const [workspace, setWorkspace] = createSignal<Workspace>(seed?.workspaceId || seed?.branch ? "branch" : "new");
  const [branch, setBranch] = createSignal(seed?.branch ?? "");
  const [base, setBase] = createSignal("");
  const [current, setCurrent] = createSignal<string | null>(null);
  const [git, setGit] = createSignal(true);
  const [legacy, setLegacy] = createSignal(false);
  const [extra, setExtra] = createSignal<Attachment[]>(seed?.attachments ?? []);
  const [branches, setBranches] = createSignal<string[]>([]);
  const [bq, setBq] = createSignal("");
  // Uninstalled agents stay pickable: the binary may live on a PATH the daemon does not see.
  const agents = createMemo(() => agentsOf(projectId()).filter(a=>!sideChat || a.chat).sort((a, b) => Number(b.installed !== false) - Number(a.installed !== false)));
  const [agent, setAgent] = createSignal(seed?.agent ?? last?.agent ?? agents()[0]?.name ?? "claude");
  const [model, setModel] = createSignal(seed?.agent ? (seed.model ?? "") : (last?.model ?? ""));
  const [selectedEffort, setEffort] = createSignal<Effort | null>(seed?.agent ? null : (last?.effort ?? null));
  const [prompt, setPrompt] = createSignal(seed?.prompt ?? "");
  const [view, setView] = createSignal<SessionView>(seed?.workspaceId || prefs().new_session !== "fixed" ? "chat" : last?.view ?? "chat");
  const [access, setAccess] = createSignal<Access>(DEFAULT_ACCESS);
  const images = usePending();
  const docs = usePendingFiles();
  let picker!: HTMLInputElement;
  let ta!: HTMLTextAreaElement;
  const [preview, setPreview] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [attachFails, setAttachFails] = createSignal(false);
  const [dragging, setDragging] = createSignal(false);

  const agentDef = createMemo(() => agents().find((a) => a.name === agent()));
  const effort = () => {
    const selected = selectedEffort();
    return selected && effortOptions(agentDef()?.chat, model()).includes(selected) ? selected : null;
  };
  const project = createMemo(() => st.projects.find((p) => p.id === projectId()));
  const groups = createMemo(() => groupProjects(st.projects, machineOf));
  const group = createMemo(() => groups().find((g) => g.projects.some((p) => p.id === projectId())));
  /** One project per machine: the repo can be added twice on one machine, but it runs in the same place. */
  const envs = createMemo(() => {
    const seen = new Map<string, Project>();
    for (const p of group()?.projects ?? []) {
      const m = machineOf(p.id) ?? "";
      if (!seen.has(m) || p.id === projectId()) seen.set(m, p);
    }
    return [...seen.values()];
  });
  const pickGroup = (key: string) => {
    const g = groups().find((x) => x.key === key);
    if (!g) return;
    const here = machineOf(projectId());
    setProjectId((g.projects.find((p) => machineOf(p.id) === here) ?? g.projects[0]).id);
  };
  const asChat = () => view() === "chat" && !!agentDef()?.chat;
  const remember = !seed || seed.useProjectPlacement;
  const preference = () => "saturn.autoChat." + group()?.key;
  const modes = [
    {id:"online", label:"Automatic", hint:"Balance across available online machines"},
    {id:"always", label:"Always on only", hint:"Balance only across machines that normally stay on"},
  ] as const;
  const [auto, setAuto] = createSignal<"online" | "always" | null>(null);
  const modeName = () => modes.find(m => m.id === auto())?.label;
  createEffect(on(() => group()?.key, () => {
    try {
      const mode = remember && localStorage.getItem(preference());
      setAuto(mode === "online" || mode === "always" ? mode : null);
    }
    catch { setAuto(null); }
  }));
  const canBalance = () => !seed?.workspaceId && asChat() && workspace() === "new" && !legacy();
  const automatic = () => auto() !== null && canBalance();
  const hosts = () => envs().filter(p => {
    const policy = placement(machineOf(p.id));
    return policy.enabled && connOf(p.id) === "open" && (auto() !== "always" || policy.alwaysOn);
  });
  let disposed = false;
  onCleanup(() => { disposed = true; });
  const close = () => setSt("composer", false);

  // The chat view shows images to the agent itself; anything else, or any file for a CLI, goes as a path.
  const addFiles = (files: File[]) => {
    const pics = asChat() ? files.filter((f) => IMAGE_TYPES.includes(f.type)) : [];
    if (pics.length) void images.add(pics);
    const rest = files.filter((f) => !pics.includes(f));
    if (rest.length) void docs.add(rest);
  };

  const lastFailed = createMemo(() => {
    if (!cur || cur.projectId !== projectId()) return null;
    return (st.runs[cur.id] ?? []).find((r) => r.status === "failed" || r.status === "error") ?? null;
  });

  const attachments = (): Attachment[] => {
    const r = lastFailed();
    if (!attachFails() || !r) return extra();
    const lines = r.failures.map((f) => `${f.file ?? "?"}:${f.line ?? ""} ${f.name} — ${f.message}`.trim());
    return [
      ...extra(),
      {
        kind: "test",
        label: `${r.name}: ${r.failed} failed`,
        value: `${r.command} failed in ${r.cwd}\n${lines.join("\n")}`,
      },
    ];
  };

  // Agents load after the composer can open, so the first model is filled in once they arrive.
  createEffect(
    on(agentDef, (def) => {
      if (!def) return;
      if (!model() && def.models.length) setModel(def.models[0]);
      else setModel(listedModel(def.models, model()));
    }),
  );
  // A project on another machine offers that machine's agents.
  createEffect(
    on(agents, (list) => {
      const a = list.find((x) => x.name === agent()) ?? list[0];
      if (!a || a.name === agent()) return;
      setAgent(a.name);
      setModel(a.models[0] ?? "");
      setEffort(null);
    }),
  );
  const pick = (a: string, m: string) => {
    if (a !== agent() || m !== model()) setEffort(null);
    setAgent(a);
    setModel(m);
  };

  createEffect(
    on(projectId, async (pid) => {
      if (!pid) return;
      setBranches([]);
      setBase("");
      const r = await call("projects.branches", { id: pid }).catch(() => null);
      if (!r || pid !== projectId()) return;
      setBranches(r.branches);
      setCurrent(r.current);
      setBase(r.default ?? r.current ?? "");
      setLegacy(r.default === undefined);
      const isGit = !!r.current || r.branches.length > 0;
      setGit(isGit);
      if (!isGit) setWorkspace("branch");
      if (!branch() || seed?.projectId !== pid) setBranch(r.current ?? "");
    }),
  );

  const place = () => {
    if (workspace() === "new")
      return { label: "New worktree", hint: "A worktree and branch of its own, named from the prompt, so it never shares a folder with another session" };
    const b = branch().trim();
    if (!b || b === current()) return { label: "Current checkout", hint: "Works in the project's own folder, next to anything else working there" };
    if (branches().includes(b)) return { label: `Worktree · ${b}`, hint: `Works in a worktree on ${b}, so the checkout stays as it is` };
    return { label: `New worktree · ${b}`, hint: `Creates ${b} in a hidden worktree and runs the repo's setup` };
  };
  /** A saturnd from before `worktree` would ignore it and work in the checkout, so it gets a branch name it understands. */
  const legacyBranch = () => {
    const words =
      prompt()
        .toLowerCase()
        .match(/[a-z0-9]+/g) ?? [];
    const name = `saturn/${words.slice(0, 5).join("-").slice(0, 40).replace(/-+$/, "") || "session"}`;
    let b = name;
    for (let n = 2; branches().includes(b); n++) b = `${name}-${n}`;
    return b;
  };
  /** Sessions still open on the branch this one would work on, which would then share its folder. */
  const sharing = createMemo(() => {
    if (workspace() === "new") return [];
    const b = branch().trim() || current();
    return Object.values(st.sessions).filter((s) => s.projectId === projectId() && !s.archived && s.status !== "exited" && s.branch === b);
  });
  const shownBranches = createMemo(() => {
    const q = bq().trim().toLowerCase();
    return branches().filter((b) => !q || b.toLowerCase().includes(q));
  });
  const fresh = () => {
    const q = bq().trim();
    return q && !branches().includes(q) ? q : null;
  };

  createEffect(() => {
    const a = agent();
    const m = model();
    const pr = prompt();
    const att = attachments();
    const acc = access();
    const reasoning = effort();
    if (asChat()) return;
    const machine = machineOf(projectId());
    let stale = false;
    const timer = setTimeout(async () => {
      const r = await callOn(machine, "compose.preview", {
        agent: a,
        model: m,
        prompt: pr,
        attachments: att,
        access: acc,
        effort: reasoning ?? undefined,
      }).catch((e: Error) => ({ display: e.message }));
      if (!stale) setPreview(r.display);
    }, 120);
    onCleanup(() => {
      stale = true;
      clearTimeout(timer);
    });
  });

  const grow = () => {
    ta.style.height = "auto";
    ta.style.height = `${Math.min(ta.scrollHeight, 320)}px`;
  };
  onMount(() =>
    requestAnimationFrame(() => {
      grow();
      ta.focus();
      ta.setSelectionRange(ta.value.length, ta.value.length);
    }),
  );
  onCleanup(() => setSt("seed", null));

  const ready = () => !busy() && (!automatic() || (!!base() && hosts().length > 0)) && !!agentDef() && (!sideChat || asChat()) && !!projectId() && (!!prompt().trim() || (asChat() && images.list().length > 0) || docs.list().length > 0);
  const start = async () => {
    const imgs = asChat() ? images.uploads() : [];
    const fs = docs.uploads();
    if (!ready() || (!prompt().trim() && !imgs.length && !fs.length)) return;
    setBusy(true);
    const chosen = { agent: agent(), model: model(), effort: effort(), view: view() };
    const balance = automatic();
    const pref = preference();
    const request = {
      projectId: projectId(),
      ...(workspace() !== "new"
        ? { branch: branch().trim() || undefined }
        : legacy()
          ? { branch: legacyBranch() }
          : { worktree: true, base: base() || undefined }),
      agent: chosen.agent,
      model: chosen.model,
      effort: chosen.effort ?? undefined,
      prompt: prompt(),
      attachments: attachments(),
      ...(imgs.length ? { images: imgs } : {}),
      ...(fs.length ? { files: fs } : {}),
      view: asChat() ? "chat" as const : "terminal" as const,
      access: agentDef()?.chat ? access() : undefined,
    };
    if (balance) {
      const destination = await attempt(chooseDestination(hosts(), chosen.agent, chosen.model, agentDef()!.chat!, base()));
      if (disposed || !destination) { setBusy(false); return; }
      request.projectId = destination;
    }
    const s = await attempt(call("compose.start", request));
    setBusy(false);
    if (!s) return;
    if (balance) {
      recordPlacement(request.projectId);
      toast("Chat started on " + machineName(request.projectId));
    }
    if (remember && canBalance()) {
      try {
        if (balance) localStorage.setItem(pref, auto()!);
        else localStorage.removeItem(pref);
      } catch {}
    }
    try {
      localStorage.setItem(LAST_KEY, JSON.stringify(chosen));
    } catch {}
    setSt("sessions", s.id, s);
    setSt("composer", false);
    if (seed?.workspaceId) attach(seed.workspaceId, s.id);
    else openSession(s.id);
  };

  const files = (e: DragEvent) => [...(e.dataTransfer?.files ?? [])];

  return (
    <div class="overlay top" onPointerDown={(e) => e.target === e.currentTarget && close()}>
      <section class="sheet new-session" aria-labelledby="composer-h">
        <div class="sheet-head">
          <h1 id="composer-h">{seed?.workspaceId && seed.projectId === projectId() ? sideChat ? "New side chat" : "New chat tab" : "New thread"}</h1>
          <p class="muted small">{sideChat ? "A separate conversation. Use Handoff to share selected messages with the main chat." : asChat() ? "A chat with the agent. Its own CLI is one switch away." : `Starts ${agent()}'s own CLI in a terminal.`}</p>
          <button class="icon-btn sheet-close" onClick={close} aria-label="Close" title="Close (Esc)">
            <Icon d={ICONS.close} size={14} />
          </button>
        </div>
        <div class="ns-inner" inert={busy()}>
          <div
            classList={{ "ns-card": true, dragging: dragging() }}
            onDragOver={(e) => {
              if (!e.dataTransfer?.types.includes("Files")) return;
              e.preventDefault();
              setDragging(true);
            }}
            onDragLeave={(e) => e.currentTarget === e.target && setDragging(false)}
            onDrop={(e) => {
              setDragging(false);
              const f = files(e);
              if (!f.length) return;
              e.preventDefault();
              addFiles(f);
            }}
          >
            <Show when={images.list().length || docs.list().length || extra().length || lastFailed()}>
              <div class="ns-attached">
                <PendingStrip images={images} />
                <Show when={docs.list().length || extra().length || lastFailed()}>
                  <div class="chips">
                    <FileChips files={docs} />
                    <For each={extra()}>
                      {(a) => (
                        <button class="chip on" onClick={() => setExtra(extra().filter((x) => x !== a))} title={`${a.value}\nClick to remove`}>
                          ✓ {a.label} ×
                        </button>
                      )}
                    </For>
                    <Show when={lastFailed()}>
                      <button classList={{ chip: true, on: attachFails() }} onClick={() => setAttachFails(!attachFails())}>
                        {attachFails() ? "✓ " : "+ "}Attach failing {lastFailed()!.name} ({lastFailed()!.failed})
                      </button>
                    </Show>
                  </div>
                </Show>
              </div>
            </Show>

            <textarea
              ref={ta}
              class="ns-prompt"
              rows={3}
              value={prompt()}
              aria-label="Prompt"
              placeholder={asChat() ? "Ask anything, or paste a screenshot" : "Ask anything"}
              onInput={(e) => {
                setPrompt(e.currentTarget.value);
                grow();
              }}
              onKeyDown={(e) => {
                if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
                e.preventDefault();
                void start();
              }}
              onPaste={(e) => {
                const f = [...(e.clipboardData?.files ?? [])];
                if (!f.length) return;
                e.preventDefault();
                addFiles(f);
              }}
            />

            <div class="ns-toolbar">
              <div class="ns-tools">
                <Show when={agentDef()?.chat}>
                  <Show when={!sideChat}>
                  <Segmented<SessionView>
                    label="Show as"
                    value={view()}
                    onChange={setView}
                    options={[
                      { id: "chat", label: "Chat" },
                      { id: "terminal", label: "Terminal" },
                    ]}
                  />
                  </Show>
                  <Popover
                    label="Access"
                    class={access() === "full" ? "warn" : ""}
                    title="What the agent may do without asking"
                    face={<span>{ACCESS.find((a) => a.value === access())?.label}</span>}
                  >
                    {(done) => (
                      <For each={ACCESS}>
                        {(a) => (
                          <button
                            role="menuitemradio"
                            aria-checked={access() === a.value}
                            classList={{
                              "ns-item": true,
                              "ns-desc": true,
                              on: access() === a.value,
                            }}
                            onClick={() => {
                              setAccess(a.value);
                              done();
                            }}
                          >
                            <span>
                              <b>{a.label}</b>
                              <span class="muted small">{a.title}</span>
                            </span>
                            <Show when={access() === a.value}>
                              <Icon d={ICONS.check} />
                            </Show>
                          </button>
                        )}
                      </For>
                    )}
                  </Popover>
                </Show>
              </div>

              <div class="ns-tools">
                <button class="ns-tool icon" onClick={() => picker.click()} aria-label="Attach files" title="Attach files (or paste or drop them)">
                  <Icon d={ICONS.attach} size={16} />
                </button>
                <input
                  ref={picker}
                  type="file"
                  multiple
                  hidden
                  onChange={(e) => {
                    addFiles([...(e.currentTarget.files ?? [])]);
                    e.currentTarget.value = "";
                    ta.focus();
                  }}
                />
                <ModelPicker agents={agents()} agent={agent()} model={model()} effort={effort()} pickModel={pick} pickEffort={setEffort} />
                <button class="ns-send" disabled={!ready()} onClick={() => void start()} aria-label="Start thread" title="Start (Enter)">
                  <Show when={busy()} fallback={<Icon d={ICONS.send} size={16} />}>
                    <span class="ns-spin" aria-hidden="true" />
                  </Show>
                </button>
              </div>
            </div>
          </div>

          <Show when={automatic()}>
            <p class="hint">
              {hosts().length ? modeName() + " · " + hosts().map(p => machineName(p.id)).join(", ") + ". Uses the destination’s copy of this branch." + (remember ? " Remembered for this project." : "") : "No matching machine online. Check Settings → Environments or choose a machine manually."}
            </p>
          </Show>
          <div class="ns-context">
            <label class="ns-tool ns-select" title="Project">
              <Icon d={ICONS.folder} />
              <select disabled={sideChat} value={group()?.key ?? ""} onChange={(e) => pickGroup(e.currentTarget.value)} aria-label="Project">
                <Show when={!groups().length}>
                  <option value="">No projects yet</option>
                </Show>
                <For each={groups()}>{(g) => <option value={g.key}>{g.name}</option>}</For>
              </select>
              <Icon d={ICONS.chevron} size={12} />
            </label>

            <Show when={group() && !sideChat}>
              <Popover
                label="Environment"
                title="The machine the session runs on"
                face={
                  <>
                    <Show when={!automatic()} fallback={<span>{modeName()}</span>}>
                      <span aria-hidden="true">{machineIcon(machineName(projectId()))}</span>
                      <span>{machineName(projectId())}</span>
                    </Show>
                  </>
                }
              >
                {(done) => (
                  <>
                    <For each={envs()}>
                      {(p) => (
                        <button
                          role="menuitemradio"
                          aria-checked={!automatic() && p.id === projectId()}
                          classList={{ "ns-item": true, "ns-desc": true, on: !automatic() && p.id === projectId() }}
                          onClick={() => {
                            setAuto(null);
                            setProjectId(p.id);
                            done();
                            ta.focus();
                          }}
                        >
                          <span>
                            <b>
                              {machineIcon(machineName(p.id))} {machineName(p.id)}
                            </b>
                            <span class="muted small mono">{p.repos[0]?.path}</span>
                          </span>
                          <Show when={!automatic() && p.id === projectId()}>
                            <Icon d={ICONS.check} />
                          </Show>
                        </button>
                      )}
                    </For>
                    <Show when={canBalance()}>
                      <For each={modes}>{mode => (
                        <button class="ns-item ns-desc" classList={{on:auto() === mode.id}} role="menuitemradio"
                          aria-checked={auto() === mode.id} onClick={() => {setAuto(mode.id); done(); ta.focus();}}>
                          <span><b>{mode.label}</b><span class="muted small">{mode.hint}</span></span>
                          <Show when={auto() === mode.id}><Icon d={ICONS.check} /></Show>
                        </button>
                      )}</For>
                    </Show>
                  </>
                )}
              </Popover>
            </Show>

            <Show when={project()}>
              <Popover
                label="Working directory"
                title={place().hint}
                onOpen={() => setBq("")}
                face={
                  <>
                    <Icon d={workspace() === "new" ? ICONS.layers : ICONS.branch} />
                    <span classList={{ "ns-place": true, fresh: place().label !== "Current checkout" }}>{place().label}</span>
                  </>
                }
              >
                {(done) => {
                  const choose = (w: Workspace, b = "") => {
                    setWorkspace(w);
                    if (w === "branch") setBranch(b);
                    done();
                    ta.focus();
                  };
                  const local = () => workspace() === "branch" && (!branch() || branch() === current());
                  return (
                    <>
                      <Show when={git()}>
                        <button
                          role="menuitemradio"
                          aria-checked={workspace() === "new"}
                          classList={{ "ns-item": true, "ns-desc": true, on: workspace() === "new" }}
                          onClick={() => choose("new")}
                        >
                          <span>
                            <b>New worktree</b>
                            <span class="muted small">A branch and folder of its own, named from the prompt</span>
                          </span>
                          <Show when={workspace() === "new"}>
                            <Icon d={ICONS.check} />
                          </Show>
                        </button>
                      </Show>
                      <button
                        role="menuitemradio"
                        aria-checked={local()}
                        classList={{ "ns-item": true, "ns-desc": true, on: local() }}
                        onClick={() => choose("branch", current() ?? "")}
                      >
                        <span>
                          <b>Current checkout</b>
                          <span class="muted small">
                            The project's own folder
                            <Show when={current()}>
                              , on <span class="mono">{current()}</span>
                            </Show>
                          </span>
                        </span>
                        <Show when={local()}>
                          <Icon d={ICONS.check} />
                        </Show>
                      </button>
                      <Show when={git()}>
                        <input
                          class="ns-branch-search"
                          ref={(el) => queueMicrotask(() => el.focus())}
                          value={bq()}
                          onInput={(e) => setBq(e.currentTarget.value)}
                          onKeyDown={(e) => {
                            if (e.key !== "Enter") return;
                            e.preventDefault();
                            const b = fresh() ?? shownBranches()[0];
                            if (b) choose("branch", b);
                          }}
                          placeholder="Or work on a branch: search, or name a new one"
                          aria-label="Search branches"
                          spellcheck={false}
                        />
                        <div class="ns-branches">
                          <Show when={fresh()}>
                            <button role="menuitem" class="ns-item" onClick={() => choose("branch", fresh()!)}>
                              <span>
                                Create <b class="mono">{fresh()}</b>
                              </span>
                              <span class="muted small">new worktree</span>
                            </button>
                          </Show>
                          <For each={shownBranches().filter((b) => b !== current())}>
                            {(b) => (
                              <button
                                role="menuitemradio"
                                aria-checked={workspace() === "branch" && branch() === b}
                                classList={{ "ns-item": true, on: workspace() === "branch" && branch() === b }}
                                onClick={() => choose("branch", b)}
                              >
                                <span class="mono">{b}</span>
                                <span class="muted small">worktree</span>
                              </button>
                            )}
                          </For>
                        </div>
                      </Show>
                    </>
                  );
                }}
              </Popover>
            </Show>

            <Show when={project() && workspace() === "new" && branches().length}>
              <Popover
                label="Start from"
                title="The branch the new worktree starts from"
                onOpen={() => setBq("")}
                face={
                  <span class="muted">
                    from <span class="mono">{base() || "HEAD"}</span>
                  </span>
                }
              >
                {(done) => (
                  <>
                    <input
                      class="ns-branch-search"
                      ref={(el) => queueMicrotask(() => el.focus())}
                      value={bq()}
                      onInput={(e) => setBq(e.currentTarget.value)}
                      onKeyDown={(e) => {
                        if (e.key !== "Enter" || !shownBranches().length) return;
                        e.preventDefault();
                        setBase(shownBranches()[0]);
                        done();
                      }}
                      placeholder="Search branches"
                      aria-label="Search branches"
                      spellcheck={false}
                    />
                    <div class="ns-branches">
                      <For each={shownBranches()}>
                        {(b) => (
                          <button
                            role="menuitemradio"
                            aria-checked={base() === b}
                            classList={{ "ns-item": true, on: base() === b }}
                            onClick={() => {
                              setBase(b);
                              done();
                              ta.focus();
                            }}
                          >
                            <span class="mono">{b}</span>
                            <Show when={b === current()}>
                              <span class="muted small">checked out</span>
                            </Show>
                          </button>
                        )}
                      </For>
                    </div>
                  </>
                )}
              </Popover>
            </Show>

            <span class="ns-hint muted">
              <Show when={sharing().length}>
                <span
                  class="ns-shared"
                  title={sharing()
                    .map((x) => x.title)
                    .join("\n")}
                >
                  {sharing().length === 1 ? `“${sharing()[0].title}” works in this folder too` : `${sharing().length} threads work in this folder too`}
                </span>
              </Show>
              <Show
                when={!sharing().length && !asChat() && preview()}
                fallback={<Show when={!sharing().length}>Enter to start · Shift+Enter for a new line</Show>}
              >
                <span class="mono ns-preview" title={preview()}>
                  {preview()}
                </span>
              </Show>
            </span>
          </div>
        </div>
      </section>
    </div>
  );
}
