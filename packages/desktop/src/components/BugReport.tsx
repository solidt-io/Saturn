import { createSignal, onMount } from "solid-js";
import { diagnostics, issueUrl, openIssue } from "../bugReport.ts";
import { activeSession, connOf, machineOf, st } from "../state.ts";

export const [reportOpen, setReportOpen] = createSignal(false);

export function BugReport() {
  let dialog!: HTMLDialogElement;
  let description!: HTMLTextAreaElement;
  let details!: HTMLTextAreaElement;
  const [message, setMessage] = createSignal("");
  const session = activeSession();
  const remote = machineOf(session?.id);
  const snapshot = diagnostics({
    platform: window.saturnHost?.platform ?? "web",
    view: st.view, stale: st.uiStale, remote: !!remote, connection: connOf(session?.id),
    hello: remote ? st.machines[remote]?.hello : st.hello,
    session, chat: session ? st.chats[session.id] : undefined,
    live: session ? st.live[session.id] : undefined,
    limited: session ? st.limited[session.id] : undefined,
  });
  onMount(() => {
    dialog.showModal();
    description.focus();
  });
  async function copy(open: boolean) {
    const body = [description.value.trim(), details.value.trim()].filter(Boolean).join("\n\n");
    if (!body) return setMessage("Enter a description or include diagnostics.");
    const host = window.saturnHost;
    try {
      if (host) await host.clipboardWrite(body);
      else await navigator.clipboard.writeText(body);
    } catch {
      return setMessage("Clipboard unavailable. Select and copy the text manually.");
    }
    setMessage("Copied. Paste into the issue description and review before posting.");
    if (!open) return;
    try {
      await openIssue();
    } catch {
      setMessage("Copied. Open " + issueUrl + " and paste the report.");
    }
  }
  return (
    <dialog ref={dialog} class="modal bug-report" aria-labelledby="report-title" onClose={() => setReportOpen(false)}>
      <div class="modal-head">
        <h2 id="report-title">Report a bug</h2>
        <button class="linkish small" onClick={() => dialog.close()}>Close</button>
      </div>
      <label class="field">
        <span>Where are you stuck?</span>
        <textarea ref={description} rows={4} placeholder="What did you try? What happened, and what did you expect?" />
      </label>
      <label class="field">
        <span>Diagnostics · edit or remove before sharing</span>
        <textarea ref={details} rows={8} spellcheck={false} value={snapshot} />
      </label>
      <p class="hint">GitHub issues are public. Remove private details. Paste the copied report into GitHub and add any screenshots there. Only you can submit it.</p>
      <div role="status">{message()}</div>
      <div class="modal-actions">
        <button class="btn" onClick={() => void copy(false)}>Copy report</button>
        <button class="btn primary" onClick={() => void copy(true)}>Copy &amp; open GitHub</button>
      </div>
    </dialog>
  );
}
