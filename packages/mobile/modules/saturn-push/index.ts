import { NativeModule, requireOptionalNativeModule } from "expo";

export interface Distributor {
  id: string;
  name: string;
}

/** What the distributor last said for one machine: an endpoint with its keys, or why it would not give one. */
export interface Endpoint {
  url: string | null;
  pubKey: string | null;
  auth: string | null;
  failed: string | null;
}

declare class SaturnPushModule extends NativeModule<{
  change: (e: { instance: string }) => void;
  testReceived: (e: { instance: string }) => void;
  hubStatus: () => void;
}> {
  distributors(): Distributor[];
  distributor(): string | null;
  useDistributor(id: string): void;
  register(instance: string, vapid: string): void;
  unregister(instance: string): void;
  endpoints(): Record<string, Endpoint>;
  startHub(name: string, url: string, token: string, approvals: boolean, done: boolean, previews: boolean): void;
  stopHub(): void;
  testHub(): boolean;
  hubStatus(): string;
  blocked(): string[];
  localTest(): void;
  setPreviews(on: boolean): void;
  setForeground(on: boolean): void;
}

/** UnifiedPush on Android; null on iOS, which has none. */
export const SaturnPush = requireOptionalNativeModule<SaturnPushModule>("SaturnPush");
