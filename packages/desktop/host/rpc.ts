import type { RPCSchema } from "electrobun/main";

export interface Connection {
  url: string;
  token: string | null;
  local: boolean;
  error: string | null;
}

export interface HostRPC {
  bun: RPCSchema<{
    requests: {
      connection: { params: {}; response: Connection };
      pickFolder: { params: {}; response: string[] };
      clipboardRead: { params: {}; response: string };
      clipboardWrite: { params: { text: string }; response: void };
      openExternal: { params: { url: string }; response: void };
      devtools: { params: {}; response: void };
    };
  }>;
  webview: RPCSchema;
}
