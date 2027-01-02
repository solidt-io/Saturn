import {lazy} from "solid-js";
const AnnotateImage=lazy(()=>import("./AnnotateImage.tsx"));
import { For, Show, createResource, createSignal, onCleanup, onMount } from "solid-js";
import type { ImageUpload } from "@saturn/protocol";
import { call, callOn, focusedId, st, toast } from "../state.ts";
import { setHandoff } from "../snapshots.ts";
import { AnnotationSurface } from "./AnnotationSurface.tsx";
import type { AnnotationTool } from "../t3/annotationMarks.ts";

export const IMAGE_ACCEPT = "image/png,image/jpeg,image/gif,image/webp";
export const IMAGE_TYPES = IMAGE_ACCEPT.split(",");
const MAX_BYTES = 5 * 1024 * 1024;
/** Agents scale larger images down anyway; sending them smaller saves the upload and the 5 MB limit. */
const MAX_SIDE = 2000;
const MAX_IMAGES = 10;

export interface Pending {
  upload: ImageUpload;
  url: string;
  name: string;
}

export function base64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, ""));
    r.onerror = () => reject(r.error ?? new Error("could not read the image"));
    r.readAsDataURL(blob);
  });
}

function encode(canvas: HTMLCanvasElement, type: string, quality?: number): Promise<Blob> {
  return new Promise((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("could not encode the image"))), type, quality));
}

/** Large stills are scaled to MAX_SIDE; a GIF is sent as is, since redrawing it would drop the animation. */
async function shrink(file: File): Promise<Blob> {
  if (file.type === "image/gif") return file;
  const bmp = await createImageBitmap(file);
  const scale = Math.min(1, MAX_SIDE / Math.max(bmp.width, bmp.height));
  if (scale === 1 && file.size <= MAX_BYTES) {
    bmp.close();
    return file;
  }
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(bmp.width * scale);
  canvas.height = Math.round(bmp.height * scale);
  canvas.getContext("2d")!.drawImage(bmp, 0, 0, canvas.width, canvas.height);
  bmp.close();
  const same = await encode(canvas, file.type);
  return same.size <= MAX_BYTES ? same : encode(canvas, "image/jpeg", 0.85);
}

export function imageFiles(list: FileList | null | undefined): File[] {
  return [...(list ?? [])].filter((f) => f.type.startsWith("image/"));
}

/** Images picked, pasted or dropped, waiting to go out with the next message. */
export function usePending(editDraft?: (edit: (text: string) => string) => void) {
  const reference = (name: string) => "🖼 " + name;
  const reservations = new Set<string>();
  const pendingPaste = new WeakSet<File>();
  function removeReference(name: string) {
    reservations.delete(name);
    editDraft?.(text => {
      const label = reference(name);
      const at = text.indexOf(label);
      if (at < 0) return text;
      return text.slice(0, at) + text.slice(at + label.length).replace(/^ /, "");
    });
  }
  const [list, setList] = createSignal<Pending[]>([]);
  const drop = (items: Pending[]) => items.forEach((p) => URL.revokeObjectURL(p.url));
  onCleanup(() => drop(list()));
  return {
    list,
    // Insert before decoding so typing or moving the caret during a large paste
    // cannot move the reference. Reserve names across concurrent pastes.
    paste(files: FileList, attach: (files: File[]) => void, insert: (text: string) => void) {
      const labels: string[] = [];
      const batch = Array.from(files, f => {
        if (!IMAGE_TYPES.includes(f.type)) return f;
        const base = (f.name || "image.png").replace(/[\\/\r\n]/g, "_");
        let name = base;
        for (let n = 2; reservations.has(name) || list().some(img => img.name === name); n++) {
          name = base.replace(/(\.[^.]+)?$/, " (" + n + ")$1");
        }
        reservations.add(name);
        labels.push(reference(name));
        const file = name === f.name ? f : new File([f], name, {type:f.type});
        pendingPaste.add(file);
        return file;
      });
      if (labels.length) insert(labels.join(" ") + " ");
      attach(batch);
    },
    restore(items: Pick<Pending,"name"|"upload">[]) {
      const restored = items.map(({name,upload}) => {
        const bytes = Uint8Array.from(atob(upload.data), c => c.charCodeAt(0));
        return {name, upload, url:URL.createObjectURL(new Blob([bytes],{type:upload.mediaType}))};
      });
      setList(current => [...restored,...current]);
    },
    uploads: () => list().map((p) => p.upload),
    async add(files: File[], valid = () => true): Promise<boolean> {
      let added = 0;
      try {
        for (const f of files) {
          if (list().length >= MAX_IMAGES) {
            toast(`At most ${MAX_IMAGES} images per message`, "error");
            return false;
          }
          if (!IMAGE_TYPES.includes(f.type)) {
            toast(`${f.name || "That file"} is not a PNG, JPEG, GIF or WebP image`, "error");
            continue;
          }
          try {
            const blob = await shrink(f);
            if (blob.size > MAX_BYTES) throw new Error(`${f.name || "the image"} is over 5 MB`);
            const upload = { mediaType: blob.type || f.type, data: await base64(blob) };
            if (!valid() || list().length >= MAX_IMAGES) return false;
            added++;
            setList([...list(), { upload, url: URL.createObjectURL(blob), name: f.name || "pasted image" }]);
          } catch (e) {
            toast((e as Error).message, "error");
          }
        }
      } finally {
        if (valid()) for (const file of files) {
          if (pendingPaste.delete(file) && !list().some(img => img.name === file.name)) removeReference(file.name);
        }
      }
      return added === files.length;
    },
    async replace(original:Pending,blob:Blob) {
      if(blob.size>MAX_BYTES)throw Error("The annotated PNG exceeds 5 MB. Your original is unchanged.");
      const upload={mediaType:blob.type,data:await base64(blob)};
      if(!list().includes(original))throw Error("The attachment is no longer available.");
      const updated={upload,url:URL.createObjectURL(blob),name:original.name.replace(/\.[^.]+$/,"")+".png"};
      setList(items=>items.map(item=>item===original?updated:item));
      drop([original]);
    },
    remove(i: number): void {
      const cur = list();
      removeReference(cur[i].name);
      drop([cur[i]]);
      setList(cur.filter((_, j) => j !== i));
    },
    clear(): void {
      reservations.clear();
      drop(list());
      setList([]);
    },
  };
}

