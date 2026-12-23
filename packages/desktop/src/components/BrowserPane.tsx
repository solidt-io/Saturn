import { Show, createEffect, createSignal, on, onCleanup, onMount } from "solid-js";
import { keyOf, pretty } from "../keys.ts";
import { st } from "../state.ts";
import {
  annotating,
  cancelStalePick,
  reviewSelection,
  browser,
  closeBrowser,
  navigate,
  send,
  setPicking,
  setZoom,
  show,
  urlFocus,
} from "../browser.ts";
import { openSettings } from "./SettingsView.tsx";
import { Icon } from "../ui/Icon.tsx";
import { showMenu } from "../ui/Menu.tsx";

const WIDTH = "saturn.browserWidth";
const ZOOMS = [30, 50, 67, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];
/** Anything that floats over the workspace. The native page would cover it, so it steps aside while one is open. */
const FLOATING = ".overlay, .modal, [aria-modal='true'], [role='menu']";

function savedWidth(): number {
  try {
    const n = Number(localStorage.getItem(WIDTH));
    return Number.isFinite(n) && n >= 320 ? n : 560;
  } catch {
    return 560;
  }
}

function step(dir: 1 | -1): void {
  const z = browser.zoom;
  const next = dir > 0 ? ZOOMS.find((x) => x > z) : [...ZOOMS].reverse().find((x) => x < z);
  if (next) setZoom(next);
}

