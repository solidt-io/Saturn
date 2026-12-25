import { sendToMachine } from "./SendToMachine.tsx";
import { ChatHandoff } from "./ChatHandoff.tsx";
import { handoffCommand, excerpts, type Excerpt } from "../sideChat.ts";
import { ownerOf } from "../workspaceStore.ts";
import { PAGE, windowStart } from "../chatWindow.ts";
import { focusPane } from "../editors.ts";
import { BrowserReview } from "./BrowserReview.tsx";
import { review, currentTarget } from "../browser.ts";
import { Dictation } from "./Dictation.tsx";
import { For, Match, Show, Switch, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { chatRows, delegations, workSummary } from "@saturn/protocol";
import { createStore } from "solid-js/store";
import type { ApprovalDecision, ChatAnswers, ChatApproval, ChatItem, ChatQuestion, ChatRow, Effort, ImageUpload, WorkItem } from "@saturn/protocol";
import { agentsOf, attempt, call, connOf, loadChat, machineOf, openSession, st, toast } from "../state.ts";
import { keyOf, pretty } from "../keys.ts";
import { behind } from "../phase.ts";
import { workLabel } from "../format.ts";
import { Markdown } from "./Markdown.tsx";
import { ACCESS } from "./Composer.tsx";
import { ModelPicker, effortLabels } from "./ModelPicker.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { Icon } from "../ui/Icon.tsx";
import { IMAGE_ACCEPT, MessageImages, PendingStrip, imageFiles, usePending } from "./Images.tsx";
import { prefs, setPref } from "../prefs.ts";
import { handoff, setHandoff } from "../snapshots.ts";

type Tool = Extract<ChatItem, { kind: "tool" }>;
type Queued = { text: string; images: ImageUpload[] };
type User = Extract<ChatItem, { kind: "user" }>;

const txt = (it: ChatItem): string => ("text" in it ? it.text : "");
const tone = (it: ChatItem): string => (it.kind === "notice" ? it.tone : "");

function ToolRow(p: { item: Tool; machine: string | null }) {
  const [open, setOpen] = createSignal(prefs().tool_calls === "expanded");
  const icon = () => (p.item.status === "running" ? "…" : p.item.status === "error" ? "✗" : "✓");
  return (
    <div class={`chat-tool tool-${p.item.status}`}>
      <button class="chat-tool-head" onClick={() => setOpen(!open())} aria-expanded={open()}>
        <span class="chat-tool-icon" aria-hidden="true">
          {icon()}
        </span>
        <span class="chat-tool-name">{p.item.name}</span>
        <span class="chat-tool-sum mono">{p.item.summary}</span>
      </button>
      <Show when={open()}>
        <Show when={p.item.detail && p.item.detail !== p.item.summary}>
          <pre class="chat-pre">{p.item.detail}</pre>
        </Show>
        <Show when={p.item.output}>
          <pre class="chat-pre chat-out">{p.item.output}</pre>
        </Show>
      </Show>
      <Show when={p.item.images?.length}>
        <MessageImages ids={p.item.images!} machine={p.machine} />
      </Show>
    </div>
  );
}

function Reasoning(p: { text: string; live: boolean }) {
  const [open, setOpen] = createSignal(prefs().reasoning === "expanded");
  return (
    <div class="chat-reason">
      <button class="chat-reason-head" onClick={() => setOpen(!open())} aria-expanded={open()}>
        {p.live ? "Thinking…" : "Thought"} <span class="muted">{open() ? "▾" : "▸"}</span>
      </button>
      <Show when={open()}>
        <div class="chat-reason-body">{p.text}</div>
      </Show>
    </div>
  );
}

/** The work between two messages, folded to one line; while the agent is on it the line shows the latest step. */
function Work(p: { items: WorkItem[]; live: string | null; machine: string | null }) {
  const [open, setOpen] = createSignal(prefs().tool_calls === "expanded");
  const live = () => p.live !== null && p.items.some((it) => it.id === p.live);
  const sum = createMemo(() => workSummary(p.items));
  const label = () => workLabel(sum());
  const images = () => p.items.flatMap((it) => (it.kind === "tool" ? (it.images ?? []) : []));
  const step = () => p.items.findLast((it): it is Tool => it.kind === "tool");
  return (
    <div class="chat-work">
      <button class="chat-work-head" onClick={() => setOpen(!open())} aria-expanded={open()}>
        <Show when={live()} fallback={<span class="chat-work-title">{label().title}</span>}>
          <span class="dot dot-busy" aria-hidden="true" />
          <span class="chat-work-title">Working…</span>
          <Show when={!open()}>
            <span class="chat-tool-sum mono">{step()?.summary || step()?.name}</span>
          </Show>
        </Show>
        <span class="chat-work-steps">{label().steps}</span>
        <Show when={sum().failed}>
          <span class="chat-work-failed">{sum().failed} failed</span>
        </Show>
        <span class="chat-work-chev" aria-hidden="true">
          {open() ? "▾" : "▸"}
        </span>
      </button>
      <Show when={open()}>
        <div class="chat-work-body">
          <For each={p.items.map((it) => it.id)}>
            {(id) => {
              const it = createMemo<WorkItem>((prev) => p.items.find((x) => x.id === id) ?? prev, p.items.find((x) => x.id === id)!);
              return (
                <Show when={it().kind === "tool"} fallback={<Reasoning text={txt(it())} live={p.live === id} />}>
                  <ToolRow item={it() as Tool} machine={p.machine} />
                </Show>
              );
            }}
          </For>
        </div>
      </Show>
      <Show when={!open() && images().length}>
        <MessageImages ids={images()} machine={p.machine} />
      </Show>
    </div>
  );
}

type Draft = { picked: Record<string, string[]>; typed: Record<string, string>; shown: Record<string, boolean>; sent: boolean };

// A status update brings new approval objects and remounts the card; what was typed must outlive that.
const drafts = new Map<string, ReturnType<typeof createStore<Draft>>>();

function draftOf(key: string) {
  let d = drafts.get(key);
  if (!d) drafts.set(key, (d = createStore<Draft>({ picked: {}, typed: {}, shown: {}, sent: false })));
  return d;
}

function Questions(p: { id: string; a: ChatApproval }) {
  const qs = (): ChatQuestion[] => p.a.questions ?? [];
  const key = `${p.id}\n${p.a.id}`;
  const [d, setD] = draftOf(key);
  const picked = d.picked;
  const typed = d.typed;
  const shown = d.shown;
  const setPicked = (q: string, v: string[]) => setD("picked", q, v);
  const setTyped = (q: string, v: string) => setD("typed", q, v);
  const setShown = (q: string, v: boolean) => setD("shown", q, v);
  const sent = () => d.sent;
  const setSent = (v: boolean) => setD("sent", v);
  onCleanup(() => {
    if (!st.chats[p.id]?.approvals.some((a) => a.id === p.a.id)) drafts.delete(key);
  });
  const masked = (q: ChatQuestion): boolean => q.secret && !shown[q.id];
  const text = (q: ChatQuestion): string => (q.secret ? (typed[q.id] ?? "") : (typed[q.id] ?? "").trim());
  // Typing an answer of your own replaces the pick of a single-choice question.
  const answer = (q: ChatQuestion): string[] => {
    const t = text(q) ? [text(q)] : [];
    return q.multi ? [...(picked[q.id] ?? []), ...t] : t.length ? t : (picked[q.id] ?? []);
  };
  const done = () => qs().every((q) => answer(q).length > 0);
  const send = (answers: ChatAnswers, secret: string[]) => {
    setSent(true);
    void attempt(call("chat.answer", { id: p.id, approval: p.a.id, answers, secret })).then((ok) => ok === undefined && setSent(false));
  };
  const submit = () => {
    if (!done() || sent()) return;
    send(
      Object.fromEntries(qs().map((q) => [q.id, answer(q)])),
      qs().filter((q) => q.secret && text(q)).map((q) => q.id),
    );
  };
  const pick = (q: ChatQuestion, label: string) => {
    if (sent()) return;
    if (!q.multi) {
      setTyped(q.id, "");
      setPicked(q.id, [label]);
      // One plain choice needs no extra click to send.
      if (qs().length === 1) send({ [q.id]: [label] }, []);
      return;
    }
    const cur = picked[q.id] ?? [];
    setPicked(q.id, cur.includes(label) ? cur.filter((l) => l !== label) : [...cur, label]);
  };
  return (
    <div class="chat-approval chat-ask" role="dialog" aria-label={p.a.title}>
      <For each={qs()}>
        {(q, i) => (
          <fieldset class="chat-q" disabled={sent()}>
            <legend class="chat-q-head">
              <Show when={q.header}>
                <span class="chat-q-chip">{q.header}</span>
              </Show>
              <Show when={q.multi}>
                <span class="small muted">Pick any</span>
              </Show>
            </legend>
            <div class="chat-q-text">
              <Markdown text={q.question} />
            </div>
            <Show when={q.options.length}>
              <div class="chat-q-opts" role={q.multi ? "group" : "radiogroup"}>
                <For each={q.options}>
                  {(o) => {
                    const on = () => (picked[q.id] ?? []).includes(o.label) && (q.multi || !text(q));
                    return (
                      <button
                        class="chat-q-opt"
                        classList={{ on: on() }}
                        role={q.multi ? "checkbox" : "radio"}
                        aria-checked={on()}
                        onClick={() => pick(q, o.label)}
                      >
                        <span class="chat-q-key" aria-hidden="true">
                          {q.multi ? (on() ? "☑" : "☐") : on() ? "◉" : "○"}
                        </span>
                        <span class="chat-q-label">{o.label}</span>
                        <Show when={o.description}>
                          <span class="chat-q-desc">{o.description}</span>
                        </Show>
                      </button>
                    );
                  }}
                </For>
              </div>
            </Show>
            <Show when={q.other || !q.options.length}>
              <div class="chat-q-other" classList={{ secret: q.secret }}>
                <Show when={q.secret}>
                  <Icon name="lock" size={14} class="chat-q-lock" title="Secret: masked here and hidden in the chat" />
                </Show>
                <input
                  type={masked(q) ? "password" : "text"}
                  autocomplete={q.secret ? "new-password" : "off"}
                  spellcheck={false}
                  placeholder={q.secret ? "Secret" : q.options.length ? "Something else…" : "Your answer"}
                  aria-label={q.secret ? `${q.header || q.question} (secret)` : `Answer to ${q.header || q.question}`}
                  value={typed[q.id] ?? ""}
                  ref={(el) => i() === 0 && !q.options.length && queueMicrotask(() => el.focus())}
                  onInput={(e) => setTyped(q.id, e.currentTarget.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.isComposing) {
                      e.preventDefault();
                      submit();
                    }
                  }}
                />
                <Show when={q.secret}>
                  <button class="icon-btn" onClick={() => setShown(q.id, !shown[q.id])} aria-pressed={!!shown[q.id]} title={shown[q.id] ? "Hide" : "Show"}>
                    <Icon name={shown[q.id] ? "eyeoff" : "eye"} size={14} />
                  </button>
                </Show>
              </div>
            </Show>
          </fieldset>
        )}
      </For>
      <div class="row-actions">
        <button class="btn primary" disabled={!done() || sent()} onClick={submit}>
          Answer
        </button>
        <button class="btn" disabled={sent()} onClick={() => void attempt(call("chat.approve", { id: p.id, approval: p.a.id, decision: "deny" }))} title="Let the agent go on without answers">
          Skip
        </button>
      </div>
    </div>
  );
}

