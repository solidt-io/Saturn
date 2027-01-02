import {
  createCipheriv,
  createECDH,
  createPrivateKey,
  hkdfSync,
  randomBytes,
  sign,
} from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { dirname } from "node:path";
import type { ChatApproval, ChatItem, PushDevice, PushNote, Session } from "@saturn/protocol";

const RECORD = 4096;
const VAPID_SUB = "https://github.com/solidt-io/Saturn";

type Kind = PushNote["kind"];

type Device = {
  endpoint: string;
  p256dh: string;
  auth: string;
  name: string;
  approvals: boolean;
  done: boolean;
  relay: boolean;
  previews: boolean;
};

type Saved = { key: string; devices: Device[] };

type Change =
  | { type: "asked"; approval: ChatApproval }
  | { type: "done" }
  | { type: "answered" };

type Seen = { busy: boolean; approvals: Set<string> };

export type PushCursor = { epoch: string; seq: number };

export type PushReplay = {
  cursor: PushCursor;
  notes: PushNote[];
  liveOnly: number[];
};

type JournalNote = { seq: number; at: number; note: PushNote };

class Journal {
  head: PushCursor = { epoch: crypto.randomUUID(), seq: 0 };
  recent: JournalNote[] = [];

  record(note: PushNote, at: number): PushCursor {
    this.head = { epoch: this.head.epoch, seq: this.head.seq + 1 };
    this.recent = this.recent.filter(
      (item) => item.note.session !== note.session || item.note.environment !== note.environment,
    );
    this.recent.push({ seq: this.head.seq, at, note: generic(note) });
    if (this.recent.length > 256) this.recent.shift();
    return { ...this.head };
  }

  replay(after: PushCursor | null, at: number): PushReplay {
    const start =
      after && after.epoch === this.head.epoch && after.seq <= this.head.seq ? after : null;
    const notes = this.recent
      .filter(
        (item) =>
          item.at >= at - 86_400_000 &&
          (start ? item.seq > start.seq : item.note.kind === "approval"),
      )
      .map((item) => item.note);
    const liveOnly = this.recent
      .filter(
        (item) => !start && item.at >= at - 86_400_000 && item.note.kind !== "approval",
      )
      .map((item) => item.seq);
    return { cursor: { ...this.head }, notes, liveOnly };
  }
}

export type PushLookup = {
  session(id: string): Session | undefined;
  items(id: string): ChatItem[];
};

export type PhoneSink = {
  previews: boolean;
  send(cursor: PushCursor, note: PushNote): void;
};

function b64(bytes: Uint8Array): string {
  return Buffer.from(bytes).toString("base64url");
}

function unb64(value: string): Buffer {
  return Buffer.from(value.trim().replace(/=+$/, ""), "base64url");
}

function pad32(bytes: Buffer): Buffer {
  if (bytes.length === 32) return bytes;
  if (bytes.length > 32) return bytes.subarray(bytes.length - 32);
  return Buffer.concat([Buffer.alloc(32 - bytes.length), bytes]);
}

function generateKey(): { privateKey: Buffer; publicKey: Buffer } {
  const ecdh = createECDH("prime256v1");
  ecdh.generateKeys();
  return { privateKey: pad32(ecdh.getPrivateKey()), publicKey: ecdh.getPublicKey() };
}

function publicFromPrivate(privateKey: Buffer): Buffer {
  const ecdh = createECDH("prime256v1");
  ecdh.setPrivateKey(privateKey);
  return ecdh.getPublicKey();
}

function hkdf(ikm: Buffer, salt: Buffer, info: Buffer, length: number): Buffer {
  return Buffer.from(hkdfSync("sha256", ikm, salt, info, length));
}

function clip(text: string, max: number): string {
  const t = text.split(/\s+/).filter(Boolean).join(" ");
  if ([...t].length <= max) return t;
  const cut = [...t].slice(0, max).join("");
  const at = cut.lastIndexOf(" ");
  const word = at >= 0 ? cut.slice(0, at) : cut;
  return `${word.replace(/[^\p{L}\p{N}]+$/u, "")}…`;
}

