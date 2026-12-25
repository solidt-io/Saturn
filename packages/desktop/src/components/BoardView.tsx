import { openSettings } from "./SettingsView.tsx";
import { DesignCanvas } from "./Design.tsx";
import { HubIssues } from "./Hub.tsx";
import { For, Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import { BOARD_COLUMNS } from "@saturn/protocol";
import type { BoardStatus, BoardTask, Subtask, TaskPr } from "@saturn/protocol";
import { attempt, call, currentProject, loadBoard, localProjects, machineOf, openSession, phase, setSt, st, toast } from "../state.ts";
import { type Phase, phaseDot, phaseLabel } from "../phase.ts";
import { ago, shortPath } from "../format.ts";
import { Markdown } from "./Markdown.tsx";
import { listedModel } from "./ModelPicker.tsx";
import { remembered } from "./Composer.tsx";
import { openLink } from "../browser.ts";

const LABEL: Record<BoardStatus, string> = {
  backlog: "Backlog",
  ready: "Ready",
  doing: "Doing",
  blocked: "Blocked",
  review: "Review",
  ci: "CI",
  mergeable: "Mergeable",
  done: "Done",
};
const DONE_SHOWN = 12;
const FILTER_KEY = "saturn.board.project";

/** Subtasks waiting for the user to tick them off, across the board. */
export function boardBadge(): number {
  return st.board.reduce((n, t) => n + t.subtasks.filter((s) => s.review).length + (t.status === "review" ? 1 : 0), 0);
}

/** Escape closes this dialog only; its data-escape="self" keeps the app from also leaving the board. */
function onEscape(f: () => void): void {
  const key = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopImmediatePropagation();
    f();
  };
  window.addEventListener("keydown", key, true);
  onCleanup(() => window.removeEventListener("keydown", key, true));
}

/** What the pull request waits for, in the words a card has room for. */
function prState(pr: TaskPr): { dot: string; text: string } {
  if (pr.draft) return { dot: "dot-off", text: "draft" };
  if (pr.ci === "failure") return { dot: "dot-bad", text: "checks failed" };
  if (pr.ci === "pending") return { dot: "dot-busy", text: "checks running" };
  if (pr.review === "changes") return { dot: "dot-bad", text: "changes requested" };
  if (pr.review === "required") return { dot: "", text: "needs review" };
  return { dot: "dot-ok", text: pr.review === "approved" ? "approved" : "checks passed" };
}

function PrChip(p: { pr: TaskPr }) {
  const s = () => prState(p.pr);
  return (
    <span class="board-pr" title={`${p.pr.repo}#${p.pr.number}: ${p.pr.title}`}>
      <span class={`dot ${s().dot}`} aria-hidden="true" />#{p.pr.number} {s().text}
    </span>
  );
}

function count(t: BoardTask, ...phases: Phase[]): number {
  return t.subtasks.filter((x) => {
    const s = x.sessionId ? st.sessions[x.sessionId] : undefined;
    return s && phases.includes(phase(s));
  }).length;
}

function projectName(id: string): string {
  return st.projects.find((p) => p.id === id)?.name ?? "removed project";
}

