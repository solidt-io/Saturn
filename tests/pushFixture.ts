export async function pushFixture() {
  const got: { path: string; auth: string; body: Uint8Array<ArrayBuffer> }[] = [];
  const wake: (() => void)[] = [];
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(req) {
      const path = new URL(req.url).pathname;
      if (path === "/gone") return new Response("", { status: 410 });
      got.push({ path, auth: req.headers.get("authorization") ?? "", body: new Uint8Array(await req.arrayBuffer()) });
      wake.splice(0).forEach((w) => w());
      return new Response("", { status: 201 });
    },
  });
  const b64 = (b: Uint8Array<ArrayBuffer>) => Buffer.from(b).toString("base64url");
  const text = (s: string) => new TextEncoder().encode(s);
  const cat = (...parts: Uint8Array<ArrayBuffer>[]) => new Uint8Array(parts.flatMap((p) => [...p]));
  const ua = (await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"])) as CryptoKeyPair;
  const uaPub = new Uint8Array(await crypto.subtle.exportKey("raw", ua.publicKey));
  const secret = crypto.getRandomValues(new Uint8Array(16));
  const hkdf = async (salt: Uint8Array<ArrayBuffer>, ikm: Uint8Array<ArrayBuffer>, info: Uint8Array<ArrayBuffer>, len: number) =>
    new Uint8Array(
      await crypto.subtle.deriveBits(
        { name: "HKDF", hash: "SHA-256", salt, info },
        await crypto.subtle.importKey("raw", ikm, "HKDF", false, ["deriveBits"]),
        len * 8,
      ),
    );
  // RFC 8291, as the phone's UnifiedPush connector reads it.
  const open = async (body: Uint8Array<ArrayBuffer>): Promise<Record<string, string>> => {
    const salt = body.slice(0, 16);
    const asPub = body.slice(21, 21 + body[20]);
    const as = await crypto.subtle.importKey("raw", asPub, { name: "ECDH", namedCurve: "P-256" }, false, []);
    const shared = new Uint8Array(await crypto.subtle.deriveBits({ name: "ECDH", public: as }, ua.privateKey, 256));
    const ikm = await hkdf(secret, shared, cat(text("WebPush: info\0"), uaPub, asPub), 32);
    const cek = await hkdf(salt, ikm, text("Content-Encoding: aes128gcm\0"), 16);
    const iv = await hkdf(salt, ikm, text("Content-Encoding: nonce\0"), 12);
    const key = await crypto.subtle.importKey("raw", cek, "AES-GCM", false, ["decrypt"]);
    const plain = new Uint8Array(await crypto.subtle.decrypt({ name: "AES-GCM", iv }, key, body.slice(21 + body[20])));
    return JSON.parse(new TextDecoder().decode(plain.slice(0, plain.lastIndexOf(2))));
  };
  const next = async (): Promise<Record<string, string>> => {
    for (let i = 0; i < 100 && !got.length; i++) await new Promise<void>((r) => (wake.push(r), setTimeout(r, 100)));
    const m = got.shift();
    if (!m) throw new Error("no push arrived");
    return open(m.body);
  };

  return { server, got, next, b64, uaPub, secret };
}
