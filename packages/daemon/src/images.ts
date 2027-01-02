import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { basename, extname, join } from "node:path";
import type { ImageUpload } from "@saturn/protocol";

const MAX_IMAGE_BYTES = 5 * 1024 * 1024;
const MAX_SHOWN_BYTES = 10 * 1024 * 1024;
const ID = /^[0-9a-f]{32}\.(png|jpg|gif|webp)$/;

function extFor(media: string): string | null {
  switch (media) {
    case "image/png":
      return "png";
    case "image/jpeg":
      return "jpg";
    case "image/gif":
      return "gif";
    case "image/webp":
      return "webp";
    default:
      return null;
  }
}

function typeFor(ext: string): string | null {
  switch (ext.toLowerCase()) {
    case "png":
      return "image/png";
    case "jpg":
    case "jpeg":
      return "image/jpeg";
    case "gif":
      return "image/gif";
    case "webp":
      return "image/webp";
    default:
      return null;
  }
}

export type StoredImage = {
  id: string;
  mediaType: string;
  path: string;
};

/** Images sent in chats, one file per content hash. */
export class ImageStore {
  readonly dir: string;

  constructor(dir: string) {
    this.dir = dir;
  }

  put(mediaType: string, bytes: Buffer): StoredImage {
    const ext = extFor(mediaType);
    if (!ext) {
      throw new Error(
        `${mediaType || "that file"} is not an image Saturn can send; use PNG, JPEG, GIF or WebP`,
      );
    }
    if (bytes.length > MAX_IMAGE_BYTES) {
      throw new Error(
        `the image is ${(bytes.length / 1048576).toFixed(1)} MB; the limit is 5 MB`,
      );
    }
    const hash = createHash("sha256").update(bytes).digest("hex");
    const id = `${hash.slice(0, 32)}.${ext}`;
    const path = join(this.dir, id);
    if (!existsSync(path)) {
      mkdirSync(this.dir, { recursive: true });
      writeFileSync(path, bytes);
    }
    return { id, mediaType, path };
  }

  upload(image: ImageUpload): StoredImage {
    return this.put(image.mediaType, Buffer.from(image.data, "base64"));
  }

  get(id: string): StoredImage | null {
    if (!ID.test(id)) return null;
    const path = join(this.dir, id);
    const ext = id.slice(id.lastIndexOf(".") + 1);
    const mediaType = typeFor(ext);
    if (!mediaType || !existsSync(path)) return null;
    return { id, mediaType, path };
  }

  read(id: string): ImageUpload {
    const img = this.get(id);
    if (!img) throw new Error("that image is gone");
    return {
      mediaType: img.mediaType,
      data: readFileSync(img.path).toString("base64"),
    };
  }

  /** An image an agent refers to by path, as Codex does; copied in so the chat keeps it if the file goes away. */
  file(path: string): string | null {
    const name = basename(path);
    if (join(this.dir, name) === path && this.get(name)) return name;
    const mediaType = typeFor(extname(path).slice(1));
    if (!mediaType || !existsSync(path)) return null;
    try {
      return this.put(mediaType, readFileSync(path)).id;
    } catch {
      return null;
    }
  }

  inline(mediaType: string, data: string): string | null {
    const dataUrl = /^data:([^;,]+);base64,(.*)$/s.exec(data);
    try {
      if (dataUrl) {
        return this.put(dataUrl[1] ?? mediaType, Buffer.from(dataUrl[2] ?? "", "base64"))
          .id;
      }
      return this.put(mediaType, Buffer.from(data, "base64")).id;
    } catch {
      return null;
    }
  }
}

/** A picture an agent points at in its text, for the client to show. */
export function readPicture(path: string): ImageUpload {
  const mediaType = typeFor(extname(path).slice(1));
  if (!mediaType) throw new Error(`${path} is not a picture`);
  if (!existsSync(path)) throw new Error(`${path} is not a picture`);
  const meta = statSync(path);
  if (!meta.isFile() || meta.size > MAX_SHOWN_BYTES) {
    throw new Error(`${path} is not a picture that can be shown`);
  }
  return {
    mediaType,
    data: readFileSync(path).toString("base64"),
  };
}

export function pictureName(path: string): string {
  return basename(path);
}