/** Saturn's browser beside the session: the desktop lays a real page over the spot this pane keeps free. */
export function BrowserPane() {
  let spot!: HTMLDivElement;
  let field!: HTMLInputElement;
  const [width, setWidth] = createSignal(savedWidth());
  const [typed, setTyped] = createSignal<string | null>(null);
  const [covered, setCovered] = createSignal(false);
  const visible = () => browser.started && st.view === "terminal" && !covered();
  let placed = false;
  createEffect(cancelStalePick);

  const bounds = (): [number, number, number, number] => {
    const r = spot.getBoundingClientRect();
    // Native WebKit sits above every HTML layer, including status messages.
    document.documentElement.style.setProperty("--browser-left", r.left + "px");
    return [r.left, r.top, r.width, r.height];
  };
  const place = () => {
    if (placed) void send({ op: "bounds", bounds: bounds(), viewport: [innerWidth, innerHeight] });
  };

  createEffect(() => {
    if (visible()) {
      placed = true;
      void show(bounds());
    } else if (placed) {
      placed = false;
      setPicking(false);
      document.documentElement.style.removeProperty("--browser-left");
      if (browser.live) void send({ op: "hide" });
    }
  });

  onMount(() => {
    const ro = new ResizeObserver(place);
    ro.observe(spot);
    const look = () => setCovered(!!document.querySelector(FLOATING));
    const mo = new MutationObserver(look);
    mo.observe(document.body, { childList: true, subtree: true });
    look();
    window.addEventListener("resize", place);
    onCleanup(() => {
      document.documentElement.style.removeProperty("--browser-left");
      ro.disconnect();
      mo.disconnect();
      window.removeEventListener("resize", place);
      if (placed && browser.live) void send({ op: "hide" });
    });
    if (!browser.started) field.focus();
  });

  createEffect(
    on(urlFocus, (n) => {
      if (!n) return;
      field.focus();
      field.select();
    }),
  );

  const drag = (e: PointerEvent) => {
    e.preventDefault();
    const start = e.clientX;
    const from = width();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => setWidth(Math.max(320, Math.min(window.innerWidth - 360, from + start - m.clientX)));
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      try {
        localStorage.setItem(WIDTH, String(width()));
      } catch {}
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
  };

  const go = (e: SubmitEvent) => {
    e.preventDefault();
    const v = field.value.trim();
    if (!v) return;
    setTyped(null);
    field.blur();
    navigate(v);
  };

  const more = (e: MouseEvent) =>
    showMenu(
      e.currentTarget as HTMLElement,
      [
        { label: "Zoom out", run: () => step(-1) },
        { label: "Actual size", run: () => setZoom(100) },
        { label: "Zoom in", run: () => step(1) },
        "sep",
        { label: "Copy the address", run: () => void window.saturnHost?.clipboardWrite(browser.url), disabled: !browser.url },
        { label: "Open in your browser", run: () => void window.saturnHost?.openExternal(browser.url), disabled: !/^https?:/.test(browser.url) },
        { label: "Inspect the page", run: () => void send({ op: "inspect" }), disabled: !browser.live },
        "sep",
        { label: "Browser settings", run: () => openSettings("browser") },
      ],
      "Browser",
    );

  return (
    <section class="browser" style={{ width: `${width()}px` }} aria-label="Browser">
      <div class="browser-grip" onPointerDown={drag} role="separator" aria-orientation="vertical" aria-label="Resize the browser" />
      <form class="browser-bar" onSubmit={go}>
        <button
          type="button"
          class="icon-btn small"
          disabled={!browser.back}
          onClick={() => void send({ op: "back" })}
          title="Back"
          aria-label="Back"
        >
          <Icon name="back" size={14} />
        </button>
        <button
          type="button"
          class="icon-btn small"
          disabled={!browser.forward}
          onClick={() => void send({ op: "forward" })}
          title="Forward"
          aria-label="Forward"
        >
          <Icon name="forward" size={14} />
        </button>
        <Show
          when={browser.loading}
          fallback={
            <button
              type="button"
              class="icon-btn small"
              disabled={!browser.live}
              onClick={() => void send({ op: "reload" })}
              title="Reload"
              aria-label="Reload"
            >
              <Icon name="refresh" size={14} />
            </button>
          }
        >
          <button type="button" class="icon-btn small" onClick={() => void send({ op: "stop" })} title="Stop" aria-label="Stop loading">
            <Icon name="x" size={14} />
          </button>
        </Show>
        <div class="browser-url">
          <input
            ref={field}
            type="text"
            spellcheck={false}
            autocomplete="off"
            placeholder="Search or type an address"
            aria-label="Address"
            value={typed() ?? browser.url}
            onInput={(e) => setTyped(e.currentTarget.value)}
            onFocus={(e) => e.currentTarget.select()}
            onKeyDown={(e) => {
              if (e.key === "Escape" && typed() !== null) {
                e.stopPropagation();
                setTyped(null);
                e.currentTarget.blur();
              }
            }}
          />
          <Show when={browser.loading}>
            <span class="browser-progress" style={{ width: `${Math.max(8, browser.progress * 100)}%` }} />
          </Show>
        </div>
        <Show when={browser.zoom !== 100}>
          <button type="button" class="chip zoom-chip" onClick={() => setZoom(100)} title="Back to actual size">
            {browser.zoom}%
          </button>
        </Show>
        <button
          type="button"
          classList={{ "icon-btn": true, small: true, on: browser.picking }}
          aria-pressed={browser.picking}
          disabled={!browser.live}
          onClick={() => setPicking(!browser.picking)}
          title={browser.picking ? "Stop picking (Esc)" : "Pick an element for the session"}
          aria-label="Pick an element"
        >
          <Icon name="pick" size={14} />
        </button>
        <button
          type="button"
          class="icon-btn small"
          aria-pressed={!!annotating()}
          disabled={!browser.live || browser.loading}
          title="Select elements, then draw and add notes for this chat"
          aria-label="Annotate page"
          onClick={() => setPicking(!annotating(), true)}
        >
          <Icon name="pencil" size={14} />
        </button>
        <button type="button" class="icon-btn small" onClick={more} title="More" aria-label="Browser actions">
          <Icon name="more" size={14} />
        </button>
        <button
          type="button"
          class="icon-btn small"
          onClick={closeBrowser}
          title={`Close the browser (${pretty(keyOf("browser"))})`}
          aria-label="Close the browser"
        >
          <Icon name="x" size={14} />
        </button>
      </form>
      <div class="browser-spot" ref={spot}>
        <Show when={!browser.started}>
          <div class="browser-empty">
            <Icon name="globe" size={28} />
            <p>Type an address or search above.</p>
            <p class="hint">
              Local links from chats and terminals open here. Pick an element on a page to hand it to the session, with a picture of it.
            </p>
          </div>
        </Show>
        <Show when={browser.started && covered()}>
          <div class="browser-empty">
            <p class="hint">{browser.title || browser.url}</p>
          </div>
        </Show>
      </div>
      {/* Below the page, so starting to pick doesn't move it. */}
      <Show when={browser.picking}>
        <div class="browser-hint" role="status">
          <Show when={annotating()} fallback="Click an element to hand it to the session with a picture. Esc stops.">
            <span class="grow">Click up to 12 elements. Click again to remove.</span>
            <button class="btn small" onClick={() => setPicking(false)}>
              Cancel
            </button>
            <button class="btn small primary" onClick={reviewSelection}>
              Draw and review
            </button>
          </Show>
        </div>
      </Show>
    </section>
  );
}
