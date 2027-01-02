import { For, Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import type { Design, DesignComponent, DesignComponentKind } from "@saturn/protocol";
import { preview } from "@saturn/protocol/preview";
import { CANVAS_HEIGHT, CANVAS_WIDTH, validateComponents, visualSource } from "@saturn/protocol/visual";

type Drag = {
  id: string;
  mode: "move" | "resize";
  pointer: number;
  start: [number, number];
  origin: DesignComponent;
};

const palette: { kind: DesignComponentKind; label: string }[] = [
  { kind: "button", label: "Knap" },
  { kind: "input", label: "Inputfelt" },
  { kind: "text", label: "Tekst" },
];

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

export function VisualCanvas(p: {
  doc: () => Design | undefined;
  locked: () => boolean;
  edit: (patch: Partial<Design>) => void;
  onSelect: (id: string | undefined) => void;
  onAdvanced: () => void;
}) {
  const [selected, setSelected] = createSignal<string>();
  const [error, setError] = createSignal("");
  const [scale, setScale] = createSignal(1);
  let frame!: HTMLDivElement;
  let canvas!: HTMLDivElement;
  let drag: Drag | undefined;

  const components = (): DesignComponent[] => p.doc()?.components ?? [];
  const selectedComponent = () => components().find((component) => component.id === selected());
  const source = createMemo(() => preview(p.doc()?.html ?? "", p.doc()?.css ?? "", selected()));

  function choose(id: string | undefined) {
    setSelected(id);
    p.onSelect(id);
  }

  function update(next: DesignComponent[]) {
    const invalid = validateComponents(next);
    if (invalid) {
      setError(invalid);
      return;
    }
    const generated = visualSource(next);
    setError("");
    p.edit({ components: next, html: generated.html, css: generated.css });
  }

  function add(kind: DesignComponentKind) {
    const rows = components();
    let number = rows.length + 1;
    while (rows.some((component) => component.id === `component-${number}`)) number++;
    const defaults = {
      button: { text: "Knap", w: 240, h: 64 },
      input: { text: "Inputfelt", w: 280, h: 60 },
      text: { text: "Tekst", w: 300, h: 80 },
    }[kind];
    const component: DesignComponent = {
      id: `component-${number}`,
      kind,
      text: defaults.text,
      x: 40 + (number % 4) * 280,
      y: 40 + (Math.floor(number / 4) % 4) * 120,
      w: defaults.w,
      h: defaults.h,
    };
    update([...rows, component]);
    choose(component.id);
  }

  function changeSelected(patch: Partial<DesignComponent>) {
    const current = selectedComponent();
    if (!current) return;
    update(components().map((component) => (component.id === current.id ? { ...component, ...patch } : component)));
  }

  function changePurpose(value: string) {
    const id = selected();
    if (!id) return;
    const purposes = { ...(p.doc()?.purposes ?? {}) };
    if (value) purposes[id] = value;
    else delete purposes[id];
    p.edit({ purposes });
  }

  function remove() {
    const id = selected();
    if (!id) return;
    update(components().filter((component) => component.id !== id));
    choose(undefined);
  }

  function point(event: PointerEvent): [number, number] {
    const rect = canvas.getBoundingClientRect();
    if (!rect.width || !rect.height) return [0, 0];
    return [
      clamp(Math.round(((event.clientX - rect.left) * CANVAS_WIDTH) / rect.width), 0, CANVAS_WIDTH),
      clamp(Math.round(((event.clientY - rect.top) * CANVAS_HEIGHT) / rect.height), 0, CANVAS_HEIGHT),
    ];
  }

  function startDrag(event: PointerEvent, component: DesignComponent, mode: Drag["mode"]) {
    if (p.locked() || !event.isPrimary || event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    drag = { id: component.id, mode, pointer: event.pointerId, start: point(event), origin: { ...component } };
    canvas.setPointerCapture(event.pointerId);
    choose(component.id);
  }

  function move(event: PointerEvent) {
    if (!drag || drag.pointer !== event.pointerId) return;
    const current = point(event);
    const dx = current[0] - drag.start[0];
    const dy = current[1] - drag.start[1];
    const origin = drag.origin;
    const patch =
      drag.mode === "move"
        ? {
            x: clamp(origin.x + dx, 0, CANVAS_WIDTH - origin.w),
            y: clamp(origin.y + dy, 0, CANVAS_HEIGHT - origin.h),
          }
        : {
            w: clamp(origin.w + dx, Math.min(20, CANVAS_WIDTH - origin.x), CANVAS_WIDTH - origin.x),
            h: clamp(origin.h + dy, Math.min(20, CANVAS_HEIGHT - origin.y), CANVAS_HEIGHT - origin.y),
          };
    update(components().map((component) => (component.id === drag?.id ? { ...component, ...patch } : component)));
  }

  function endDrag(event: PointerEvent) {
    if (!drag || drag.pointer !== event.pointerId) return;
    drag = undefined;
    if (canvas.hasPointerCapture(event.pointerId)) canvas.releasePointerCapture(event.pointerId);
  }

  onMount(() => {
    const observer = new ResizeObserver(() => {
      if (frame.clientWidth > 0) setScale(frame.clientWidth / CANVAS_WIDTH);
    });
    observer.observe(frame);
    onCleanup(() => observer.disconnect());
  });

  return (
    <div class="visual-editor">
      <div class="design-bar visual-palette" aria-label="Visuelle komponenter">
        <span class="label">Tilføj</span>
        <For each={palette}>
          {(item) => (
            <button class="btn small" disabled={p.locked()} onClick={() => add(item.kind)}>
              {item.label}
            </button>
          )}
        </For>
        <span class="grow" />
        <button class="btn small" disabled={p.locked()} onClick={p.onAdvanced}>
          Avanceret HTML/CSS
        </button>
      </div>
      <div class="visual-editor-grid">
        <div class="visual-frame" ref={frame}>
          <div
            class="visual-canvas"
            ref={canvas}
            aria-label="Visuel designcanvas"
            style={{ transform: `scale(${scale()})` }}
            onPointerMove={move}
            onPointerUp={endDrag}
            onPointerCancel={endDrag}
            onLostPointerCapture={endDrag}
            onPointerDown={(event) => {
              if (event.target === canvas) choose(undefined);
            }}
          >
            <iframe sandbox="" tabindex="-1" title="Visual design preview" srcdoc={source().source} />
            <div class="visual-hit-layer">
              <For each={components()}>
                {(component) => (
                  <div
                    class="visual-hit"
                    classList={{ selected: selected() === component.id }}
                    style={{
                      left: `${component.x}px`,
                      top: `${component.y}px`,
                      width: `${component.w}px`,
                      height: `${component.h}px`,
                    }}
                    role="button"
                    tabindex={0}
                    aria-label={`Vælg ${component.id}`}
                    onPointerDown={(event) => startDrag(event, component, "move")}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" || event.key === " ") {
                        event.preventDefault();
                        choose(component.id);
                      }
                    }}
                  >
                    <Show when={selected() === component.id}>
                      <div
                        class="visual-resize-handle"
                        aria-label="Skalér komponent"
                        onPointerDown={(event) => startDrag(event, component, "resize")}
                      />
                    </Show>
                  </div>
                )}
              </For>
            </div>
          </div>
        </div>
        <aside class="visual-inspector" aria-label="Komponentegenskaber">
          <Show
            when={selectedComponent()}
            keyed
            fallback={<p class="hint">Vælg en komponent for at redigere tekst, placering og annotation.</p>}
          >
            {(component) => (
              <div class="visual-inspector-body">
                <strong>{component.id}</strong>
                <label>
                  Tekst
                  <textarea
                    rows={3}
                    value={component.text}
                    disabled={p.locked()}
                    onInput={(event) => changeSelected({ text: event.currentTarget.value })}
                  />
                </label>
                <div class="visual-geometry">
                  {(["x", "y", "w", "h"] as const).map((key) => (
                    <label>
                      {key.toUpperCase()}
                      <input
                        type="number"
                        value={component[key]}
                        disabled={p.locked()}
                        onChange={(event) => changeSelected({ [key]: Number(event.currentTarget.value) })}
                      />
                    </label>
                  ))}
                </div>
                <label>
                  Annotation / formål
                  <textarea
                    rows={4}
                    value={p.doc()?.purposes[component.id] ?? ""}
                    disabled={p.locked()}
                    placeholder="Hvad skal agenten ændre?"
                    onInput={(event) => changePurpose(event.currentTarget.value)}
                  />
                </label>
                <button class="btn small" disabled={p.locked()} onClick={remove}>
                  Slet komponent
                </button>
              </div>
            )}
          </Show>
        </aside>
      </div>
      <Show when={error()}>
        <p role="alert">{error()}</p>
      </Show>
      <p class="hint">Træk en komponent for at flytte den. Brug håndtaget nederst til højre for at skalere den.</p>
    </div>
  );
}
