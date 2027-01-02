import { For, Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { Portal } from "solid-js/web";
import {
  ERASER_RADII,
  HIGHLIGHT_WIDTHS,
  PALETTE,
  PEN_WIDTHS,
  TEXT_SIZES,
  boxFromPoints,
  clearSavedDrawing,
  eraseAtPoint,
  hitTestMark,
  loadHandFont,
  markBounds,
  readSavedDrawing,
  renderCommentPinOnCanvas,
  renderMarkOnCanvas,
  resizeMarkByCorner,
  translateMark,
  writeSavedDrawing,
  type AnnotationTool,
  type Mark,
  type Point,
  type RegionComment,
  type ResizeCorner,
} from "../t3/annotationMarks.ts";
import { Icon, type IconName } from "../ui/Icon.tsx";
import { toast } from "../state.ts";

interface Snapshot {
  marks: Mark[];
  comments: RegionComment[];
}

export interface AnnotationSurfaceProps {
  imageUrl: string;
  title: string;
  storageKey?: string;
  initialTool?: AnnotationTool;
  initialComments?: RegionComment[];
  showMetadataToggle?: boolean;
  metadataDefault?: boolean;
  submitLabel?: string;
  onSubmit: (result: { blob: Blob; comments: RegionComment[]; generalNote: string; includeMetadata: boolean }) => Promise<void>;
  onClose: () => void;
}

const TOOL_LIST: { id: AnnotationTool; label: string; key: string; icon: IconName }[] = [
  { id: "comment", label: "Comment (Point at what you mean)", key: "C", icon: "comment" },
  { id: "select", label: "Select / Move / Resize (Alt-drag to duplicate)", key: "V", icon: "select" },
  { id: "pen", label: "Pen", key: "P", icon: "pencil" },
  { id: "highlight", label: "Highlight", key: "H", icon: "highlight" },
  { id: "arrow", label: "Arrow", key: "A", icon: "arrow" },
  { id: "line", label: "Line", key: "L", icon: "line" },
  { id: "rect", label: "Rectangle", key: "R", icon: "box" },
  { id: "ellipse", label: "Ellipse", key: "O", icon: "ellipse" },
  { id: "cover", label: "Cover up (redact)", key: "B", icon: "cover" },
  { id: "text", label: "Handwritten label", key: "T", icon: "type" },
  { id: "eraser", label: "Eraser (partial stroke)", key: "E", icon: "eraser" },
];

export function AnnotationSurface(p: AnnotationSurfaceProps) {
  let dialog!: HTMLDialogElement;
  let canvas!: HTMLCanvasElement;
  let commentInput: HTMLTextAreaElement | undefined;
  let textInput: HTMLTextAreaElement | undefined;

  const image = new Image();
  const saved = p.storageKey ? readSavedDrawing(p.storageKey) : undefined;

  let seq = 1;
  const nextId = () => ++seq;
  const seedComments = saved?.comments.length ? saved.comments : (p.initialComments ?? []);
  for (const m of saved?.marks ?? []) if (m.id >= seq) seq = m.id + 1;
  for (const c of seedComments) if (c.id >= seq) seq = c.id + 1;

  const [tool, setTool] = createSignal<AnnotationTool>(p.initialTool ?? "comment");
  const [color, setColor] = createSignal<string>("#ef4444");
  const [sizeIdx, setSizeIdx] = createSignal<number>(1);
  const [eraserIdx, setEraserIdx] = createSignal<number>(2);
  const [ready, setReady] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [includeMeta, setIncludeMeta] = createSignal(p.metadataDefault ?? true);
  const [generalNote, setGeneralNote] = createSignal("");

  const [history, setHistory] = createSignal<Snapshot[]>([{ marks: saved?.marks ?? [], comments: seedComments }]);
  const [histIdx, setHistIdx] = createSignal(0);
  const current = () => history()[histIdx()];
  const marks = () => current().marks;
  const comments = () => current().comments;

  const [selectedId, setSelectedId] = createSignal<number | null>(null);
  const [editingCommentId, setEditingCommentId] = createSignal<number | null>(seedComments[0]?.id ?? null);
  const [editingText, setEditingText] = createSignal<{ id?: number; at: Point; value: string; size: number; color: string } | null>(null);

  let draftMark: Mark | null = null;
  let draftRegion: { from: Point; to: Point } | null = null;
  let dragState:
    | { kind: "move"; markId: number; start: Point; orig: Mark; duplicated: boolean }
    | { kind: "resize"; markId: number; corner: ResizeCorner; orig: Mark }
    | { kind: "erase"; changed: boolean; working: Mark[] }
    | null = null;
  let activePointer: number | null = null;

  const unit = () => (canvas ? Math.max(1, canvas.width / Math.max(1, canvas.getBoundingClientRect().width)) : 1);

  function commit(nextMarks: Mark[], nextComments: RegionComment[]) {
    const snap: Snapshot = { marks: nextMarks, comments: nextComments };
    const next = [...history().slice(0, histIdx() + 1), snap].slice(-80);
    setHistory(next);
    setHistIdx(next.length - 1);
    if (p.storageKey) writeSavedDrawing(p.storageKey, snap);
    paint();
  }

  function step(delta: number) {
    const next = Math.max(0, Math.min(history().length - 1, histIdx() + delta));
    if (next === histIdx()) return;
    setHistIdx(next);
    setSelectedId(null);
    if (p.storageKey) writeSavedDrawing(p.storageKey, history()[next]);
    paint();
  }

  function toCanvasPoint(e: PointerEvent): Point {
    const r = canvas.getBoundingClientRect();
    return {
      x: ((e.clientX - r.left) * canvas.width) / Math.max(1, r.width),
      y: ((e.clientY - r.top) * canvas.height) / Math.max(1, r.height),
    };
  }

  function handleRects(m: Mark): { corner: ResizeCorner; x: number; y: number }[] {
    const b = markBounds(m);
    if (m.kind === "arrow" || m.kind === "line") {
      return [
        { corner: "nw", x: m.from.x, y: m.from.y },
        { corner: "se", x: m.to.x, y: m.to.y },
      ];
    }
    return [
      { corner: "nw", x: b.x, y: b.y },
      { corner: "ne", x: b.x + b.width, y: b.y },
      { corner: "sw", x: b.x, y: b.y + b.height },
      { corner: "se", x: b.x + b.width, y: b.y + b.height },
    ];
  }

  function paint(forExport = false) {
    if (!canvas || !ready()) return;
    const ctx = canvas.getContext("2d")!;
    const u = unit();
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    const list = dragState?.kind === "erase" ? dragState.working : marks();
    for (const m of list) renderMarkOnCanvas(ctx, m, 1);
    if (!forExport && draftMark) renderMarkOnCanvas(ctx, draftMark, 1);
    comments().forEach((c, idx) => renderCommentPinOnCanvas(ctx, c, idx, u, !forExport && c.id === editingCommentId()));
    if (!forExport && draftRegion) {
      const box = boxFromPoints(draftRegion.from, draftRegion.to);
      ctx.save();
      ctx.strokeStyle = "#7c3aed";
      ctx.fillStyle = "rgba(124, 58, 237, 0.14)";
      ctx.lineWidth = 2 * u;
      ctx.setLineDash([5 * u, 4 * u]);
      ctx.fillRect(box.x, box.y, box.width, box.height);
      ctx.strokeRect(box.x, box.y, box.width, box.height);
      ctx.restore();
    }
    if (!forExport && selectedId() !== null) {
      const sel = list.find((m) => m.id === selectedId());
      if (sel) {
        const b = markBounds(sel);
        ctx.save();
        ctx.strokeStyle = "#3b82f6";
        ctx.lineWidth = 1.5 * u;
        ctx.setLineDash([4 * u, 3 * u]);
        ctx.strokeRect(b.x - 3 * u, b.y - 3 * u, b.width + 6 * u, b.height + 6 * u);
        ctx.setLineDash([]);
        for (const h of handleRects(sel)) {
          ctx.fillStyle = "#ffffff";
          ctx.strokeStyle = "#3b82f6";
          ctx.lineWidth = 1.5 * u;
          ctx.fillRect(h.x - 4 * u, h.y - 4 * u, 8 * u, 8 * u);
          ctx.strokeRect(h.x - 4 * u, h.y - 4 * u, 8 * u, 8 * u);
        }
        ctx.restore();
      }
    }
  }

  createEffect(() => {
    ready();
    selectedId();
    editingCommentId();
    marks();
    comments();
    paint();
  });

  function hitCommentPin(pt: Point): RegionComment | undefined {
    const u = unit();
    const r = 15 * u;
    return [...comments()].reverse().find((c) => {
      const cx = Math.max(12 * u, Math.min(canvas.width - 12 * u, c.box.x));
      const cy = Math.max(12 * u, Math.min(canvas.height - 12 * u, c.box.y));
      return Math.hypot(pt.x - cx, pt.y - cy) <= r;
    });
  }

  function finishTextEditor() {
    const ed = editingText();
    if (!ed) return;
    setEditingText(null);
    const trimmed = ed.value.trim();
    if (!trimmed) {
      if (ed.id !== undefined) commit(marks().filter((m) => m.id !== ed.id), comments());
      return;
    }
    if (ed.id !== undefined) {
      commit(
        marks().map((m) => (m.id === ed.id && m.kind === "text" ? { ...m, text: trimmed, color: ed.color, size: ed.size } : m)),
        comments(),
      );
    } else {
      const id = nextId();
      commit([...marks(), { id, kind: "text", text: trimmed, at: ed.at, size: ed.size, color: ed.color, width: 2 }], comments());
      setSelectedId(id);
    }
  }

  function onPointerDown(e: PointerEvent) {
    if (!ready() || busy() || e.button !== 0 || activePointer !== null) return;
    if (editingText()) finishTextEditor();
    const pt = toCanvasPoint(e);
    const u = unit();
    const t = tool();

    // Clicking an existing comment pin selects/opens it in Comment or Select mode
    if (t === "comment" || t === "select") {
      const pin = hitCommentPin(pt);
      if (pin) {
        setEditingCommentId(pin.id);
        setSelectedId(null);
        queueMicrotask(() => commentInput?.focus());
        return;
      }
    }

    if (t === "text") {
      const hitText = [...marks()].reverse().find((m) => m.kind === "text" && hitTestMark(m, pt, 10 * u));
      if (hitText && hitText.kind === "text") {
        setEditingText({ id: hitText.id, at: hitText.at, value: hitText.text, size: hitText.size, color: hitText.color });
      } else {
        setEditingText({ at: pt, value: "", size: TEXT_SIZES[sizeIdx()] * u, color: color() });
      }
      queueMicrotask(() => textInput?.focus());
      return;
    }

    activePointer = e.pointerId;
    canvas.setPointerCapture(e.pointerId);

    if (t === "comment") {
      setSelectedId(null);
      draftRegion = { from: pt, to: pt };
      paint();
      return;
    }

    if (t === "select") {
      const curSel = selectedId() !== null ? marks().find((m) => m.id === selectedId()) : undefined;
      if (curSel) {
        const hitHandle = handleRects(curSel).find((h) => Math.hypot(pt.x - h.x, pt.y - h.y) <= 9 * u);
        if (hitHandle) {
          dragState = { kind: "resize", markId: curSel.id, corner: hitHandle.corner, orig: curSel };
          return;
        }
      }
      const hit = [...marks()].reverse().find((m) => hitTestMark(m, pt, 10 * u));
      if (hit) {
        if (e.altKey) {
          const dup: Mark = { ...structuredClone(hit), id: nextId() };
          commit([...marks(), dup], comments());
          setSelectedId(dup.id);
          dragState = { kind: "move", markId: dup.id, start: pt, orig: dup, duplicated: true };
        } else {
          setSelectedId(hit.id);
          dragState = { kind: "move", markId: hit.id, start: pt, orig: hit, duplicated: false };
        }
      } else {
        setSelectedId(null);
      }
      paint();
      return;
    }

    if (t === "eraser") {
      const r = ERASER_RADII[eraserIdx()] * u;
      const res = eraseAtPoint(marks(), pt, r, nextId);
      dragState = { kind: "erase", changed: res.changed, working: res.marks };
      paint();
      return;
    }

    setSelectedId(null);
    const id = nextId();
    if (t === "pen" || t === "highlight") {
      const w = (t === "highlight" ? HIGHLIGHT_WIDTHS[sizeIdx()] : PEN_WIDTHS[sizeIdx()]) * u;
      draftMark = { id, kind: t, color: color(), width: w, points: [pt] };
    } else if (t === "arrow" || t === "line") {
      draftMark = { id, kind: t, color: color(), width: PEN_WIDTHS[sizeIdx()] * u, from: pt, to: pt };
    } else if (t === "rect" || t === "ellipse" || t === "cover") {
      draftMark = {
        id,
        kind: t,
        color: t === "cover" ? "#141414" : color(),
        width: PEN_WIDTHS[sizeIdx()] * u,
        box: { x: pt.x, y: pt.y, width: 0, height: 0 },
      };
    }
    paint();
  }

  function onPointerMove(e: PointerEvent) {
    if (activePointer !== e.pointerId) return;
    const pt = toCanvasPoint(e);
    const u = unit();
    if (draftRegion) {
      draftRegion = { ...draftRegion, to: pt };
      paint();
      return;
    }
    if (dragState) {
      const ds = dragState;
      if (ds.kind === "move") {
        const dx = pt.x - ds.start.x;
        const dy = pt.y - ds.start.y;
        const moved = translateMark(ds.orig, dx, dy);
        const list = marks().map((m) => (m.id === ds.markId ? moved : m));
        history()[histIdx()] = { marks: list, comments: comments() };
        paint();
      } else if (ds.kind === "resize") {
        const resized = resizeMarkByCorner(ds.orig, ds.corner, pt);
        const list = marks().map((m) => (m.id === ds.markId ? resized : m));
        history()[histIdx()] = { marks: list, comments: comments() };
        paint();
      } else if (ds.kind === "erase") {
        const r = ERASER_RADII[eraserIdx()] * u;
        const res = eraseAtPoint(ds.working, pt, r, nextId);
        if (res.changed) dragState = { kind: "erase", changed: true, working: res.marks };
        paint();
      }
      return;
    }
    if (!draftMark) return;
    if (draftMark.kind === "pen" || draftMark.kind === "highlight") {
      const prev = draftMark.points[draftMark.points.length - 1];
      if (!prev || Math.hypot(pt.x - prev.x, pt.y - prev.y) >= 1.5 * u) {
        draftMark = { ...draftMark, points: [...draftMark.points, pt] };
      }
    } else if (draftMark.kind === "arrow" || draftMark.kind === "line") {
      draftMark = { ...draftMark, to: pt };
    } else if (draftMark.kind === "rect" || draftMark.kind === "ellipse" || draftMark.kind === "cover") {
      const anchor = { x: draftMark.box.x, y: draftMark.box.y };
      // Preserve initial drag origin on first move
      const origin = (draftMark as Mark & { _origin?: Point })._origin ?? anchor;
      const box = boxFromPoints(origin, pt, e.shiftKey);
      draftMark = Object.assign({ ...draftMark, box }, { _origin: origin });
    }
    paint();
  }

  function onPointerUp(e: PointerEvent) {
    if (activePointer !== e.pointerId) return;
    activePointer = null;
    try {
      canvas.releasePointerCapture(e.pointerId);
    } catch {}

    if (draftRegion) {
      const box = boxFromPoints(draftRegion.from, draftRegion.to);
      draftRegion = null;
      const id = nextId();
      const next: RegionComment = {
        id,
        box: box.width < 6 && box.height < 6 ? { x: box.x, y: box.y, width: 0, height: 0 } : box,
        note: "",
      };
      commit(marks(), [...comments(), next]);
      setEditingCommentId(id);
      queueMicrotask(() => commentInput?.focus());
      return;
    }

    if (dragState) {
      const stDrag = dragState;
      dragState = null;
      if (stDrag.kind === "erase") {
        if (stDrag.changed) commit(stDrag.working, comments());
      } else {
        commit([...marks()], comments());
      }
      return;
    }

    if (draftMark) {
      const finished = draftMark;
      draftMark = null;
      const valid =
        finished.kind === "pen" || finished.kind === "highlight"
          ? finished.points.length >= 2
          : finished.kind === "arrow" || finished.kind === "line"
            ? Math.hypot(finished.to.x - finished.from.x, finished.to.y - finished.from.y) >= 4
            : finished.kind === "rect" || finished.kind === "ellipse" || finished.kind === "cover"
              ? finished.box.width >= 4 || finished.box.height >= 4
              : true;
      if (valid) {
        const clean = { ...finished };
        delete (clean as Record<string, unknown>)._origin;
        commit([...marks(), clean], comments());
      } else {
        paint();
      }
    }
  }

  function recolorSelected(nextColor: string) {
    setColor(nextColor);
    const id = selectedId();
    if (id !== null) {
      commit(
        marks().map((m) => (m.id === id ? { ...m, color: nextColor } : m)),
        comments(),
      );
    }
  }

  function deleteSelected() {
    const id = selectedId();
    if (id === null) return;
    setSelectedId(null);
    commit(
      marks().filter((m) => m.id !== id),
      comments(),
    );
  }

  function clearAll() {
    setSelectedId(null);
    setEditingCommentId(null);
    setEditingText(null);
    commit([], []);
  }

  function updateCommentNote(id: number, note: string) {
    const next = comments().map((c) => (c.id === id ? { ...c, note } : c));
    history()[histIdx()] = { marks: marks(), comments: next };
    if (p.storageKey) writeSavedDrawing(p.storageKey, history()[histIdx()]);
    setHistory([...history()]);
  }

  function removeComment(id: number) {
    if (editingCommentId() === id) setEditingCommentId(null);
    commit(
      marks(),
      comments().filter((c) => c.id !== id),
    );
  }

  async function submit() {
    if (!ready() || busy()) return;
    if (editingText()) finishTextEditor();
    setBusy(true);
    try {
      await loadHandFont();
      paint(true);
      const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
      if (!blob) throw new Error("Could not export annotated image");
      await p.onSubmit({
        blob,
        comments: comments(),
        generalNote: generalNote().trim(),
        includeMetadata: includeMeta(),
      });
      if (p.storageKey) clearSavedDrawing(p.storageKey);
      p.onClose();
    } catch (e) {
      toast((e as Error).message, "error");
      paint(false);
    } finally {
      setBusy(false);
    }
  }

  onMount(() => {
    dialog.showModal();
    void loadHandFont().then(() => paint());
    image.onload = () => {
      const scale = Math.min(1, 2200 / Math.max(image.naturalWidth || 1, image.naturalHeight || 1));
      canvas.width = Math.max(1, Math.round((image.naturalWidth || 800) * scale));
      canvas.height = Math.max(1, Math.round((image.naturalHeight || 600) * scale));
      setReady(true);
      paint();
    };
    image.onerror = () => {
      toast("Could not load image for annotation", "error");
      p.onClose();
    };
    image.src = p.imageUrl;
  });

  onCleanup(() => {
    image.onload = image.onerror = null;
    if (dialog.open) dialog.close();
  });

  const hasContent = () => marks().length > 0 || comments().length > 0 || !!generalNote().trim();

  return (
    <Portal>
      <dialog
        ref={dialog}
        class="annot-dialog"
        aria-label={p.title}
        aria-modal="true"
        data-escape="self"
        onCancel={(e) => {
          e.preventDefault();
          if (!busy()) p.onClose();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            if (editingText()) {
              e.preventDefault();
              finishTextEditor();
              return;
            }
            if (selectedId() !== null) {
              e.preventDefault();
              setSelectedId(null);
              return;
            }
            return;
          }
          if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.isComposing) return;
          if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "z") {
            e.preventDefault();
            step(e.shiftKey ? 1 : -1);
            return;
          }
          if ((e.key === "Delete" || e.key === "Backspace") && selectedId() !== null) {
            e.preventDefault();
            deleteSelected();
            return;
          }
          if (e.ctrlKey || e.metaKey || e.altKey) return;
          const match = TOOL_LIST.find((item) => item.key.toLowerCase() === e.key.toLowerCase());
          if (match) {
            e.preventDefault();
            setTool(match.id);
          }
        }}
      >
        <div class="annot-header">
          <strong>{p.title}</strong>
          <div class="annot-toolbar" role="toolbar" aria-label="Annotation tools">
            <For each={TOOL_LIST}>
              {(item) => (
                <button
                  type="button"
                  classList={{ "annot-tool": true, on: tool() === item.id }}
                  aria-pressed={tool() === item.id}
                  title={`${item.label} (${item.key})`}
                  onClick={() => setTool(item.id)}
                >
                  <Icon name={item.icon} size={15} />
                </button>
              )}
            </For>
            <span class="annot-sep" />
            <div class="annot-colors" role="group" aria-label="Color">
              <For each={PALETTE}>
                {(swatch) => (
                  <button
                    type="button"
                    classList={{ "annot-swatch": true, on: color() === swatch }}
                    style={{ background: swatch }}
                    title={swatch}
                    aria-label={`Color ${swatch}`}
                    onClick={() => recolorSelected(swatch)}
                  />
                )}
              </For>
              <input
                type="color"
                class="annot-color-picker"
                aria-label="Custom color"
                title="Any color"
                value={color()}
                onInput={(e) => recolorSelected(e.currentTarget.value)}
              />
            </div>
            <span class="annot-sep" />
            <Show
              when={tool() === "eraser"}
              fallback={
                <div class="annot-sizes" role="group" aria-label="Stroke size">
                  <For each={[0, 1, 2]}>
                    {(idx) => (
                      <button
                        type="button"
                        classList={{ "annot-size": true, on: sizeIdx() === idx }}
                        title={["Small", "Medium", "Large"][idx]}
                        onClick={() => setSizeIdx(idx)}
                      >
                        <i style={{ width: `${5 + idx * 3}px`, height: `${5 + idx * 3}px` }} />
                      </button>
                    )}
                  </For>
                </div>
              }
            >
              <div class="annot-sizes" role="group" aria-label="Eraser size">
                <For each={[0, 1, 2, 3, 4]}>
                  {(idx) => (
                    <button
                      type="button"
                      classList={{ "annot-size": true, on: eraserIdx() === idx }}
                      title={`Eraser size ${idx + 1}`}
                      onClick={() => setEraserIdx(idx)}
                    >
                      <i style={{ width: `${4 + idx * 2}px`, height: `${4 + idx * 2}px` }} />
                    </button>
                  )}
                </For>
              </div>
            </Show>
            <span class="annot-sep" />
            <button type="button" class="annot-tool" disabled={histIdx() === 0} title="Undo (Ctrl+Z)" onClick={() => step(-1)}>
              <Icon name="undo" size={14} />
            </button>
            <button type="button" class="annot-tool" disabled={histIdx() + 1 >= history().length} title="Redo (Ctrl+Shift+Z)" onClick={() => step(1)}>
              <Icon name="forward" size={14} />
            </button>
            <Show when={selectedId() !== null}>
              <button type="button" class="annot-tool" title="Delete selected" onClick={deleteSelected}>
                <Icon name="trash" size={14} />
              </button>
            </Show>
            <button type="button" class="annot-tool" disabled={!marks().length && !comments().length} title="Clear drawing" onClick={clearAll}>
              Clear
            </button>
          </div>
          <span class="grow" />
          <button type="button" class="btn small" disabled={busy()} onClick={p.onClose}>
            Done
          </button>
          <button type="button" class="btn small primary" disabled={!ready() || busy() || !hasContent()} onClick={() => void submit()}>
            {busy() ? "Adding…" : (p.submitLabel ?? "Add to chat")}
          </button>
        </div>

        <div class="annot-body">
          <div class="annot-stage">
            <div class="annot-canvas-wrap">
              <canvas
                ref={canvas}
                class={`annot-canvas tool-${tool()}`}
                onPointerDown={onPointerDown}
                onPointerMove={onPointerMove}
                onPointerUp={onPointerUp}
                onPointerCancel={() => {
                  activePointer = null;
                  draftMark = null;
                  draftRegion = null;
                  dragState = null;
                  paint();
                }}
              />
              <Show when={editingText()}>
                {(ed) => {
                  const pos = () => {
                    const r = canvas?.getBoundingClientRect();
                    if (!r || !canvas.width) return { left: "20px", top: "20px" };
                    return {
                      left: `${(ed().at.x / canvas.width) * r.width}px`,
                      top: `${(ed().at.y / canvas.height) * r.height}px`,
                    };
                  };
                  return (
                    <textarea
                      ref={textInput}
                      class="annot-inline-text"
                      style={{ ...pos(), color: ed().color }}
                      placeholder="Type label…"
                      rows={1}
                      value={ed().value}
                      onInput={(e) => setEditingText({ ...ed(), value: e.currentTarget.value })}
                      onBlur={finishTextEditor}
                      onKeyDown={(e) => {
                        e.stopPropagation();
                        if (e.key === "Enter" && !e.shiftKey) {
                          e.preventDefault();
                          finishTextEditor();
                        }
                      }}
                    />
                  );
                }}
              </Show>
            </div>
          </div>

          <aside class="annot-sidebar">
            <div class="annot-side-head">
              <span>Comments ({comments().length})</span>
              <span class="muted small">Click or drag on the image with C</span>
            </div>
            <div class="annot-comments">
              <For each={comments()} fallback={<p class="muted small">Draw a box with Comment (C) to point at something specific, or add a general note below.</p>}>
                {(c, idx) => (
                  <div classList={{ "annot-comment-card": true, on: editingCommentId() === c.id }} onClick={() => setEditingCommentId(c.id)}>
                    <div class="annot-comment-head">
                      <span class="annot-pin-num">#{idx() + 1}</span>
                      <Show when={c.selector}>
                        <code class="annot-sel" title={c.selector}>{c.selector}</code>
                      </Show>
                      <span class="grow" />
                      <button
                        type="button"
                        class="icon-btn small"
                        aria-label={`Remove comment #${idx() + 1}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          removeComment(c.id);
                        }}
                      >
                        <Icon name="x" size={12} />
                      </button>
                    </div>
                    <textarea
                      ref={(el) => {
                        if (editingCommentId() === c.id) commentInput = el;
                      }}
                      rows={2}
                      aria-label={`Note ${idx() + 1}`}
                      placeholder={`Say what you want for #${idx() + 1}…`}
                      value={c.note}
                      onInput={(e) => updateCommentNote(c.id, e.currentTarget.value)}
                      onKeyDown={(e) => {
                        e.stopPropagation();
                        if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                          e.preventDefault();
                          void submit();
                        }
                      }}
                    />
                  </div>
                )}
              </For>
            </div>
            <div class="annot-general">
              <label class="small muted" for="annot-general-note">Overall note (optional)</label>
              <textarea
                id="annot-general-note"
                rows={2}
                placeholder="Add an overall note for the agent…"
                value={generalNote()}
                onInput={(e) => setGeneralNote(e.currentTarget.value)}
                onKeyDown={(e) => {
                  e.stopPropagation();
                  if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                    e.preventDefault();
                    void submit();
                  }
                }}
              />
              <Show when={p.showMetadataToggle}>
                <label class="annot-meta-check">
                  <input type="checkbox" checked={includeMeta()} onChange={(e) => setIncludeMeta(e.currentTarget.checked)} />
                  <span>Include page URL, selectors, HTML & CSS</span>
                </label>
              </Show>
            </div>
          </aside>
        </div>
      </dialog>
    </Portal>
  );
}
