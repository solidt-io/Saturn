import { For, Show, createEffect, createSignal, on, onCleanup, onMount } from "solid-js";
import { keyOf, pretty } from "../keys.ts";
import { st } from "../state.ts";
import {
  annotating,
  cancelStalePick,
  liveAnnotate,
  reviewSelection,
  runLiveAnnotateAction,
  setLiveAnnotateActive,
  updateLiveAnnotate,
  browser,
  closeBrowser,
  navigate,
  send,
  setPicking,
  setZoom,
  show,
  urlFocus,
} from "../browser.ts";
import { PALETTE, type AnnotationTool } from "../t3/annotationMarks.ts";
import { openSettings } from "./SettingsView.tsx";
import { Icon, type IconName } from "../ui/Icon.tsx";
import { showMenu } from "../ui/Menu.tsx";

const LIVE_TOOLS: { id: AnnotationTool; label: string; key: string; icon: IconName }[] = [
  { id: "comment", label: "Comment (click element or drag box)", key: "C", icon: "comment" },
  { id: "select", label: "Select / Move (Alt-drag duplicates)", key: "V", icon: "select" },
  { id: "pen", label: "Pen", key: "P", icon: "pencil" },
  { id: "highlight", label: "Highlight", key: "H", icon: "highlight" },
  { id: "arrow", label: "Arrow", key: "A", icon: "arrow" },
  { id: "line", label: "Line", key: "L", icon: "line" },
  { id: "rect", label: "Rectangle", key: "R", icon: "box" },
  { id: "ellipse", label: "Ellipse", key: "O", icon: "ellipse" },
  { id: "cover", label: "Cover up (redact)", key: "B", icon: "cover" },
  { id: "text", label: "Handwritten label", key: "T", icon: "type" },
  { id: "eraser", label: "Eraser", key: "E", icon: "eraser" },
];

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
    const onShortcut = (e: KeyboardEvent) => {
      if (!browser.open || !browser.live || e.isComposing) return;
      if ((e.metaKey || e.ctrlKey) && e.altKey && !e.shiftKey) {
        const k = e.key.toLowerCase();
        if (k === "c") {
          e.preventDefault();
          void setLiveAnnotateActive(true, "comment");
        } else if (k === "p") {
          e.preventDefault();
          void setLiveAnnotateActive(true, "pen");
        }
      }
    };
    window.addEventListener("keydown", onShortcut, true);
    window.addEventListener("resize", place);
    onCleanup(() => {
      document.documentElement.style.removeProperty("--browser-left");
      ro.disconnect();
      mo.disconnect();
      window.removeEventListener("keydown", onShortcut, true);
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
          classList={{ "icon-btn": true, small: true, on: liveAnnotate.active }}
          aria-pressed={liveAnnotate.active}
          disabled={!browser.live || browser.loading}
          title="Comment or draw directly on the live page (Ctrl+Alt+C / Ctrl+Alt+P)"
          aria-label="Comment or draw"
          onClick={() => void setLiveAnnotateActive(!liveAnnotate.active)}
        >
          <Icon name="pencil" size={14} />
        </button>
        <button type="button" class="icon-btn small" disabled={!browser.live || browser.loading || browser.picking || liveAnnotate.active}
          title="Select multiple elements and review a screenshot" aria-label="Annotate page"
          onClick={() => setPicking(true, true)}>
          <Icon name="camera" size={14} />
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
      <Show when={liveAnnotate.active || liveAnnotate.marks > 0 || liveAnnotate.comments > 0}>
        <div class="browser-annot-bar" role="toolbar" aria-label="Page annotation tools">
          <Show
            when={liveAnnotate.active}
            fallback={
              <div class="browser-annot-paused">
                <span class="muted small">
                  {liveAnnotate.marks} mark{liveAnnotate.marks === 1 ? "" : "s"}, {liveAnnotate.comments} comment{liveAnnotate.comments === 1 ? "" : "s"} on page
                </span>
                <span class="grow" />
                <button type="button" class="btn small" onClick={() => void setLiveAnnotateActive(true)}>
                  Resume tools
                </button>
                <button type="button" class="btn small" onClick={() => runLiveAnnotateAction("clear")}>
                  Clear
                </button>
                <button type="button" class="btn small primary" onClick={() => runLiveAnnotateAction("capture")}>
                  Add to chat
                </button>
              </div>
            }
          >
            <div class="browser-annot-row">
              <For each={LIVE_TOOLS}>
                {(t) => (
                  <button
                    type="button"
                    classList={{ "annot-tool": true, on: liveAnnotate.tool === t.id }}
                    aria-pressed={liveAnnotate.tool === t.id}
                    title={`${t.label} (${t.key})`}
                    onClick={() => updateLiveAnnotate({ tool: t.id })}
                  >
                    <Icon name={t.icon} size={14} />
                  </button>
                )}
              </For>
              <span class="annot-sep" />
              <For each={PALETTE.slice(0, 6)}>
                {(sw) => (
                  <button
                    type="button"
                    classList={{ "annot-swatch": true, on: liveAnnotate.color === sw }}
                    style={{ background: sw }}
                    title={sw}
                    onClick={() => updateLiveAnnotate({ color: sw })}
                  />
                )}
              </For>
              <input
                type="color"
                class="annot-color-picker"
                aria-label="Any color"
                value={liveAnnotate.color}
                onInput={(e) => updateLiveAnnotate({ color: e.currentTarget.value })}
              />
            </div>
            <div class="browser-annot-row">
              <Show
                when={liveAnnotate.tool === "eraser"}
                fallback={
                  <div class="annot-sizes">
                    <For each={[0, 1, 2]}>
                      {(i) => (
                        <button
                          type="button"
                          classList={{ "annot-size": true, on: liveAnnotate.sizeIdx === i }}
                          onClick={() => updateLiveAnnotate({ sizeIdx: i })}
                        >
                          <i style={{ width: `${5 + i * 3}px`, height: `${5 + i * 3}px` }} />
                        </button>
                      )}
                    </For>
                  </div>
                }
              >
                <div class="annot-sizes">
                  <For each={[0, 1, 2, 3, 4]}>
                    {(i) => (
                      <button
                        type="button"
                        classList={{ "annot-size": true, on: liveAnnotate.eraserIdx === i }}
                        onClick={() => updateLiveAnnotate({ eraserIdx: i })}
                      >
                        <i style={{ width: `${4 + i * 2}px`, height: `${4 + i * 2}px` }} />
                      </button>
                    )}
                  </For>
                </div>
              </Show>
              <button type="button" class="annot-tool" disabled={!liveAnnotate.canUndo} title="Undo" onClick={() => runLiveAnnotateAction("undo")}>
                <Icon name="undo" size={13} />
              </button>
              <button type="button" class="annot-tool" disabled={!liveAnnotate.canRedo} title="Redo" onClick={() => runLiveAnnotateAction("redo")}>
                <Icon name="forward" size={13} />
              </button>
              <button
                type="button"
                class="annot-tool"
                disabled={!liveAnnotate.marks && !liveAnnotate.comments}
                title="Clear drawing"
                onClick={() => runLiveAnnotateAction("clear")}
              >
                Clear
              </button>
              <label class="annot-meta-inline" title="Include URL, selectors, HTML & CSS">
                <input
                  type="checkbox"
                  checked={liveAnnotate.includeMetadata}
                  onChange={(e) => updateLiveAnnotate({ includeMetadata: e.currentTarget.checked })}
                />
                <span>DOM</span>
              </label>
              <span class="grow" />
              <button type="button" class="btn small" onClick={() => void setLiveAnnotateActive(false)}>
                Done
              </button>
              <Show when={liveAnnotate.marks > 0 || liveAnnotate.comments > 0}>
                <button type="button" class="btn small primary" onClick={() => runLiveAnnotateAction("capture")}>
                  Add to chat
                </button>
              </Show>
            </div>
          </Show>
        </div>
      </Show>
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
