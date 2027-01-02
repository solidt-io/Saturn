import { preview } from "@saturn/protocol/preview";
import { onMount, onCleanup } from "solid-js";
import { Portal } from "solid-js/web";
import { canBrowse, openBrowser, setLiveAnnotateActive } from "../browser.ts";

export function HtmlPreview(p: { text: string; close: () => void }) {
  let dialog!: HTMLDialogElement;
  onMount(() => dialog.showModal());
  onCleanup(() => dialog.close());
  const source = () => preview(p.text, "").source;

  const openAndAnnotate = () => {
    const dataUrl = "data:text/html;charset=utf-8," + encodeURIComponent(source());
    dialog.close();
    openBrowser(dataUrl);
    setTimeout(() => void setLiveAnnotateActive(true, "comment"), 350);
  };

  return (
    <Portal>
      <dialog
        class="chat-html"
        ref={dialog}
        aria-label="HTML preview"
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            dialog.close();
          }
          if ((e.metaKey || e.ctrlKey) && e.altKey && e.key.toLowerCase() === "c" && canBrowse()) {
            e.preventDefault();
            openAndAnnotate();
          }
        }}
        onClose={p.close}
      >
        <header>
          <strong>HTML preview</strong>
          <span class="muted">Scripts and network access disabled</span>
          <span class="grow" />
          {canBrowse() && (
            <button class="btn small primary" title="Point & comment in browser (Ctrl+Alt+C)" onClick={openAndAnnotate}>
              Point &amp; comment
            </button>
          )}
          <button class="btn small" onClick={() => dialog.close()}>
            Close
          </button>
        </header>
        <iframe title="Static HTML" sandbox="" referrerpolicy="no-referrer" srcdoc={source()} />
      </dialog>
    </Portal>
  );
}
