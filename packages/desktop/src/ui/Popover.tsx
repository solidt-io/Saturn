import { Show, createEffect, createSignal, onCleanup, untrack } from "solid-js";
import type { JSX } from "solid-js";
import { Icon } from "./Icon.tsx";

/** Opens a menu next to its trigger, and closes it on outside clicks or Escape. */
export function Popover(p: { class?: string; panel?: string; align?: "right"; label: string; title?: string; face: JSX.Element; children: (close: () => void) => JSX.Element; onOpen?: () => void; disabled?: boolean }) {
  const [open, setOpen] = createSignal(false);
  const [up, setUp] = createSignal(false);
  const [room, setRoom] = createSignal(360);
  let root!: HTMLDivElement;
  let trigger!: HTMLButtonElement;
  const close = () => setOpen(false);
  const outside = (e: PointerEvent) => !root.contains(e.target as Node) && close();
  const esc = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    close();
    trigger.focus();
  };
  createEffect(() => {
    if (!open()) return;
    if (p.disabled) {
      close();
      return;
    }
    const bounds = root.getBoundingClientRect();
    const above = bounds.top - 14;
    const below = window.innerHeight - bounds.bottom - 14;
    const openUp = below < 360 && above > below;
    setUp(openUp);
    setRoom(Math.min(360, openUp ? above : below));
    untrack(() => p.onOpen?.());
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("keydown", esc, true);
    onCleanup(() => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("keydown", esc, true);
    });
  });
  return (
    <div class="ns-pop-root" ref={root} data-popover={open() ? "open" : undefined}>
      <button type="button"
        ref={trigger}
        class={`ns-tool ${p.class ?? ""}`}
        aria-haspopup="menu"
        aria-expanded={open()}
        aria-label={p.label}
        title={p.title}
        disabled={p.disabled}
        onClick={() => setOpen(!open())}
      >
        {p.face}
        <Icon name="chev-d" size={12} />
      </button>
      <Show when={open()}>
        <div
          class={`ns-pop ${p.panel ?? ""}`}
          classList={{ up: up(), right: p.align === "right" }}
          style={{ "max-height": `${room()}px` }}
          role="menu"
          aria-label={p.label}
        >
          {p.children(close)}
        </div>
      </Show>
    </div>
  );
}
