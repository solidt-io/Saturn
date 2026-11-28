import { For, Match, Show, Switch, createEffect, createMemo, createSignal, on, onMount } from "solid-js";
import { delegations } from "@saturn/protocol";
import type { ApprovalDecision, ChatApproval, ChatItem, ImageUpload } from "@saturn/protocol";
import { agentsOf, attempt, call, connOf, loadChat, machineOf, openSession, st } from "../state.ts";
import { keyOf, pretty } from "../keys.ts";
import { Markdown } from "./Markdown.tsx";
import { ACCESS, Popover } from "./Composer.tsx";
import { Icon } from "../ui/Icon.tsx";
import { IMAGE_ACCEPT, MessageImages, PendingStrip, imageFiles, usePending } from "./Images.tsx";
import { prefs } from "../prefs.ts";
import { handoff, setHandoff } from "../snapshots.ts";

type Tool = Extract<ChatItem, { kind: "tool" }>;
type Queued = { text: string; images: ImageUpload[] };
type User = Extract<ChatItem, { kind: "user" }>;

const txt = (it: ChatItem): string => ("text" in it ? it.text : "");
const tone = (it: ChatItem): string => (it.kind === "notice" ? it.tone : "");

function ToolRow(p: { item: Tool }) {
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

function Approval(p: { id: string; a: ChatApproval }) {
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

/** A task this chat's agent delegated: its agent works in a session of its own, shown here instead of as a tab. */
function TaskCard(p: { id: string }) {
  const session = () => st.sessions[p.id];
  const chat = () => st.chats[p.id];
  createEffect(() => {
    if (connOf(p.id) === "open" && session() && !chat()) void loadChat(p.id);
  });
  const answer = () => {
    const items = chat()?.items ?? [];
    for (let i = items.length - 1; i >= 0; i--)
      if (items[i].kind === "assistant" || (items[i].kind === "notice" && tone(items[i]) === "error")) return items[i];
    return null;
  };
  const state = () => (!chat() ? "" : chat()!.approvals.length ? "waiting" : chat()!.busy ? "running" : answer()?.kind === "notice" ? "failed" : "done");
  const label: Record<string, string> = {
    waiting: "Waiting for you",
    running: "Working…",
    failed: "Failed",
    done: "Done",
    "": "",
  };
  return (
    <Show when={session()} fallback={<div class="chat-task muted small">Task {p.id} was archived</div>}>
      <div class={`chat-task task-${state()}`} aria-label={`Task: ${session()!.title}`}>
        <div class="chat-task-head">
          <span class={`dot ${{ running: "dot-busy", waiting: "dot-busy", failed: "dot-bad", done: "dot-ok", "": "" }[state()]}`} aria-hidden="true" />
          <span class="chat-task-agent">{[session()!.agent, session()!.modelLabel ?? session()!.model].filter(Boolean).join(" · ")}</span>
          <span class="chat-task-title">{session()!.title}</span>
          <span class="small muted">{label[state()]}</span>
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
            <Markdown text={txt(answer()!)} />
          </div>
        </Show>
        <For each={chat()?.approvals ?? []}>{(a) => <Approval id={p.id} a={a} />}</For>
      </div>
    </Show>
  );
}

export function Chat(p: { id: string; visible: boolean }) {
  let list!: HTMLDivElement;
  let ta!: HTMLTextAreaElement;
  let picker!: HTMLInputElement;
  const [text, setText] = createSignal("");
  const [sending, setSending] = createSignal(false);
  const [dragging, setDragging] = createSignal(false);
  const images = usePending();
  const [queue, setQueue] = createSignal<Queued[]>([]);
  createEffect(() => {
    const h = handoff();
    if (!h || h.sid !== p.id) return;
    setHandoff(null);
    if (h.files.length) void images.add(h.files);
    if (h.text) setText((t) => (t.trim() ? `${t.trimEnd()} ${h.text}` : h.text));
  });
  let stick = true;

  const chat = () => st.chats[p.id];
  const session = () => st.sessions[p.id];
  const access = () => ACCESS.find((a) => a.value === (session()?.access ?? "ask"));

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
        if (!st.palette && !st.composer) requestAnimationFrame(() => ta?.focus());
      },
    ),
  );
  onMount(() => list.addEventListener("scroll", () => (stick = list.scrollHeight - list.scrollTop - list.clientHeight < 40)));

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

  // While the agent works a message waits here; steering also stops the agent so it goes out sooner.
  const send = async () => {
    const m: Queued = { text: text().trim(), images: images.uploads() };
    if ((!m.text && !m.images.length) || sending()) return;
    if (chat()?.busy || queue().length) {
      setQueue([...queue(), m]);
      clearInput();
      if (prefs().while_busy === "steer" && chat()?.busy) void attempt(call("chat.interrupt", { id: p.id }));
      return;
    }
    if (await deliver(m)) clearInput();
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
  const shown = (it: ChatItem): boolean =>
    it.kind === "tool"
      ? prefs().tool_calls !== "hidden" || (it as Tool).status !== "done"
      : it.kind !== "reasoning" || prefs().reasoning !== "hidden" || (!!chat()?.busy && lastId() === it.id);

  const tasks = createMemo(() => {
    const kids = Object.values(st.sessions)
      .filter((s) => s.parentId === p.id)
      .sort((a, b) => a.createdAt - b.createdAt)
      .map((s) => s.id);
    return delegations(chat()?.items ?? [], kids);
  });

  const lastId = () => {
    const items = chat()?.items ?? [];
    return items.length ? items[items.length - 1].id : null;
  };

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
      <div class="chat-list" ref={list}>
        <div class="chat-inner">
          <Show when={chat()?.ready} fallback={<div class="chat-empty muted">Loading the conversation…</div>}>
            <Show when={!chat()!.items.length && !chat()!.busy}>
              <div class="chat-empty muted">
                No messages yet. {session()?.agent} answers here; {pretty(keyOf("session.view")) || "the view toggle"} opens its own CLI on the same session.
              </div>
            </Show>
            <For each={chat()!.items.filter(shown)}>
              {(it) => (
                <Switch>
                  <Match when={it.kind === "user"}>
                    <div class="chat-user">
                      <Show when={(it as User).images?.length}>
                        <MessageImages ids={(it as User).images!} machine={machineOf(p.id)} />
                      </Show>
                      <Show when={txt(it)}>
                        <div>{txt(it)}</div>
                      </Show>
                    </div>
                  </Match>
                  <Match when={it.kind === "assistant"}>
                    <div class="chat-assistant">
                      <Markdown text={txt(it)} />
                    </div>
                  </Match>
                  <Match when={it.kind === "reasoning" && (txt(it) || (chat()!.busy && lastId() === it.id))}>
                    <Reasoning text={txt(it)} live={chat()!.busy && lastId() === it.id} />
                  </Match>
                  <Match when={tasks().get(it.id)}>{(task) => <TaskCard id={task()} />}</Match>
                  <Match when={it.kind === "tool"}>
                    <ToolRow item={it as Tool} />
                  </Match>
                  <Match when={it.kind === "notice"}>
                    <div class={`chat-notice notice-${tone(it)}`}>{txt(it)}</div>
                  </Match>
                </Switch>
              )}
            </For>
            <For each={chat()!.approvals}>{(a) => <Approval id={p.id} a={a} />}</For>
            <Show when={chat()!.busy && !chat()!.approvals.length}>
              <div class="chat-working muted">
                <span class="dot dot-busy" aria-hidden="true" /> Working…
              </div>
            </Show>
          </Show>
        </div>
      </div>
      <div class="chat-input">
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
          <textarea
            ref={ta}
            rows={1}
            value={text()}
            aria-label="Message"
            placeholder={
              chat()?.busy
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
              if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
              const mod = e.ctrlKey || e.metaKey;
              if (modEnter() !== mod) return;
              e.preventDefault();
              void send();
            }}
          />
          <div class="capsule-bar">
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
            <Show
              when={session()?.driver}
              fallback={
                <span class="tag" title={[session()?.agent, session()?.modelLabel ?? session()?.model].filter(Boolean).join(" · ")}>
                  {session()?.modelLabel ?? session()?.model ?? session()?.agent}
                </span>
              }
            >
              <Popover
                label="Switch agent"
                title="Switch this conversation to another agent or model"
                face={
                  <span class="ns-agent">
                    <b>{session()?.agent ?? "agent"}</b>
                    <span class="muted">{session()?.modelLabel ?? session()?.model ?? "default"}</span>
                  </span>
                }
              >
                {(done) => (
                  <>
                    <For each={agentsOf(machineOf(p.id)).filter((a) => a.chat)}>
                      {(a) => (
                        <div class="ns-group">
                          <div class="ns-group-head">
                            <span>{a.name}</span>
                            <Show when={a.name === session()?.agent}><span class="muted">now</span></Show>
                          </div>
                          <For each={a.models.length ? a.models : [""]}>
                            {(m) => (
                              <button
                                role="menuitemradio"
                                aria-checked={a.name === session()?.agent && m === (session()?.model ?? "")}
                                classList={{ "ns-item": true, on: a.name === session()?.agent && m === (session()?.model ?? "") }}
                                aria-label={`${a.name} ${m || "default"}`}
                                onClick={() => {
                                  void attempt(
                                    call("chat.switch", { id: p.id, agent: a.name, model: m }).then(() => loadChat(p.id)),
                                  );
                                  done();
                                }}
                              >
                                <span>{m || "default model"}</span>
                              </button>
                            )}
                          </For>
                        </div>
                      )}
                    </For>
                    <p class="muted small">Switching keeps each agent's own thread; the first switch carries this conversation over as context.</p>
                  </>
                )}
              </Popover>
            </Show>
            <span class="tag" title={access()?.title}>
              {access()?.label}
            </span>
            <span class="grow" />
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
