import { type JSX, For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { Portal } from "solid-js/web";

export type MenuItem = { label: string; icon?: () => JSX.Element; run(): void; danger?: boolean; disabled?: boolean; hint?: string } | "sep";

type Anchor = { x: number; y: number; end: boolean };

const [open, setOpen] = createSignal<{ at: Anchor; items: MenuItem[]; label: string } | null>(null);

/** Opens a menu below an element, or at the pointer for a context menu. */
export function showMenu(at: HTMLElement | MouseEvent, items: MenuItem[], label: string): void {
  if (at instanceof MouseEvent) {
    at.preventDefault();
    setOpen({ at: { x: at.clientX, y: at.clientY, end: false }, items, label });
    return;
  }
  const r = at.getBoundingClientRect();
  setOpen({ at: { x: r.right, y: r.bottom + 4, end: true }, items, label });
}

function MenuPopup(p: { at: Anchor; items: MenuItem[]; label: string }) {
  let el!: HTMLDivElement;
  const close = () => setOpen(null);
  const buttons = () => [...el.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
  const move = (d: number) => {
    const b = buttons();
    const i = b.indexOf(document.activeElement as HTMLButtonElement);
    b[(i + d + b.length) % b.length]?.focus();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      move(e.key === "ArrowDown" ? 1 : -1);
    }
  };
  const onDown = (e: PointerEvent) => {
    if (!el.contains(e.target as Node)) close();
  };
  onMount(() => {
    const r = el.getBoundingClientRect();
    const left = p.at.end ? p.at.x - r.width : p.at.x;
    el.style.left = `${Math.max(8, Math.min(left, window.innerWidth - r.width - 8))}px`;
    el.style.top = `${Math.max(8, Math.min(p.at.y, window.innerHeight - r.height - 8))}px`;
    el.style.visibility = "visible";
    buttons()[0]?.focus();
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("pointerdown", onDown, true);
    window.addEventListener("blur", close);
  });
  onCleanup(() => {
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("pointerdown", onDown, true);
    window.removeEventListener("blur", close);
  });
  return (
    <div class="menu" role="menu" aria-label={p.label} ref={el} data-popover="open">
      <For each={p.items}>
        {(it) =>
          it === "sep" ? (
            <div class="menu-sep" role="separator" />
          ) : (
            <button
              role="menuitem"
              classList={{ danger: !!it.danger }}
              disabled={it.disabled}
              onClick={() => {
                close();
                it.run();
              }}
            >
              <span class="menu-label">{it.icon?.()}{it.label}</span>
              <Show when={it.hint}>
                <span class="menu-hint">{it.hint}</span>
              </Show>
            </button>
          )
        }
      </For>
    </div>
  );
}

export function MenuHost() {
  return (
    <Show when={open()} keyed>
      {(m) => (
        <Portal>
          <MenuPopup at={m.at} items={m.items} label={m.label} />
        </Portal>
      )}
    </Show>
  );
}
