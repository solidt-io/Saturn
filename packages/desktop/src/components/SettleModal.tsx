import { Show, createResource, createSignal, onMount } from "solid-js";
import { attempt, call, closeTab, setSt, st, toast } from "../state.ts";
import { shortPath } from "../format.ts";

export function SettleModal(p: { id: string }) {
  const s = () => st.sessions[p.id];
  const [target] = createResource(() => p.id, (id) => call("sessions.settle", { id, dryRun: true }).catch(() => null));
  const [notes, setNotes] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  let ta!: HTMLTextAreaElement;
  onMount(() => requestAnimationFrame(() => ta.focus()));

  const settle = async () => {
    if (busy()) return;
    setBusy(true);
    const r = await attempt(call("sessions.settle", { id: p.id, notes: notes() }));
    setBusy(false);
    if (!r) return;
    setSt("settle", null);
    closeTab(p.id);
    toast(r.summarizer ? "Settled. Writing the summary…" : `Settled to ${shortPath(r.path, st.hello?.home)}`);
  };

  return (
    <div class="overlay" onClick={(e) => e.target === e.currentTarget && setSt("settle", null)}>
      <div class="modal" role="dialog" aria-modal="true" aria-labelledby="settle-h">
        <div class="modal-head">
          <h2 id="settle-h">Settle “{s()?.title}”</h2>
          <span class="muted small">Writes a summary to the project wiki, stops the session and archives it</span>
        </div>
        <label class="field">
          <span>Notes (optional)</span>
          <textarea
            ref={ta}
            rows={5}
            value={notes()}
            onInput={(e) => setNotes(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                e.preventDefault();
                void settle();
              }
            }}
            placeholder="What was decided, what is left. Goes at the top of the summary."
          />
        </label>
        <Show when={target()}>
          <dl class="facts wide">
            <dt>file</dt>
            <dd class="mono" title={target()!.path}>
              {shortPath(target()!.path, st.hello?.home)}
            </dd>
            <dt>summary</dt>
            <dd>
              {target()!.summarizer ? (
                <code>{target()!.summarizer}</code>
              ) : (
                <span class="muted">your notes only (set [settle] run in config.toml for an agent summary)</span>
              )}
            </dd>
          </dl>
          <p class="hint">The file also gets the prompt, commits and uncommitted changes, the last test results and the end of the transcript.</p>
        </Show>
        <div class="modal-actions">
          <button class="btn" onClick={() => setSt("settle", null)}>
            Cancel
          </button>
          <button class="btn primary" disabled={busy() || !s()} onClick={() => void settle()}>
            Settle <kbd>Ctrl ↵</kbd>
          </button>
        </div>
      </div>
    </div>
  );
}
