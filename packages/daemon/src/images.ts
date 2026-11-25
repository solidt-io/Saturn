import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, extname, join } from "node:path";
import type { ImageUpload } from "@saturn/protocol";

const TYPES: Record<string, string> = { "image/png": "png", "image/jpeg": "jpg", "image/gif": "gif", "image/webp": "webp" };
const BY_EXT: Record<string, string> = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp" };
/** Claude's API refuses larger images, and Codex and ACP agents pass them on to similar APIs. */
export const MAX_IMAGE_BYTES = 5 * 1024 * 1024;
const ID = /^[0-9a-f]{32}\.(png|jpg|gif|webp)$/;

export interface StoredImage {
  id: string;
  mediaType: string;
  path: string;
}

/**
 * Images sent in chats, one file per content hash. Chat items only carry the id, so a long
 * conversation with screenshots stays small on the wire; the client fetches each image once.
 */
export class ImageStore {
  readonly dir: string;

  constructor(dir: string) {
    this.dir = dir;
  }

  put(mediaType: string, bytes: Uint8Array): StoredImage {
    const ext = TYPES[mediaType];
    if (!ext) throw new Error(`${mediaType || "that file"} is not an image Saturn can send; use PNG, JPEG, GIF or WebP`);
    if (bytes.length > MAX_IMAGE_BYTES) throw new Error(`the image is ${(bytes.length / 1048576).toFixed(1)} MB; the limit is 5 MB`);
    const id = `${createHash("sha256").update(bytes).digest("hex").slice(0, 32)}.${ext}`;
    const path = join(this.dir, id);
    if (!existsSync(path)) {
      mkdirSync(this.dir, { recursive: true });
      writeFileSync(path, bytes);
    }
    return { id, mediaType, path };
  }

  upload(u: ImageUpload): StoredImage {
    return this.put(u.mediaType, Buffer.from(u.data, "base64"));
  }

  get(id: string): StoredImage | null {
    if (!ID.test(id)) return null;
    const path = join(this.dir, id);
    return existsSync(path) ? { id, mediaType: BY_EXT[extname(id).slice(1)], path } : null;
  }

  read(id: string): ImageUpload {
    const img = this.get(id);
    if (!img) throw new Error("that image is gone");
    return { mediaType: img.mediaType, data: readFileSync(img.path).toString("base64") };
  }

  /** An image an agent refers to by path, as Codex does; copied in so the chat keeps it if the file goes away. */
  file(path: string): string | null {
    if (dirname(path) === this.dir && this.get(basename(path))) return basename(path);
    const type = BY_EXT[extname(path).slice(1).toLowerCase()];
    if (!type || !existsSync(path)) return null;
    try {
      return this.put(type, readFileSync(path)).id;
    } catch {
      return null;
    }
  }

  /** An image an agent sent inline: base64 data, or a data: URL. */
  inline(mediaType: string, data: string): string | null {
    const m = /^data:([^;,]+);base64,(.*)$/s.exec(data);
    try {
      return this.put(m ? m[1] : mediaType, Buffer.from(m ? m[2] : data, "base64")).id;
    } catch {
      return null;
    }
  }
}