function Approval(p: { id: string; a: ChatApproval }) {
  if (p.a.questions?.length) return <Questions id={p.id} a={p.a} />;
  const [open, setOpen] = createSignal(false);
  const decide = (decision: ApprovalDecision) => void attempt(call("chat.approve", { id: p.id, approval: p.a.id, decision }));
  return (
    <div class="chat-approval" role="alertdialog" aria-label={p.a.title}>
      <div class="chat-approval-title">{p.a.title}</div>
      <Show when={p.a.detail}>
        <button class="linkish" onClick={() => setOpen(!open())}>
          {open() ? "Hide details" : "Show details"}
        </button>
        <Show when={open()}>
          <pre class="chat-pre">{p.a.detail}</pre>
        </Show>
      </Show>
      <div class="row-actions">
        <button class="btn primary" onClick={() => decide("allow")}>
          Allow
        </button>
        <button class="btn" onClick={() => decide("always")} title="Allow this kind of action for the rest of the session">
          Always
        </button>
        <button class="btn" onClick={() => decide("deny")}>
          Deny
        </button>
      </div>
    </div>
  );
}

type TaskState = "" | "waiting" | "running" | "failed" | "done";
const taskLabel: Record<TaskState, string> = { waiting: "Waiting for you", running: "Working…", failed: "Failed", done: "Done", "": "" };
const taskDot: Record<TaskState, string> = { running: "dot-busy", waiting: "dot-wait", failed: "dot-bad", done: "dot-done", "": "" };

