import { For, createSignal } from "solid-js";
import type { Params } from "@saturn/protocol";
import { callOn, machineOf, toast } from "../state.ts";
import { base64 } from "./Images.tsx";

const MAX_FILES = 10;
const MAX_BYTES = 1024 ** 3;
const CHUNK = 2 * 1024 ** 2;

const mb = (n: number): string => `${(n / 1048576).toFixed(1)} MB`;

/** Files picked, pasted or dropped; saturnd puts them in the session's tmp folder and hands the agent their paths. */
export function usePendingFiles() {
  const [list, setList] = createSignal<File[]>([]);
  const [progress, setProgress] = createSignal("");
  return {
    list,
    progress,
    clear: () => setList([]),
    start(request: Params<"compose.start">, cancelled: () => boolean, plan=false) {
      const machine = machineOf(request.projectId);
      return this.stream(list(), machine, cancelled, upload => callOn(machine, plan?"compose.plan":"compose.start", { ...request, upload }));
    },
    async stream<T>(files: File[], machine: string | null, cancelled: () => boolean, send: (upload?:string) => Promise<T>) {
      const total = files.reduce((n, f) => n + f.size, 0);
      if (!files.length) return send();
      const specs = files.map(f => ({ name: f.name || "pasted file", size: f.size }));
      const upload = await callOn(machine, "upload.begin", { files: specs });
      let sent = 0;
      try {
        for (const [index, file] of files.entries()) {
          for (let offset = 0; offset < file.size; offset += CHUNK) {
            if (cancelled()) return;
            setProgress(`Uploading ${mb(sent)} of ${mb(total)}`);
            const slice = file.slice(offset, offset + CHUNK);
            await callOn(machine, "upload.chunk", { upload, index, offset, data: await base64(slice) });
            sent += slice.size;
          }
        }
        if (!cancelled()) return await send(upload);
      } finally {
        setProgress("");
        await callOn(machine, "upload.cancel", { upload }).catch(() => {});
      }
    },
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
        setList([...list(), f]);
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
    <>
    <span role="status">{p.files.progress()}</span>
    <For each={p.files.list()}>
      {(f, i) => (
        <button class="chip on" onClick={() => p.files.remove(i())} title={`${f.name} · ${mb(f.size)}\nClick to remove`}>
          📎 {f.name} ×
        </button>
      )}
    </For>
    </>
  );
}
