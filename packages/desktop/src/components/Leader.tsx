import { For, Show, createSignal, onCleanup, onMount, createEffect } from "solid-js";
import { keyboard } from "../vimMode.ts";

export type Command = { key: string; label: string; run?: () => void; children?: Command[] };
// Keep focus on the original editor. Both the keyboard and pointer execute the
// same commands so the displayed shortcuts always reflect the active context.
export function createLeader(commands: () => Command[]) {
  const [path, setPath] = createSignal<Command[]>();
  const active = () => path()?.at(-1)?.children ?? commands();
  const close = () => setPath(undefined);
  createEffect(() => {
    if (!keyboard()) close();
  });
  function invoke(command: Command) {
    if (command.children) {
      setPath([...(path() ?? []), command]);
      return;
    }
    close();
    command.run?.();
  }
  function handle(e: KeyboardEvent) {
    if (!keyboard() || e.isComposing || e.altKey || e.ctrlKey || e.metaKey || e.key === "Shift") return false;
    if (!path() && e.key !== " ") return false;
    if (e.repeat && e.key === " ") {
      e.preventDefault();
      e.stopPropagation();
      return true;
    }
    if (!path()) setPath([]);
    else if (e.key === "Backspace" && path()!.length) setPath(path()!.slice(0, -1));
    else {
      const command = active().find((c) => c.key === e.key);
      if (command) invoke(command);
      else close();
    }
    e.preventDefault();
    e.stopPropagation();
    return true;
  }
  function Panel() {
    let panel: HTMLDivElement | undefined;
    const dismiss = (e: Event) => {
      if (path() && !panel?.contains(e.target as Node)) close();
    };
    onMount(() => {
      document.addEventListener("pointerdown", dismiss, true);
      document.addEventListener("focusin", dismiss, true);
      window.addEventListener("blur", close);
    });
    onCleanup(() => {
      document.removeEventListener("pointerdown", dismiss, true);
      document.removeEventListener("focusin", dismiss, true);
      window.removeEventListener("blur", close);
    });
    return (
      <Show when={path()}>
        {(trail) => (
          <div
            ref={panel}
            class="leader-guide"
            role="group"
            aria-label="Space commands"
            data-escape="self"
            onMouseDown={(e) => e.preventDefault()}
          >
            <header>
              <kbd>Space</kbd>
              <For each={trail()}>{(c) => <kbd>{c.key}</kbd>}</For>
              <strong>{trail().at(-1)?.label ?? "Commands"}</strong>
              <span class="grow" />
              <small>Esc to close</small>
            </header>
            <div>
              <For each={active()}>
                {(c) => (
                  <button type="button" onClick={() => invoke(c)}>
                    <kbd>{c.key === " " ? "Space" : c.key}</kbd>
                    {c.label}
                    <Show when={c.children}>
                      <span>›</span>
                    </Show>
                  </button>
                )}
              </For>
            </div>
          </div>
        )}
      </Show>
    );
  }
  return { handle, Panel, close };
}
