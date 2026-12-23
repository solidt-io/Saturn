import { For, Show, createSignal, onMount } from "solid-js";
import { Portal } from "solid-js/web";
import { handoffText, type Excerpt } from "../sideChat.ts";
import { st } from "../state.ts";
import { compatible } from "../workspaceStore.ts";

export function ChatHandoff(p: {
  root: string;
  source: string;
  messages: Excerpt[];
  instruction: string;
  cancel: () => void;
  accept: (draft: string) => void;
}) {
  let dialog!: HTMLDialogElement;
  const [task, setTask] = createSignal(p.instruction || "Implement the approach discussed in the side chat.");
  const last = p.messages.map((m) => m.role).lastIndexOf("user");
  const [checked, setChecked] = createSignal(p.messages.map((_, i) => i >= Math.max(0, last)));
  const selected = () => p.messages.filter((_, i) => checked()[i]);
  const ready = () =>
    st.view === "terminal" &&
    st.active === p.root &&
    compatible(p.root, p.source) &&
    st.sessions[p.root]?.view === "chat" &&
    st.sessions[p.source]?.view === "chat";
  onMount(() => {
    dialog.showModal();
  });
  return (
    <Portal>
      <dialog ref={dialog} class="modal chat-handoff" aria-labelledby="handoff-title" onCancel={p.cancel}>
        <div>
          <h2 id="handoff-title">Handoff to main chat</h2>
          <p class="modal-sub">
            {st.sessions[p.source]?.title} → {st.sessions[p.root]?.title}
          </p>
        </div>
        <label class="field">
          What should the main chat do?
          <textarea rows={3} value={task()} onInput={(e) => setTask(e.currentTarget.value)} />
        </label>
        <MessageSelection messages={p.messages} checked={checked()} setChecked={setChecked} />
        <p class="hint">Only selected text is added to the draft. Handoff does not copy files, tool output or code changes.</p>
        <Show when={!ready()}>
          <div class="error-text">Reopen the main chat before handing off.</div>
        </Show>
        <div class="modal-actions">
          <button class="btn" onClick={p.cancel}>
            Cancel
          </button>
          <button
            class="btn primary"
            disabled={!ready() || !task().trim() || !selected().length}
            onClick={() => p.accept(handoffText(task(), selected(), st.sessions[p.source].branch))}
          >
            Add to main draft
          </button>
        </div>
      </dialog>
    </Portal>
  );
}


export function MessageSelection(p: {messages: Excerpt[]; checked: boolean[]; setChecked: (next: boolean[]) => void}) {
  let list!: HTMLDivElement;
  onMount(() => { list.scrollTop = list.scrollHeight; });
  return (
    <>
        <div class="section-head">
          <strong>Messages to include · {p.checked.filter(Boolean).length}</strong>
          <button
            class="linkish"
            onClick={() => {
              const all = p.checked.filter(Boolean).length !== p.messages.length;
              p.setChecked(p.messages.map(() => all));
            }}
          >
            {p.checked.filter(Boolean).length === p.messages.length ? "Clear selection" : "Select all"}
          </button>
        </div>
        <div class="handoff-list" ref={list}>
          <For each={p.messages}>
            {(message, i) => (
              <label>
                <input
                  type="checkbox"
                  checked={p.checked[i()]}
                  onChange={(e) => {
                    const next = [...p.checked];
                    next[i()] = e.currentTarget.checked;
                    p.setChecked(next);
                  }}
                />
                <span>
                  <strong>{message.role === "user" ? "You" : "Assistant"}</strong>
                  {message.text}
                </span>
              </label>
            )}
          </For>
        </div>
    </>
  );
}
