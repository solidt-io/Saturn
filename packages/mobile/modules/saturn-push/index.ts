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

declare class SaturnPushModule extends NativeModule<{ change: (e: { instance: string }) => void }> {
  distributors(): Distributor[];
  distributor(): string | null;
  useDistributor(id: string): void;
  register(instance: string, vapid: string): void;
  unregister(instance: string): void;
  endpoints(): Record<string, Endpoint>;
  setPreviews(on: boolean): void;
  setForeground(on: boolean): void;
}

/** UnifiedPush on Android; null on iOS, which has none. */
export const SaturnPush = requireOptionalNativeModule<SaturnPushModule>("SaturnPush");
