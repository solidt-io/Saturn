import { For, createSignal } from "solid-js";
import type { FileUpload } from "@saturn/protocol";
import { toast } from "../state.ts";
import { base64 } from "./Images.tsx";

const MAX_FILES = 10;
/** saturnd takes at most 10 MB of files with a new session; base64 of that still fits its 16 MB message cap. */
const MAX_BYTES = 10 * 1024 * 1024;

interface Pending {
  name: string;
  size: number;
  upload: FileUpload;
}

const mb = (n: number): string => `${(n / 1048576).toFixed(1)} MB`;

/** Files picked, pasted or dropped; saturnd puts them in the session's tmp folder and hands the agent their paths. */
export function usePendingFiles() {
  const [list, setList] = createSignal<Pending[]>([]);
  return {
    list,
    uploads: () => list().map((p) => p.upload),
    async add(files: File[]): Promise<void> {
      for (const f of files) {
        if (list().length >= MAX_FILES) {
          toast(`At most ${MAX_FILES} files per session`, "error");
          return;
        }
        const total = list().reduce((n, p) => n + p.size, 0) + f.size;
        if (total > MAX_BYTES) {
          toast(`${f.name} would bring the files to ${mb(total)}; the limit is ${mb(MAX_BYTES)}`, "error");
          continue;
        }
        try {
          const name = f.name || "pasted file";
          const upload = { name, data: await base64(f) };
          setList([...list(), { name, size: f.size, upload }]);
        } catch (e) {
          toast((e as Error).message, "error");
        }
      }
    },
    remove(i: number): void {
      setList(list().filter((_, j) => j !== i));
    },
  };
}

export type PendingFiles = ReturnType<typeof usePendingFiles>;

export function FileChips(p: { files: PendingFiles }) {
  return (
    <For each={p.files.list()}>
      {(f, i) => (
        <button class="chip on" onClick={() => p.files.remove(i())} title={`${f.name} · ${mb(f.size)}\nClick to remove`}>
          📎 {f.name} ×
        </button>
      )}
    </For>
  );
}