function ensureChat(id: string): void {
  if (connOf(id) === "open" && st.sessions[id] && !st.chats[id]) void loadChat(id);
}

function taskState(id: string): TaskState {
  const c = st.chats[id];
  if (!c) return "";
  if (c.approvals.length) return "waiting";
  if (c.busy) return "running";
  for (let i = c.items.length - 1; i >= 0; i--) {
    const it = c.items[i];
    if (it.kind === "assistant") return "done";
    if (it.kind === "notice" && tone(it) === "error") return "failed";
  }
  return "done";
}

/** A delegated task as its parent chat sees it, with the task's own chat loaded once the connection is up. */
function useTask(id: () => string) {
  const session = () => st.sessions[id()];
  const chat = () => st.chats[id()];
  createEffect(() => ensureChat(id()));
  const answer = () => {
    const items = chat()?.items ?? [];
    for (let i = items.length - 1; i >= 0; i--)
      if (items[i].kind === "assistant" || (items[i].kind === "notice" && tone(items[i]) === "error")) return items[i];
    return null;
  };
  const state = () => taskState(id());
  const who = () => [session()?.agent, session()?.modelLabel ?? session()?.model].filter(Boolean).join(" · ");
  return { session, chat, answer, state, who };
}

/** A task this chat's agent delegated: its agent works in a session of its own, shown here instead of as a tab. */
function TaskCard(p: { id: string }) {
  const { session, chat, answer, state, who } = useTask(() => p.id);
  return (
    <Show when={session()} fallback={<div class="chat-task muted small">Task {p.id} was archived</div>}>
      <div class={`chat-task task-${state()}`} aria-label={`Task: ${session()!.title}`}>
        <div class="chat-task-head">
          <span class={`dot ${taskDot[state()]}`} aria-hidden="true" />
          <span class="chat-task-agent">{who()}</span>
          <span class="chat-task-title">{session()!.title}</span>
          <span class="small muted">{taskLabel[state()]}</span>
          <span class="chat-task-actions">
            <Show when={state() === "running" || state() === "waiting"}>
              <button class="linkish" onClick={() => void attempt(call("tasks.stop", { id: p.id }))}>
                Stop
              </button>
            </Show>
            <button class="linkish" onClick={() => openSession(p.id)}>
              Open
            </button>
          </span>
        </div>
        <Show when={answer()}>
          <div class={`chat-task-body ${answer()!.kind === "notice" ? "notice-error" : ""}`}>
            <Markdown text={txt(answer()!)} from={{ session: p.id, item: answer()!.id }} />
          </div>
        </Show>
        <For each={chat()?.approvals ?? []}>{(a) => <Approval id={p.id} a={a} />}</For>
      </div>
    </Show>
  );
}