export function pasteAtCaret(ta: HTMLTextAreaElement, value: string) {
  ta.setRangeText(value, ta.selectionStart, ta.selectionEnd, "end");
  ta.dispatchEvent(new Event("input", { bubbles: true }));
}

export type PendingImages = ReturnType<typeof usePending>;

export function PendingStrip(p: { images: PendingImages }) {
  const [editing,edit]=createSignal<Pending>();

  return (
    <Show when={p.images.list().length}>
      <Show when={editing()} keyed>{img=><AnnotateImage name={img.name} url={img.url} save={blob=>p.images.replace(img,blob)} close={()=>edit(undefined)}/>}</Show>
      <div class="img-strip">
        <For each={p.images.list()}>
          {(img, i) => (
            <div class="img-thumb">
              <button type="button" class="img-preview" aria-label={"Preview "+img.name} onClick={()=>zoom(img.url)}><img src={img.url} alt={img.name} /></button>
              <Show when={img.upload.mediaType!=="image/gif"}>
                <button class="img-annotate" type="button" aria-label={"Annotate "+img.name} title="Annotate image" onClick={()=>edit(img)}>✎</button>
              </Show>
              <button class="img-remove" onClick={() => p.images.remove(i())} aria-label={`Remove ${img.name}`} title="Remove">
                ×
              </button>
            </div>
          )}
        </For>
      </div>
    </Show>
  );
}

/** Blob URLs for images on a machine; they live as long as the window, since chats show them again and again. */
const urls = new Map<string, Promise<string>>();
/** A message being written is drawn again for every word, so an image that failed waits before it is asked for again. */
const RETRY_MS = 5000;

function imageUrl(key: string, load: () => Promise<ImageUpload>): Promise<string> {
  let u = urls.get(key);
  if (!u) {
    u = load().then((img) => {
      const bytes = Uint8Array.from(atob(img.data), (c) => c.charCodeAt(0));
      return URL.createObjectURL(new Blob([bytes], { type: img.mediaType }));
    });
    u.catch(() => setTimeout(() => urls.delete(key), RETRY_MS));
    urls.set(key, u);
  }
  return u;
}

/** The message a file is shown in. An agent may write a new picture over the old one, so each message keeps its own. */
export interface FileSource {
  session: string;
  item: string;
}

export function FileImage(p: { from: FileSource; path: string; alt: string }) {
  const [url] = createResource(() =>
    imageUrl(`file:${p.from.session}:${p.from.item}:${p.path}`, () => call("images.file", { id: p.from.session, path: p.path })).catch(() => null),
  );
  return (
    <Show
      when={url()}
      fallback={
        <span class="md-noimg" title={p.path}>
          {url.loading ? "Loading image…" : `Image not found: ${p.alt || p.path}`}
        </span>
      }
    >
      <button class="md-img" onClick={() => zoom(url()!)} aria-label={`Open image ${p.alt}`.trim()} title={p.alt || p.path}>
        <img src={url()!} alt={p.alt} />
      </button>
    </Show>
  );
}

