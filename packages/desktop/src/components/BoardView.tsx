import { defaultModel } from "../favorites.ts";
import { Documents } from "../spaces/Documents.tsx";
import { projectColor, setProjectColor } from "../projectColors.ts";
import { ProjectPicker, Swatches } from "./ProjectPicker.tsx";
import { openSettings } from "./SettingsView.tsx";
import { Icon } from "../ui/Icon.tsx";
import { showMenu } from "../ui/Menu.tsx";
import {
  PriorityIcon,
  TypeIcon,
  TaskTags,
  TaskFields,
  TaskHistory,
  StatusChip,
  priorities,
  color,
  localDate,
  capital,
} from "./TaskFields.tsx";
import type { TaskProperties, Params } from "@saturn/protocol";
import { HubIssues } from "./Hub.tsx";
import { For, Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import { BOARD_COLUMNS } from "@saturn/protocol";
import type { BoardStatus, BoardTask, Subtask, TaskPr } from "@saturn/protocol";
import {
  attempt,
  call,
  currentProject,
  loadBoard,
  localProjects,
  machineOf,
  openSession,
  phase,
  setSt,
  st,
  toast,
} from "../state.ts";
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
    if (e.key !== "Escape" || document.querySelector("dialog[open], [data-popover=open]")) return;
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
      aria-pressed={open() === t().ref}
      onKeyDown={(e) => moveKey(e, t())}
      draggable={true}
      onDragStart={(e) => {
        e.dataTransfer?.setData("text/plain", t().ref);
        if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
      }}
      onClick={() => p.onOpen()}
      aria-label={`Task: ${t().title}`}
    >
      <span class="task-key">
        <TypeIcon value={t().workType} />
        <span>{t().id}</span>
        <Show when={favorites().includes(t().ref)}>
          <Icon name="pin" size={12} />
        </Show>
      </span>
      <span class="board-card-title">{t().title}</span>
      <span class="board-card-meta">
        <TaskTags task={t()} />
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
  const [model, setModel] = createSignal(
    first?.name === last?.agent ? listedModel(first.models, last?.model ?? "") : defaultModel(first),
  );
  const [branch, setBranch] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const def = () => st.agents.find((a) => a.name === agent());
  const send = async () => {
    setBusy(true);
    const r = await attempt(
      call("board.send", {
        ref: p.task.ref,
        index: p.sub.index,
        agent: agent(),
        model: model() || undefined,
        branch: branch().trim() || undefined,
      }),
    );
    setBusy(false);
    if (!r) return;
    setSt("sessions", r.session.id, r.session);
    toast(`Sent to ${agent()}`);
    p.onDone();
  };
  return (
    <div class="board-send">
      <Show
        when={agents().length}
        fallback={<span class="muted small">No chat agent is installed, so none can report back.</span>}
      >
        <select
          value={agent()}
          onChange={(e) => {
            setAgent(e.currentTarget.value);
            setModel(defaultModel(def()));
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
        <input
          value={branch()}
          onInput={(e) => setBranch(e.currentTarget.value)}
          placeholder="branch (optional)"
          spellcheck={false}
          aria-label="Branch"
        />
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
        <input
          type="checkbox"
          checked={p.sub.done}
          onChange={(e) => tick(e.currentTarget.checked)}
          aria-label={`Done: ${p.sub.text}`}
        />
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

// Selecting another card unmounts the panel. Keep unfinished Markdown in this window.
const drafts = new Map<string, { base: string; body: string }>();
function TaskPanel(p: { at: string; close: () => void }) {
  const t = createMemo(() => st.board.find((x) => x.ref === p.at));
  const previous = drafts.get(p.at);
  const [editing, setEditing] = createSignal(!!previous);
  const [draft, setDraft] = createSignal(previous?.body ?? "");
  const [base, setBase] = createSignal(previous?.base ?? "");
  const finishEdit = () => {
    drafts.delete(p.at);
    setEditing(false);
  };
  const [adding, setAdding] = createSignal("");
  const [deleting, setDeleting] = createSignal(false);
  const [history, setHistory] = createSignal(false);
  const update = (patch: Params<"board.update">) => attempt(call("board.update", { ...patch, ref: p.at }));
  const refs = createMemo(() => st.board.map((x) => x.ref).filter((r) => r !== p.at));
  onEscape(() => (editing() && !history() ? finishEdit() : p.close()));

  return (
    <aside class="task-panel" data-escape="self" role="dialog" aria-label={t()?.title ?? "Task"}>
      <div class="task-panel-head">
        <button aria-pressed={!history()} onClick={() => setHistory(false)}>
          <Icon name="task" size={14} />
          Details
        </button>
        <button aria-pressed={history()} onClick={() => setHistory(true)}>
          <Icon name="history" size={14} />
          History
        </button>
        <span class="grow" />
        <button disabled={editing()} onClick={() => navigate("Docs", undefined, p.at)}>
          <Icon name="wiki" size={14} />
          Linked docs
        </button>
        <button class="icon-btn" aria-label="Close task" onClick={p.close}>
          <Icon name="x" />
        </button>
      </div>
      <Show when={t()} fallback={<div class="hint">Loading task…</div>}>
        <div class="board-modal">
          <div class="task-key">
            <TypeIcon value={t()!.workType} />
            {t()!.ref}
          </div>
          <Show when={!history()} fallback={<TaskHistory task={t()!} />}>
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
                <span class="field-title">
                  <StatusChip name={t()!.status} />
                  Status
                </span>
                <select
                  value={t()!.status}
                  onChange={(e) => void update({ status: e.currentTarget.value as BoardStatus })}
                >
                  <For each={BOARD_COLUMNS}>{(c) => <option value={c}>{LABEL[c]}</option>}</For>
                </select>
              </label>
              <label class="field grow">
                <span class="field-title">
                  <Icon name="link" size={14} />
                  Waits for
                </span>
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
                <span class="field-title">
                  <Icon name="folder" size={14} />
                  Project
                </span>
                <span class="board-fact">{projectName(t()!.projectId)}</span>
              </div>
            </div>
            <TaskFields value={t()!} project={t()!.projectId} update={(patch) => void update(patch)} />
            <Show when={t()!.waitingOn.length}>
              <div class="board-wait">Waiting for {t()!.waitingOn.join(", ")} to be done.</div>
            </Show>
            <div class="board-facts">
              <label class="field">
                <span class="field-title">
                  <Icon name="forge" size={14} />
                  Pull request
                </span>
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
                  fallback={
                    <span class="board-fact muted small">
                      None open. Saturn finds it from the branch an agent worked on, or the one named here.
                    </span>
                  }
                >
                  {(pr) => (
                    <span class="board-fact board-pr-line">
                      <PrChip pr={pr()} />
                      <button class="linkish small" onClick={() => openLink(pr().url)}>
                        Open {pr().repo}#{pr().number}
                      </button>
                      <button
                        class="linkish small"
                        onClick={() => void update({ pr: "" })}
                        title="Find it from the branch again"
                      >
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
                    setBase(t()!.body);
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
                onInput={(e) => {
                  const body = e.currentTarget.value;
                  setDraft(body);
                  if (body === base()) drafts.delete(p.at);
                  else drafts.set(p.at, { base: base(), body });
                }}
                rows={14}
                spellcheck={false}
                aria-label="Markdown"
              />
              <Show when={base() !== t()!.body}>
                <p role="alert">
                  This task changed while you were editing. Copy your draft, then cancel and reopen the editor to see
                  the latest version.
                </p>
              </Show>
              <div class="modal-actions">
                <button class="btn" onClick={finishEdit}>
                  Cancel
                </button>
                <button
                  class="btn primary"
                  disabled={base() !== t()!.body}
                  onClick={async () => {
                    if (await update({ body: draft() })) finishEdit();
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
                    if (ok !== undefined) {
                      drafts.delete(p.at);
                      p.close();
                    }
                  }}
                >
                  Delete
                </button>
              </Show>
              <button class="btn" onClick={() => favorite(p.at)}>
                {favorites().includes(p.at) ? "Unfavorite" : "Favorite"}
              </button>
              <button class="btn" onClick={() => build(t()!)}>
                Build
              </button>
              <span class="grow board-path" title={t()!.path}>
                {shortPath(t()!.path, st.hello?.home)} · changed {ago(t()!.updatedAt)}
              </span>
              <button class="btn primary" onClick={() => p.close()}>
                Done
              </button>
            </div>
          </Show>
        </div>
      </Show>
    </aside>
  );
}

function NewTask(p: { status: BoardStatus; projectId: string; close: (task?: BoardTask) => void }) {
  const [title, setTitle] = createSignal("");
  const [projectId, setProjectId] = createSignal(
    (machineOf(p.projectId) ? "" : p.projectId) || localProjects().find((x) => x.id !== "wiki")?.id || "",
  );
  const [status, setStatus] = createSignal<BoardStatus>(p.status);
  const [fields, setFields] = createSignal<TaskProperties>({
    priority: priorities.includes(priorityFilter()) ? priorityFilter() : undefined,
    module: facet()?.type === "module" ? facet()!.name : undefined,
    labels: facet()?.type === "label" ? [facet()!.name] : [],
  });
  const [subs, setSubs] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const create = async () => {
    setBusy(true);
    const t = await attempt(
      call("board.create", {
        ...fields(),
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
    if (t) p.close(t);
  };
  onEscape(() => p.close());
  return (
    <div class="overlay top" data-escape="self" onClick={(e) => e.target === e.currentTarget && p.close()}>
      <div class="modal new-task-form" role="dialog" aria-modal="true" aria-labelledby="new-task-h">
        <div class="modal-head">
          <h2 class="field-title" id="new-task-h">
            <span class="space-icon">
              <Icon name="task" />
            </span>
            New task
          </h2>
        </div>
        <label class="field">
          <span class="field-title">
            <Icon name="task" size={14} />
            Title
          </span>
          <input
            value={title()}
            onInput={(e) => setTitle(e.currentTarget.value)}
            ref={(el) => setTimeout(() => el.focus())}
          />
        </label>
        <div class="field-row">
          <label class="field">
            <span class="field-title">
              <Icon name="folder" size={14} />
              Project
            </span>
            <select value={projectId()} onChange={(e) => setProjectId(e.currentTarget.value)}>
              <For each={localProjects()}>{(x) => <option value={x.id}>{x.name}</option>}</For>
            </select>
          </label>
          <label class="field">
            <span class="field-title">
              <Icon name="lanes" size={14} />
              Column
            </span>
            <select value={status()} onChange={(e) => setStatus(e.currentTarget.value as BoardStatus)}>
              <For each={BOARD_COLUMNS.filter((c) => c !== "done")}>{(c) => <option value={c}>{LABEL[c]}</option>}</For>
            </select>
          </label>
        </div>
        <TaskFields
          fresh
          value={fields()}
          project={projectId()}
          update={(patch) => setFields((old) => ({ ...old, ...patch }))}
        />
        <label class="field">
          <span class="field-title">
            <Icon name="rows" size={14} />
            Subtasks, one per line (optional)
          </span>
          <textarea value={subs()} onInput={(e) => setSubs(e.currentTarget.value)} rows={4} />
        </label>
        <div class="modal-actions">
          <button class="btn" onClick={() => p.close()}>
            Cancel
          </button>
          <button
            class="btn primary"
            disabled={busy() || !title().trim() || !projectId()}
            onClick={() => void create()}
          >
            Create
          </button>
        </div>
      </div>
    </div>
  );
}

type Facet = { type: "module" | "label"; name: string };
type Section = "Docs" | "Overview" | "Work items" | "Areas" | "Labels";
const [section, setSection] = createSignal<Section>("Work items");
const [facet, setFacet] = createSignal<Facet>();
const [docTask, setDocTask] = createSignal<string>();
const [shared, setShared] = createSignal(false);
const [available, setAvailable] = createSignal(false);
const [priorityFilter, setPriorityFilter] = createSignal("");
const [sort, setSort] = createSignal("Recently updated");
const [showAll, setShowAll] = createSignal(localStorage.getItem("saturn.tasks.allColumns") === "true");
const tint = () => projectColor(project());
export const taskProject = () => project();
function navigate(next: Section, filter?: Facet, docRef?: string) {
  setShared(false);
  setDocTask(docRef);
  setInbox(false);
  setOpen(null);
  setFacet(filter);
  setQuery("");
  setPriorityFilter("");
  setSection(next);
}
type TaskView = {
  facet?: Facet;
  priority?: string;
  sort?: string;
  name: string;
  project: string;
  inbox: boolean;
  board: boolean;
  query: string;
};
function savedList<T>(key: string): T[] {
  try {
    const list = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
}
const [project, setProject] = createSignal(localStorage.getItem(FILTER_KEY) ?? "");
const [inbox, setInbox] = createSignal(false);
const [query, setQuery] = createSignal("");
const [kanban, setKanban] = createSignal(localStorage.getItem("saturn.tasks.layout") !== "list");
const [views, setViews] = createSignal(savedList<TaskView>("saturn.tasks.views"));
const [favorites, setFavorites] = createSignal(savedList<string>("saturn.tasks.favorites"));
const [open, setOpen] = createSignal<string | null>(null);
function pick(id: string, review = false) {
  navigate("Work items");
  setProject(id);
  if (id) setSt("focusProject", id);
  setInbox(review);
  setQuery("");
  localStorage.setItem(FILTER_KEY, id);
}
function layout(board: boolean) {
  setKanban(board);
  localStorage.setItem("saturn.tasks.layout", board ? "board" : "list");
}
function favorite(ref: string) {
  const next = favorites().includes(ref) ? favorites().filter((x) => x !== ref) : [...favorites(), ref];
  localStorage.setItem("saturn.tasks.favorites", JSON.stringify(setFavorites(next)));
}
function build(t: BoardTask) {
  setOpen(null);
  setSt({
    composer: true,
    seed: {
      projectId: t.projectId,
      agent: null,
      model: null,
      branch: null,
      prompt: [t.title, t.body, "Task " + t.ref].join("\n\n"),
      attachments: [],
    },
  });
}
function needsReview(t: BoardTask) {
  return t.status === "review" || t.subtasks.some((s) => s.review);
}

const scoped = () => st.board.filter((t) => !project() || t.projectId === project());
function groups(tasks: BoardTask[], type: Facet["type"]) {
  const result = new Map<string, BoardTask[]>();
  for (const t of tasks)
    for (const name of type === "label" ? (t.labels ?? []) : t.module ? [t.module] : []) {
      const list = result.get(name) ?? [];
      list.push(t);
      result.set(name, list);
    }
  return [...result].sort(([a], [b]) => a.localeCompare(b));
}
function inspect(t: BoardTask) {
  if (open() === t.ref) return;
  setOpen(t.ref);
}
function GroupIcon(p: { type: Facet["type"]; name: string }) {
  return p.type === "module" ? (
    <Icon name="cube" size={14} />
  ) : (
    <i class="task-dot" style={{ background: color(p.name) }} />
  );
}
export function TaskNavigation() {
  const [name, setName] = createSignal("");
  const save = (next: TaskView[]) => localStorage.setItem("saturn.tasks.views", JSON.stringify(setViews(next)));
  const items = createMemo(scoped);
  const links = [
    ["Overview", "overview"],
    ["Work items", "lanes"],
    ["Docs", "wiki"],
    ["Areas", "cube"],
    ["Labels", "tag"],
  ] as const;
  const searching = () => !shared() && section() === "Work items";
  return (
    <div class="task-nav" style={{ "--space": tint() }}>
      <button class="navlink to-threads" onClick={() => setSt("view", "terminal")}>
        <Icon name="back" />
        Threads
      </button>
      <ProjectPicker id={project()} pick={pick} />
      <label class="task-search">
        <Icon name="search" size={14} />
        <input
          aria-label="Search tasks"
          placeholder="Search work items"
          value={query()}
          onInput={(e) => {
            const value = e.currentTarget.value;
            if (!searching()) navigate("Work items");
            setQuery(value);
          }}
        />
        <Show when={query()}>
          <button aria-label="Clear search" onClick={() => setQuery("")}>
            <Icon name="x" size={13} />
          </button>
        </Show>
      </label>
      <For each={links}>
        {([text, icon]) => (
          <button
            class="navlink"
            classList={{ on: !shared() && !inbox() && !facet() && section() === text }}
            onClick={() => navigate(text)}
          >
            <Icon name={icon} />
            <span class="navlink-label">{text}</span>
            <Show when={text === "Work items"}>
              <small>{items().length}</small>
            </Show>
          </button>
        )}
      </For>
      <button class="navlink" classList={{ on: inbox() && !shared() }} onClick={() => pick(project(), true)}>
        <Icon name="archive" />
        <span class="navlink-label">Inbox</span>
        <small>{items().filter(needsReview).length}</small>
      </button>
      <For each={["module", "label"] as const}>
        {(type) => {
          const list = createMemo(() => groups(items(), type));
          return (
            <Show when={list().length}>
              <details open>
                <summary>{type === "module" ? "Areas" : "Labels"}</summary>
                <For each={list()}>
                  {([name, rows]) => (
                    <button
                      class="navlink"
                      classList={{ on: !shared() && facet()?.type === type && facet()?.name === name }}
                      onClick={() => navigate("Work items", { type, name })}
                    >
                      <GroupIcon name={name} type={type} />
                      <span class="navlink-label">{name}</span>
                      <small>{rows.length}</small>
                    </button>
                  )}
                </For>
              </details>
            </Show>
          );
        }}
      </For>
      <Show when={items().some((t) => favorites().includes(t.ref))}>
        <details open>
          <summary>Pinned</summary>
          <For each={items().filter((t) => favorites().includes(t.ref))}>
            {(t) => (
              <button
                class="navlink"
                onClick={() => {
                  navigate("Work items");
                  inspect(t);
                }}
              >
                <Icon name="pin" size={13} />
                <span class="navlink-label">{t.title}</span>
              </button>
            )}
          </For>
        </details>
      </Show>
      <details open={views().length > 0}>
        <summary>Saved views</summary>
        <For each={views()}>
          {(v) => (
            <div class="saved-task-view">
              <button
                class="navlink"
                onClick={() => {
                  pick(v.project, v.inbox);
                  layout(v.board);
                  setQuery(v.query);
                  setFacet(v.facet);
                  setPriorityFilter(v.priority ?? "");
                  setSort(v.sort ?? "Recently updated");
                }}
              >
                <span class="navlink-label">{v.name}</span>
              </button>
              <button
                class="icon-btn"
                aria-label={"Remove " + v.name}
                onClick={() => save(views().filter((x) => x !== v))}
              >
                <Icon name="x" size={13} />
              </button>
            </div>
          )}
        </For>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!name().trim()) return;
            save([
              ...views(),
              {
                name: name().trim(),
                project: project(),
                inbox: inbox(),
                board: kanban(),
                query: query(),
                facet: facet(),
                priority: priorityFilter(),
                sort: sort(),
              },
            ]);
            setName("");
          }}
        >
          <input placeholder="Save current view as…" value={name()} onInput={(e) => setName(e.currentTarget.value)} />
          <Show when={name().trim()}>
            <button class="btn">Save view</button>
          </Show>
        </form>
      </details>
      <div class="space-bottom">
        <button
          class="navlink"
          classList={{ on: shared() }}
          onClick={() => (available() ? setShared(true) : openSettings("environments"))}
        >
          <Icon name="globe" />
          {available() ? "Shared tasks" : "Set up shared tasks"}
        </button>
        <Swatches value={tint()} choose={(index) => setProjectColor(project(), index)} />
      </div>
    </div>
  );
}

const mainColumns: BoardStatus[] = ["backlog", "doing", "review", "done"];
function columns() {
  return BOARD_COLUMNS.filter((c) => showAll() || mainColumns.includes(c) || scoped().some((t) => t.column === c));
}
async function move(t: BoardTask, c: BoardStatus) {
  if (t.status === c) return;
  const result = await attempt(call("board.update", { ref: t.ref, status: c }));
  if (result && result.column !== c)
    toast(
      result.waitingOn.length
        ? "Waiting for " + result.waitingOn.join(", ")
        : "Pull request status keeps this task in " + LABEL[result.column],
    );
}
function moveKey(e: KeyboardEvent, t: BoardTask) {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
  const list = columns();
  const next =
    e.key === "Enter"
      ? "done"
      : e.key === "["
        ? list[list.indexOf(t.column) - 1]
        : e.key === "]"
          ? list[list.indexOf(t.column) + 1]
          : null;
  if (!next) return;
  e.preventDefault();
  e.stopPropagation();
  void move(t, next);
}
function Progress(p: { rows: BoardTask[] }) {
  const done = () => p.rows.filter((t) => t.column === "done").length;
  return (
    <div class="task-progress">
      <progress value={done()} max={p.rows.length || 1} />
      <span>
        {done()} / {p.rows.length} done
      </span>
    </div>
  );
}
function Summary(p: { items: BoardTask[]; create: () => void }) {
  const type = () => (section() === "Areas" ? "module" : "label");
  const week = new Date();
  week.setDate(week.getDate() + 7);
  const summary = () => [
    { name: "Overdue", rows: p.items.filter((t) => t.due && t.due < localDate() && t.column !== "done") },
    {
      name: "Next 7 days",
      rows: p.items.filter((t) => t.due && t.due >= localDate() && t.due < localDate(week) && t.column !== "done"),
    },
    { name: "In progress", rows: p.items.filter((t) => t.column === "doing") },
    { name: "Needs review", rows: p.items.filter(needsReview) },
  ];
  return (
    <div class="task-summary">
      <Show
        when={section() === "Overview"}
        fallback={
          <div class="space-groups">
            <For
              each={groups(p.items, type())}
              fallback={
                <div class="task-empty">
                  <Icon name={type() === "module" ? "box" : "tag"} size={26} />
                  <h2>No {section().toLowerCase()} yet</h2>
                  <p>Set {type() === "module" ? "an area" : "labels"} on a work item to group it here.</p>
                  <button class="btn" onClick={p.create}>
                    Create a work item
                  </button>
                </div>
              }
            >
              {([name, rows]) => (
                <button class="space-group" onClick={() => navigate("Work items", { type: type(), name })}>
                  <strong>
                    <GroupIcon type={type()} name={name} />
                    {name}
                  </strong>
                  <Progress rows={rows} />
                </button>
              )}
            </For>
          </div>
        }
      >
        <h2>{project() ? projectName(project()) : "All projects"}</h2>
        <Progress rows={p.items} />
        <div class="space-groups">
          <For each={summary()}>
            {(g) => (
              <section class="space-group">
                <strong>
                  {g.name}
                  <small>{g.rows.length}</small>
                </strong>
                <For each={g.rows} fallback={<span class="muted">No tasks</span>}>
                  {(t) => (
                    <button onClick={() => inspect(t)}>
                      <StatusChip name={t.column} />
                      {t.title}
                      <small>{t.due}</small>
                    </button>
                  )}
                </For>
              </section>
            )}
          </For>
        </div>
      </Show>
    </div>
  );
}
export function BoardView() {
  onMount(() => {
    const current = currentProject();
    if (project() && !localProjects().some((x) => x.id === project())) pick("");
    if (localStorage.getItem(FILTER_KEY) === null && current && !machineOf(current.id)) pick(current.id);
    void call("hub.settings", {})
      .then((s) => setAvailable(s.enabled || !!s.joined))
      .catch(() => setAvailable(false));
  });
  onCleanup(() => {
    setShared(false);
    setOpen(null);
  });
  return (
    <Show
      when={shared()}
      fallback={
        <Show when={section() === "Docs" ? (project() ? "project:" + project() : "general") : ""} keyed fallback={<LocalBoard />}>
          {(scope) => (
            <Documents
              draftKey={scope}
              filter={docTask()}
              name={project() ? projectName(project()) : "All projects"}
              tasks={scoped().map((t) => ({ id: t.ref, title: t.ref + " · " + t.title }))}
              request={(request) => call("board.docs", { project: scope, request })}
              back={(ref) => {
                navigate("Work items");
                const task = scoped().find((t) => t.ref === ref);
                if (task) inspect(task);
              }}
            />
          )}
        </Show>
      }
    >
      <HubIssues close={() => setShared(false)} />
    </Show>
  );
}

function LocalBoard() {
  const [creating, setCreating] = createSignal<BoardStatus>();
  const [allDone, setAllDone] = createSignal(false);
  const [over, setOver] = createSignal<BoardStatus>();
  const items = createMemo(scoped);
  const tasks = createMemo(() => {
    const words = query().toLowerCase().trim().split(/\s+/);
    const f = facet();
    const rank = (t: BoardTask) => (priorities.indexOf(t.priority ?? "") < 0 ? 4 : priorities.indexOf(t.priority!));
    return items()
      .filter((t) => {
        if (inbox() && !needsReview(t)) return false;
        if (priorityFilter() && (t.priority || "none") !== priorityFilter()) return false;
        if (f && !(f.type === "label" ? t.labels?.includes(f.name) : t.module === f.name)) return false;
        const text = [
          t.ref,
          t.title,
          t.body,
          t.module,
          t.priority,
          t.due,
          t.workType,
          ...(t.labels ?? []),
          LABEL[t.column],
          projectName(t.projectId),
        ]
          .join(" ")
          .toLowerCase();
        return words.every((w) => text.includes(w));
      })
      .sort((a, b) => {
        if (sort() === "Title") return a.title.localeCompare(b.title);
        if (sort() === "Priority") return rank(a) - rank(b) || b.updatedAt - a.updatedAt;
        if (sort() === "Due date") return (a.due || "9999").localeCompare(b.due || "9999") || b.updatedAt - a.updatedAt;
        return b.updatedAt - a.updatedAt;
      });
  });
  const start = (status: BoardStatus = "backlog") => {
    setOpen(null);
    setCreating(status);
  };
  const onFocus = () => loadBoard();
  onMount(() => {
    loadBoard();
    window.addEventListener("focus", onFocus);
  });
  onCleanup(() => {
    window.removeEventListener("focus", onFocus);
    setOpen(null);
  });
  const heading = () => (inbox() ? "Inbox" : (facet()?.name ?? section()));
  const work = () => section() === "Work items";
  const actions = (el: HTMLElement) =>
    showMenu(
      el,
      [
        {
          label: showAll() ? "Hide unused workflow columns" : "Show all workflow columns",
          run: () => localStorage.setItem("saturn.tasks.allColumns", String(setShowAll((x) => !x))),
        },
        { label: "Refresh tasks", run: loadBoard },
      ],
      "Board settings",
    );
  return (
    <div class="task-space" style={{ "--space": tint() }}>
      <div class="task-crumbs">
        <span class="space-icon">
          <Icon name="board" />
        </span>
        <strong>{project() ? projectName(project()) : "All projects"}</strong>
        <Icon name="chev-r" size={13} />
        <h1>Tasks</h1>
        <span class="grow" />
        <button class="icon-btn" aria-label="Board settings" onClick={(e) => actions(e.currentTarget)}>
          <Icon name="more" />
        </button>
      </div>
      <div class="task-toolbar">
        <Icon name={work() ? "lanes" : "overview"} size={15} />
        <strong>{heading()}</strong>
        <small>{work() ? tasks().length : items().length}</small>
        <span class="grow" />
        <Show when={work()}>
          <div class="task-switch">
            <button aria-pressed={kanban()} aria-label="Board" onClick={() => layout(true)}>
              <Icon name="lanes" size={14} />
              Kanban
            </button>
            <button aria-pressed={!kanban()} aria-label="List" onClick={() => layout(false)}>
              <Icon name="rows" size={14} />
              List
            </button>
          </div>
          <button
            class="icon-btn"
            classList={{ on: !!priorityFilter() }}
            title="Filter by priority"
            aria-label="Filter by priority"
            aria-pressed={!!priorityFilter()}
            onClick={(e) =>
              showMenu(
                e.currentTarget,
                ["", ...priorities, "none"].map((value) => ({
                  label: value === "none" ? "No priority" : value ? capital(value) : "All priorities",
                  icon: () => (value ? <PriorityIcon value={value} /> : <Icon name="filter" size={14} />),
                  hint: priorityFilter() === value ? "✓" : "",
                  run: () => setPriorityFilter(value),
                })),
                "Filter by priority",
              )
            }
          >
            <Icon name="filter" size={15} />
          </button>
          <Show when={priorityFilter()}>
            {(v) => (
              <button class="priority-filter" onClick={() => setPriorityFilter("")} aria-label="Clear priority filter">
                <PriorityIcon value={v()} />
                {v() === "none" ? "No priority" : capital(v())}
                <Icon name="x" size={12} />
              </button>
            )}
          </Show>
          <button
            class="icon-btn"
            title={"Sort by " + sort()}
            aria-label="Sort tasks"
            onClick={(e) =>
              showMenu(
                e.currentTarget,
                ["Recently updated", "Title", "Priority", "Due date"].map((name) => ({
                  label: name,
                  icon: () => (
                    <Icon
                      name={
                        name === "Priority"
                          ? "sort"
                          : name === "Due date"
                            ? "calendar"
                            : name === "Title"
                              ? "rows"
                              : "history"
                      }
                      size={14}
                    />
                  ),
                  hint: sort() === name ? "✓" : "",
                  run: () => setSort(name),
                })),
                "Sort tasks",
              )
            }
          >
            <Icon name="sort" />
          </button>
        </Show>
        <button class="task-add" disabled={!localProjects().length} onClick={() => start()}>
          <Icon name="plus" size={14} />
          New task
        </button>
      </div>
      <div class="task-content">
        <Show when={work()} fallback={<Summary items={items()} create={() => start()} />}>
          <Show
            when={kanban()}
            fallback={
              <div class="task-list">
                <For each={tasks()} fallback={<p class="hint">No tasks in this view.</p>}>
                  {(t) => (
                    <div class="task-line" classList={{ current: open() === t.ref }}>
                      <button
                        onClick={() => favorite(t.ref)}
                        aria-label={"Favorite " + t.title}
                        aria-pressed={favorites().includes(t.ref)}
                      >
                        <Icon name="pin" size={14} />
                      </button>
                      <span class="task-phase">
                        <StatusChip name={t.column} />
                        {LABEL[t.column]}
                      </span>
                      <button class="task-name" onClick={() => inspect(t)} onKeyDown={(e) => moveKey(e, t)}>
                        {t.title}
                        <small>
                          {projectName(t.projectId)} / {t.id}
                        </small>
                      </button>
                      <span class="board-card-meta">
                        <TaskTags task={t} />
                      </span>
                      <button class="btn" onClick={() => build(t)}>
                        Build
                      </button>
                    </div>
                  )}
                </For>
              </div>
            }
          >
            <div class="board">
              <For each={columns()}>
                {(c) => {
                  const list = createMemo(() => tasks().filter((t) => t.column === c));
                  const shown = () => (c === "done" && !allDone() ? list().slice(0, DONE_SHOWN) : list());
                  const add = () => start(c);
                  return (
                    <section
                      class="board-col"
                      classList={{ over: over() === c }}
                      aria-label={LABEL[c]}
                      onDragOver={(e) => {
                        e.preventDefault();
                        setOver(c);
                      }}
                      onDragLeave={(e) => {
                        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setOver(undefined);
                      }}
                      onDragEnd={() => setOver(undefined)}
                      onDrop={(e) => {
                        e.preventDefault();
                        setOver(undefined);
                        const ref = e.dataTransfer?.getData("text/plain");
                        const t = st.board.find((t) => t.ref === ref);
                        if (t) void move(t, c);
                      }}
                    >
                      <h2 class="board-col-head">
                        <StatusChip name={c} />
                        {LABEL[c]}
                        <small>{list().length}</small>
                        <span class="grow" />
                        <Show when={c !== "done"}>
                          <button
                            aria-label={"Add to " + LABEL[c]}
                            class="icon-btn"
                            disabled={!localProjects().length}
                            onClick={add}
                          >
                            <Icon name="plus" size={14} />
                          </button>
                        </Show>
                      </h2>
                      <div class="board-cards">
                        <For each={shown()}>{(t) => <Card task={t} all={!project()} onOpen={() => inspect(t)} />}</For>
                        <Show when={c === "done" && list().length > DONE_SHOWN}>
                          <button class="linkish small" onClick={() => setAllDone((v) => !v)}>
                            {allDone() ? "Show fewer" : "Show all " + list().length}
                          </button>
                        </Show>
                        <Show when={c !== "done" && localProjects().length}>
                          <button class="task-quick" aria-label={"Create in " + LABEL[c]} onClick={add}>
                            <Icon name="plus" size={13} />
                            New task
                          </button>
                        </Show>
                      </div>
                    </section>
                  );
                }}
              </For>
            </div>
          </Show>
        </Show>
        <Show when={open()} keyed>
          {(ref) => <TaskPanel at={ref} close={() => setOpen(null)} />}
        </Show>
      </div>
      <Show when={!localProjects().length}>
        <p class="hint">Use the + beside All projects to create your first project.</p>
      </Show>
      <Show when={creating()} keyed>
        {(status) => (
          <NewTask
            status={status}
            projectId={project() || currentProject()?.id || ""}
            close={(task) => {
              setCreating(undefined);
              if (task) {
                if (project() && task.projectId !== project()) pick(task.projectId);
                loadBoard();
                inspect(task);
              }
            }}
          />
        )}
      </Show>
    </div>
  );
}