const PEEK = 12;

/** The latest steps of a delegated agent, live, so it can be watched without leaving the parent chat. */
function TaskPeek(p: { id: string }) {
  let box!: HTMLDivElement;
  const chat = () => st.chats[p.id];
  const items = () => (chat()?.items ?? []).filter((it) => it.kind !== "reasoning" || txt(it)).slice(-PEEK);
  const last = () => items().at(-1)?.id;
  let stick = true;
  createEffect(() => {
    const it = items().at(-1);
    void [items().length, it && "text" in it ? it.text.length : it?.kind === "tool" ? it.output?.length : 0, chat()?.busy];
    if (stick) requestAnimationFrame(() => box && (box.scrollTop = box.scrollHeight));
  });
  return (
    <div
      class="agents-peek"
      id={`peek-${p.id}`}
      ref={box}
      aria-live="polite"
      onScroll={() => (stick = box.scrollHeight - box.scrollTop - box.clientHeight < 40)}
    >
      <Show when={items().length} fallback={<div class="muted small">Nothing yet.</div>}>
        <For each={items()}>
          {(it) => (
            <Switch>
              <Match when={it.kind === "user"}>
                <div class="chat-user">{txt(it)}</div>
              </Match>
              <Match when={it.kind === "assistant"}>
                <div class="chat-assistant">
                  <Markdown text={txt(it)} from={{ session: p.id, item: it.id }} />
                </div>
              </Match>
              <Match when={it.kind === "reasoning"}>
                <Reasoning text={txt(it)} live={!!chat()?.busy && last() === it.id} />
              </Match>
              <Match when={it.kind === "tool"}>
                <ToolRow item={it as Tool} machine={machineOf(p.id)} />
              </Match>
              <Match when={it.kind === "notice"}>
                <div class={`chat-notice notice-${tone(it)}`}>{txt(it)}</div>
              </Match>
            </Switch>
          )}
        </For>
      </Show>
    </div>
  );
}


function AgentRow(p: { id: string; watching: boolean; watch: (on: boolean) => void }) {
  const { session, state, who } = useTask(() => p.id);
  return (
    <Show when={session()}>
      <div class={`agents-row task-${state()}`}>
        <div class="agents-row-head">
          <span class={`dot ${taskDot[state()]}`} aria-hidden="true" />
          <span class="chat-task-title">{session()!.title}</span>
          <span class="chat-task-actions">
            <button
              class="linkish"
              aria-expanded={p.watching}
              aria-controls={`peek-${p.id}`}
              aria-label={`${p.watching ? "Hide" : "Watch"} ${session()!.title}`}
              onClick={() => p.watch(!p.watching)}
            >
              {p.watching ? "Hide" : "Watch"}
            </button>
            <Show when={state() === "running" || state() === "waiting"}>
              <button class="linkish" aria-label={`Stop ${session()!.title}`} onClick={() => void attempt(call("tasks.stop", { id: p.id }))}>
                Stop
              </button>
            </Show>
            <button class="linkish" aria-label={`Open ${session()!.title} in a tab`} onClick={() => openSession(p.id)}>
              Open
            </button>
          </span>
          <span class="agents-row-meta small muted">{[who(), taskLabel[state()]].filter(Boolean).join(" · ")}</span>
        </div>
        <Show when={p.watching}>
          <TaskPeek id={p.id} />
        </Show>
      </div>
    </Show>
  );
}

/** Every agent this chat delegated to, counted where it stays in sight, and opened into a list to watch each one work. */
function AgentsBar(p: { ids: string[] }) {
  const [open, setOpen] = createSignal(false);
  const [watching, setWatching] = createSignal<string | null>(null);
  const states = () => p.ids.map((id) => taskState(id));
  const count = (s: TaskState) => states().filter((x) => x === s).length;
  const finished = () => count("done") + count("failed");
  const hidden = () => prefs().agent_cards === "hidden";
  const dot = () => (count("running") || count("waiting") ? "dot-busy" : count("") ? "" : count("failed") ? "dot-bad" : "dot-ok");
  createEffect(() => p.ids.forEach(ensureChat));
  return (
    <div class="agents" classList={{ open: open() }}>
      <div class="agents-top">
        <button class="agents-head" aria-expanded={open()} onClick={() => setOpen(!open())} title={open() ? "Hide the agents" : "Show the agents"}>
          <span class={`dot ${dot()}`} aria-hidden="true" />
          <span class="agents-count">
            Agents {finished()}/{p.ids.length} finished
          </span>
          <span class="small muted">
            {[
              count("running") && `${count("running")} working`,
              count("waiting") && `${count("waiting")} waiting for you`,
              count("failed") && `${count("failed")} failed`,
            ]
              .filter(Boolean)
              .join(" · ") || (count("") ? "loading…" : "all done")}
          </span>
          <span class="grow" />
          <span class="muted">{open() ? "▾" : "▸"}</span>
        </button>
        <button
          class="linkish agents-cards"
          title={hidden() ? "Show each agent's card in the conversation" : "Keep agents out of the conversation; ones waiting for you still show"}
          onClick={() => void setPref({ agent_cards: hidden() ? "shown" : "hidden" })}
        >
          {hidden() ? "Show cards" : "Hide cards"}
        </button>
      </div>
      <Show when={open()}>
        <div class="agents-list">
          <For each={p.ids}>{(id) => <AgentRow id={id} watching={watching() === id} watch={(on) => setWatching(on ? id : null)} />}</For>
        </div>
      </Show>
    </div>
  );
}


