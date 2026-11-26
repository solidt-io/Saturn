import { Show, createSignal, onCleanup, onMount } from "solid-js";
import { Portal } from "solid-js/web";

interface Ask {
  title: string;
  body: string;
  ok: string;
  danger?: boolean;
  done(yes: boolean): void;
}

const [ask, setAsk] = createSignal<Ask | null>(null);

/** A sheet that asks before an action other people will see. Resolves true only on the confirm button. */
export function confirmSheet(p: { title: string; body: string; ok: string; danger?: boolean }): Promise<boolean> {
  ask()?.done(false);
  return new Promise((done) => setAsk({ ...p, done }));
}

function Sheet(p: { a: Ask }) {
  let ok!: HTMLButtonElement;
  const finish = (yes: boolean) => {
    setAsk(null);
    p.a.done(yes);
  };
  const key = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopImmediatePropagation();
    finish(false);
  };
  onMount(() => {
    window.addEventListener("keydown", key, true);
    ok.focus();
  });
  onCleanup(() => window.removeEventListener("keydown", key, true));
  return (
    <div class="overlay top" data-escape="self" onPointerDown={(e) => e.target === e.currentTarget && finish(false)}>
      <div class="modal confirm" role="alertdialog" aria-modal="true" aria-labelledby="confirm-h" aria-describedby="confirm-b">
        <h2 id="confirm-h">{p.a.title}</h2>
        <p id="confirm-b" class="muted">
          {p.a.body}
        </p>
        <div class="modal-actions">
          <button class="btn" onClick={() => finish(false)}>
            Cancel
          </button>
          <button ref={ok} classList={{ btn: true, primary: !p.a.danger, danger: !!p.a.danger }} onClick={() => finish(true)}>
            {p.a.ok}
          </button>
        </div>
      </div>
    </div>
  );
}

export function ConfirmHost() {
  return (
    <Show when={ask()} keyed>
      {(a) => (
        <Portal>
          <Sheet a={a} />
        </Portal>
      )}
    </Show>
  );
}