/** The description without the checklist, which the subtask list already shows. */
function description(body: string): string {
  const out: string[] = [];
  let skipDeeper = -1;
  for (const line of body.split("\n")) {
    const indent = line.length - line.trimStart().length;
    if (skipDeeper >= 0 && line.trim() && indent > skipDeeper) continue;
    skipDeeper = -1;
    if (/^\s*[-*+] \[[ xX]\] /.test(line)) {
      skipDeeper = indent;
      continue;
    }
    if (/^#{2,}\s+subtasks\s*$/i.test(line.trim())) continue;
    out.push(line);
  }
  return out
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function Card(p: { task: BoardTask; all: boolean; onOpen: () => void }) {
  const t = () => p.task;
  const done = () => t().subtasks.filter((s) => s.done).length;
  const review = () => t().subtasks.filter((s) => s.review).length;
  return (
    <button
      class="board-card"
      draggable={true}
      onDragStart={(e) => {
        e.dataTransfer?.setData("text/plain", t().ref);
        if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
      }}
      onClick={() => p.onOpen()}
      aria-label={`Task: ${t().title}`}
    >
      <span class="board-card-title">{t().title}</span>
      <span class="board-card-meta">
        <Show when={p.all}>
          <span class="chip">{projectName(t().projectId)}</span>
        </Show>
        <Show when={t().subtasks.length}>
          <span title="Subtasks done">
            {done()}/{t().subtasks.length}
          </span>
        </Show>
        <Show when={count(t(), "approval", "question")}>
          <span class="board-working board-waiting" title="Agents waiting on an approval or an answer">
            <span class="dot dot-wait" aria-hidden="true" />
            {count(t(), "approval", "question")} waiting on you
          </span>
        </Show>
        <Show when={count(t(), "working")}>
          <span class="board-working" title="Agents working on it now">
            <span class="dot dot-busy" aria-hidden="true" />
            {count(t(), "working")} working
          </span>
        </Show>
        <Show when={review()}>
          <span class="board-review">{review()} to review</span>
        </Show>
        <Show when={t().pr}>{(pr) => <PrChip pr={pr()} />}</Show>
      </span>
      <Show when={t().waitingOn.length}>
        <span class="board-wait">waits for {t().waitingOn.join(", ")}</span>
      </Show>
    </button>
  );
}

function SendRow(p: { task: BoardTask; sub: Subtask; onDone: () => void }) {
  const agents = createMemo(() => st.agents.filter((a) => a.chat && a.installed !== false));
  const last = remembered();
  const first = agents().find((a) => a.name === last?.agent) ?? agents()[0];
  const [agent, setAgent] = createSignal(first?.name ?? "");
  const [model, setModel] = createSignal(first?.name === last?.agent ? listedModel(first.models, last?.model ?? "") : (first?.models[0] ?? ""));
  const [branch, setBranch] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const def = () => st.agents.find((a) => a.name === agent());
  const send = async () => {
    setBusy(true);
    const r = await attempt(
      call("board.send", { ref: p.task.ref, index: p.sub.index, agent: agent(), model: model() || undefined, branch: branch().trim() || undefined }),
    );
    setBusy(false);
    if (!r) return;
    setSt("sessions", r.session.id, r.session);
    toast(`Sent to ${agent()}`);
    p.onDone();
  };
  return (
    <div class="board-send">
      <Show when={agents().length} fallback={<span class="muted small">No chat agent is installed, so none can report back.</span>}>
        <select
          value={agent()}
          onChange={(e) => {
            setAgent(e.currentTarget.value);
            setModel(def()?.models[0] ?? "");
          }}
          aria-label="Agent"
        >
          <For each={agents()}>{(a) => <option value={a.name}>{a.name}</option>}</For>
        </select>
        <Show when={def()?.models.length}>
          <select value={model()} onChange={(e) => setModel(e.currentTarget.value)} aria-label="Model">
            <For each={def()!.models}>{(m) => <option value={m}>{m}</option>}</For>
          </select>
        </Show>
        <input value={branch()} onInput={(e) => setBranch(e.currentTarget.value)} placeholder="branch (optional)" spellcheck={false} aria-label="Branch" />
        <button class="btn primary" disabled={busy() || !agent()} onClick={() => void send()}>
          Start
        </button>
      </Show>
      <button class="btn" onClick={() => p.onDone()}>
        Cancel
      </button>
    </div>
  );
}

function SubtaskRow(p: { task: BoardTask; sub: Subtask; close: () => void }) {
  const [sending, setSending] = createSignal(false);
  const session = () => (p.sub.sessionId ? st.sessions[p.sub.sessionId] : undefined);
  const live = () => !!session() && !session()!.archived;
  const tick = (done: boolean) => void attempt(call("board.subtask", { ref: p.task.ref, index: p.sub.index, done }));
  return (
    <li classList={{ "board-sub": true, done: p.sub.done }}>
      <div class="board-sub-line">
        <input type="checkbox" checked={p.sub.done} onChange={(e) => tick(e.currentTarget.checked)} aria-label={`Done: ${p.sub.text}`} />
        <span class="board-sub-text">{p.sub.text}</span>
        <Show when={p.sub.review}>
          <span class="board-review">review</span>
          <button class="btn small" onClick={() => tick(true)}>
            Approve
          </button>
        </Show>
        <Show when={live()}>
          <button
            class="btn small"
            onClick={() => {
              p.close();
              openSession(session()!.id);
            }}
            title={`${session()!.agent ?? "agent"} · ${phaseLabel(phase(session()!), session()!, st.live[session()!.id])}`}
          >
            <span class={`dot ${phaseDot(phase(session()!))}`} aria-hidden="true" />
            Open
          </button>
        </Show>
        <Show when={!p.sub.done && !live() && !sending()}>
          <button class="btn small" onClick={() => setSending(true)}>
            Send to agent
          </button>
        </Show>
        <button
          class="icon-btn"
          title="Remove subtask"
          aria-label={`Remove ${p.sub.text}`}
          onClick={() => void attempt(call("board.subtask", { ref: p.task.ref, index: p.sub.index, remove: true }))}
        >
          ×
        </button>
      </div>
      <Show when={p.sub.notes.length}>
        <div class="board-notes">
          <For each={p.sub.notes}>{(n) => <div>{n}</div>}</For>
        </div>
      </Show>
      <Show when={sending()}>
        <SendRow task={p.task} sub={p.sub} onDone={() => setSending(false)} />
      </Show>
    </li>
  );
}

function TaskModal(p: { at: string; close: () => void }) {
  const t = createMemo(() => st.board.find((x) => x.ref === p.at));
  const [editing, setEditing] = createSignal(false);
  const [draft, setDraft] = createSignal("");
  const [adding, setAdding] = createSignal("");
  const [deleting, setDeleting] = createSignal(false);
  const update = (patch: { title?: string; status?: BoardStatus; body?: string; blockedBy?: string[]; addSubtasks?: string[]; pr?: string }) =>
    attempt(call("board.update", { ref: p.at, ...patch }));
  const refs = createMemo(() => st.board.map((x) => x.ref).filter((r) => r !== p.at));
  onEscape(() => (editing() ? setEditing(false) : p.close()));

  return (
    <div class="overlay top" data-escape="self" onClick={(e) => e.target === e.currentTarget && p.close()}>
      <Show when={t()} fallback={<div class="modal">This task is gone.</div>}>
        <div class="modal wide board-modal" role="dialog" aria-modal="true" aria-label={t()!.title}>
          <div class="modal-head">
            <input
              class="board-title-input"
              value={t()!.title}
              onChange={(e) => e.currentTarget.value.trim() && void update({ title: e.currentTarget.value })}
              onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
              aria-label="Title"
            />
          </div>
          <div class="board-facts">
            <label class="field">
              <span>Status</span>
              <select value={t()!.status} onChange={(e) => void update({ status: e.currentTarget.value as BoardStatus })}>
                <For each={BOARD_COLUMNS}>{(c) => <option value={c}>{LABEL[c]}</option>}</For>
              </select>
            </label>
            <label class="field grow">
              <span>Waits for</span>
              <input
                value={t()!.blockedBy.join(", ")}
                list="board-refs"
                placeholder="project/task, …"
                spellcheck={false}
                onChange={(e) =>
                  void update({
                    blockedBy: e.currentTarget.value
                      .split(",")
                      .map((x) => x.trim())
                      .filter(Boolean),
                  })
                }
              />
              <datalist id="board-refs">
                <For each={refs()}>{(r) => <option value={r} />}</For>
              </datalist>
            </label>
            <div class="field">
              <span>Project</span>
              <span class="board-fact">{projectName(t()!.projectId)}</span>
            </div>
          </div>
          <Show when={t()!.waitingOn.length}>
            <div class="board-wait">Waiting for {t()!.waitingOn.join(", ")} to be done.</div>
          </Show>
          <div class="board-facts">
            <label class="field">
              <span>Pull request</span>
              <input
                class="board-pr-input"
                value=""
                placeholder={t()!.pr ? "Another number or URL" : "Number or URL"}
                spellcheck={false}
                onChange={(e) => {
                  const el = e.currentTarget;
                  if (el.value.trim()) void update({ pr: el.value.trim() }).then((r) => r && (el.value = ""));
                }}
              />
            </label>
            <div class="field grow">
              <span>&nbsp;</span>
              <Show
                when={t()!.pr}
                fallback={<span class="board-fact muted small">None open. Saturn finds it from the branch an agent worked on, or the one named here.</span>}
              >
                {(pr) => (
                  <span class="board-fact board-pr-line">
                    <PrChip pr={pr()} />
                    <button class="linkish small" onClick={() => openLink(pr().url)}>
                      Open {pr().repo}#{pr().number}
                    </button>
                    <button class="linkish small" onClick={() => void update({ pr: "" })} title="Find it from the branch again">
                      Unlink
                    </button>
                  </span>
                )}
              </Show>
            </div>
          </div>

          <div class="label">Subtasks</div>
          <ul class="board-subs">
            <For each={t()!.subtasks}>{(s) => <SubtaskRow task={t()!} sub={s} close={p.close} />}</For>
          </ul>
          <input
            value={adding()}
            onInput={(e) => setAdding(e.currentTarget.value)}
            onKeyDown={async (e) => {
              if (e.key !== "Enter" || !adding().trim()) return;
              const r = await update({ addSubtasks: [adding()] });
              if (r) setAdding("");
            }}
            placeholder="Add a subtask and press Enter"
            aria-label="New subtask"
          />

          <div class="label board-desc-head">
            Description
            <Show when={!editing()}>
              <button
                class="linkish"
                onClick={() => {
                  setDraft(t()!.body);
                  setEditing(true);
                }}
              >
                Edit
              </button>
            </Show>
          </div>
          <Show
            when={editing()}
            fallback={
              <Show when={description(t()!.body)} fallback={<p class="muted small">No description yet.</p>}>
                <div class="board-desc">
                  <Markdown text={description(t()!.body)} />
                </div>
              </Show>
            }
          >
            <textarea
              class="code board-editor"
              value={draft()}
              onInput={(e) => setDraft(e.currentTarget.value)}
              rows={14}
              spellcheck={false}
              aria-label="Markdown"
            />
            <div class="modal-actions">
              <button class="btn" onClick={() => setEditing(false)}>
                Cancel
              </button>
              <button
                class="btn primary"
                onClick={async () => {
                  if (await update({ body: draft() })) setEditing(false);
                }}
              >
                Save
              </button>
            </div>
          </Show>

          <div class="sheet-foot">
            <Show
              when={deleting()}
              fallback={
                <button class="btn danger" onClick={() => setDeleting(true)}>
                  Delete…
                </button>
              }
            >
              <span class="small">Delete the task file?</span>
              <button class="btn" onClick={() => setDeleting(false)}>
                Cancel
              </button>
              <button
                class="btn danger"
                onClick={async () => {
                  const ok = await attempt(call("board.remove", { ref: p.at }));
                  if (ok !== undefined) p.close();
                }}
              >
                Delete
              </button>
            </Show>
            <span class="grow board-path" title={t()!.path}>
              {shortPath(t()!.path, st.hello?.home)} · changed {ago(t()!.updatedAt)}
            </span>
            <button class="btn primary" onClick={() => p.close()}>
              Done
            </button>
          </div>
        </div>
      </Show>
    </div>
  );
}

function NewTask(p: { projectId: string; close: (ref?: string) => void }) {
  const [title, setTitle] = createSignal("");
  const [projectId, setProjectId] = createSignal((machineOf(p.projectId) ? "" : p.projectId) || localProjects().find((x) => x.id !== "wiki")?.id || "");
  const [status, setStatus] = createSignal<BoardStatus>("backlog");
  const [subs, setSubs] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const create = async () => {
    setBusy(true);
    const t = await attempt(
      call("board.create", {
        project: projectId(),
        title: title(),
        status: status(),
        subtasks: subs()
          .split("\n")
          .map((x) => x.trim())
          .filter(Boolean),
      }),
    );
    setBusy(false);
    if (t) p.close(t.ref);
  };
  onEscape(() => p.close());
  return (
    <div class="overlay top" data-escape="self" onClick={(e) => e.target === e.currentTarget && p.close()}>
      <div class="modal" role="dialog" aria-modal="true" aria-labelledby="new-task-h">
        <div class="modal-head">
          <h2 id="new-task-h">New task</h2>
        </div>
        <label class="field">
          <span>Title</span>
          <input value={title()} onInput={(e) => setTitle(e.currentTarget.value)} ref={(el) => setTimeout(() => el.focus())} />
        </label>
        <div class="field-row">
          <label class="field">
            <span>Project</span>
            <select value={projectId()} onChange={(e) => setProjectId(e.currentTarget.value)}>
              <For each={localProjects()}>{(x) => <option value={x.id}>{x.name}</option>}</For>
            </select>
          </label>
          <label class="field">
            <span>Column</span>
            <select value={status()} onChange={(e) => setStatus(e.currentTarget.value as BoardStatus)}>
              <option value="backlog">Backlog</option>
              <option value="ready">Ready</option>
              <option value="doing">Doing</option>
            </select>
          </label>
        </div>
        <label class="field">
          <span>Subtasks, one per line (optional)</span>
          <textarea value={subs()} onInput={(e) => setSubs(e.currentTarget.value)} rows={4} />
        </label>
        <div class="modal-actions">
          <button class="btn" onClick={() => p.close()}>
            Cancel
          </button>
          <button class="btn primary" disabled={busy() || !title().trim() || !projectId()} onClick={() => void create()}>
            Create
          </button>
        </div>
      </div>
    </div>
  );
}

export function BoardView() {
  const [design,setDesign]=createSignal(false);
  const [available, setAvailable] = createSignal(false);
  const [shared, setShared] = createSignal(false);
  onMount(() => void call("hub.settings", {}).then(s => setAvailable(s.enabled || !!s.joined)).catch(() => {}));
  return <Show when={design()} fallback={<Show when={shared()} fallback={<LocalBoard design={()=>setDesign(true)} available={available()} open={() => setShared(true)} />}>
    <HubIssues close={() => setShared(false)} />
  </Show>}><DesignCanvas back={()=>setDesign(false)}/></Show>;
}

function LocalBoard(props: {design:()=>void; available: boolean; open: () => void}) {
  const saved = (() => {
    try {
      return localStorage.getItem(FILTER_KEY) ?? "";
    } catch {
      return "";
    }
  })();
  const [project, setProject] = createSignal(saved && st.projects.some((p) => p.id === saved) ? saved : "");
  const [open, setOpen] = createSignal<string | null>(null);
  const [creating, setCreating] = createSignal(false);
  const [allDone, setAllDone] = createSignal(false);
  const [over, setOver] = createSignal<BoardStatus | null>(null);

  const pick = (id: string) => {
    setProject(id);
    try {
      localStorage.setItem(FILTER_KEY, id);
    } catch {}
  };
  const tasks = createMemo(() => st.board.filter((t) => !project() || t.projectId === project()));
  const column = (c: BoardStatus) => {
    const list = tasks()
      .filter((t) => t.column === c)
      .sort((a, b) => b.updatedAt - a.updatedAt);
    return c === "done" && !allDone() ? list.slice(0, DONE_SHOWN) : list;
  };
  const doneCount = () => tasks().filter((t) => t.column === "done").length;

  const drop = async (c: BoardStatus, ref: string) => {
    const t = st.board.find((x) => x.ref === ref);
    if (!t || t.status === c) return;
    const r = await attempt(call("board.update", { ref, status: c }));
    if (r && r.column !== c) toast(`Moved to ${LABEL[c]}, but it still waits for ${r.waitingOn.join(", ")}`);
  };

  const onFocus = () => loadBoard();
  onMount(() => {
    loadBoard();
    window.addEventListener("focus", onFocus);
  });
  onCleanup(() => window.removeEventListener("focus", onFocus));

  return (
    <div class="page board-page">
      <div class="page-head">
        <h1>Tasks</h1>
        <span class="muted">Local · Markdown</span>
        <button class="btn" disabled={!st.projects.length} onClick={props.design}>Design canvas</button>
        <Show when={props.available} fallback={
          <button class="btn" onClick={() => openSettings("environments")}>Set up shared tasks</button>
        }>
          <button class="btn" onClick={props.open}>Shared tasks</button>
        </Show>
        <select value={project()} onChange={(e) => pick(e.currentTarget.value)} aria-label="Project">
          <option value="">All projects</option>
          <For each={localProjects()}>{(p) => <option value={p.id}>{p.name}</option>}</For>
        </select>
        <button class="btn primary" onClick={() => setCreating(true)} disabled={!st.projects.length}>
          New task
        </button>
      </div>
      <div class="board">
        <For each={BOARD_COLUMNS}>
          {(c) => (
            <section
              classList={{ "board-col": true, over: over() === c }}
              aria-label={LABEL[c]}
              onDragOver={(e) => {
                e.preventDefault();
                setOver(c);
              }}
              onDragLeave={(e) => e.currentTarget === e.target && setOver(null)}
              onDrop={(e) => {
                e.preventDefault();
                setOver(null);
                const ref = e.dataTransfer?.getData("text/plain");
                if (ref) void drop(c, ref);
              }}
            >
              <h2 class="board-col-head">
                {LABEL[c]}
                <span class="muted">{c === "done" ? doneCount() : column(c).length}</span>
              </h2>
              <div class="board-cards">
                <For each={column(c)}>{(t) => <Card task={t} all={!project()} onOpen={() => setOpen(t.ref)} />}</For>
                <Show when={c === "done" && doneCount() > DONE_SHOWN}>
                  <button class="linkish small" onClick={() => setAllDone(!allDone())}>
                    {allDone() ? "Show fewer" : `Show all ${doneCount()}`}
                  </button>
                </Show>
              </div>
            </section>
          )}
        </For>
      </div>
      <Show when={!st.board.length}>
        <p class="hint">
          Each task is a markdown file in the project's wiki folder (<code>tasks/</code>), with its subtasks as a checklist. Send a subtask to an agent and it
          reports back here for you to review. Agents can read and add tasks through Saturn's MCP tools.
        </p>
      </Show>
      <Show when={open()}>
        <TaskModal at={open()!} close={() => setOpen(null)} />
      </Show>
      <Show when={creating()}>
        <NewTask
          projectId={project() || currentProject()?.id || ""}
          close={(ref) => {
            setCreating(false);
            if (ref) {
              loadBoard();
              setOpen(ref);
            }
          }}
        />
      </Show>
    </div>
  );
}