export function Chat(p: { id: string; visible: boolean; focused:boolean }) {
  let list!: HTMLDivElement;
  let ta!: HTMLTextAreaElement;
  let picker!: HTMLInputElement;
  const [text, setText] = createSignal("");
  const [sending, setSending] = createSignal(false);
  const [changingModel, setChangingModel] = createSignal(false);
  const [dragging, setDragging] = createSignal(false);
  const images = usePending();
  const [queue, setQueue] = createSignal<Queued[]>([]);
  createEffect(() => {
    const h = handoff();
    if (!h || h.sid !== p.id) return;
    setHandoff(null);
    if (h.files.length) void images.add(h.files);
    if (h.text) {
      setText(t => t.trim() ? t + "\n\n" + h.text : h.text);
      requestAnimationFrame(() => { if (ta?.isConnected && p.visible) resize(); });
    }
  });
  let stick = true;

  const chat = () => st.chats[p.id];
  const session = () => st.sessions[p.id];
  const [dismissed, dismiss] = createSignal(false);
  createEffect(() => { if (!chat()?.suggestion) dismiss(false); });
  const hint = () => p.visible && !text() && !images.list().length && !queue().length && !sending() && !changingModel() &&
    !chat()?.busy && !chat()?.approvals.length && chat()?.suggestions && !dismissed() && chat()?.suggestion;
  function acceptHint() {
    const value = hint();
    if (!value) return;
    dismiss(true);
    setText(value);
    resize();
    ta.focus();
    ta.setSelectionRange(value.length, value.length);
  }
  async function toggleHints() {
    const id = p.id;
    const enabled = !chat()?.suggestions;
    if (enabled && !await confirmSheet({ title: "Suggest the next message?", body: "After each reply in this chat, your agent may use additional plan quota to suggest a follow-up. You decide what to send.", ok: "Enable suggestions" })) return;
    if (id === p.id && !changingModel() && !chat()?.busy && !sending()) void changeModel(call("chat.suggestions", {id, enabled}));
  }
  const access = () => ACCESS.find((a) => a.value === (session()?.access ?? "ask"));
  const reported = () => session()?.modelLabel?.match(/^(.*?) · (\w+) effort$/);
  const selectedEffort = () => {
    const effort = session()?.effort;
    return effort === "default" ? null : (effort ?? null);
  };
  const displayedEffort = () => {
    const effort = reported()?.[2] ?? selectedEffort();
    return effort ? effortLabels[effort as Effort] ?? effort : "";
  };
  let modelReady: Promise<boolean> | undefined;
  const changeModel = async (change: Promise<unknown>) => {
    setChangingModel(true);
    modelReady = attempt(change.then(() => true)).then(Boolean);
    await modelReady;
    modelReady = undefined;
    setChangingModel(false);
    if (p.visible && p.focused && ta.isConnected) ta.focus();
  };
  const setEffort = (effort: Effort | null) => {
    if (changingModel() || chat()?.busy || sending()) return;
    void changeModel(call("chat.effort", { id: p.id, effort }));
  };
  const pickModel = (agent: string, model: string) => {
    if (changingModel() || chat()?.busy || sending()) return;
    if (agent === session()?.agent && model === (session()?.model ?? "")) return;
    void changeModel(call("chat.switch", { id: p.id, agent, model }).then(() => loadChat(p.id)));
  };

  createEffect(() => {
    if (connOf(p.id) === "open" && p.visible && !chat()) void loadChat(p.id);
  });

  const toBottom = () => requestAnimationFrame(() => list && (list.scrollTop = list.scrollHeight));
  createEffect(() => {
    const items = chat()?.items;
    const last = items?.[items.length - 1];
    void [items?.length, last && "text" in last ? last.text.length : last?.kind === "tool" ? last.output?.length : 0, chat()?.approvals.length, chat()?.busy];
    if (stick) toBottom();
  });
  createEffect(
    on(
      () => p.visible,
      (v) => {
        if (!v) return;
        stick = true;
        toBottom();
        if (!st.palette && !st.composer) requestAnimationFrame(() => {if(p.focused && !document.activeElement?.matches(".pane-divider"))ta?.focus();});
      },
    ),
  );
  onMount(() => {
    // An image takes its height only once it has loaded.
    list.addEventListener("load", () => stick && toBottom(), true);
    list.addEventListener("scroll", () => {
      const below = list.scrollHeight - list.scrollTop;
      stick = below - list.clientHeight < 40;
      if (!list.clientHeight || list.scrollTop > 1200 || !view().start) return;
      setPages(pages() + 1);
      list.scrollTop = list.scrollHeight - below;
    });
  });

  const resize = () => {
    ta.style.height = "auto";
    ta.style.height = Math.min(ta.scrollHeight, 240) + "px";
  };

  const deliver = async (m: Queued): Promise<boolean> => {
    setSending(true);
    const ok = await attempt(call("chat.send", { id: p.id, text: m.text, ...(m.images.length ? { images: m.images } : {}) }));
    setSending(false);
    stick = true;
    return ok !== undefined;
  };

  const clearInput = () => {
    images.clear();
    setText("");
    resize();
  };

  const mainChat = () => {
    const root = ownerOf(p.id);
    return root && st.sessions[root]?.view === "chat" ? root : undefined;
  };
  const [transfer, setTransfer] = createSignal<{root:string; messages:Excerpt[]; instruction:string; command?:string}>();
  const prepareHandoff = (command?: string) => {
    const root = mainChat();
    if (!root) return;
    const messages = excerpts(chat()?.items ?? []);
    if (!messages.length) return toast("Wait for a text message before handing off.", "info");
    setTransfer({root, messages, instruction: command ? handoffCommand(command) ?? "" : "", command});
  };
  const send = async () => {
    if (connOf(p.id) !== "open") return toast("Machine offline. Your draft is still here.", "info");
    if (mainChat() && handoffCommand(text()) !== undefined) {
      if (images.list().length) return toast("Handoff only transfers text. Remove the attached images first.", "info");
      prepareHandoff(text());
      return;
    }

    const m: Queued = { text: text().trim(), images: images.uploads() };
    if ((!m.text && !m.images.length) || sending()) return;
    const draft = text();
    const attachments = images.list();
    const unchanged = () => draft === text() && attachments === images.list();
    // Enter may arrive before the model change is acknowledged. Never send
    // to the old model or replace a draft edited while the request was pending.
    if (modelReady) {
      setSending(true);
      const ready = await modelReady;
      setSending(false);
      if (!ready || !unchanged() || !p.visible || !ta.isConnected) return;
    }
    if (chat()?.busy || queue().length) {
      setQueue([...queue(), m]);
      clearInput();
      if (prefs().while_busy === "steer" && chat()?.busy) void attempt(call("chat.interrupt", { id: p.id }));
      return;
    }
    if ((await deliver(m)) && unchanged()) clearInput();
  };

  createEffect(
    on(
      () => !!chat()?.busy,
      (busy, was) => {
        if (busy || was === false || !queue().length || sending()) return;
        const [next, ...rest] = queue();
        setQueue(rest);
        void deliver(next).then((ok) => !ok && setQueue([next, ...queue()]));
      },
    ),
  );

  const sendNow = (i: number) => {
    const m = queue()[i];
    setQueue([m, ...queue().filter((_, j) => j !== i)]);
    void attempt(call("chat.interrupt", { id: p.id }));
  };

  const modEnter = () => prefs().send_key === "mod-enter";
  const sendHint = () => (modEnter() ? "Ctrl+Enter" : "Enter");
  const kids = createMemo(
    () =>
      Object.values(st.sessions)
        .filter((s) => s.parentId === p.id)
        .sort((a, b) => a.createdAt - b.createdAt)
        .map((s) => s.id),
    [],
    { equals: (a, b) => a.length === b.length && a.every((x, i) => x === b[i]) },
  );
  const tasks = createMemo(() => delegations(chat()?.items ?? [], kids()));
  const agents = () => kids().filter((id) => !st.sessions[id]?.archived);

  const lastId = () => {
    const items = chat()?.items ?? [];
    return items.length ? items[items.length - 1].id : null;
  };
  const live = () => (chat()?.busy ? lastId() : null);

  const shown = (it: ChatItem): boolean => {
    const task = tasks().get(it.id);
    return !task || prefs().agent_cards !== "hidden" || taskState(task) === "waiting";
  };
  const rows = createMemo(
    () => new Map(chatRows((chat()?.items ?? []).filter(shown), { tools: prefs().tool_calls, reasoning: prefs().reasoning, tasks: tasks(), live: live() }).map((r) => [r.key, r])),
  );
  const keys = createMemo(() => [...rows().keys()]);
  const [pages, setPages] = createSignal(0);
  const view = createMemo(
    (v: { start: number; pages: number }) => {
      const n = keys().length;
      const start = pages() === v.pages ? windowStart(n, v.start, stick) : Math.max(0, Math.min(v.start, n) - PAGE);
      return { start, pages: pages() };
    },
    { start: 0, pages: 0 },
  );
  const working = () => {
    const last = [...rows().values()].at(-1);
    return !!last && "work" in last && last.work.some((it) => it.id === live());
  };

  const Item = (r: { it: ChatItem }) => (
    <Switch>
      <Match when={r.it.kind === "user"}>
        <div class="chat-user">
          <Show when={(r.it as User).images?.length}>
            <MessageImages ids={(r.it as User).images!} machine={machineOf(p.id)} />
          </Show>
          <Show when={txt(r.it)}>
            <div>{txt(r.it)}</div>
          </Show>
        </div>
      </Match>
      <Match when={r.it.kind === "assistant"}>
        <div class="chat-assistant">
          <Markdown text={txt(r.it)} from={{ session: p.id, item: r.it.id }} />
        </div>
      </Match>
      <Match when={r.it.kind === "reasoning"}>
        <Reasoning text={txt(r.it)} live={live() === r.it.id} />
      </Match>
      <Match when={tasks().get(r.it.id)}>{(task) => <TaskCard id={task()} />}</Match>
      <Match when={r.it.kind === "tool"}>
        <ToolRow item={r.it as Tool} machine={machineOf(p.id)} />
      </Match>
      <Match when={r.it.kind === "notice"}>
        <div class={`chat-notice notice-${tone(r.it)}`}>{txt(r.it)}</div>
      </Match>
    </Switch>
  );

  return (
    <div
      class={`chat chat-${prefs().chat_width}`}
      classList={{ hidden: !p.visible, dragging: dragging() }}
      onDragOver={(e) => {
        if (!e.dataTransfer?.types.includes("Files")) return;
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={(e) => e.currentTarget === e.target && setDragging(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDragging(false);
        void images.add(imageFiles(e.dataTransfer?.files));
        ta.focus();
      }}
    >
      <Show keyed when={transfer()}>
        {t => <ChatHandoff root={t.root} source={p.id} messages={t.messages} instruction={t.instruction}
          cancel={()=>{ setTransfer(undefined); ta.focus(); }}
          accept={draft=>{
            if (t.command && text() === t.command) setText("");
            setTransfer(undefined);
            focusPane("main");
            setHandoff({sid:t.root, files:[], text:draft});
          }}/>}
      </Show>
      <Show keyed when={st.view === "terminal" && review()?.target.sid === p.id && currentTarget(review()!.target) && review()}>
        {item=><BrowserReview selection={item} attach={async (file,message)=>{
          const valid=()=>ta.isConnected && st.view === "terminal" && review()===item && !!currentTarget(item.target) && !sending();
          if (!valid() || !await images.add([file],valid)) return false;
          focusPane(p.id === st.active ? "main" : p.id);
          setText(t=>t.trim() ? t.trimEnd()+"\n\n"+message : message);
          resize();
          return true;
        }} />}
      </Show>
      <Show when={session() && connOf(p.id) !== "open"}>
        <div class="offline-chat">
          <span>Connection lost. The last response may be incomplete.</span>
          <button class="linkish" onClick={() => void sendToMachine(session()!)}>Send to machine…</button>
        </div>
      </Show>
      <div class="chat-list" ref={list}>
        <div class="chat-inner">
          <Show when={chat()?.ready} fallback={<div class="chat-empty muted">Loading the conversation…</div>}>
            <Show when={!chat()!.items.length && !chat()!.busy}>
              <div class="chat-empty muted">
                No messages yet. {session()?.agent} answers here; {pretty(keyOf("session.view")) || "the view toggle"} opens its own CLI on the same session.
              </div>
            </Show>
            <For each={keys().slice(view().start)}>
              {(key) => {
                const row = createMemo<ChatRow>((prev) => rows().get(key) ?? prev, rows().get(key)!);
                const work = () => {
                  const r = row();
                  return "work" in r ? r.work : null;
                };
                return (
                  <Show when={!work()} fallback={<Work items={work() ?? []} live={live()} machine={machineOf(p.id)} />}>
                    <Item it={(row() as { item: ChatItem }).item} />
                  </Show>
                );
              }}
            </For>
            <For each={chat()!.approvals}>{(a) => <Approval id={p.id} a={a} />}</For>
            <Show when={chat()!.busy && !chat()!.approvals.length && !working()}>
              <div class="chat-working muted">
                <span class="dot dot-busy" aria-hidden="true" /> Working…
              </div>
            </Show>
            <Show when={!chat()!.busy && chat()!.background}>
              <div class="chat-working muted">
                <span class="dot dot-back" aria-hidden="true" /> {behind(chat())}
              </div>
            </Show>
          </Show>
        </div>
      </div>
      <div class="chat-input">
        <Show when={agents().length}>
          <AgentsBar ids={agents()} />
        </Show>
        <Show when={queue().length}>
          <div class="chat-queue" aria-label="Queued messages">
            <For each={queue()}>
              {(m, i) => (
                <div class="chat-queued">
                  <Icon name="clock" size={13} />
                  <span class="chat-queued-text">{m.text || "Image"}</span>
                  <Show when={m.images.length}>
                    <span class="small muted">
                      {m.images.length} {m.images.length === 1 ? "image" : "images"}
                    </span>
                  </Show>
                  <Show when={chat()?.busy && i() === 0}>
                    <button class="linkish" onClick={() => sendNow(i())} title="Stop the agent and send this now">
                      Send now
                    </button>
                  </Show>
                  <button class="icon-btn" onClick={() => setQueue(queue().filter((_, j) => j !== i()))} aria-label="Remove from queue" title="Remove">
                    <Icon name="x" size={12} />
                  </button>
                </div>
              )}
            </For>
          </div>
        </Show>
        <div class="capsule">
          <PendingStrip images={images} />
          <Show when={hint()}>
            <div class="next-prompt">
              <button type="button" onClick={acceptHint} title="Use suggestion (Tab or →)">{hint()} <kbd>Tab</kbd></button>
              <button type="button" aria-label="Dismiss suggestion" title="Dismiss (Esc)" onClick={() => { dismiss(true); ta.focus(); }}>×</button>
            </div>
          </Show>
          <textarea
            ref={ta}
            rows={1}
            value={text()}
            aria-label="Message"
            placeholder={
              chat()?.approvals.length
                ? "The agent is waiting on your answer above…"
                : chat()?.busy
                  ? prefs().while_busy === "steer"
                    ? "The agent is working. Sending stops it and sends this…"
                    : "The agent is working. Your message waits until it is done…"
                  : `Message ${session()?.agent ?? "the agent"}`
            }
            onInput={(e) => {
              setText(e.currentTarget.value);
              resize();
            }}
            onPaste={(e) => {
              const files = imageFiles(e.clipboardData?.files);
              if (!files.length) return;
              e.preventDefault();
              void images.add(files);
            }}
            onKeyDown={(e) => {
              if (hint() && !e.isComposing && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && ["Tab", "ArrowRight", "Escape"].includes(e.key)) {
                e.preventDefault();
                e.stopPropagation();
                if (e.key === "Escape") dismiss(true);
                else acceptHint();
                return;
              }
              if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
              const mod = e.ctrlKey || e.metaKey;
              if (modEnter() !== mod) return;
              e.preventDefault();
              void send();
            }}
          />
          <div class="capsule-bar">
            <Show when={mainChat()}>
              <button class="chat-handoff-btn" title="Hand off selected messages to the main chat" disabled={!chat()?.ready || !chat()?.items.some(i=>i.kind==="user" || i.kind==="assistant")}
                onClick={()=>prepareHandoff()}>Handoff</button>
            </Show>
            <button class="icon-btn" onClick={() => picker.click()} title="Attach images (or paste or drop them)" aria-label="Attach images">
              <Icon name="image" />
            </button>
            <input
              ref={picker}
              type="file"
              accept={IMAGE_ACCEPT}
              multiple
              hidden
              onChange={(e) => {
                void images.add(imageFiles(e.currentTarget.files));
                e.currentTarget.value = "";
                ta.focus();
              }}
            />
            <Dictation
              id={p.id}
              visible={p.visible}
              insert={(words) => {
                setText((draft) => (draft.trim() ? draft.trimEnd() + " " + words : words));
                resize();
                if (p.visible) ta.focus();
              }}
            />
            <Show when={session()?.driver === "claude" || session()?.driver === "codex"}>
              <button class="icon-btn hint-toggle" aria-label="Suggest next prompt" aria-pressed={!!chat()?.suggestions}
                title={chat()?.suggestions ? "Turn off next message suggestions" : "Suggest the next message after each reply"}
                disabled={changingModel() || sending() || chat()?.busy} onClick={toggleHints}>✦</button>
            </Show>
            <span class="tag" title={access()?.title}>
              {access()?.label}
            </span>
            <span class="grow" />
            <Show
              when={session()?.driver}
              fallback={
                <span class="tag" title={[session()?.agent, session()?.modelLabel ?? session()?.model].filter(Boolean).join(" · ")}>
                  {session()?.modelLabel ?? session()?.model ?? session()?.agent}
                </span>
              }
            >
              <ModelPicker
                label="Model and reasoning"
                title={chat()?.busy ? "Wait for the agent to finish before changing model or effort" : "Switch agent, model or reasoning"}
                disabled={changingModel() || chat()?.busy || sending()}
                reasoning={session()?.effort !== undefined}
                agents={agentsOf(p.id).filter((agent) => agent.chat)}
                agent={session()?.agent ?? session()?.driver ?? ""}
                model={session()?.model ?? ""}
                reportedModel={reported()?.[1] || session()?.modelLabel || undefined}
                reportedEffort={displayedEffort()}
                effort={selectedEffort()}
                pickModel={pickModel}
                pickEffort={setEffort}
              />
            </Show>
            <Show when={chat()?.busy}>
              <button class="send stop" onClick={() => void attempt(call("chat.interrupt", { id: p.id }))} aria-label="Stop" title="Stop the agent">
                <Icon name="stop" size={14} />
              </button>
            </Show>
            <Show when={!chat()?.busy || text().trim() || images.list().length}>
              <button
                class="send"
                disabled={(!text().trim() && !images.list().length) || sending()}
                onClick={() => void send()}
                aria-label={chat()?.busy ? (prefs().while_busy === "steer" ? "Stop and send" : "Queue") : "Send"}
                title={`${chat()?.busy ? (prefs().while_busy === "steer" ? "Stop and send" : "Send when the agent is done") : "Send"} (${sendHint()})`}
              >
                <Icon name="up" size={15} />
              </button>
            </Show>
          </div>
        </div>
      </div>
    </div>
  );
}
