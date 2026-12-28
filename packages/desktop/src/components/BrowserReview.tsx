import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { Portal } from "solid-js/web";
import { browser, currentTarget, describe, pageAddress, review, setReview } from "../browser.ts";
import { st } from "../state.ts";

type Selection = NonNullable<ReturnType<typeof review>>;
type Point = [number, number];
type Stroke = { mask: boolean; points: Point[] };

export function BrowserReview(p: { selection: Selection; attach: (file: File, text: string) => Promise<boolean> }) {
  const item = p.selection;
  const [metadata, setMetadata] = createSignal(!item.desktop);
  const [mask, setMask] = createSignal(false);
  const [ready, setReady] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [count, setCount] = createSignal(0);
  const strokes: Stroke[] = [];
  const notes: string[] = [];
  const image = new Image();
  const url = URL.createObjectURL(item.screenshot);
  const page = pageAddress(item.picks[0]?.url ?? browser.url);
  let canvas!: HTMLCanvasElement;
  let dialog!: HTMLDialogElement;
  let general!: HTMLTextAreaElement;
  let pointer: number | undefined;
  const close = () => {
    if (!saving()) setReview(undefined);
  };

  function render() {
    const ctx = canvas.getContext("2d")!;
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    const unit = Math.max(1, canvas.width / 800);
    ctx.lineJoin = ctx.lineCap = "round";
    for (const stroke of strokes) {
      const [x, y] = stroke.points[0];
      if (stroke.mask) {
        const [u, v] = stroke.points.at(-1)!;
        ctx.fillStyle = "#141414";
        ctx.fillRect(Math.floor(Math.min(x, u)), Math.floor(Math.min(y, v)), Math.ceil(Math.abs(x - u)) + 1, Math.ceil(Math.abs(y - v)) + 1);
      } else {
        ctx.beginPath();
        ctx.strokeStyle = "#ef244c";
        ctx.lineWidth = 3 * unit;
        ctx.moveTo(x, y);
        for (const [u, v] of stroke.points) ctx.lineTo(u, v);
        ctx.stroke();
      }
    }
    item.picks.forEach((pick, index) => {
      const sx = canvas.width / pick.size[0],
        sy = canvas.height / pick.size[1];
      const [x, y, w, h] = pick.rect;
      ctx.lineWidth = 2 * unit;
      ctx.strokeStyle = ctx.fillStyle = "#c02648";
      ctx.strokeRect(x * sx, y * sy, w * sx, h * sy);
      const r = 13 * unit;
      const cx = Math.max(r, Math.min(canvas.width - r, x * sx)),
        cy = Math.max(r, Math.min(canvas.height - r, y * sy));
      ctx.beginPath();
      ctx.arc(cx, cy, r, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = "white";
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.font = "bold " + 14 * unit + "px sans-serif";
      ctx.fillText(String(index + 1), cx, cy);
    });
  }
  onMount(() => {
    dialog.showModal();
    image.onload = () => {
      const scale = Math.min(1, 2000 / Math.max(image.width, image.height));
      canvas.width = Math.max(1, Math.round(image.width * scale));
      canvas.height = Math.max(1, Math.round(image.height * scale));
      render();
      setReady(true);
    };
    image.onerror = () => setError("Could not decode the screenshot. Discard and try again.");
    image.src = url;
  });
  onCleanup(() => {
    image.onload = image.onerror = null;
    URL.revokeObjectURL(url);
    dialog.close();
  });
  function point(e: PointerEvent): Point {
    const r = canvas.getBoundingClientRect();
    return [((e.clientX - r.left) * canvas.width) / r.width, ((e.clientY - r.top) * canvas.height) / r.height];
  }
  function undo() {
    if (pointer !== undefined) return;
    strokes.pop();
    setCount(strokes.length);
    render();
  }
  async function add() {
    if (!ready() || saving() || pointer !== undefined || !currentTarget(item.target)) return;
    setSaving(true);
    try {
      const text = [
        item.desktop ? "" : metadata() ? "Page feedback on " + page : "Page feedback",
        general.value.trim(),
        ...item.picks.map((pick, i) => "#" + (i + 1) + " " + (notes[i] || "").trim() + (metadata() ? "\n" + describe(pick).chat : "")),
      ].join("\n\n").trim();
      const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
      if (!blob) throw Error("Could not prepare the screenshot");
      if (review() !== item || !currentTarget(item.target)) return;
      if (await p.attach(new File([blob], item.desktop ? "screenshot.png" : "page-feedback.png", { type: blob.type }), text)) setReview(undefined);
      else throw Error("Could not attach the screenshot. Check the image limit and try again.");
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }
  const [error, setError] = createSignal("");
  return (
    <Portal>
      <dialog
        ref={dialog}
        class="browser-review"
        aria-label={item.desktop ? "Review screenshot" : "Review page feedback"}
        aria-modal="true"
        data-escape="self"
        onCancel={(e) => {
          e.preventDefault();
          close();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") e.stopPropagation();
          if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key.toLowerCase() === "z" && !(e.target instanceof HTMLTextAreaElement)) {
            e.preventDefault();
            if (ready() && !saving()) undo();
          }
        }}
      >
        <div class="feedback-header">
          <strong>{item.desktop ? "Screenshot" : "Page feedback"}</strong>
          <span class="muted">{st.sessions[item.target.sid]?.title}</span>
          <span class="grow" />
          <button class="btn small" aria-pressed={!mask()} onClick={() => setMask(false)}>
            Pen
          </button>
          <button class="btn small" aria-pressed={mask()} onClick={() => setMask(true)}>
            Black out
          </button>
          <button class="btn small" disabled={!count() || saving()} onClick={undo}>
            Undo
          </button>
        </div>
        <div class="feedback-layout">
          <div class="feedback-image">
            <canvas
              ref={canvas}
              aria-label="Draw on screenshot"
              onPointerDown={(e) => {
                if (!ready() || saving() || e.button !== 0 || pointer !== undefined) return;
                e.preventDefault();
                pointer = e.pointerId;
                canvas.setPointerCapture(pointer);
                strokes.push({ mask: mask(), points: [point(e)] });
                setCount(strokes.length);
                render();
              }}
              onPointerMove={(e) => {
                if (pointer !== e.pointerId) return;
                const stroke = strokes.at(-1)!;
                if (stroke.mask) stroke.points[1] = point(e);
                else stroke.points.push(point(e));
                render();
              }}
              onLostPointerCapture={(e) => {
                if (pointer === e.pointerId) pointer = undefined;
              }}
              onPointerUp={(e) => {
                if (pointer !== e.pointerId) return;
                const stroke = strokes.at(-1)!;
                if (stroke.mask) stroke.points[1] = point(e);
                else stroke.points.push(point(e));
                pointer = undefined;
                render();
              }}
            />
          </div>
          <div class="feedback-notes">
            <Show when={!item.desktop}>
            <label>
              <input type="checkbox" checked={metadata()} disabled={saving()} onChange={(e) => setMetadata(e.currentTarget.checked)} /> Include page
              details
            </label></Show>
            <small style={{ display: "block", "margin-top": "6px" }}>
              {metadata()
                ? "Check the URL, HTML and CSS for private details. Black out only changes the image."
                : "Only the marked screenshot and your notes will be added."}
            </small>
            <textarea ref={general} rows={3} aria-label="Overall feedback" placeholder="What should change?" disabled={saving()} />
            <For each={item.picks}>
              {(pick, i) => (
                <div class="feedback-note">
                  <strong>
                    #{i() + 1} {metadata() ? pick.selector : "Note"}
                  </strong>
                  <textarea
                    rows={2}
                    placeholder="Describe this change"
                    aria-label={"Note " + (i() + 1)}
                    disabled={saving()}
                    onInput={(e) => (notes[i()] = e.currentTarget.value)}
                  />
                  <Show when={metadata()}>
                    <details>
                      <summary>HTML and CSS</summary>
                      <pre>{describe(pick).chat}</pre>
                    </details>
                  </Show>
                </div>
              )}
            </For>
          </div>
        </div>
        <div class="feedback-header">
          <Show when={error()}>
            <span role="alert">{error()}</span>
          </Show>
          <span class="grow" />
          <button class="btn" disabled={saving()} onClick={close}>
            Discard
          </button>
          <button class="btn primary" disabled={!ready() || saving()} onClick={() => void add()}>
            Add to draft
          </button>
        </div>
      </dialog>
    </Portal>
  );
}
