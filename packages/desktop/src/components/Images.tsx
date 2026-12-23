import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import type { ImageUpload } from "@saturn/protocol";
import { callOn, toast } from "../state.ts";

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
export function usePending() {
  const [list, setList] = createSignal<Pending[]>([]);
  const drop = (items: Pending[]) => items.forEach((p) => URL.revokeObjectURL(p.url));
  onCleanup(() => drop(list()));
  return {
    list,
    uploads: () => list().map((p) => p.upload),
    async add(files: File[], valid = () => true): Promise<boolean> {
      let added = 0;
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
      return added === files.length;
    },
    remove(i: number): void {
      const cur = list();
      drop([cur[i]]);
      setList(cur.filter((_, j) => j !== i));
    },
    clear(): void {
      drop(list());
      setList([]);
    },
  };
}

export type PendingImages = ReturnType<typeof usePending>;

export function PendingStrip(p: { images: PendingImages }) {
  return (
    <Show when={p.images.list().length}>
      <div class="img-strip">
        <For each={p.images.list()}>
          {(img, i) => (
            <div class="img-thumb">
              <img src={img.url} alt={img.name} />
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

/** Blob URLs for images in saturnd's store; they live as long as the window, since chats show them again and again. */
const urls = new Map<string, Promise<string>>();

function imageUrl(machine: string | null, id: string): Promise<string> {
  const key = `${machine ?? ""}:${id}`;
  let u = urls.get(key);
  if (!u) {
    u = callOn(machine, "images.get", { id }).then((img) => {
      const bytes = Uint8Array.from(atob(img.data), (c) => c.charCodeAt(0));
      return URL.createObjectURL(new Blob([bytes], { type: img.mediaType }));
    });
    u.catch(() => urls.delete(key));
    urls.set(key, u);
  }
  return u;
}

const [zoomed, setZoomed] = createSignal<string | null>(null);
export const zoom = (url: string): void => void setZoomed(url);

function StoredImage(p: { id: string; machine: string | null }) {
  const [url] = createResource(
    () => p.id,
    (id) => imageUrl(p.machine, id).catch(() => null),
  );
  return (
    <Show when={url()} fallback={<div class="img-thumb img-missing">{url.loading ? "" : "image gone"}</div>}>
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
  const close = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || !zoomed()) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    setZoomed(null);
  };
  window.addEventListener("keydown", close, true);
  onCleanup(() => window.removeEventListener("keydown", close, true));
  return (
    <Show when={zoomed()}>
      <div class="overlay lightbox" role="dialog" aria-modal="true" aria-label="Image" onClick={() => setZoomed(null)}>
        <img src={zoomed()!} alt="" />
      </div>
    </Show>
  );
}
