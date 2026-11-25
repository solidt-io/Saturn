import { createSignal } from "solid-js";
import { attempt, call, loadSessionInfo, setSt, st, toast } from "../state.ts";

export function SuggestModal() {
  const s = st.suggest!;
  const [text, setText] = createSignal(s.content);
  const save = async () => {
    const r = await attempt(call("config.write", { projectId: s.projectId, repo: s.repo, content: text() }));
    if (!r) return;
    setSt("suggest", null);
    toast("Saved saturn.toml");
    for (const id of st.tabs) void loadSessionInfo(id);
  };
  return (
    <div class="overlay" onClick={(e) => e.target === e.currentTarget && setSt("suggest", null)}>
      <div class="modal wide" role="dialog" aria-modal="true" aria-labelledby="suggest-h">
        <div class="modal-head">
          <h2 id="suggest-h">saturn.toml</h2>
          <span class="muted small mono">{s.path}</span>
        </div>
        <p class="hint">Optional. Saturn already reads your scripts and compose file; only add what it gets wrong. Nothing is written until you save.</p>
        <textarea class="code" rows={18} value={text()} onInput={(e) => setText(e.currentTarget.value)} spellcheck={false} />
        <div class="modal-actions">
          <button class="btn" onClick={() => setSt("suggest", null)}>
            Cancel
          </button>
          <button class="btn primary" onClick={() => void save()}>
            Save file
          </button>
        </div>
      </div>
    </div>
  );
}
