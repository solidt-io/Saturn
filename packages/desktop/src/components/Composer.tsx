import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import { DEFAULT_ACCESS } from "@saturn/protocol";
import type { Access, Attachment, SessionView } from "@saturn/protocol";
import { activeSession, agentsOf, attempt, call, callOn, currentProject, machineOf, openSession, setSt, st } from "../state.ts";
import type { ComposerSeed } from "../state.ts";
import { IMAGE_TYPES, PendingStrip, usePending } from "./Images.tsx";
import { FileChips, usePendingFiles } from "./Files.tsx";
import { Segmented } from "../ui/Segmented.tsx";
import { prefs } from "../prefs.ts";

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

/** What a new session starts with: the last one's agent, model and view, or the ones fixed in Settings › Thread. */
export function remembered(): {
  agent: string;
  model: string;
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
};

/** A button with a menu below it that closes on outside clicks and on Escape without closing the composer. */
export function Popover(p: { class?: string; label: string; title?: string; face: JSX.Element; children: (close: () => void) => JSX.Element; onOpen?: () => void }) {
  const [open, setOpen] = createSignal(false);
  const [up, setUp] = createSignal(false);
  let root!: HTMLDivElement;
  const close = () => setOpen(false);
  const outside = (e: PointerEvent) => !root.contains(e.target as Node) && close();
  const esc = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    close();
  };
  createEffect(() => {
    if (!open()) return;
    setUp(window.innerHeight - root.getBoundingClientRect().bottom < 380);
    p.onOpen?.();
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("keydown", esc);
    onCleanup(() => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("keydown", esc);
    });
  });
  return (
    <div class="ns-pop-root" ref={root} data-popover={open() ? "open" : undefined}>
      <button
        class={`ns-tool ${p.class ?? ""}`}
        aria-haspopup="menu"
        aria-expanded={open()}
        aria-label={p.label}
        title={p.title}
        onClick={() => setOpen(!open())}
      >
        {p.face}
        <Icon d={ICONS.chevron} size={12} />
      </button>
      <Show when={open()}>
        <div classList={{ "ns-pop": true, up: up() }} role="menu" aria-label={p.label}>
          {p.children(close)}
        </div>
      </Show>
    </div>
  );
}

