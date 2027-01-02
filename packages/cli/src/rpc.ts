import { SaturnClient, type ClientState } from "@saturn/protocol/client";

/** Untyped RPC so the CLI can call daemon methods that are not yet in the protocol table. */
export class RpcClient {
  inner: SaturnClient;

  constructor(url: string, token: string | null) {
    this.inner = new SaturnClient(url, token, false);
  }

  get url(): string {
    return this.inner.url;
  }

  connect(): Promise<void> {
    return this.inner.connect();
  }

  close(): void {
    this.inner.close();
  }

  call(method: string, params: unknown = {}): Promise<unknown> {
    return this.inner.call(method as never, params as never);
  }

  on(event: string, fn: (data: unknown) => void): () => void {
    return this.inner.on(event as never, fn as never);
  }

  onState(fn: (s: ClientState) => void): () => void {
    return this.inner.onState(fn);
  }
}
