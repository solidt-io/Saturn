import { For, Match, Show, Switch, createEffect, createMemo, createSignal, on, onMount } from "solid-js";
import { delegations } from "@saturn/protocol";
import type { ApprovalDecision, ChatApproval, ChatItem } from "@saturn/protocol";
import { attempt, call, connOf, loadChat, machineOf, openSession, st } from "../state.ts";
import { keyOf, pretty } from "../keys.ts";
import { Markdown } from "./Markdown.tsx";
import { ACCESS } from "./Composer.tsx";
import { Icon } from "../ui/Icon.tsx";
import { IMAGE_ACCEPT, MessageImages, PendingStrip, imageFiles, usePending } from "./Images.tsx";

type Tool = Extract<ChatItem, { kind: "tool" }>;
type User = Extract<ChatItem, { kind: "user" }>;

const txt = (it: ChatItem): string => ("text" in it ? it.text : "");
const tone = (it: ChatItem): string => (it.kind === "notice" ? it.tone : "");

function ToolRow(p: { item: Tool }) {
  const [open, setOpen] = createSignal(false);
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
  const [open, setOpen] = createSignal(false);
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

  const send = async () => {
    const t = text().trim();
    const imgs = images.uploads();
    if ((!t && !imgs.length) || sending() || chat()?.busy) return;
    setSending(true);
    const ok = await attempt(
      call("chat.send", {
        id: p.id,
        text: t,
        ...(imgs.length ? { images: imgs } : {}),
      }),
    );
    setSending(false);
    if (ok === undefined) return;
    images.clear();
    setText("");
    resize();
    stick = true;
  };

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
      class="chat"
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
            <For each={chat()!.items}>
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
        <div class="capsule">
          <PendingStrip images={images} />
          <textarea
            ref={ta}
            rows={1}
            value={text()}
            aria-label="Message"
            placeholder={chat()?.busy ? "The agent is working. Write your next message…" : `Message ${session()?.agent ?? "the agent"}`}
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
              if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
                e.preventDefault();
                void send();
              }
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
            <span class="tag" title={[session()?.agent, session()?.modelLabel ?? session()?.model].filter(Boolean).join(" · ")}>
              {session()?.modelLabel ?? session()?.model ?? session()?.agent}
            </span>
            <span class="tag" title={access()?.title}>
              {access()?.label}
            </span>
            <span class="grow" />
            <Show
              when={chat()?.busy}
              fallback={
                <button
                  class="send"
                  disabled={(!text().trim() && !images.list().length) || sending()}
                  onClick={() => void send()}
                  aria-label="Send"
                  title="Send (Enter)"
                >
                  <Icon name="up" size={15} />
                </button>
              }
            >
              <button class="send stop" onClick={() => void attempt(call("chat.interrupt", { id: p.id }))} aria-label="Stop" title="Stop the agent">
                <Icon name="stop" size={14} />
              </button>
            </Show>
          </div>
        </div>
      </div>
    </div>
  );
}
