import {ToolOutput} from "./ToolOutput.tsx";
import {ReadAloud} from "./ReadAloud.tsx";
import {useImageSend} from "./HeldSend.tsx";
import {CitationDraft} from "./CitationDraft.tsx";
import {type Citation,citationRange,includeCitations,parseSentCitations,readCitations,MAX_QUOTE} from "../t3/assistantCitations.ts";
import {canAcceptChatDrop,readDroppedReference,setReferenceDrag} from "../t3/referenceDrag.ts";
import {takeContext} from "../threadIntent.ts";
import { terminalSelections, updateSelections } from "../terminalSelections.ts";
import { includeOutput, formatTerminalContextLabel } from "../t3/terminalContext.ts";
import { WorkingChanges } from "./WorkingChanges.tsx";
import { turnFolds, duration } from "../t3/turnFolds.ts";
import { turnTime } from "../turnClock.ts";
import { recover, persist, markDraft, readText, saveText, type Queued } from "../composerRecovery.ts";
import { SelectionActions } from "./SelectionActions.tsx";
import { lazy } from "solid-js";
const ProposedPlan = lazy(() => import("./ProposedPlan.tsx"));
const RichPrompt = lazy(() => import("./RichPrompt.tsx"));
import { messageMatches } from "./messageMatches.ts";
import { promptMenu } from "./PromptMenu.tsx";
import { PromptStash } from "./PromptStash.tsx";
import { sendToMachine } from "./SendToMachine.tsx";
import { ChatHandoff } from "./ChatHandoff.tsx";
import { handoffCommand, excerpts, type Excerpt } from "../sideChat.ts";
import { ownerOf } from "../workspaceStore.ts";
import { readTimelinePosition } from "../t3/timelineScrollAnchoring.ts";
import { PAGE, windowStart } from "../chatWindow.ts";
import { linkedMessage, withThreads, copyThread } from "../threadLinks.ts";
import { showMenu } from "../ui/Menu.tsx";
import { focusPane, newChatTab, openBeside } from "../editors.ts";
import { BrowserReview } from "./BrowserReview.tsx";
import { review, currentTarget } from "../browser.ts";
import { Dictation } from "./Dictation.tsx";
import { For, Match, Show, Switch, createResource, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { chatRows, delegations, workSummary } from "@saturn/protocol";
import { createStore } from "solid-js/store";
import type { ApprovalDecision, ChatAnswers, ChatApproval, ChatItem, ChatQuestion, ChatRow, Effort, WorkItem } from "@saturn/protocol";
import { agentsOf, attempt, call, connOf, loadChat, machineOf, openSession, st, toast } from "../state.ts";
import { keyOf, pretty } from "../keys.ts";
import { behind } from "../phase.ts";
import { workLabel } from "../format.ts";
import { CopyText, Markdown } from "./Markdown.tsx";
import { ACCESS } from "./Composer.tsx";
import { shouldRedirectInputToComposer, shouldTypeToFocusComposer } from "../t3/composerFocusRedirect.ts";
import { formatThreadFindCount, stepThreadFindIndex } from "../t3/threadFind.ts";
import { visiblePrompt, buildComposerPromptHistoryEntries, stepComposerPromptHistory, type ComposerPromptHistoryPosition } from "../t3/composerPromptHistory.ts";
import { TimelineMinimap } from "./TimelineMinimap.tsx";
import { AccessPicker } from "./AccessPicker.tsx";
import { useTimeline } from "./timeline.ts";
import { commandDisplayText, commandProgramName } from "../t3/commandLabel.ts";
import { ModelPicker, effortLabels } from "./ModelPicker.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { Icon } from "../ui/Icon.tsx";
import { FileChips, usePendingFiles } from "./Files.tsx";
import { pasteAtCaret, zoom, IMAGE_TYPES, MessageImages, PendingStrip, usePending } from "./Images.tsx";
import { prefs, setPref } from "../prefs.ts";
import { handoff, setHandoff } from "../snapshots.ts";

type Tool = Extract<ChatItem, { kind: "tool" }>;

type User = Extract<ChatItem, { kind: "user" }>;

const txt = (it: ChatItem): string => it.kind==="user" ? visiblePrompt(it.text) : "text" in it ? it.text : "";
const tone = (it: ChatItem): string => (it.kind === "notice" ? it.tone : "");

// Adapted from T3 Code TimelineUserMessageRow and useTallEnoughToFold.
function UserMessage(p: {text: string; found:boolean}) {
  const message = createMemo(() => linkedMessage(p.text));
  const [tall,setTall]=createSignal(false);
  const [expanded,setExpanded]=createSignal(false);
  let body!:HTMLDivElement;
  onMount(()=>{
    const observer=new ResizeObserver(entries=>{
      const height=entries.at(-1)?.borderBoxSize?.[0]?.blockSize??body.offsetHeight;
      if(height)setTall(height>=22*(Number.parseFloat(getComputedStyle(document.documentElement).fontSize)||16));
    });
    observer.observe(body);
    onCleanup(()=>observer.disconnect());
  });
  const cited = createMemo(() => parseSentCitations(message().draft));
  return <>
    <div classList={{"prompt-fold":tall() && !expanded() && !p.found}}>
      <div ref={body}>
        <Show when={cited()} fallback={message().draft}>
          {(parsed) => (
            <>
              <Show when={parsed().lead}>
                <div style={{ "margin-bottom": "8px" }}>{parsed().lead}</div>
              </Show>
              <div class="sent-citations">
                <For each={parsed().citations}>
                  {(c) => (
                    <div class="sent-citation-card">
                      <blockquote class="sent-citation-quote">{c.quote}</blockquote>
                      <Show when={c.note}>
                        <div class="sent-citation-note">{c.note}</div>
                      </Show>
                    </div>
                  )}
                </For>
              </div>
            </>
          )}
        </Show>
      </div>
    </div>
    <Show when={tall() && !p.found}>
      <button class="prompt-expand" aria-expanded={expanded()} onClick={()=>setExpanded(v=>!v)}>{expanded()?"Show less":"Show more"}</button>
    </Show>
    <For each={message().ids}>{id =>
      <Show when={st.sessions[id]?.view === "chat"}>
        <button class="linkish thread-source ref-chip ref-chat" onClick={() => openBeside(st.active, id)}>Open thread · {st.sessions[id].title}</button>
      </Show>
    }</For>
    <Show when={message().context}>
      <details class="linked-context"><summary>Shared conversation</summary>{message().context}</details>
    </Show>
  </>;
}

function ToolRow(p: { session:string; item: Tool; machine: string | null }) {
  const [open, setOpen] = createSignal(prefs().tool_calls === "expanded");
  const shell = () => /^(bash|shell|exec_command|command|terminal)$/i.test(p.item.name);
  const label = createMemo(() => shell() ? commandProgramName(p.item.summary) ?? p.item.name : p.item.name);
  const icon = () => (p.item.status === "running" ? "…" : p.item.status === "error" ? "✗" : "✓");
  return (
    <div class={`chat-tool tool-${p.item.status}`}>
      <button class="chat-tool-head" onClick={() => setOpen(!open())} aria-expanded={open()}>
        <span class="chat-tool-icon" aria-hidden="true">
          {icon()}
        </span>
        <span class="chat-tool-name">{label()}</span>
        <span class="chat-tool-sum mono">{shell() ? commandDisplayText(p.item.summary) : p.item.summary}</span>
      </button>
      <Show when={open()}>
        <ToolOutput item={p.item} session={p.session}/>
      </Show>
      <Show when={p.item.images?.length}>
        <MessageImages ids={p.item.images!} machine={p.machine} />
      </Show>
    </div>
  );
}

function Working() {
  const started = Date.now();
  const [seconds, setSeconds] = createSignal(0);
  onMount(() => {
    const timer = setInterval(() => setSeconds(Math.floor((Date.now() - started) / 1000)), 1000);
    onCleanup(() => clearInterval(timer));
  });
  return (
    <div class="chat-working muted">
      <span class="dot dot-busy" aria-hidden="true" /> Working…
      <Show when={seconds() >= 2}>
        <span>{seconds() >= 60 ? Math.floor(seconds() / 60) + "m " : ""}{seconds() % 60}s</span>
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
        <Show when={!open()}><span class="thought-preview" dir="auto">{p.text.slice(0,512).replace(/^#+\s*|\*\*/g,"")}</span></Show>
      </button>
      <Show when={open()}>
        <div class="chat-reason-body"><Markdown text={p.text} /></div>
      </Show>
    </div>
  );
}

/** The work between two messages, folded to one line; while the agent is on it the line shows the latest step. */
function Work(p: { session: string; items: WorkItem[]; live: string | null; machine: string | null }) {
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
                  <ToolRow session={p.session} item={it() as Tool} machine={p.machine} />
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
  const [open, setOpen] = createSignal(st.sessions[p.id]?.driver === "pi");
  const [sending,setSending]=createSignal(false);
  const decide = async (decision: ApprovalDecision) => {
    if (sending()) return;
    setSending(true);
    try { await attempt(call("chat.approve", { id: p.id, approval: p.a.id, decision })); }
    finally { setSending(false); }
  };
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
        <button class="btn primary" disabled={sending()} onClick={() => void decide("allow")}>
          Allow
        </button>
        <Show when={st.sessions[p.id]?.driver !== "pi"}>
        <button class="btn" disabled={sending()} onClick={() => void decide("always")} title="Allow this kind of action for the rest of the session">
          Always
        </button>
        </Show>
        <button class="btn" disabled={sending()} onClick={() => void decide("deny")}>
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
  const { session, answer, state, who } = useTask(() => p.id);
  const openSide = () => openBeside(st.active, p.id);
  return (
    <Show when={session()} fallback={<div class="chat-task muted small">Task {p.id} was archived</div>}>
      <div
        class={`chat-task task-${state()}`}
        aria-label={`Task: ${session()!.title}`}
        draggable
        onDragStart={(e) => setReferenceDrag(e.dataTransfer, { kind: "subagent", label: session()!.title, value: p.id })}
        onContextMenu={(e) =>
          showMenu(
            e,
            [
              { label: "Open beside chat", run: openSide },
              { label: "Open in main view", run: () => openSession(p.id) },
              { label: "Copy thread link", run: () => void copyThread(p.id) },
            ],
            session()!.title,
          )
        }
      >
        <div class="chat-task-head">
          <span class={`dot ${taskDot[state()]}`} aria-hidden="true" />
          <span class="chat-task-agent">{who()}</span>
          <button class="linkish chat-task-title" onClick={openSide} title="Open subagent beside chat">
            {session()!.title}
          </button>
          <span class="small muted">{taskLabel[state()]}</span>
          <span class="chat-task-actions">
            <Show when={state() === "running" || state() === "waiting"}>
              <button class="linkish" onClick={() => void attempt(call("tasks.stop", { id: p.id }))}>
                Stop
              </button>
            </Show>
            <button class="linkish" onClick={openSide} title="Open beside chat (right-click for main view)">
              Open beside
            </button>
          </span>
        </div>
        <Show when={answer()}>
          <div class={`chat-task-body ${answer()!.kind === "notice" ? "notice-error" : ""}`}>
            <Markdown text={txt(answer()!)} from={{ session: p.id, item: answer()!.id }} />
          </div>
        </Show>
      </div>
    </Show>
  );
}

// Keep delegated requests reachable even when their tool card is outside the
// current history window, or the task was started outside the parent transcript.
function ChildApprovals(p: { ids:string[] }) {
  const waiting=createMemo(()=>p.ids.filter(id=>st.live[id]?.approvals.length));
  return <Show when={waiting().length}>
    <section class="child-approvals" aria-label="Agent requests">
      <For each={waiting()}>{id=><div>
        <button class="linkish" onClick={()=>openSession(id)}>
          {st.sessions[id]?.title} · {st.sessions[id]?.agent} <Icon name="chev-r" size={12}/>
        </button>
        <For each={st.live[id]?.approvals}>{a=><Approval id={id} a={a}/>}</For>
      </div>}</For>
    </section>
  </Show>;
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
                <div class="chat-user" >{txt(it)}</div>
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
                <ToolRow session={p.id} item={it as Tool} machine={machineOf(p.id)} />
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
  const openSide = () => openBeside(st.active, p.id);
  return (
    <Show when={session()}>
      <div
        class={`agents-row task-${state()}`}
        draggable
        onDragStart={(e) => setReferenceDrag(e.dataTransfer, { kind: "subagent", label: session()!.title, value: p.id })}
        onContextMenu={(e) =>
          showMenu(
            e,
            [
              { label: "Open beside chat", run: openSide },
              { label: "Open in main view", run: () => openSession(p.id) },
              { label: "Copy thread link", run: () => void copyThread(p.id) },
            ],
            session()!.title,
          )
        }
      >
        <div class="agents-row-head">
          <span class={`dot ${taskDot[state()]}`} aria-hidden="true" />
          <button class="linkish chat-task-title" onClick={openSide} title="Open beside chat">
            {session()!.title}
          </button>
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
            <button class="linkish" aria-label={`Open ${session()!.title} beside chat`} onClick={openSide}>
              Open beside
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
  const [rich, setRich] = createSignal(false);
  const toggleRich = () => {
    if (!setRich(v => !v)) requestAnimationFrame(() => { ta.focus(); resize(); });
  };
  let ta!: HTMLTextAreaElement;
  let picker!: HTMLInputElement;
  const [resume, {mutate: setResume}] = createResource(
    () => p.visible && connOf(p.id) === "open" ? [p.id, !!st.limited[p.id], !!st.chats[p.id]?.busy] as const : false,
    ([id]) => attempt(call("chat.resume", {id})),
  );
  const [text, setText] = createSignal(readText(p.id));
  const citationKey="citations:"+p.id;
  const [citations,setCitations]=createSignal(readCitations(readText(citationKey)));
  const hasContext=()=>!!(citations().length || selections().length);
  createEffect(()=>{
    try { saveText(citationKey,citations().length?JSON.stringify(citations()):""); }catch{storageError();}
  });
  const cite=(c:Citation)=>{
    if(c.text.length>MAX_QUOTE)return toast("Select up to 8,000 characters to cite.");
    setCitations(items=>[...items,c]);
  };
  let citationTimer:ReturnType<typeof setTimeout>;
  let highlight:Highlight|undefined;
  const clearCitation=()=>{
    clearTimeout(citationTimer);
    if(highlight && CSS.highlights?.get("saturn-citation")===highlight)CSS.highlights.delete("saturn-citation");
  };
  onCleanup(clearCitation);
  function revealDetails(range:Range){
    for(let node=range.startContainer.parentElement;node;node=node.parentElement){
      if(node instanceof HTMLDetailsElement)node.open=true;
    }
  }
  const showCitation=(c:Citation)=>{
    clearCitation();
    jumpTo(c.messageId);
    const fold=folds().hidden.get(c.messageId);
    if(fold && !openFold(fold))toggleFold(fold);
    requestAnimationFrame(()=>{
      if(!p.visible)return;
      const body=list.querySelector('[data-message="'+CSS.escape(c.messageId)+'"] .md');
      const range=body && citationRange(body,c);
      if(!range)return toast("The original passage is no longer available.");
      revealDetails(range);
      list.scrollTop+=range.getBoundingClientRect().top-list.getBoundingClientRect().top-50;
      if(typeof Highlight!=="undefined" && CSS.highlights){
        highlight=new Highlight(range);
        CSS.highlights.set("saturn-citation",highlight);
        citationTimer=setTimeout(clearCitation,4000);
      }else{
        document.getSelection()?.removeAllRanges();
        document.getSelection()?.addRange(range);
      }
    });
  };
  let warned = false;
  function storageError() {
    if (!warned) toast("Could not save your draft on this device. Keep this window open.", "error");
    warned = true;
  }
  createEffect(() => {
    try { saveText(p.id,text()); } catch { storageError(); }
  });
  const [sending, setSending] = createSignal(false);
  const [changingSetting, setChangingSetting] = createSignal(false);
  const [dragging, setDragging] = createSignal(false);
  const images = usePending(edit => setText(edit));
  const docs = usePendingFiles();
  const intake=useImageSend(images);
  const preparing=intake.preparing;
  createEffect(()=>{if(!p.visible)intake.cancel();});
  const addFiles = (files: FileList | File[] | null | undefined) => {
    void intake.add(Array.from(files ?? []).filter(f=>IMAGE_TYPES.includes(f.type)));
    void docs.add(Array.from(files ?? []).filter(f => !IMAGE_TYPES.includes(f.type)));
  };
  const [editing, setEditing] = createSignal<Queued>();
  const [revision, setRevision] = createSignal("");
  const saveEdit = () => {
    const item = editing();
    if (!item || !(revision().trim() || item.images.length || item.files.length)) return;
    setQueue(q => q.map(m => m === item ? { ...m, text: revision().trim() } : m));
    setEditing(undefined);
    ta.focus();
  };
  const [queue, setQueue] = createSignal<Queued[]>([]);
  const [recovered, setRecovered] = createSignal(false);
  const [paused, setPaused] = createSignal(false);
  let disposedDraft = false;
  onCleanup(() => { disposedDraft = true; });
  onMount(async () => {
    try {
      const saved = await recover(p.id);
      if (disposedDraft || !saved) return;
      if (saved.queue.length) {
        setPaused(true);
        setQueue(saved.queue);
      }
      images.restore(saved.images);
      await docs.add(saved.files);
    } catch { storageError(); }
    finally { if (!disposedDraft) setRecovered(true); }
  });
  createEffect(() => {
    markDraft(p.id, hasContext() || !!text() || !!images.list().length || !!docs.list().length || !!queue().length);
  });
  createEffect(() => {
    if (!recovered()) return;
    const value = {queue:queue(), files:docs.list(), images:images.list().map(({name,upload})=>({name,upload}))};
    void persist(p.id,value).catch(storageError);
  });
  createEffect(() => {
    const h = handoff();
    if (!h || h.sid !== p.id) return;
    setHandoff(null);
    if (h.files.length) addFiles(h.files);
    if (h.text) {
      setText(t => t.trim() ? t + "\n\n" + h.text : h.text);
      requestAnimationFrame(() => { if (ta?.isConnected && p.visible) resize(); });
    }
  });
  const chat = () => st.chats[p.id];
  const session = () => st.sessions[p.id];
  const canPlan=()=>!!session()?.driver && session()?.driver!=="acp" && session()?.access!=="readonly";
  const selections=()=>terminalSelections(p.id);
  const [context]=createResource(()=>p.visible && chat()?.ready && !chat()?.busy && connOf(p.id)==="open"?[p.id,chat()?.items.at(-1)?.id] as const:false,
    ([id])=>takeContext(id));
  const usage=()=>context.latest;
  const percent=()=>usage()?.limit && usage()?.used!=null?Math.round(100*usage()!.used!/usage()!.limit!):null;
  const compact=async()=>{
    if(chat()?.busy)return toast("Wait for this turn to finish.");
    if(!await confirmSheet({title:"Compact context?",body:"Ask the provider to summarize earlier messages. This can consume tokens and omit details.",ok:"Compact"}))return;
    if(await attempt(call("chat.compact",{id:p.id})))toast("Compaction requested");
  };
  const [workspaceRevision,setWorkspaceRevision]=createSignal(0);
  const [turns,setTurns]=createSignal<import("@saturn/protocol").TurnRecord[]>([]);
  createEffect(()=>{
    if(!p.visible || !chat()?.ready || chat()?.busy || connOf(p.id)!=="open")return;
    const id=p.id;
    void chat()?.items.at(-1)?.id;
    let cancelled=false;
    onCleanup(()=>{cancelled=true;});
    void call("chat.turns",{id}).then(rows=>{if(!cancelled)setTurns(rows);},()=>{});
  });
  const records=createMemo(()=>new Map(turns().map(t=>[t.id,t])));
  const [mode,setMode]=createSignal<boolean>();
  const planning=()=>mode()??(canPlan() && !!turns().at(-1)?.plan);
  const togglePlan=()=>setMode(!planning());
  const preparePlan=(value:string,plan:boolean)=>{
    setMode(plan);
    replacePrompt((text().trim()?text().trimEnd()+"\n\n":"")+value);
  };
  const [dismissed, dismiss] = createSignal(false);
  createEffect(() => { if (!chat()?.suggestion) dismiss(false); });
  const hint = () => p.visible && !hasContext() && !text() && !docs.list().length && !images.list().length && !queue().length && !sending() && !changingSetting() &&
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
    if (id === p.id && !changingSetting() && !chat()?.busy && !sending()) void changeSetting(call("chat.suggestions", {id, enabled}));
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
  const changeSetting = async (change: Promise<unknown>) => {
    setChangingSetting(true);
    modelReady = attempt(change.then(() => true)).then(Boolean);
    await modelReady;
    modelReady = undefined;
    setChangingSetting(false);
    if (p.visible && p.focused && ta.isConnected) ta.focus();
  };
  const setEffort = (effort: Effort | null) => {
    if (changingSetting() || chat()?.busy || sending()) return;
    void changeSetting(call("chat.effort", { id: p.id, effort }));
  };
  const pickModel = (agent: string, model: string) => {
    if (changingSetting() || chat()?.busy || sending()) return;
    if (agent === session()?.agent && model === (session()?.model ?? "")) return;
    void changeSetting(call("chat.switch", { id: p.id, agent, model }).then(() => loadChat(p.id)));
  };

  createEffect(() => {
    if (connOf(p.id) === "open" && p.visible && !chat()) void loadChat(p.id);
  });

  let recalled: ComposerPromptHistoryPosition | null = null;
  const prompts = createMemo(() => buildComposerPromptHistoryEntries(chat()?.items ?? []));
  function recallPrompt(e:KeyboardEvent) {
    if(e.isComposing || e.altKey || e.metaKey || e.ctrlKey || e.shiftKey ||
       (e.key!=="ArrowUp" && e.key!=="ArrowDown") || (text() && !recalled))return false;
    const step=stepComposerPromptHistory({entries:prompts(),position:recalled,currentPrompt:text(),
      direction:e.key==="ArrowUp"?"backward":"forward"});
    if(!step)return false;
    e.preventDefault();
    recalled=step.position;
    setText(step.prompt);
    return true;
  }
  const lastUser = createMemo(() => chat()?.items.findLast(it => it.kind === "user")?.id ?? null);
  const timeline = useTimeline(p.id, () => list, () => p.visible, () => !!chat()?.ready, lastUser);
  let stick = true;
  createEffect(on(() => p.visible, visible => {
    if (visible && !st.palette && !st.composer) requestAnimationFrame(() => {
      if (p.focused && !document.activeElement?.matches(".pane-divider")) ta?.focus();
      resize();
    });
  }));
  onMount(() => {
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

  const [finding, setFinding] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [index, setIndex] = createSignal(0);
  let findInput: HTMLInputElement | undefined;
  const hits = createMemo(() => {
    const needle = query().toLowerCase().trim();
    if (!needle || !finding()) return [];
    const matches: { id: string; occurrence: number }[] = [];
    for (const item of chat()?.items ?? []) {
      if (item.kind !== "user" && item.kind !== "assistant") continue;
      const body = txt(item).toLowerCase();
      let occurrence = 0;
      for (let pos = body.indexOf(needle); pos >= 0; pos = body.indexOf(needle,pos+needle.length))
        matches.push({id:item.id, occurrence:occurrence++});
    }
    return matches;
  });
  const result = () => hits()[Math.min(index(), hits().length - 1)];
  createEffect(() => {
    const hit = result();
    if (!hit || !p.visible || !p.focused) return;
    const needle = query().trim();
    const frame = requestAnimationFrame(() => {
      jumpTo(hit.id);
      const row = list.querySelector<HTMLElement>('[data-message="' + CSS.escape(hit.id) + '"]');
      if (!row || typeof Highlight === "undefined" || !CSS.highlights) return;
      const ranges = messageMatches(row, needle);
      const range = ranges[hit.occurrence];
      CSS.highlights.set("saturn-matches", new Highlight(...ranges));
      if (!range) return;
      revealDetails(range);
      CSS.highlights.set("saturn-current", new Highlight(range));
      const rect = range.getBoundingClientRect();
      const bounds = list.getBoundingClientRect();
      if (rect.bottom > bounds.bottom || rect.top < bounds.top)
        list.scrollTop += rect.top - bounds.top - bounds.height / 3;
    });
    onCleanup(() => {
      cancelAnimationFrame(frame);
      CSS.highlights?.delete("saturn-current");
      CSS.highlights?.delete("saturn-matches");
    });
  });
  const step = (delta: number) => setIndex(i => stepThreadFindIndex(i, hits().length, delta));
  const closeFind = () => { setFinding(false); ta.focus(); };
  const insert = (value: string) => {
    ta.focus();
    ta.setRangeText(value, ta.value.length, ta.value.length, "end");
    setText(ta.value);
    recalled = null;
    resize();
  };
  onMount(() => {
    const active = () => p.visible && p.focused && st.view === "terminal" && !st.composer && !st.palette;
    const key = (e: KeyboardEvent) => {
      if (!active() || e.defaultPrevented || chat()?.approvals.length) return;
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        setFinding(true);
        findInput?.focus();
        findInput?.select();
      } else if (shouldTypeToFocusComposer(e)) {
        e.preventDefault();
        insert(e.key);
      }
    };
    const paste = (e: ClipboardEvent) => {
      if (!active() || chat()?.approvals.length || !shouldRedirectInputToComposer(e) || !e.clipboardData) return;
      if (e.clipboardData.files.length) { images.paste(e.clipboardData.files, addFiles, insert); ta.focus(); }
      else if (e.clipboardData.getData("text/plain")) insert(e.clipboardData.getData("text/plain"));
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", key);
    window.addEventListener("paste", paste);
    onCleanup(() => { window.removeEventListener("keydown", key); window.removeEventListener("paste", paste); });
  });

  const [pending, setPending] = createSignal<{message: Queued; previous: string | null}>();
  const [fresh,setFresh]=createSignal(false);
  const firstUser=()=>chat()?.items.find(i=>i.kind==="user" || i.kind==="assistant");
  const deliver = async (m: Queued, target=p.id): Promise<boolean> => {
    setPending({message:m, previous:lastUser()});
    setSending(true);
    const ok = await attempt(docs.stream(m.files, machineOf(p.id), () => !ta.isConnected, upload =>
      call(m.plan?"chat.plan":"chat.send", { id: target, text: m.text, upload, ...(m.images.length ? { images: m.images } : {}) })));
    setPending(undefined);
    setSending(false);
    return ok !== undefined;
  };

  const clearInput = () => {
    setCitations([]);
    updateSelections(p.id,[]);
    menu.close();
    docs.clear();
    images.clear();
    recalled = null;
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
  function replacePrompt(value: string) {
    recalled = null;
    setText(value);
    ta.focus();
    ta.setSelectionRange(value.length, value.length);
    resize();
  }
  const openControl = (label: string) => ta.closest(".capsule")?.querySelector<HTMLButtonElement>('button[aria-label="' + label + '"]')?.click();
  const menu = promptMenu(p.id, () => ta, () => replacePrompt(ta.value), () => [
    ...(session()?.driver && session()?.driver!=="acp"?[{id:"compact",detail:"Summarize earlier context",run:()=>void compact()}]:[]),
    ...(canBranch() && firstUser()?.kind==="user"?[{id:"clear",detail:"Start fresh on the next message",run:()=>setFresh(true)}]:[]),
    ...(canPlan()?[{id:"plan",detail:planning()?"Exit plan mode":"Plan before implementing",run:togglePlan}]:[]),
    {id: "model", detail: "Switch model or reasoning", run: () => openControl("Model and reasoning")},
    ...(session()?.access === "readonly" ? [] : [{id:"access", detail:"Change approval mode", run: () => openControl("Access")}]),
    {id: "attach", detail: "Attach files or images", run: () => picker.click()},
    {id: "find", detail: "Find in conversation", run: () => { setFinding(true); findInput?.focus(); }},
    {id: "stash", detail: "Restore a saved prompt", run: () => openControl("Prompt stash")},
    {id: "latest", detail: "Jump to latest message", run: timeline.bottom},
    ...(mainChat() ? [{id:"handoff", detail:"Hand off to the main chat", run: () => prepareHandoff()}] : []),
  ]);
  const canBranch = () => !!session()?.driver && !session()?.parentId && session()?.access !== "readonly" && !mainChat();
  const checkpoints=createMemo(()=>{
    const map=new Map<string,number>();
    const items=chat()?.items??[];
    const history=turns();
    let index=history.length-1, found=false, changed=false;
    if(!history.length || history.at(-1)?.id!==items.at(-1)?.id)return map;
    for(let i=items.length-1;i>=0;i--){
      const item=items[i];
      if(item.kind==="user"){
        if(!found)break;
        if(changed)map.set(item.id,index+1);
        found=false;
      }else if(!found && item.kind==="assistant"){
        const turn=history[index--];
        if(turn?.id!==item.id || !turn.changes || turn.changes.skipped || turn.changes.files.some(f=>f.deleted))break;
        changed ||= turn.changes.total>0;
        found=true;
      }
    }
    return map;
  });
  const rewindFiles=async(item:ChatItem)=>{
    const start=checkpoints().get(item.id);
    if(start===undefined)return;
    const range=turns().slice(start), messages=range.map(t=>t.id);
    const paths=[...new Set(range.flatMap(t=>t.changes!.files.map(f=>f.path)))];
    const id=p.id;
    if(!await confirmSheet({title:"Rewind conversation and files?",danger:true,ok:"Rewind files",
      body:"Restore "+paths.length+(paths.length===1?" file":" files")+" from before "+range.length+(range.length===1?" turn":" turns")+", including concurrent edits. New files may be removed. The original conversation remains available. "+paths.join(", ")}))return;
    if(!await attempt(call("chat.rewindFiles",{id,messages})))return;
    setWorkspaceRevision(v=>v+1);
    const next=await attempt(call("chat.branch",{id,message:item.id,before:true}));
    if(!next){await attempt(call("chat.rewindFiles",{id,messages,redo:true}));return;}
    setHandoff({sid:next.id,files:[],text:linkedMessage(txt(item)).draft});
    openSession(next.id);
  };
  const branch = async (item: ChatItem) => {
    const before = item.kind === "user";
    const source = p.id;
    if (!await confirmSheet({
      title: before ? "Rewind to this prompt?" : "Fork from this reply?",
      body: (before ? "Open the earlier conversation with this prompt as an editable draft. Reattach any files or images. " : "Continue in a separate chat through this reply. ") +
        "The original thread stays intact. The new agent gets the text history and shares the same files. No file changes are undone.",
      ok: before ? "Rewind" : "Fork chat",
    })) return;
    const next = await attempt(call("chat.branch", {id:source,message:item.id,before}));
    if (!next) return;
    if (item.kind === "user") setHandoff({sid:next.id,files:[],text:linkedMessage(txt(item)).draft});
    openSession(next.id);
  };
  const piSteer = () => session()?.driver==="pi" && prefs().while_busy==="steer" && !queue().length;
  const busyAction = () => piSteer() ? "Steer Pi" : prefs().while_busy==="steer" && !paused() && session()?.driver!=="pi" ? "Stop and send" : "Queue";
  const send = async () => {
    if (!recovered() || sending()) return;
    if(intake.hold(()=>[p.id,p.visible,p.focused,text(),docs.list(),selections(),citations(),planning(),fresh(),
      session()?.model,session()?.agent,session()?.access,session()?.effort,busyAction(),chat()?.busy],()=>void send()))return;
    menu.close();
    if (connOf(p.id) !== "open") return toast("Machine offline. Your draft is still here.", "info");
    if (mainChat() && handoffCommand(text()) !== undefined) {
      if (images.list().length || docs.list().length || hasContext()) return toast("Handoff only transfers text. Remove attachments first.", "info");
      prepareHandoff(text());
      return;
    }

    const selected=selections(),quoted=citations();
    const m: Queued = { plan:planning(), files: docs.list(), text: includeOutput(includeCitations(text().trim(),quoted),selected), images: images.uploads() };
    if(m.plan && !canPlan()) return toast("Choose Claude, Codex or Pi for planning.","error");
    if ((!m.text && !m.images.length && !m.files.length) || preparing() || sending()) return;
    const draft = text();
    const attachments = images.list();
    const unchanged = () => quoted===citations() && selected===selections() && draft === text() && attachments === images.list() && m.files === docs.list();
    // Enter may arrive before the model change is acknowledged. Never send
    // to the old model or replace a draft edited while the request was pending.
    if (modelReady) {
      setSending(true);
      const ready = await modelReady;
      setSending(false);
      if (!ready || !unchanged() || !p.visible || !ta.isConnected) return;
    }
    if (m.text.includes("saturn://thread/")) {
      setSending(true);
      const expanded = await attempt(withThreads(m.text));
      setSending(false);
      if (!expanded || !unchanged() || !p.visible) return;
      m.text = expanded;
    }
    if(fresh()) {
      if(chat()?.busy || queue().length || !canBranch() || firstUser()?.kind!=="user")
        return toast("Finish this turn and its queue before starting fresh.","info");
      setSending(true);
      const next=await attempt(call("chat.branch",{id:p.id,message:firstUser()!.id,before:true}));
      if(!next){setSending(false);return;}
      const title=m.text.split("\n")[0]?.trim().slice(0,70) || "New chat";
      await attempt(call("sessions.rename",{id:next.id,title}));
      if(await deliver(m,next.id)){
        setFresh(false);
        if(unchanged())clearInput();
        if(p.visible && p.focused)openSession(next.id);
      }
      return;
    }
    // Pi accepts additional prompts with streamingBehavior=steer. Interrupting
    // would clear Pi's own queue and cancel pending tool approvals.
    if ((chat()?.busy && (m.plan || !piSteer())) || queue().length) {
      setQueue([...queue(), m]);
      clearInput();
      if (busyAction()==="Stop and send" && chat()?.busy) void attempt(call("chat.interrupt", { id: p.id }));
      return;
    }
    if ((await deliver(m)) && unchanged()) clearInput();
  };

  // One dispatch per busy → idle transition. An exceptionally fast reply can
  // finish before chat.send resolves. Keep that transition until the RPC settles.
  const [dispatch, setDispatch] = createSignal(false);
  createEffect(on(() => chat()?.busy, (busy, previous) => {
    if (busy === false && previous && queue().length) setDispatch(true);
  }));
  createEffect(() => {
    if (!queue().length) { setDispatch(false); setPaused(false); return; }
    if (connOf(p.id) !== "open") { setPaused(true); return; }
    if (!dispatch() || paused() || editing() || sending() || changingSetting() || !chat()?.ready || chat()?.busy) return;
    setDispatch(false);
    const [next,...rest] = queue();
    setQueue(rest);
    void deliver(next).then(ok => {
      if (!ok) {
        setQueue(q => [next,...q]);
        setPaused(true);
      }
    });
  });
  const resumeQueue = () => {
    setPaused(false);
    if (!chat()?.busy) setDispatch(true);
  };

  let draggedMessage: Queued | undefined;
  const moveQueued = (item: Queued, delta: number) => setQueue(current => {
    const i = current.indexOf(item);
    const j = i + delta;
    if (i < 0 || j < 0 || j >= current.length) return current;
    const next = [...current];
    [next[i], next[j]] = [next[j], next[i]];
    return next;
  });

  const sendNow = (i: number) => {
    const m = queue()[i];
    if (session()?.driver==="pi" && !m.plan && chat()?.busy) {
      setQueue(q=>q.filter(item=>item!==m));
      void deliver(m).then(ok=>{
        if (!ok) {setQueue(q=>[m,...q]);setPaused(true);}
      });
      return;
    }
    setQueue([m, ...queue().filter((_, j) => j !== i)]);
    resumeQueue();
    if (chat()?.busy) void attempt(call("chat.interrupt", { id: p.id }));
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
  let initialPosition=readTimelinePosition(p.id);
  const view = createMemo(
    (v: { start: number; pages: number }) => {
      const n = keys().length;
      if(initialPosition && !initialPosition.atEnd && chat()?.ready && n){
        const id=initialPosition.rowId;
        initialPosition=undefined;
        const index=keys().indexOf(id);
        if(index>=0){
          stick=false;
          return {start:Math.max(0,index-PAGE),pages:pages()};
        }
      }
      const start = pages() === v.pages ? windowStart(n, v.start, stick) : Math.max(0, Math.min(v.start, n) - (pages() - v.pages) * PAGE);
      return { start, pages: pages() };
    },
    { start: 0, pages: 0 },
  );

  function jumpTo(id: string) {
    const index = keys().indexOf(id);
    if (index < 0) return;
    stick = false;
    const count = Math.ceil((view().start - index) / PAGE);
    if (count > 0) setPages(n => n + count);
    timeline.jump(id);
  }

  const [unfolded,setUnfolded]=createSignal(new Set<string>());
  // A work row already folds adjacent tools. Keep the whole-turn disclosure
  // for intermediate assistant messages so search and citations can reveal them.
  const folds = createMemo(() => {
    const visible = keys().slice(view().start).flatMap((key): ChatItem[] => {
      const row = rows().get(key)!;
      return "work" in row ? row.work : [row.item];
    });
    const folds = turnFolds(visible, !!chat()?.busy, id => tasks().has(id));
    if (!prefs().one_answer) {
      for (const [first, fold] of folds.starts) {
        if (fold.tools && !fold.entries.some(it => it.kind === "assistant")) {
          folds.starts.delete(first);
          for (const it of fold.entries) folds.hidden.delete(it.id);
        }
      }
    }
    return folds;
  });
  const openFold=(id:string)=>unfolded().has(id) || folds().hidden.get(result()?.id??"")===id;
  const toggleFold=(id:string)=>setUnfolded(current=>{
    const next=new Set(current);
    if(!next.delete(id))next.add(id);
    return next;
  });

  const working = () => {
    const last = [...rows().values()].at(-1);
    return !!last && "work" in last && last.work.some((it) => it.id === live());
  };

  const Item = (props: { item: ChatItem }) => (
    <Switch>
      <Match when={props.item.kind === "user"}>
        <div class="chat-user" data-message={props.item.id} classList={{ "find-match": result()?.id === props.item.id }}>
          <Show when={(props.item as User).images?.length}>
            <MessageImages ids={(props.item as User).images!} machine={machineOf(p.id)} />
          </Show>
          <Show when={txt(props.item)}>
            <UserMessage text={txt(props.item)} found={result()?.id===props.item.id} />
            <div class="message-tools">
              <Show when={canBranch() && checkpoints().has(props.item.id)}><button class="icon-btn" aria-label="Rewind conversation and files" title="Rewind conversation and files" disabled={!!chat()?.busy || sending()} onClick={()=>void rewindFiles(props.item)}><Icon name="clock" size={14}/></button></Show>
              <Show when={canBranch()}><button class="icon-btn" aria-label="Rewind to prompt" title="Rewind to prompt" disabled={!!chat()?.busy || sending()} onClick={() => void branch(props.item)}><Icon name="undo" size={14} /></button></Show>
              <CopyText text={txt(props.item)} label="Copy prompt" />
              <button class="icon-btn" title="Reuse prompt" aria-label="Reuse prompt" onClick={() => insert((text() ? "\n\n" : "") + txt(props.item))}><Icon name="pencil" size={14} /></button>
            </div>
          </Show>
        </div>
      </Match>
      <Match when={props.item.kind === "assistant"}>
        <div class="chat-assistant" data-message={props.item.id} classList={{ "find-match": result()?.id === props.item.id }}>
          <Show when={records().get(props.item.id)?.plan} fallback={<Markdown text={txt(props.item)} from={{ session: p.id, item: props.item.id }} />}>
            <ProposedPlan text={txt(props.item)} session={p.id} item={props.item.id} found={result()?.id===props.item.id} draft={preparePlan}/>
          </Show>
          <Show when={(!chat()!.busy || lastId() !== props.item.id) && txt(props.item).trim()}>
            <div class="message-tools">
              <Show when={canBranch()}><button class="icon-btn" aria-label="Fork from reply" title="Fork from reply" disabled={!!chat()?.busy || sending()} onClick={() => void branch(props.item)}><Icon name="branch" size={14} /></button></Show>
              <CopyText text={txt(props.item)} label="Copy response" />
              <Show when={!records().get(props.item.id)?.plan}><ReadAloud/></Show>
              <button class="icon-btn" title="Quote reply" aria-label="Quote reply" onClick={() => insert((text() ? "\n\n" : "") + txt(props.item).replace(/^/gm, "> ") + "\n")}><Icon name="reply" size={14} /></button>
            </div>
          </Show>
        </div>
        <Show when={records().get(props.item.id)?.changes}>{saved=>
          <WorkingChanges id={p.id} saved={saved()} message={props.item.id} changed={()=>setWorkspaceRevision(n=>n+1)} comment={quote=>insert((text()?"\n\n":"")+quote)}/>
        }</Show>
      </Match>
      <Match when={props.item.kind === "reasoning" && (txt(props.item) || (chat()!.busy && lastId() === props.item.id))}>
        <Reasoning text={txt(props.item)} live={chat()!.busy && lastId() === props.item.id} />
      </Match>
      <Match when={tasks().get(props.item.id)}>{(task) => <TaskCard id={task()} />}</Match>
      <Match when={props.item.kind === "tool"}>
        <ToolRow session={p.id} item={props.item as Tool} machine={machineOf(p.id)} />
      </Match>
      <Match when={props.item.kind === "notice"}>
        <div class={`chat-notice notice-${tone(props.item)}`}>{txt(props.item)}</div>
      </Match>
    </Switch>
  );

  return (
    <div
      class={`chat chat-${prefs().chat_width}`}
      classList={{ hidden: !p.visible, dragging: dragging() }}
      onDragOver={(e) => {
        if (!canAcceptChatDrop(e.dataTransfer)) return;
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={(e) => e.currentTarget === e.target && setDragging(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDragging(false);
        const ref = readDroppedReference(e.dataTransfer, p.id);
        if (ref) {
          insert((text() ? " " : "") + ref.insert + " ");
          ta.focus();
          return;
        }
        addFiles(e.dataTransfer?.files);
        ta.focus();
      }}
    >
      <Show when={dragging()}>
        <div class="chat-drop-overlay" aria-hidden="true">
          <div class="chat-drop-pill">
            <Icon name="plus" size={14} />
            Drop to add to your message
          </div>
        </div>
      </Show>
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
      <Show when={finding()}>
        <div class="thread-find" role="search">
          <Icon name="search" size={14} />
          <input ref={findInput} aria-label="Find in conversation" placeholder="Find in conversation"
            value={query()} onInput={e => { setIndex(0); setQuery(e.currentTarget.value); }}
            onKeyDown={e => {
              if (e.key === "Escape") closeFind();
              if (e.key === "Enter" && !e.isComposing) step(e.shiftKey ? -1 : 1);
            }} />
          <span aria-live="polite">{formatThreadFindCount(index(), hits().length)}</span>
          <button aria-label="Previous match" onClick={() => step(-1)}>↑</button>
          <button aria-label="Next match" onClick={() => step(1)}>↓</button>
          <button aria-label="Close find" onClick={closeFind}><Icon name="x" size={14} /></button>
        </div>
      </Show>
      <Show when={p.visible && p.focused}>
        <SelectionActions cite={cite} list={()=>list} quote={q=>insert((text()?"\n\n":"")+q)} ask={q=>newChatTab(mainChat()??p.id,q+"\n")}/>
      </Show>
      <div class="timeline-viewport">
      <div class="chat-list" ref={list} onContextMenu={e => {
        const sel = window.getSelection();
        const value = sel?.toString().trim();
        if (!value || !list.contains(sel?.anchorNode ?? null)) return;
        showMenu(e, [
          {label: "Copy", run: () => void (window.saturnHost?.clipboardWrite(value) ?? navigator.clipboard.writeText(value))},
          {label: "Quote", run: () => { setText(t => (t ? t+"\n" : "") + value.replace(/^/gm, "> ") + "\n"); ta.focus(); resize(); }},
          {label: "Ask in side chat", run: () => newChatTab(mainChat() ?? p.id, value.replace(/^/gm, "> ")+"\n\n")},
        ], "Selection");
      }}>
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
                const first = () => work()?.[0].id ?? key;
                const fold = () => prefs().tool_calls === "expanded" || prefs().reasoning === "expanded"
                  ? undefined : folds().hidden.get(first());
                return (<>
                <Show when={prefs().tool_calls!=="expanded" && prefs().reasoning!=="expanded" && folds().starts.get(first())}>{fold=>{
                  const elapsed=()=>records().get(fold().reply)?.ms??turnTime(p.id,fold().id);
                  const updates = () => fold().entries.filter(it => it.kind === "assistant").length;
                  const summary = () => {
                    const parts: string[] = [];
                    if (updates()) parts.push(updates() + " update" + (updates() === 1 ? "" : "s"));
                    if (fold().tools) parts.push(fold().tools + " tool" + (fold().tools === 1 ? "" : "s"));
                    return parts.length ? parts.join(" · ") : "Thinking";
                  };
                  return <button class="turn-disclosure" aria-expanded={openFold(fold().id)} onClick={()=>toggleFold(fold().id)}>
                    <Show
                      when={prefs().step_marks === "squares"}
                      fallback={<Icon name="check" size={12} />}
                    >
                      <span class="step-diamond" aria-hidden="true" />
                    </Show>
                    <span>{elapsed()!==undefined?"Worked for "+duration(elapsed()!):"Work details"}</span>
                    <Icon name={openFold(fold().id)?"chev-d":"chev-r"} size={14}/>
                    <span class="grow"/><span class="muted small">{summary()}</span>
                  </button>;
                }}</Show>
                <Show when={!fold() || openFold(fold()!)}>
                  <Show when={work()} fallback={<Item item={(row() as { item: ChatItem }).item} />}>
                    {items => (
                      <Show when={fold()} fallback={<Work items={items()} session={p.id} live={live()} machine={machineOf(p.id)} />}>
                        <For each={items()}>{it => <Item item={it} />}</For>
                      </Show>
                    )}
                  </Show>
                </Show>
                </>);
              }}
            </For>
            <Show when={p.visible && !chat()?.busy && chat()?.items.at(-1)?.kind==="assistant"}><WorkingChanges id={p.id} revision={workspaceRevision()} comment={quote=>insert((text()?"\n\n":"")+quote)}/></Show>
            <Show when={pending()}>{out => <Show when={out().previous === lastUser()}>
              <div class="chat-user pending-prompt" aria-label="Sending message">
                {out().message.text || out().message.files.map(f => f.name).join(", ") || "Image"}
                <span class="muted small">Sending…</span>
              </div>
            </Show>}</Show>
            <For each={chat()!.approvals}>{(a) => <Approval id={p.id} a={a} />}</For>
            <Show when={chat()!.busy && !chat()!.approvals.length && !working()}>
              <Working />
            </Show>
            <Show when={!chat()!.busy && chat()!.background}>
              <div class="chat-working muted">
                <span class="dot dot-back" aria-hidden="true" /> {behind(chat())}
              </div>
            </Show>
          </Show>
        </div>
      </div>
      <Show when={prompts().length >= 2 && timeline.overflow()}>
        <TimelineMinimap prompts={prompts()} current={timeline.current()} jump={jumpTo} />
      </Show>
      </div>
      <div class="chat-input">
        <intake.Banner/>
        <CitationDraft items={citations()} change={setCitations} source={showCitation} send={()=>void send()}/>
        <For each={selections()}>{selection=>
          <div class="terminal-context">
            <details><summary>{formatTerminalContextLabel(selection)}</summary><pre>{selection.text}</pre></details>
            <button type="button" class="icon-btn" aria-label="Remove terminal output" onClick={()=>updateSelections(p.id,selections().filter(v=>v!==selection))}>×</button>
          </div>}
        </For>
        <Show when={fresh()}>
          <div class="fresh-session" role="status">
            <span>Your next message starts a fresh chat in this workspace. The current thread stays available.</span>
            <button type="button" class="linkish" disabled={sending()} onClick={()=>setFresh(false)}>Keep current chat</button>
          </div>
        </Show>
        <Show when={timeline.away()}>
          <button class="jump-latest" onClick={timeline.bottom} aria-label="Jump to latest" title="Jump to latest (End)">↓</button>
        </Show>
        <Show when={resume()}>{r => <div class="resume-controls">
          <Show when={usage()?.used!=null}>
            <button class="context-meter" classList={{warn:(percent()??0)>=85}} disabled={!!chat()?.busy}
              title={"Latest provider usage · "+usage()?.used?.toLocaleString()+(usage()?.limit?" / "+usage()?.limit?.toLocaleString():"")+" tokens · Compact context"}
              onClick={()=>void compact()}>{percent()!==null?percent()+"% context":usage()?.used?.toLocaleString()+" tokens"}{(percent()??0)>=85?" · Compact":""}</button>
          </Show>
          <Show when={r().retryAt}>{at => <span>Limited · {r().mode === "off" ? "Reset / retry" : "Retry"} {new Date(at()).toLocaleString()}</span>}</Show>
          <select aria-label="Resume after usage limit" title="Night mode retries after every usage reset until turned off" value={r().mode}
            onChange={async e => {
              const mode = e.currentTarget.value as "once" | "night" | "off";
              const result = await attempt(call("chat.resume", {id:p.id, mode}));
              if (result) setResume(result);
            }}>
            <option value="off">Auto-resume off</option>
            <option value="once">Resume once</option>
            <option value="night">Night mode · repeat</option>
          </select>
        </div>}</Show>
        <Show when={agents().length}>
          <ChildApprovals ids={agents()} />
          <AgentsBar ids={agents()} />
        </Show>
        <Show when={queue().length}>
          <div class="chat-queue" aria-label="Queued messages">
            <div class="queue-controls">
              <span>{queue().length} queued{paused() ? " · paused" : ""}</span>
              <button class="linkish" disabled={connOf(p.id) !== "open"} onClick={() => paused() ? resumeQueue() : setPaused(true)}>
                {paused() ? "Resume queue" : "Pause queue"}
              </button>
            </div>
            <For each={queue()}>
              {(m, i) => (
                <div class="chat-queued" aria-label={`Queued message ${i()+1} of ${queue().length}, not sent`}
                  draggable={!editing() && !sending() && queue().length>1}
                  onDragStart={e=>{
                    draggedMessage=m;
                    e.dataTransfer?.setData("application/x-saturn-queue",p.id);
                  }}
                  onDragOver={e=>{if(draggedMessage) {e.preventDefault();e.stopPropagation();}}}
                  onDragEnd={()=>draggedMessage=undefined}
                  onDrop={e=>{
                    const item=draggedMessage;
                    if(!item) return;
                    e.preventDefault(); e.stopPropagation();
                    draggedMessage=undefined;
                    if(!editing() && !sending()) moveQueued(item,i()-queue().indexOf(item));
                  }}>
                  <Icon name="clock" size={13} />
                  <Show when={m.plan}><span class="tag">Plan</span></Show>
                  <Show when={editing() === m} fallback={
                    <button class="chat-queued-text" title="Edit queued message" disabled={!!editing()} onClick={() => {
                      setRevision(m.text);
                      setEditing(m);
                    }}>{m.text || m.files.map(f => f.name).join(", ") || "Image"}</button>
                  }>
                    <textarea rows={2} class="queue-edit" aria-label="Edit queued message" value={revision()}
                      ref={el => queueMicrotask(() => el.focus())} onInput={e => setRevision(e.currentTarget.value)}
                      onKeyDown={e => {
                        if (e.isComposing) return;
                        if (e.key === "Enter" && !e.shiftKey) {e.preventDefault();saveEdit();}
                        if (e.key === "Escape") { e.stopPropagation(); setEditing(undefined); }
                      }} />
                    <button class="linkish" onClick={saveEdit}>Save</button>
                    <button class="linkish" onClick={() => setEditing(undefined)}>Cancel</button>
                  </Show>
                  <Show when={m.files.length && m.text}>
                    <span class="muted small" title={m.files.map(f=>f.name).join(", ")}>{m.files.length} file{m.files.length===1?"":"s"}</span>
                  </Show>
                  <For each={m.images}>{(image,index)=>{
                    const url="data:"+image.mediaType+";base64,"+image.data;
                    return <button class="queue-preview" aria-label={"Preview image "+(index()+1)} onClick={()=>zoom(url)}>
                      <img src={url} alt=""/>
                    </button>;
                  }}</For>
                  <Show when={!editing() && !sending()}>
                    <Show when={queue().length > 1}>
                      <button class="icon-btn" disabled={!i()} aria-label="Move earlier" onClick={() => moveQueued(m,-1)}>↑</button>
                      <button class="icon-btn" disabled={i() === queue().length - 1} aria-label="Move later" onClick={() => moveQueued(m,1)}>↓</button>
                    </Show>
                    <button class="linkish" disabled={connOf(p.id) !== "open"} onClick={() => sendNow(i())} title={session()?.driver==="pi"?"Steer Pi without stopping the current turn":"Send this next, stopping the current turn if needed"}>
                      Send now
                    </button>
                  </Show>
                  <button class="icon-btn" disabled={!!editing()} onClick={() => setQueue(queue().filter((_, j) => j !== i()))} aria-label="Remove from queue" title="Remove">
                    <Icon name="x" size={12} />
                  </button>
                </div>
              )}
            </For>
          </div>
        </Show>
        <div class="capsule">
          <menu.Menu />
          <FileChips files={docs} />
          <PendingStrip images={images} />
          <Show when={!rich() && hint()}>
            <div class="next-prompt">
              <button type="button" onClick={acceptHint} title="Use suggestion (Tab or →)">{hint()} <kbd>Tab</kbd></button>
              <button type="button" aria-label="Dismiss suggestion" title="Dismiss (Esc)" onClick={() => { dismiss(true); ta.focus(); }}>×</button>
            </div>
          </Show>
          <Show when={rich()}><RichPrompt menu={menu} label="Message" value={text()} recall={recallPrompt} change={value=>{recalled=null;setText(value);}} files={(files,insert) => images.paste(files,addFiles,insert)} send={() => void send()} /></Show>
            <textarea
            style={{ display: rich() ? "none" : undefined }}
              ref={ta}
            rows={1}
            value={text()}
            aria-label="Message"
            placeholder={
              chat()?.approvals.length
                ? "The agent is waiting on your answer above…"
                : chat()?.busy
                  ? piSteer() ? "Steer Pi without interrupting the current turn…" : busyAction()==="Stop and send"
                    ? "The agent is working. Sending stops it and sends this…"
                    : "The agent is working. Your message waits until it is done…"
                  : `Message ${session()?.agent ?? "the agent"} · # PRs, @ files, $ skills, / commands`
            }
            onInput={(e) => {
              recalled = null;
              setText(e.currentTarget.value);
              menu.update();
              resize();
            }}
            onPaste={(e) => {
              const files = e.clipboardData?.files;
              if (!files?.length) return;
              e.preventDefault();
              images.paste(files, addFiles, value => pasteAtCaret(ta, value));
            }}
            onKeyDown={(e) => {
              if (!hint() && menu.handle(e, e.shiftKey || modEnter())) {
                e.preventDefault();
                e.stopPropagation();
                return;
              }
              if (hint() && !e.isComposing && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && ["Tab", "ArrowRight", "Escape"].includes(e.key)) {
                e.preventDefault();
                e.stopPropagation();
                if (e.key === "Escape") dismiss(true);
                else acceptHint();
                return;
              }
              if(ta.selectionStart===ta.selectionEnd && ta.selectionEnd===ta.value.length && recallPrompt(e)){
                ta.setSelectionRange(text().length,text().length);
                resize();
                return;
              }
              timeline.keydown(e, ta);
              if (e.defaultPrevented || e.key !== "Enter" || e.shiftKey || e.isComposing || e.keyCode === 229) return;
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
            <button class="icon-btn" onClick={() => picker.click()} title="Attach files (or paste or drop them)" aria-label="Attach files">
              <Icon name="image" />
            </button>
            <input
              ref={picker}
              type="file"
              multiple
              hidden
              onChange={(e) => {
                addFiles(e.currentTarget.files);
                e.currentTarget.value = "";
                ta.focus();
              }}
            />
            <button type="button" class="format-toggle" aria-label="Rich text" title="Toggle rich text or Markdown source" aria-pressed={rich()} onClick={toggleRich}>Aa</button>
            <PromptStash draft={includeCitations(text(),citations())} replace={value=>{setCitations([]);replacePrompt(value);}} docs={docs} images={images} disabled={!recovered() || !!preparing() || sending()} />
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
                disabled={changingSetting() || sending() || chat()?.busy} onClick={toggleHints}>✦</button>
            </Show>
            <Show when={canPlan() || planning()}><button type="button" class="plan-toggle" aria-pressed={planning()} disabled={sending()} title="Inspect and plan without editing files" onClick={togglePlan}>Plan</button></Show>
            <Show when={planning()}><span class="tag">Read only</span></Show>
            <Show when={!planning()}>
            <Show when={session()?.driver && session()?.access !== "readonly"} fallback={<span class="tag" title={access()?.title}>{access()?.label}</span>}>
              <AccessPicker driver={session()?.driver} value={session()?.access ?? "ask"}
                disabled={changingSetting() || chat()?.busy || sending()}
                change={access => void changeSetting(call("chat.access", { id: p.id, access }))} />
            </Show>
            </Show>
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
                disabled={changingSetting() || chat()?.busy || sending()}
                reasoning={session()?.effort !== undefined}
                agents={agentsOf(p.id).filter(agent => session()?.access === "readonly" ? agent.chat === "codex" || agent.chat === "claude" || agent.chat === "pi" : agent.chat)}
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
            <Show when={!chat()?.busy || preparing() || text().trim() || hasContext() || images.list().length || docs.list().length}>
              <button
                class="send"
                disabled={(!text().trim() && !hasContext() && !images.list().length && !docs.list().length && !preparing()) || intake.held() || sending()}
                onClick={() => void send()}
                aria-label={chat()?.busy ? busyAction() : "Send"}
                title={`${chat()?.busy ? busyAction() : "Send"} (${sendHint()})`}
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
