import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import type { Access, Attachment, SessionView } from "@saturn/protocol";
import { activeSession, attempt, call, currentProject, openSession, setSt, st, toast } from "../state.ts";
import type { ComposerSeed } from "../state.ts";
import { IMAGE_ACCEPT, PendingStrip, imageFiles, usePending } from "./Images.tsx";

const LAST_KEY = "saturn.composer";

function remembered(): { agent: string; model: string; view?: SessionView; access?: Access } | null {
  try {
    return JSON.parse(localStorage.getItem(LAST_KEY) ?? "null");
  } catch {
    return null;
  }
}

export function Composer() {
  const cur = activeSession();
  const last = remembered();
  const seed: ComposerSeed | null = st.seed ? JSON.parse(JSON.stringify(st.seed)) : null;
  const [projectId, setProjectId] = createSignal(seed?.projectId ?? currentProject()?.id ?? "");
  const [branch, setBranch] = createSignal(seed ? (seed.branch ?? "") : (cur?.branch ?? ""));
  const [extra, setExtra] = createSignal<Attachment[]>(seed?.attachments ?? []);
  const [branches, setBranches] = createSignal<string[]>([]);
  // Uninstalled agents stay pickable: the binary may live on a PATH the daemon does not see.
  const agents = createMemo(() => [...st.agents].sort((a, b) => Number(b.installed !== false) - Number(a.installed !== false)));
  const [agent, setAgent] = createSignal(seed?.agent ?? last?.agent ?? agents()[0]?.name ?? "claude");
  const [model, setModel] = createSignal(seed?.agent ? (seed.model ?? "") : (last?.model ?? ""));
  const [prompt, setPrompt] = createSignal(seed?.prompt ?? "");
  const [view, setView] = createSignal<SessionView>(last?.view ?? "chat");
  const [access, setAccess] = createSignal<Access>(last?.access ?? "ask");
  const images = usePending();
  let picker!: HTMLInputElement;
  const addImages = (files: File[]) => {
    if (!files.length) return;
    if (asChat()) void images.add(files);
    else toast("Images go with the chat view; a CLI in a terminal takes its prompt as text", "error");
  };
  const [preview, setPreview] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [attachFails, setAttachFails] = createSignal(false);
  let ta!: HTMLTextAreaElement;

  const agentDef = createMemo(() => st.agents.find((a) => a.name === agent()));
  const project = createMemo(() => st.projects.find((p) => p.id === projectId()));
  const asChat = () => view() === "chat" && !!agentDef()?.chat;

  const lastFailed = createMemo(() => {
    if (!cur || cur.projectId !== projectId()) return null;
    return (st.runs[cur.id] ?? []).find((r) => r.status === "failed" || r.status === "error") ?? null;
  });

  const attachments = (): Attachment[] => {
    const r = lastFailed();
    if (!attachFails() || !r) return extra();
    const lines = r.failures.map((f) => `${f.file ?? "?"}:${f.line ?? ""} ${f.name} — ${f.message}`.trim());
    return [...extra(), { kind: "test", label: `${r.name}: ${r.failed} failed`, value: `${r.command} failed in ${r.cwd}\n${lines.join("\n")}` }];
  };

  createEffect(
    on(agent, (_, prev) => {
      const def = agentDef();
      if (!def) return;
      if (prev === undefined) {
        if (!model() && def.models.length) setModel(def.models[0]);
        return;
      }
      setModel(def.models[0] ?? "");
    }),
  );

  createEffect(
    on(projectId, async (pid) => {
      if (!pid) return;
      const r = await call("projects.branches", { id: pid }).catch(() => null);
      if (!r) return;
      setBranches(r.branches);
      const keep = seed ? seed.projectId === pid : cur?.projectId === pid;
      if (!branch() || !keep) setBranch(r.current ?? "");
    }),
  );

  let timer: ReturnType<typeof setTimeout> | undefined;
  createEffect(() => {
    const a = agent();
    const m = model();
    const pr = prompt();
    const att = attachments();
    const acc = access();
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const r = await call("compose.preview", { agent: a, model: m, prompt: pr, attachments: att, access: acc }).catch((e: Error) => ({ display: e.message }));
      setPreview(r.display.length > 400 ? r.display.slice(0, 400) + "…" : r.display);
    }, 120);
  });

  onMount(() =>
    requestAnimationFrame(() => {
      ta.focus();
      ta.setSelectionRange(ta.value.length, ta.value.length);
    }),
  );
  onCleanup(() => setSt("seed", null));

  const start = async () => {
    const imgs = asChat() ? images.uploads() : [];
    if (busy() || (!prompt().trim() && !imgs.length) || !projectId()) return;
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
        view: asChat() ? "chat" : "terminal",
        access: agentDef()?.chat ? access() : undefined,
      }),
    );
    setBusy(false);
    if (!s) return;
    try {
      localStorage.setItem(LAST_KEY, JSON.stringify({ agent: agent(), model: model(), view: view(), access: access() }));
    } catch {}
    setSt("sessions", s.id, s);
    setSt("composer", false);
    openSession(s.id);
  };

  return (
    <div class="overlay" onClick={(e) => e.target === e.currentTarget && setSt("composer", false)}>
      <div class="modal composer" role="dialog" aria-modal="true" aria-labelledby="composer-h">
        <div class="modal-head">
          <h2 id="composer-h">New session</h2>
          <span class="muted small">{asChat() ? "A chat with the agent; its CLI is one switch away" : "Starts the agent's own CLI in a terminal"}</span>
        </div>

        <div class="field-row">
          <label class="field">
            <span>Project</span>
            <select value={projectId()} onChange={(e) => setProjectId(e.currentTarget.value)}>
              <For each={st.projects}>{(p) => <option value={p.id}>{p.name}</option>}</For>
            </select>
          </label>
          <label class="field grow">
            <span>Branch</span>
            <input
              list="composer-branches"
              value={branch()}
              onInput={(e) => setBranch(e.currentTarget.value)}
              placeholder="current branch, or a new name"
              spellcheck={false}
            />
            <datalist id="composer-branches">
              <For each={branches()}>{(b) => <option value={b} />}</For>
            </datalist>
          </label>
        </div>
        <Show when={project() && branch() && !branches().includes(branch())}>
          <div class="hint">New branch: Saturn creates it in a hidden worktree and runs the repo's setup.</div>
        </Show>

        <div class="field">
          <span>Agent</span>
          <div class="pills" role="radiogroup" aria-label="Agent">
            <For each={agents()}>
              {(a) => (
                <button
                  role="radio"
                  aria-checked={agent() === a.name}
                  classList={{ pill: true, on: agent() === a.name, muted: a.installed === false }}
                  title={a.installed === false ? `${a.name} was not found on the daemon's PATH` : undefined}
                  onClick={() => setAgent(a.name)}
                >
                  {a.name}
                  <Show when={a.installed === false}>
                    <span class="small"> · not installed</span>
                  </Show>
                </button>
              )}
            </For>
          </div>
        </div>

        <div class="field">
          <span>Model</span>
          <div class="pills" role="radiogroup" aria-label="Model">
            <For each={agentDef()?.models ?? []}>
              {(m) => (
                <button role="radio" aria-checked={model() === m} classList={{ pill: true, on: model() === m }} onClick={() => setModel(m)}>
                  {m}
                </button>
              )}
            </For>
            <input
              class="pill-input"
              value={agentDef()?.models.includes(model()) ? "" : model()}
              onInput={(e) => setModel(e.currentTarget.value)}
              placeholder={agentDef()?.models.length ? "other…" : "default"}
              aria-label="Other model"
              spellcheck={false}
            />
          </div>
        </div>

        <Show when={agentDef()?.chat}>
          <div class="field-row">
            <div class="field">
              <span>Show as</span>
              <div class="seg" role="radiogroup" aria-label="Show as">
                <button role="radio" aria-checked={view() === "chat"} classList={{ on: view() === "chat" }} onClick={() => setView("chat")}>
                  Chat
                </button>
                <button role="radio" aria-checked={view() === "terminal"} classList={{ on: view() === "terminal" }} onClick={() => setView("terminal")}>
                  Terminal
                </button>
              </div>
            </div>
            <div class="field">
              <span>Access</span>
              <div class="seg" role="radiogroup" aria-label="Access">
                <button
                  role="radio"
                  aria-checked={access() === "ask"}
                  classList={{ on: access() === "ask" }}
                  onClick={() => setAccess("ask")}
                  title="Works in the checkout and asks before anything else"
                >
                  Ask first
                </button>
                <button
                  role="radio"
                  aria-checked={access() === "full"}
                  classList={{ on: access() === "full" }}
                  onClick={() => setAccess("full")}
                  title="Runs commands and edits files without asking"
                >
                  Full access
                </button>
              </div>
            </div>
          </div>
        </Show>

        <label class="field">
          <span>Prompt</span>
          <textarea
            ref={ta}
            rows={7}
            value={prompt()}
            onInput={(e) => setPrompt(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                e.preventDefault();
                void start();
              }
            }}
            placeholder="What should the agent do?"
            onPaste={(e) => {
              const files = imageFiles(e.clipboardData?.files);
              if (!files.length) return;
              e.preventDefault();
              addImages(files);
            }}
            onDragOver={(e) => e.dataTransfer?.types.includes("Files") && e.preventDefault()}
            onDrop={(e) => {
              const files = imageFiles(e.dataTransfer?.files);
              if (!files.length) return;
              e.preventDefault();
              addImages(files);
            }}
          />
        </label>
        <Show when={asChat()}>
          <div class="composer-images">
            <PendingStrip images={images} />
            <button class="linkish small" onClick={() => picker.click()}>
              Attach images
            </button>
            <span class="small muted">or paste or drop them in the prompt</span>
            <input
              ref={picker}
              type="file"
              accept={IMAGE_ACCEPT}
              multiple
              hidden
              onChange={(e) => {
                addImages(imageFiles(e.currentTarget.files));
                e.currentTarget.value = "";
              }}
            />
          </div>
        </Show>

        <Show when={extra().length || lastFailed()}>
          <div class="chips">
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

        <Show when={!asChat()}>
          <div class="preview">
            <span class="muted">runs</span> <code>{preview()}</code>
          </div>
        </Show>

        <div class="modal-actions">
          <button class="btn" onClick={() => setSt("composer", false)}>
            Cancel
          </button>
          <button class="btn primary" disabled={busy() || (!prompt().trim() && !(asChat() && images.list().length)) || !projectId()} onClick={() => void start()}>
            Start <kbd>Ctrl ↵</kbd>
          </button>
        </div>
      </div>
    </div>
  );
}