export function Composer() {
  const cur = activeSession();
  const last = remembered();
  const seed: ComposerSeed | null = st.seed ? JSON.parse(JSON.stringify(st.seed)) : null;
  const [projectId, setProjectId] = createSignal(seed?.projectId ?? currentProject()?.id ?? "");
  const [branch, setBranch] = createSignal(seed ? (seed.branch ?? "") : (cur?.branch ?? ""));
  const [current, setCurrent] = createSignal<string | null>(null);
  const [extra, setExtra] = createSignal<Attachment[]>(seed?.attachments ?? []);
  const [branches, setBranches] = createSignal<string[]>([]);
  const [bq, setBq] = createSignal("");
  // Uninstalled agents stay pickable: the binary may live on a PATH the daemon does not see.
  const agents = createMemo(() => [...agentsOf(projectId())].sort((a, b) => Number(b.installed !== false) - Number(a.installed !== false)));
  const [agent, setAgent] = createSignal(seed?.agent ?? last?.agent ?? agents()[0]?.name ?? "claude");
  const [model, setModel] = createSignal(seed?.agent ? (seed.model ?? "") : (last?.model ?? ""));
  const [prompt, setPrompt] = createSignal(seed?.prompt ?? "");
  const [view, setView] = createSignal<SessionView>(last?.view ?? "chat");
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
  const project = createMemo(() => st.projects.find((p) => p.id === projectId()));
  const asChat = () => view() === "chat" && !!agentDef()?.chat;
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
      if (def && !model() && def.models.length) setModel(def.models[0]);
    }),
  );
  // A project on another machine offers that machine's agents.
  createEffect(
    on(agents, (list) => {
      const a = list.find((x) => x.name === agent()) ?? list[0];
      if (!a || a.name === agent()) return;
      setAgent(a.name);
      setModel(a.models[0] ?? "");
    }),
  );
  const pick = (a: string, m: string) => {
    setAgent(a);
    setModel(m);
  };

  createEffect(
    on(projectId, async (pid) => {
      if (!pid) return;
      const r = await call("projects.branches", { id: pid }).catch(() => null);
      if (!r) return;
      setBranches(r.branches);
      setCurrent(r.current);
      const keep = seed ? seed.projectId === pid : cur?.projectId === pid;
      if (!branch() || !keep) setBranch(r.current ?? "");
    }),
  );

  const place = () => {
    const b = branch().trim();
    if (!b || b === current()) return { label: "Local", hint: "Works in the project's own checkout" };
    if (branches().includes(b))
      return {
        label: "Worktree",
        hint: `Works in a worktree on ${b}, so the checkout stays as it is`,
      };
    return {
      label: "New worktree",
      hint: `Creates ${b} in a hidden worktree and runs the repo's setup`,
    };
  };
  const shownBranches = createMemo(() => {
    const q = bq().trim().toLowerCase();
    return branches().filter((b) => !q || b.toLowerCase().includes(q));
  });
  const fresh = () => {
    const q = bq().trim();
    return q && !branches().includes(q) ? q : null;
  };

  let timer: ReturnType<typeof setTimeout> | undefined;
  createEffect(() => {
    const a = agent();
    const m = model();
    const pr = prompt();
    const att = attachments();
    const acc = access();
    if (asChat()) return;
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const r = await callOn(machineOf(projectId()), "compose.preview", {
        agent: a,
        model: m,
        prompt: pr,
        attachments: att,
        access: acc,
      }).catch((e: Error) => ({ display: e.message }));
      setPreview(r.display);
    }, 120);
  });
  onCleanup(() => clearTimeout(timer));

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

  const ready = () => !busy() && !!projectId() && (!!prompt().trim() || (asChat() && images.list().length > 0) || docs.list().length > 0);
  const start = async () => {
    const imgs = asChat() ? images.uploads() : [];
    const fs = docs.uploads();
    if (busy() || (!prompt().trim() && !imgs.length && !fs.length) || !projectId()) return;
    setBusy(true);
    const s = await attempt(
      call("compose.start", {
        projectId: projectId(),
        branch: branch().trim() || undefined,
        agent: agent(),
        model: model(),
        prompt: prompt(),
        attachments: attachments(),
        ...(imgs.length ? { images: imgs } : {}),
        ...(fs.length ? { files: fs } : {}),
        view: asChat() ? "chat" : "terminal",
        access: agentDef()?.chat ? access() : undefined,
      }),
    );
    setBusy(false);
    if (!s) return;
    try {
      localStorage.setItem(LAST_KEY, JSON.stringify({ agent: agent(), model: model(), view: view() }));
    } catch {}
    setSt("sessions", s.id, s);
    setSt("composer", false);
    openSession(s.id);
  };

  const files = (e: DragEvent) => [...(e.dataTransfer?.files ?? [])];

  return (
    <div class="overlay top" onPointerDown={(e) => e.target === e.currentTarget && close()}>
      <section class="sheet new-session" aria-labelledby="composer-h">
        <div class="sheet-head">
          <h1 id="composer-h">New session</h1>
          <p class="muted small">{asChat() ? "A chat with the agent. Its own CLI is one switch away." : `Starts ${agent()}'s own CLI in a terminal.`}</p>
          <button class="icon-btn sheet-close" onClick={close} aria-label="Close" title="Close (Esc)">
            <Icon d={ICONS.close} size={14} />
          </button>
        </div>
        <div class="ns-inner">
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
                <Popover
                  label="Agent and model"
                  title="Agent and model"
                  face={
                    <span class="ns-agent">
                      <b>{agent()}</b>
                      <span class="muted">{model() || "default"}</span>
                    </span>
                  }
                >
                  {(done) => (
                    <>
                      <For each={agents()}>
                        {(a) => (
                          <div class="ns-group">
                            <div class="ns-group-head">
                              <span>{a.name}</span>
                              <Show when={a.installed === false}>
                                <span class="muted" title={`${a.name} was not found on the daemon's PATH`}>
                                  not installed
                                </span>
                              </Show>
                              <Show when={a.chat}>
                                <span class="muted">chat</span>
                              </Show>
                            </div>
                            <For each={a.models.length ? a.models : [""]}>
                              {(m) => {
                                const on = () => agent() === a.name && model() === m;
                                return (
                                  <button
                                    role="menuitemradio"
                                    aria-checked={on()}
                                    aria-label={`${a.name} ${m || "default"}`}
                                    classList={{
                                      "ns-item": true,
                                      on: on(),
                                      muted: a.installed === false,
                                    }}
                                    onClick={() => {
                                      pick(a.name, m);
                                      done();
                                    }}
                                  >
                                    <span>{m || "default model"}</span>
                                    <Show when={on()}>
                                      <Icon d={ICONS.check} />
                                    </Show>
                                  </button>
                                );
                              }}
                            </For>
                          </div>
                        )}
                      </For>
                      <label class="ns-other">
                        <span class="muted small">Other {agent()} model</span>
                        <input
                          value={agentDef()?.models.includes(model()) ? "" : model()}
                          onInput={(e) => setModel(e.currentTarget.value)}
                          onKeyDown={(e) => e.key === "Enter" && done()}
                          placeholder={agentDef()?.models.length ? "model id" : "default"}
                          aria-label="Other model"
                          spellcheck={false}
                        />
                      </label>
                    </>
                  )}
                </Popover>

                <Show when={agentDef()?.chat}>
                  <Segmented<SessionView>
                    label="Show as"
                    value={view()}
                    onChange={setView}
                    options={[
                      { id: "chat", label: "Chat" },
                      { id: "terminal", label: "Terminal" },
                    ]}
                  />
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
                <button class="ns-send" disabled={!ready()} onClick={() => void start()} aria-label="Start session" title="Start (Enter)">
                  <Show when={busy()} fallback={<Icon d={ICONS.send} size={16} />}>
                    <span class="ns-spin" aria-hidden="true" />
                  </Show>
                </button>
              </div>
            </div>
          </div>

          <div class="ns-context">
            <label class="ns-tool ns-select" title="Project">
              <Icon d={ICONS.folder} />
              <select value={projectId()} onChange={(e) => setProjectId(e.currentTarget.value)} aria-label="Project">
                <Show when={!st.projects.length}>
                  <option value="">No projects yet</option>
                </Show>
                <For each={st.projects}>{(p) => <option value={p.id}>{machineOf(p.id) ? `${p.name} · ${machineOf(p.id)}` : p.name}</option>}</For>
              </select>
              <Icon d={ICONS.chevron} size={12} />
            </label>

            <Show when={project()}>
              <Popover
                label="Branch"
                title={place().hint}
                onOpen={() => setBq("")}
                face={
                  <>
                    <Icon d={ICONS.branch} />
                    <span class="mono">{branch() || current() || "no branch"}</span>
                    <span
                      classList={{
                        "ns-place": true,
                        fresh: place().label !== "Local",
                      }}
                    >
                      {place().label}
                    </span>
                  </>
                }
              >
                {(done) => {
                  const choose = (b: string) => {
                    setBranch(b);
                    done();
                    ta.focus();
                  };
                  return (
                    <>
                      <input
                        class="ns-branch-search"
                        ref={(el) => queueMicrotask(() => el.focus())}
                        value={bq()}
                        onInput={(e) => setBq(e.currentTarget.value)}
                        onKeyDown={(e) => {
                          if (e.key !== "Enter") return;
                          e.preventDefault();
                          const b = fresh() ?? shownBranches()[0];
                          if (b) choose(b);
                        }}
                        placeholder="Search branches, or name a new one"
                        aria-label="Search branches"
                        spellcheck={false}
                      />
                      <div class="ns-branches">
                        <Show when={fresh()}>
                          <button role="menuitem" class="ns-item" onClick={() => choose(fresh()!)}>
                            <span>
                              Create <b class="mono">{fresh()}</b>
                            </span>
                            <span class="muted small">new worktree</span>
                          </button>
                        </Show>
                        <For each={shownBranches()}>
                          {(b) => (
                            <button
                              role="menuitemradio"
                              aria-checked={branch() === b}
                              classList={{
                                "ns-item": true,
                                on: branch() === b,
                              }}
                              onClick={() => choose(b)}
                            >
                              <span class="mono">{b}</span>
                              <span class="muted small">{b === current() ? "checked out" : "worktree"}</span>
                            </button>
                          )}
                        </For>
                      </div>
                    </>
                  );
                }}
              </Popover>
            </Show>

            <span class="ns-hint muted">
              <Show when={!asChat() && preview()} fallback={<>Enter to start · Shift+Enter for a new line</>}>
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