const [zoomed, setZoomed] = createSignal<string | null>(null);
export const zoom = (url: string): void => void setZoomed(url);

function StoredImage(p: { id: string; machine: string | null }) {
  let box!: HTMLDivElement;
  const [near, setNear] = createSignal(false);
  const [url] = createResource(
    () => near() && p.id,
    (id) => imageUrl(`${p.machine ?? ""}:${id}`, () => callOn(p.machine, "images.get", { id })).catch(() => null),
  );
  // An agent that works on a screen leaves hundreds of images in one chat.
  onMount(() => {
    const root = box.closest(".chat-list");
    const seen = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && (setNear(true), seen.disconnect()), { root, rootMargin: "400px" });
    seen.observe(box);
    onCleanup(() => seen.disconnect());
  });
  return (
    <Show
      when={url()}
      fallback={
        <div class="img-thumb img-missing" ref={box}>
          {url.state === "ready" ? "image gone" : ""}
        </div>
      }
    >
      <button class="img-thumb" onClick={() => setZoomed(url()!)} aria-label="Open image" title="Open image">
        <img src={url()!} alt="" />
      </button>
    </Show>
  );
}

/** `machine` is the one that stored the images, as for the session they were sent in. */
export function MessageImages(p: { ids: string[]; machine: string | null }) {
  return (
    <div class="img-strip">
      <For each={p.ids}>{(id) => <StoredImage id={id} machine={p.machine} />}</For>
    </div>
  );
}

export function Lightbox() {
  const [annotTool, setAnnotTool] = createSignal<AnnotationTool | null>(null);
  const close = (e: KeyboardEvent) => {
    if (!zoomed()) return;
    if (e.key === "Escape" && !annotTool()) {
      e.preventDefault();
      e.stopImmediatePropagation();
      setZoomed(null);
      return;
    }
    if ((e.metaKey || e.ctrlKey) && e.altKey && !e.shiftKey) {
      const k = e.key.toLowerCase();
      if (k === "c") {
        e.preventDefault();
        setAnnotTool("comment");
      } else if (k === "p") {
        e.preventDefault();
        setAnnotTool("pen");
      }
    }
  };
  window.addEventListener("keydown", close, true);
  onCleanup(() => window.removeEventListener("keydown", close, true));
  return (
    <Show when={zoomed()}>
      {(src) => (
        <>
          <div class="overlay lightbox" role="dialog" aria-modal="true" aria-label="Image" onClick={() => !annotTool() && setZoomed(null)}>
            <div class="lightbox-bar" onClick={(e) => e.stopPropagation()}>
              <button
                type="button"
                class="btn small primary"
                title="Draw a box and comment straight into your message (Ctrl+Alt+C)"
                onClick={() => setAnnotTool("comment")}
              >
                Point &amp; comment
              </button>
              <button type="button" class="btn small" title="Draw on image (Ctrl+Alt+P)" onClick={() => setAnnotTool("pen")}>
                Draw
              </button>
              <button type="button" class="btn small" onClick={() => setZoomed(null)}>
                Close
              </button>
            </div>
            <img src={src()} alt="" onClick={(e) => e.stopPropagation()} />
          </div>
          <Show when={annotTool()}>
            {(tool) => (
              <AnnotationSurface
                imageUrl={src()}
                title="Point at what you mean"
                storageKey={`lightbox:${src()}`}
                initialTool={tool()}
                submitLabel="Add to chat"
                onClose={() => setAnnotTool(null)}
                onSubmit={async ({ blob, comments, generalNote }) => {
                  const sid = focusedId();
                  if (!sid || !st.sessions[sid]) {
                    toast("Open a chat first", "error");
                    return;
                  }
                  const lines: string[] = [];
                  if (generalNote) lines.push(generalNote);
                  comments.forEach((c, idx) => {
                    lines.push(`#${idx + 1} ${(c.note || "(marked region)").trim()}`);
                  });
                  setHandoff({
                    sid,
                    files: [new File([blob], "annotated-image.png", { type: "image/png" })],
                    text: lines.join("\n\n").trim(),
                  });
                  setAnnotTool(null);
                  setZoomed(null);
                  toast("Added annotated image to chat draft");
                }}
              />
            )}
          </Show>
        </>
      )}
    </Show>
  );
}
