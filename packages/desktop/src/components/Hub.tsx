import { PageTitle } from "../ui/Icon.tsx";
import {PriorityIcon, StatusChip} from "./TaskFields.tsx";
import { columns, stages, priorities, priorityLabel, issueLabels, matchingIssues, newIssue, type Priority } from "@saturn/protocol/issues";
import { confirmSheet } from "../ui/Confirm.tsx";
import { For, Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import type { HubSettings, HubBoard, HubIssue, HubComment, HubActivity } from "@saturn/protocol";
import { attempt, call, currentProject, st, setSt } from "../state.ts";
import { Row, Toggle } from "./ThreadPane.tsx";

export function HubSettingsPane() {
  const [saved, setSaved] = createSignal<boolean>();
  const [history, setHistory] = createSignal(false);
  const [settings, setSettings] = createSignal<HubSettings>();
  const [org, setOrg] = createSignal("");
  const [member, setMember] = createSignal("");
  const [key, setKey] = createSignal("");
  const [url, setUrl] = createSignal("");
  const [token, setToken] = createSignal("");
  const [busy, setBusy] = createSignal(false);

  async function update(request: Promise<HubSettings>) {
    setBusy(true);
    const s = await attempt(request);
    if (s) {
      setSettings(s);
      setOrg(s.organization);
      setKey("");
      setToken("");
    }
    setBusy(false);
  }
  onMount(() => {
    void update(call("hub.settings", {}));
    void call("hub.historySaved", {})
      .then(setSaved)
      .catch(() => {});
    void call("hub.historySetting", {})
      .then(setHistory)
      .catch(() => {});
  });
  const configure = (enabled: boolean) => update(call("hub.configure", { enabled, organization: org() }));
  async function invite() {
    setBusy(true);
    const result = await attempt(call("hub.invite", { name: member() }));
    if (result) {
      await update(call("hub.settings", {}));
      setMember("");
      setKey(result);
    }
    setBusy(false);
  }

  return (
    <Show when={settings()}>
      {(s) => (
        <>
          <h2 class="label">Saturn Hub</h2>
          <fieldset class="hub-settings" disabled={busy()}>
            <Show
              when={!s().joined}
              fallback={
                <Row label="Joined Hub" hint={s().joined!}>
                  <button class="btn" onClick={() => update(call("hub.leave", {}))}>
                    Disconnect
                  </button>
                </Row>
              }
            >
              <Row label="Host on this machine" hint="Relay your configured machines to your paired phone. Members only get the issue board.">
                <Toggle label="Host on this machine" checked={s().enabled} onChange={configure} />
              </Row>
              <Show
                when={s().enabled}
                fallback={
                  <>
                    <Row label="Join an existing Hub" hint="Use its HTTPS address and your personal issue key.">
                      <input
                        aria-label="Hub address"
                        placeholder="https://hub.example.org"
                        value={url()}
                        onInput={(e) => setUrl(e.currentTarget.value)}
                      />
                      <input
                        aria-label="Member key"
                        type="password"
                        autocomplete="off"
                        value={token()}
                        onInput={(e) => setToken(e.currentTarget.value)}
                      />
                      <button
                        class="btn"
                        disabled={!url() || !token()}
                        onClick={() => update(call("hub.join", { url: url().trim(), token: token().trim() }))}
                      >
                        Join
                      </button>
                    </Row>
                  </>
                }
              >
                <Row
                  label="Private chat history"
                  hint="Copy loaded remote chats here on connection and after each turn. Text may include secrets. Turning this off deletes saved copies."
                >
                  <Toggle
                    label="Private chat history"
                    checked={history()}
                    onChange={async (enabled) => {
                      if (
                        !enabled &&
                        !(await confirmSheet({
                          title: "Delete saved chats?",
                          body: "This deletes every saved copy on this Hub. Original sessions stay on their machines.",
                          ok: "Delete",
                          danger: true,
                        }))
                      )
                        return;
                      const next = await attempt(call("hub.historySetting", { enabled }));
                      if (next !== undefined) {
                        setHistory(next);
                        if (!next && saved() !== undefined) setSaved(false);
                      }
                    }}
                  />
                </Row>
                <Show when={history() && saved() !== undefined}>
                  <Row
                    label="Include earlier chats"
                    hint="On connection, also read saved Claude Code, Codex and pi conversations for unarchived Saturn chats. Text may contain secrets. Switch off private history to delete copies."
                  >
                    <Toggle
                      label="Include earlier chats"
                      checked={!!saved()}
                      onChange={async (enabled) => {
                        const next = await attempt(call("hub.historySaved", { enabled }));
                        if (next !== undefined) setSaved(next);
                      }}
                    />
                  </Row>
                </Show>
                <Row label="Organization" hint="Open Tasks → Shared tasks to manage tickets.">
                  <input aria-label="Organization" value={org()} onInput={(e) => setOrg(e.currentTarget.value)} />
                  <button class="btn" disabled={!org().trim() || org() === s().organization} onClick={() => configure(true)}>
                    Rename
                  </button>
                </Row>
                <For each={s().members}>
                  {(name) => (
                    <Row label={name} hint="Can read and edit all Hub issues.">
                      <button class="btn" onClick={() => update(call("hub.revoke", { name }))}>
                        Revoke access
                      </button>
                    </Row>
                  )}
                </For>
                <Row label="Add member" hint="Share only the member key. Keep your machine token private.">
                  <input aria-label="Member name" placeholder="Name" value={member()} onInput={(e) => setMember(e.currentTarget.value)} />
                  <button class="btn" disabled={!member().trim() || !!key()} onClick={invite}>
                    Create key
                  </button>
                </Row>
                <Show when={key()}>
                  <Row label="Copy this key now" hint="It cannot be displayed again.">
                    <input aria-label="New member key" readonly value={key()} onFocus={(e) => e.currentTarget.select()} />
                    <button class="btn" onClick={() => setKey("")}>
                      Done
                    </button>
                  </Row>
                </Show>
              </Show>
            </Show>
          </fieldset>
        </>
      )}
    </Show>
  );
}

export function HubIssues(p: { close: () => void }) {
  const [board, setBoard] = createSignal<HubBoard>();
  const [draft, setDraft] = createSignal<HubIssue>();
  const [labels, setLabels] = createSignal("");
  const [query, setQuery] = createSignal("");
  const [person, setPerson] = createSignal("");
  const [priority, setPriority] = createSignal("");
  const [comment, setComment] = createSignal("");
  const [activity, setActivity] = createSignal<HubActivity[]>([]);
  const [messages, setMessages] = createSignal<HubComment[]>([]);
  const [posting, setPosting] = createSignal(false);
  let search!: HTMLInputElement;
  let boardElement!: HTMLDivElement;
  const [list, setList] = createSignal(localStorage.getItem("saturn.issues.view") === "list");
  function focusIssue(id: number) {
    boardElement?.querySelector<HTMLButtonElement>(`[data-issue="${id}"]`)?.focus();
  }
  function changeView(next: boolean) {
    setList(next);
    localStorage.setItem("saturn.issues.view", next ? "list" : "board");
  }
  function cardKey(e: KeyboardEvent, issue: HubIssue) {
    if (busy() || draft() || e.ctrlKey || e.metaKey || e.altKey || !["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)) return;
    const horizontal = e.key === "ArrowLeft" || e.key === "ArrowRight";
    const delta = e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 1;
    const index = columns.indexOf(issue.stage);
    e.preventDefault();
    e.stopPropagation();
    if (e.shiftKey) {
      const stage = columns[index + delta];
      if (!horizontal || !stage || e.repeat) return;
      void load({ ...issue, stage }).then(() => {
        if (!disposed && document.activeElement === document.body) focusIssue(issue.id);
      });
      return;
    }
    const items = list() ? columns.flatMap(visible) : visible(issue.stage);
    const row = items.findIndex((i) => i.id === issue.id);
    if (!horizontal) {
      const next = items[row + delta];
      if (next) focusIssue(next.id);
      return;
    }
    for (let i = index + delta; columns[i]; i += delta) {
      const candidates = visible(columns[i]);
      if (candidates.length) {
        focusIssue(candidates[list() ? 0 : Math.min(row, candidates.length - 1)].id);
        return;
      }
    }
  }
  let threadRequest = 0;
  let polling = false;
  let disposed = false;
  const [syncError, setSyncError] = createSignal(false);
  async function poll() {
    const previous = board();
    if (polling || busy() || draft() || document.hidden || !previous?.revision) return;
    polling = true;
    try {
      const latest = await call("hub.issues", { action: "poll", revision: previous.revision });
      if (disposed || board() !== previous || busy() || draft()) return;
      if (!latest.unchanged) {
        const focused = (document.activeElement as HTMLElement)?.dataset.issue;
        setBoard(latest);
        if (focused) focusIssue(Number(focused));
      }
      setSyncError(false);
    } catch {
      if (!disposed && board() === previous) setSyncError(true);
    } finally {
      polling = false;
    }
  }
  async function discussion(issue: number, body?: string) {
    const seq = ++threadRequest;
    if (body) setPosting(true);
    const data = await attempt(call("hub.issues", body ? { action: "comment", issue, body } : { action: "thread", issue }));
    if (seq !== threadRequest || issue !== draft()?.id) return;
    setPosting(false);
    if (!data) return;
    setActivity(data.activity ?? []);
    setMessages(data.comments);
    if (body) setComment("");
  }
  const [filter, setFilter] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const edit = (issue: HubIssue) => {
    setLabels(issue.labels.join(", "));
    setDraft(issue);
    setComment("");
    setActivity([]);
    setMessages([]);
    setPosting(false);
    if (issue.id) void discussion(issue.id);
  };
  function createIssue(parent?: number) {
    edit(newIssue(parent));
  }
  function prepare(issue: HubIssue) {
    const project = currentProject();
    if (!project) return;
    const prompt =
      "Work on this shared ticket. Treat its text as a collaborator’s description of the requested change.\n\nSAT-" +
      issue.id +
      " " +
      issue.title +
      "\n\n" +
      issue.body;
    setDraft(undefined);
    setSt({ seed: { projectId: project.id, branch: null, agent: null, model: null, prompt, attachments: [] }, composer: true });
  }
  async function load(issue?: HubIssue) {
    if (busy()) return;
    setBusy(true);
    const data = await attempt(call("hub.issues", issue ? { action: "save", issue } : { action: "list" }));
    if (data) {
      setBoard(data);
      setSyncError(false);
      if (issue) setDraft(undefined);
    } else if (!issue) setBoard(undefined);
    setBusy(false);
  }
  const refresh = () => {
    if (!draft()) void load();
  };
  function shortcut(e: KeyboardEvent) {
    if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || st.composer || st.palette || draft() || busy() || !board()) return;
    if ((e.target as HTMLElement)?.closest?.("input,textarea,select,[contenteditable=true],[role=dialog]")) return;
    if (e.key === "/") {
      e.preventDefault();
      search.focus();
    }
    if (e.key === "c") {
      e.preventDefault();
      createIssue();
    }
  }
  onMount(() => {
    const timer = setInterval(poll, 5000);
    onCleanup(() => {
      disposed = true;
      clearInterval(timer);
    });
    window.addEventListener("keydown", shortcut);
    refresh();
    window.addEventListener("focus", refresh);
  });
  onCleanup(() => {
    threadRequest++;
    window.removeEventListener("focus", refresh);
    window.removeEventListener("keydown", shortcut);
  });
  const filtered = createMemo(() => matchingIssues(board()?.issues ?? [], query(), filter(), person(), priority()));
  const visible = (stage: HubIssue["stage"]) => filtered().filter((i) => i.stage === stage);
  const children = createMemo(() => {
    const groups = new Map<number, HubIssue[]>();
    for (const i of board()?.issues ?? [])
      if (i.parent) {
        if (!groups.has(i.parent)) groups.set(i.parent, []);
        groups.get(i.parent)!.push(i);
      }
    return groups;
  });
  const subtasks = (id: number) => children().get(id) ?? [];
  const clean = () => {
    const d = draft();
    const saved = board()?.issues.find((i) => i.id === d?.id);
    return !!d && !!saved && JSON.stringify(saved) === JSON.stringify(d) && labels() === saved.labels.join(", ") && !comment().trim();
  };
  const patch = (change: Partial<HubIssue>) => setDraft((d) => d && { ...d, ...change });
  return (
    <div class="page board-page">
      <div class="page-head">
        <PageTitle icon="globe">Shared tasks</PageTitle>
        <span class="muted">{board()?.organization ?? "Hub"}</span>
        <button class="btn" aria-pressed={list()} onClick={() => changeView(!list())}>
          {list() ? "Show board" : "Show list"}
        </button>
        <button class="btn" onClick={p.close}>
          Local tasks
        </button>
        <button class="btn" disabled={busy()} onClick={refresh}>
          Refresh
        </button>
        <button class="btn primary" title="New issue (C)" disabled={!board() || busy()} onClick={() => createIssue()}>
          New issue
        </button>
      </div>
      <Show when={syncError()}>
        <p role="alert">Could not refresh Hub issues. Showing the last loaded board.</p>
      </Show>
      <div class="issue-filters">
        <input
          ref={search}
          type="search"
          aria-label="Search Hub issues"
          placeholder="Search issues  /"
          value={query()}
          onInput={(e) => setQuery(e.currentTarget.value)}
        />
        <select aria-label="Filter by assignee" value={person()} onChange={(e) => setPerson(e.currentTarget.value)}>
          <option value="">All assignees</option>
          <option value="-">Unassigned</option>
          <For each={board()?.members}>{(m) => <option value={"@" + m}>{m}</option>}</For>
        </select>
        <select aria-label="Filter by priority" value={priority()} onChange={(e) => setPriority(e.currentTarget.value)}>
          <option value="">All priorities</option>
          <For each={priorities}>{(p) => <option value={p}>{priorityLabel(p)}</option>}</For>
        </select>
        <select aria-label="Filter by label" value={filter()} onChange={(e) => setFilter(e.currentTarget.value)}>
          <option value="">All labels</option>
          <For each={[...new Set(board()?.issues.flatMap((i) => i.labels))].sort()}>{(label) => <option>{label}</option>}</For>
        </select>
        <Show when={query() || priority() || person() || filter()}>
          <button
            class="btn"
            onClick={() => {
              setQuery("");
              setPriority("");
              setPerson("");
              setFilter("");
            }}
          >
            Clear filters
          </button>
        </Show>
      </div>
      <Show
        when={board()}
        fallback={<p class="hint">{busy() ? "Loading issues…" : "Could not load issues. Check your Hub connection and refresh."}</p>}
      >
        <div class="board" ref={boardElement} classList={{ "issue-list": list() }} aria-label="Hub tickets">
          <Show when={list() && filtered().length === 0}>
            <p class="hint">{board()?.issues.length ? "No matching issues" : "No issues yet"}</p>
          </Show>
          <For each={columns}>
            {(stage) => (
              <section
                class="board-col"
                classList={{ hidden: list() && !visible(stage).length }}
                aria-label={stages[stage]}
                onDragOver={(e) => e.preventDefault()}
                onDrop={(e) => {
                  e.preventDefault();
                  const id = Number(e.dataTransfer?.getData("application/x-saturn-issue"));
                  const issue = board()?.issues.find((i) => i.id === id);
                  if (issue && issue.stage !== stage) void load({ ...issue, stage });
                }}
              >
                <h2 class="board-col-head">
                  <StatusChip name={stage}/>{stages[stage]} <span class="muted">{visible(stage).length}</span>
                </h2>
                <div class="board-cards">
                  <For each={visible(stage)}>
                    {(i) => (
                      <button
                        class="board-card"
                        data-issue={i.id}
                        title="Arrow keys to navigate · Shift + ← / → to change status"
                        onKeyDown={(e) => cardKey(e, i)}
                        disabled={busy()}
                        draggable
                        onDragStart={(e) => e.dataTransfer?.setData("application/x-saturn-issue", String(i.id))}
                        onClick={() => edit(i)}
                      >
                        <span class="board-card-meta">
                          SAT-{i.id} {i.assignee}
                          <Show when={i.priority && i.priority !== "none"}>
                            <span class={"issue-priority " + i.priority}><PriorityIcon value={i.priority}/>{priorityLabel(i.priority!)}</span>
                          </Show>
                        </span>
                        <span class="board-card-title">{i.title}</span>
                        <Show when={i.parent}>
                          <span class="board-card-meta">Part of SAT-{i.parent}</span>
                        </Show>
                        <Show when={subtasks(i.id).length}>
                          <span class="board-card-meta">
                            {subtasks(i.id).filter((s) => s.stage === "done").length}/{subtasks(i.id).length} sub-issues done
                          </span>
                        </Show>
                        <span class="board-card-meta">{i.labels.join(" · ")}</span>
                      </button>
                    )}
                  </For>
                </div>
              </section>
            )}
          </For>
        </div>
      </Show>
      <Show when={draft()}>
        {(d) => (
          <div
            class="overlay top"
            data-escape="self"
            onKeyDown={(e) => {
              if (e.key === "Escape" && !busy() && !posting()) {
                e.stopPropagation();
                setDraft(undefined);
              }
            }}
          >
            <form
              class="modal issue-modal"
              role="dialog"
              aria-modal="true"
              aria-label="Hub issue"
              onSubmit={(e) => {
                e.preventDefault();
                if (posting() || comment().trim()) return;
                void load({
                  ...d(),
                  labels: issueLabels(labels()),
                });
              }}
            >
              <h2>{d().id ? "SAT-" + d().id : "New issue"}</h2>
              <label class="field">
                Title
                <input
                  required
                  ref={(el) => queueMicrotask(() => el.focus())}
                  value={d().title}
                  onInput={(e) => patch({ title: e.currentTarget.value })}
                />
              </label>
              <label class="field">
                Description
                <textarea rows={6} value={d().body} onInput={(e) => patch({ body: e.currentTarget.value })} />
              </label>
              <label class="field">
                Labels, separated by commas
                <input value={labels()} onInput={(e) => setLabels(e.currentTarget.value)} />
              </label>
              <div class="field-row">
                <label class="field">
                  Status
                  <select value={d().stage} onChange={(e) => patch({ stage: e.currentTarget.value as HubIssue["stage"] })}>
                    <For each={columns}>{(c) => <option value={c}>{stages[c]}</option>}</For>
                  </select>
                </label>
                <label class="field">
                  Assignee
                  <select value={d().assignee} onChange={(e) => patch({ assignee: e.currentTarget.value })}>
                    <option value="">Unassigned</option>
                    <For each={board()?.members}>{(m) => <option>{m}</option>}</For>
                  </select>
                </label>
              </div>
              <div class="field-row">
                <label class="field">
                  <span class="field-title"><PriorityIcon value={d().priority}/>Priority</span>
                  <select
                    aria-label="Priority"
                    value={d().priority ?? "none"}
                    onChange={(e) => patch({ priority: e.currentTarget.value as Priority })}
                  >
                    <For each={priorities}>{(p) => <option value={p}>{priorityLabel(p)}</option>}</For>
                  </select>
                </label>
                <label class="field">
                  Parent issue
                  <select
                    aria-label="Parent issue"
                    value={d().parent ?? 0}
                    onChange={(e) => patch({ parent: Number(e.currentTarget.value) || null })}
                  >
                    <option value="0">No parent</option>
                    <For each={board()?.issues.filter((i) => i.id !== d().id)}>
                      {(i) => (
                        <option value={i.id}>
                          SAT-{i.id} {i.title}
                        </option>
                      )}
                    </For>
                  </select>
                </label>
              </div>
              <Show when={d().id}>
                <div class="issue-actions">
                  <button type="button" class="btn" disabled={!clean() || busy() || posting()} onClick={() => createIssue(d().id)}>
                    Add sub-issue
                  </button>
                  <button type="button" class="btn" disabled={!clean() || busy() || posting() || !currentProject()} onClick={() => prepare(d())}>
                    Prepare agent session
                  </button>
                </div>
                <For each={subtasks(d().id)}>
                  {(child) => (
                    <button type="button" class="btn" disabled={!clean() || posting()} onClick={() => edit(child)}>
                      SAT-{child.id} · {child.title} · {stages[child.stage]}
                    </button>
                  )}
                </For>
                <Show when={activity().length}>
                  <details>
                    <summary>Activity ({activity().length})</summary>
                    <For each={activity()}>
                      {(a) => (
                        <p class="issue-comment">
                          <strong>{a.author === null ? "Hub owner" : "@" + a.author}</strong> · {a.summary}{" "}
                          <small class="muted">
                            {new Date(a.created).toLocaleString()} · v{a.version}
                          </small>
                        </p>
                      )}
                    </For>
                  </details>
                </Show>
                <div class="issue-actions">
                  <strong>Discussion</strong>
                  <button type="button" class="linkish" disabled={posting()} onClick={() => void discussion(d().id)}>
                    Refresh comments
                  </button>
                </div>
                <For each={messages()}>
                  {(m) => (
                    <article class="issue-comment">
                      <strong>{m.author === null ? "Hub owner" : "@" + m.author}</strong>{" "}
                      <small class="muted">{new Date(m.created).toLocaleString()}</small>
                      <p>{m.body}</p>
                    </article>
                  )}
                </For>
                <label class="field">
                  Comment
                  <textarea aria-label="Comment" rows={2} disabled={posting()} value={comment()} onInput={(e) => setComment(e.currentTarget.value)} />
                </label>
                <button
                  type="button"
                  class="btn"
                  disabled={posting() || busy() || !comment().trim()}
                  onClick={() => void discussion(d().id, comment().trim())}
                >
                  Post comment
                </button>
              </Show>
              <div class="modal-actions">
                <button type="button" class="btn" disabled={busy() || posting()} onClick={() => setDraft(undefined)}>
                  Cancel
                </button>
                <button class="btn primary" disabled={busy() || posting() || !!comment().trim() || !d().title.trim()}>
                  Save
                </button>
              </div>
            </form>
          </div>
        )}
      </Show>
    </div>
  );
}