function plain(md: string): string {
  return md
    .replace(/^\s*(?:```.*|#{1,6}\s+|>\s?|[-*+]\s+|\d+[.)]\s+)/gm, "")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replaceAll("**", "")
    .replaceAll("__", "")
    .replaceAll("`", "");
}

function asDevice(input: Record<string, unknown> | PushDevice): Device {
  return {
    endpoint: String(input.endpoint ?? ""),
    p256dh: String(input.p256dh ?? ""),
    auth: String(input.auth ?? ""),
    name: String(input.name ?? ""),
    approvals: input.approvals !== false,
    done: input.done !== false,
    relay: input.relay === true,
    previews: input.previews !== false,
  };
}

function generic(note: PushNote): PushNote {
  return {
    kind: note.kind,
    session: note.session,
    title: "Saturn",
    body:
      note.kind === "approval"
        ? "A chat is waiting for you."
        : note.kind === "done"
          ? "A chat finished a turn."
          : "",
    ...(note.environment ? { environment: note.environment } : {}),
  };
}

export function asNote(value: PushNote): PushNote {
  return {
    kind: value.kind,
    session: value.session,
    title: value.title,
    body: value.body,
    ...(value.environment ? { environment: value.environment } : {}),
  };
}

/** RFC 8291 aes128gcm body for a subscription's p256dh key and auth secret. */
export function encrypt(
  p256dh: string,
  auth: string,
  plainText: Uint8Array,
  sender = generateKey(),
  salt = randomBytes(16),
): Buffer {
  const uaBytes = unb64(p256dh);
  if (uaBytes.length !== 65 || uaBytes[0] !== 4) {
    throw new Error("invalid p256dh");
  }
  const authSecret = unb64(auth);
  if (plainText.length + 17 > RECORD) throw new Error("push message is too long");

  const asBytes = sender.publicKey;
  const ecdh = createECDH("prime256v1");
  ecdh.setPrivateKey(sender.privateKey);
  const shared = ecdh.computeSecret(uaBytes);
  const info = Buffer.concat([
    Buffer.from("WebPush: info\0"),
    uaBytes,
    asBytes,
  ]);
  const ikm = hkdf(shared, authSecret, info, 32);
  const cek = hkdf(ikm, salt, Buffer.from("Content-Encoding: aes128gcm\0"), 16);
  const nonce = hkdf(ikm, salt, Buffer.from("Content-Encoding: nonce\0"), 12);

  const record = Buffer.concat([Buffer.from(plainText), Buffer.from([2])]);
  const cipher = createCipheriv("aes-128-gcm", cek, nonce);
  const sealed = Buffer.concat([cipher.update(record), cipher.final(), cipher.getAuthTag()]);

  const header = Buffer.alloc(21);
  salt.copy(header, 0);
  header.writeUInt32BE(RECORD, 16);
  header[20] = asBytes.length;
  return Buffer.concat([header, asBytes, sealed]);
}

function signingKey(privateKey: Buffer, publicKey: Buffer) {
  return createPrivateKey({
    key: {
      kty: "EC",
      crv: "P-256",
      d: b64(privateKey),
      x: b64(publicKey.subarray(1, 33)),
      y: b64(publicKey.subarray(33, 65)),
    },
    format: "jwk",
  });
}

/** RFC 8292 Authorization header, valid for twelve hours. */
export function vapid(
  privateKey: Buffer,
  publicKey: Buffer,
  endpoint: string,
  now = Math.floor(Date.now() / 1000),
): string {
  const aud = new URL(endpoint).origin;
  const header = b64(Buffer.from(JSON.stringify({ typ: "JWT", alg: "ES256" })));
  const claims = b64(
    Buffer.from(
      JSON.stringify({
        aud,
        exp: now + 12 * 3600,
        sub: VAPID_SUB,
      }),
    ),
  );
  const signed = `${header}.${claims}`;
  const sig = sign("sha256", Buffer.from(signed), {
    key: signingKey(privateKey, publicKey),
    dsaEncoding: "ieee-p1363",
  });
  return `vapid t=${signed}.${b64(sig)}, k=${b64(publicKey)}`;
}

export class PushService {
  private readonly file: string;
  private readonly lookup: PushLookup;
  private readonly privateKey: Buffer;
  private readonly publicKeyBytes: Buffer;
  private devices: Device[];
  private readonly seen = new Map<string, Seen>();
  private chain = Promise.resolve();
  private readonly journal = new Journal();
  private readonly direct = new Journal();
  private readonly phones = new Set<PhoneSink>();
  private emit: ((event: string, data: unknown) => void) | null = null;
  private readonly routes: Array<{ id: string; at: number; value: { environment: string | null; session: string } }> =
    [];

  constructor(file: string, lookup: PushLookup) {
    this.file = file;
    this.lookup = lookup;
    mkdirSync(dirname(file), { recursive: true });
    const saved = this.load();
    let privateKey: Buffer | undefined;
    try {
      const raw = unb64(saved.key);
      if (raw.length === 32) {
        publicFromPrivate(raw);
        privateKey = raw;
      }
    } catch {
      privateKey = undefined;
    }
    const fresh = !privateKey;
    const pair = privateKey
      ? { privateKey, publicKey: publicFromPrivate(privateKey) }
      : generateKey();
    this.privateKey = pair.privateKey;
    this.publicKeyBytes = pair.publicKey;
    this.devices = saved.devices.map((device) => asDevice(device));
    if (fresh) this.save();
  }

  setEmit(emit: (event: string, data: unknown) => void): void {
    this.emit = emit;
  }

  supports(method: string): boolean {
    return (
      method === "push.key" ||
      method === "push.register" ||
      method === "push.unregister" ||
      method === "push.test" ||
      method === "push.missed" ||
      method === "push.resolve"
    );
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (method === "push.key") return { key: b64(this.publicKeyBytes) };
    if (method === "push.register") {
      this.register(asDevice(params));
      return null;
    }
    if (method === "push.unregister") {
      this.unregister(String(params.endpoint ?? ""));
      return null;
    }
    if (method === "push.test") {
      await this.test(String(params.endpoint ?? ""));
      return null;
    }
    if (method === "push.missed") {
      const after = params.after as PushCursor | null | undefined;
      return this.missed(after && after.epoch ? after : null);
    }
    if (method === "push.resolve") return this.resolve(String(params.id ?? ""));
    throw new Error(`Unknown push method: ${method}`);
  }

  missed(after: PushCursor | null): PushReplay {
    return this.journal.replay(after, Date.now());
  }

  resolve(id: string): { environment: string | null; session: string } | null {
    const now = Date.now();
    for (let i = this.routes.length - 1; i >= 0; i--) {
      const route = this.routes[i]!;
      if (route.id === id && now - route.at < 86_400_000) return route.value;
    }
    return null;
  }

  subscribePhone(after: PushCursor | null, sink: PhoneSink): PushReplay {
    this.phones.add(sink);
    return this.direct.replay(after, Date.now());
  }

  unsubscribePhone(sink: PhoneSink): void {
    this.phones.delete(sink);
  }

  async forward(note: PushNote): Promise<void> {
    await this.sendAll(note);
  }

  /** Fed every chat.status; only a new approval, a finished turn or an answered approval is sent. */
  status(sessionId: string, busy: boolean, approvals: ChatApproval[]): void {
    for (const change of this.change(sessionId, busy, approvals)) {
      const note = this.note(sessionId, change);
      if (!note) continue;
      const cursor = this.journal.record(note, Date.now());
      this.emit?.("push.note", { ...note, cursor });
      this.chain = this.chain
        .then(() => this.sendAll(note))
        .catch((error) => {
          console.error("saturnd: push:", error);
        });
    }
  }

  private load(): Saved {
    if (!existsSync(this.file)) return { key: "", devices: [] };
    try {
      const saved = JSON.parse(readFileSync(this.file, "utf8")) as Saved;
      return {
        key: typeof saved.key === "string" ? saved.key : "",
        devices: Array.isArray(saved.devices) ? saved.devices : [],
      };
    } catch {
      return { key: "", devices: [] };
    }
  }

  private save(): void {
    const tmp = `${this.file}.tmp`;
    const body = JSON.stringify(
      { key: b64(this.privateKey), devices: this.devices },
      null,
      2,
    );
    writeFileSync(tmp, body, { mode: 0o600 });
    chmodSync(tmp, 0o600);
    renameSync(tmp, this.file);
    chmodSync(this.file, 0o600);
  }

  private register(device: Device): void {
    encrypt(device.p256dh, device.auth, Buffer.alloc(0));
    new URL(device.endpoint);
    this.devices = this.devices.filter((item) => item.endpoint !== device.endpoint);
    this.devices.push(device);
    this.save();
  }

  private unregister(endpoint: string): void {
    const before = this.devices.length;
    this.devices = this.devices.filter((item) => item.endpoint !== endpoint);
    if (this.devices.length !== before) this.save();
  }

  private change(sessionId: string, busy: boolean, approvals: ChatApproval[]): Change[] {
    const seen = this.seen.get(sessionId) ?? { busy: false, approvals: new Set<string>() };
    const out: Change[] = approvals
      .filter((approval) => !seen.approvals.has(approval.id))
      .map((approval) => ({ type: "asked", approval }));
    const had = seen.approvals.size > 0;
    if (seen.busy && !busy) out.push({ type: "done" });
    else if (had && approvals.length === 0) out.push({ type: "answered" });
    seen.busy = busy;
    seen.approvals = new Set(approvals.map((approval) => approval.id));
    if (!busy && approvals.length === 0) this.seen.delete(sessionId);
    else this.seen.set(sessionId, seen);
    return out;
  }

  private note(sessionId: string, change: Change): PushNote | null {
    const session = this.lookup.session(sessionId);
    if (!session) return null;
    const title = session.title.trim() ? session.title : "Chat";
    if (change.type === "asked") {
      const heading = change.approval.title.trim();
      const detail = change.approval.detail.trim();
      const what =
        !detail || heading.includes(detail)
          ? heading
          : !heading
            ? detail
            : `${heading}: ${detail}`;
      return {
        kind: "approval",
        session: sessionId,
        title,
        body: clip(`Waiting for you. ${what}`, 180),
      };
    }
    if (change.type === "done") {
      if (session.parentId) return null;
      const last = [...this.lookup.items(sessionId)]
        .reverse()
        .find((item) => item.kind === "assistant" && item.text.trim());
      return {
        kind: "done",
        session: sessionId,
        title,
        body: clip(plain(last && "text" in last ? last.text : "Done."), 180),
      };
    }
    return { kind: "dismiss", session: sessionId, title, body: "" };
  }

  private wants(device: Device, kind: Kind): boolean {
    if (kind === "approval" || kind === "dismiss") return device.approvals;
    if (kind === "done") return device.done || device.approvals;
    return true;
  }

  private async sendAll(note: PushNote): Promise<void> {
    const cursor = this.direct.record(note, Date.now());
    for (const phone of this.phones) {
          phone.send(cursor, phone.previews ? asNote(note) : generic(note));
    }
    await Promise.all(
      this.devices
        .filter((device) => this.wants(device, note.kind) && (!note.environment || device.relay))
        .map(async (device) => {
        const outgoing =
          note.kind === "done" && !device.done
            ? { ...note, kind: "dismiss" as const, body: "", title: "Saturn" }
            : note;
        try {
          await this.send(device, outgoing);
        } catch (error) {
          console.error(`saturnd: push to ${device.name}:`, error);
        }
      }),
    );
  }

  private async test(endpoint: string): Promise<void> {
    const device = this.devices.find((item) => item.endpoint === endpoint);
    if (!device) throw new Error("this phone is not registered for notifications");
    await this.send(device, {
      kind: "test",
      session: "",
      title: "Saturn",
      body: "Notifications from this machine work.",
    });
  }

  private async send(device: Device, note: PushNote): Promise<void> {
    const outgoing = !device.previews && note.kind !== "test" ? generic(note) : note;
    const body = encrypt(
      device.p256dh,
      device.auth,
      Buffer.from(JSON.stringify(outgoing)),
    );
    const response = await fetch(device.endpoint, {
      method: "POST",
      headers: {
        TTL: "86400",
        Urgency: outgoing.kind === "done" ? "normal" : "high",
        "Content-Encoding": "aes128gcm",
        "Content-Type": "application/octet-stream",
        Authorization: vapid(this.privateKey, this.publicKeyBytes, device.endpoint),
      },
      body: new Uint8Array(body),
      redirect: "manual",
    });
    if (response.status === 404 || response.status === 410) {
      this.unregister(device.endpoint);
      throw new Error(`${device.endpoint} is gone (${response.status}); removed it`);
    }
    if (!response.ok) {
      const text = await response.text().catch(() => "");
      throw new Error(`the push server answered ${response.status} ${clip(text, 200)}`);
    }
  }
}
