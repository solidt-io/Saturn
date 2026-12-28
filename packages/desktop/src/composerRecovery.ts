import { createSignal } from "solid-js";
import type { ImageUpload } from "@saturn/protocol";

export type Queued = { plan?:boolean; files: File[]; text: string; images: ImageUpload[] };
export type Recovery = {
  files: File[];
  images: { name: string; upload: ImageUpload }[];
  queue: Queued[];
};

// WebKit can reject File records in private or embedded stores. Keep small
// attachments as structured binary data. Larger ones use native storage to
// avoid buffering an entire upload in the renderer.
type BinaryFile = {name:string; type:string; lastModified:number; bytes:ArrayBuffer};
type StoredFile = File | BinaryFile;
type Stored = Omit<Recovery,"files"|"queue"> & {
  attachmentIds?: string[];
  files:StoredFile[];
  queue:(Omit<Queued,"files"> & {files:StoredFile[]})[];
};
function hydrate(file:StoredFile) {
  return file instanceof File ? file : new File([file.bytes],file.name,{type:file.type,lastModified:file.lastModified});
}
async function encode(value:Recovery):Promise<Stored> {
  const size = [...value.files,...value.queue.flatMap(item=>item.files)].reduce((n,f)=>n+f.size,0);
  if (size>32*1024*1024) return value;
  const pack = (list:File[]) => Promise.all(list.map(async f=>({
    name:f.name, type:f.type, lastModified:f.lastModified, bytes:await f.arrayBuffer(),
  })));
  return {...value, files:await pack(value.files),
    queue:await Promise.all(value.queue.map(async item=>({...item, files:await pack(item.files)})))};
}
// A reload can interrupt IndexedDB while the previous draft still contains
// a removed file. Record the current selection synchronously, without copying
// binary content or file names into localStorage. Keep IDs across hydration.
const identities = new WeakMap<object, string>();
function identity(item: object) {
  let id = identities.get(item);
  if (!id) {
    id = crypto.getRandomValues(new Uint32Array(4)).join("-");
    identities.set(item, id);
  }
  return id;
}
const selectionKey = (id: string) => "saturn.pendingAttachments." + id;
function restoreSelection(id: string, value: Stored): Recovery {
  const files = value.files.map(hydrate);
  const items = [...files, ...value.images.map(image => image.upload)];
  items.forEach((item, index) => identities.set(item, value.attachmentIds?.[index] ?? "legacy-" + index));
  let selection: Set<string> | undefined;
  try {
    const saved = localStorage.getItem(selectionKey(id));
    if (saved) selection = new Set<string>(JSON.parse(saved));
  } catch {}
  return {
    files: files.filter(file => !selection || selection.has(identity(file))),
    images: value.images.filter(image => !selection || selection.has(identity(image.upload))),
    queue: value.queue.map(item => ({ ...item, files: item.files.map(hydrate) })),
  };
}
const writes = new Map<string,Promise<void>>();
let database: Promise<IDBDatabase> | undefined;
function open() {
  return database ??= new Promise<IDBDatabase>((resolve,reject)=>{
    const request = indexedDB.open("saturn-composer",1);
    request.onupgradeneeded = () => request.result.createObjectStore("attachments");
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}
export async function recover(id:string) {
  await writes.get(id)?.catch(()=>{});
  const db = await open();
  const value = await new Promise<Stored | undefined>((resolve,reject)=>{
    const req = db.transaction("attachments").objectStore("attachments").get(id);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
  if (!value) return;
  return restoreSelection(id, value);
}
// Keep writes ordered even if an earlier attachment is still being read when
// the user removes it, sends the message, or reopens the thread.
export function persist(id:string, value:Recovery) {
  const prior = writes.get(id) ?? Promise.resolve();
  const attachmentIds = [...value.files, ...value.images.map(image => image.upload)].map(identity);
  const key = selectionKey(id);
  const selection = JSON.stringify(attachmentIds);
  try { localStorage.setItem(key, selection); } catch {}
  const next = prior.catch(()=>{}).then(async () => {
    await storeRecovery(id, { ...await encode(value), attachmentIds });
    if (writes.get(id) === next) {
      try {
        if (localStorage.getItem(key) === selection) localStorage.removeItem(key);
      } catch {}
    }
  });
  writes.set(id,next);
  const cleanup = () => {if(writes.get(id)===next)writes.delete(id);};
  void next.then(cleanup,cleanup);
  return next;
}
async function storeRecovery(id:string,value:Stored) {
  const db = await open();
  return new Promise<void>((resolve,reject)=>{
    const tx = db.transaction("attachments","readwrite");
    tx.oncomplete = () => resolve();
    tx.onabort = () => reject(tx.error);
    const store = tx.objectStore("attachments");
    if (value.files.length || value.images.length || value.queue.length) store.put(value,id);
    else store.delete(id);
  });
}

const key = (id:string) => "saturn.draft."+id;
export function readText(id:string) {
  try { return localStorage.getItem(key(id)) ?? sessionStorage.getItem(key(id)) ?? ""; }
  catch { return ""; }
}
export function saveText(id:string,text:string) {
  if (text) localStorage.setItem(key(id),text);
  else localStorage.removeItem(key(id));
  sessionStorage.removeItem(key(id));
}
const [markers, setMarkers] = createSignal(new Set<string>());
export const hasDraft = (id:string) => markers().has(id) || !!readText(id) || !!readText("citations:"+id);
export function markDraft(id:string, present:boolean) {
  if (markers().has(id) === present) return;
  const next = new Set(markers());
  if (present) next.add(id); else next.delete(id);
  setMarkers(next);
}
