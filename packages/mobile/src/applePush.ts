import { router } from "expo-router";
import * as Notifications from "expo-notifications";
import { call, getState, subscribe } from "./store.ts";

// Only resolve signed-in Saturn routes. Never open a URL supplied by a push.
export function listenApple(rotate: (token: string) => void) {
  Notifications.setNotificationHandler({
    handleNotification: async (notification) => ({
      shouldShowBanner: !notification.request.content.data?.saturnRoute,
      shouldShowList: true,
      shouldPlaySound: false,
      shouldSetBadge: false,
    }),
  });
  Notifications.addPushTokenListener((token) => {
    if (token.type === "ios") rotate(token.data);
  });
  let cancel: (() => void) | undefined;
  function open(response: Notifications.NotificationResponse | null) {
    const candidate = response?.notification.request.content.data?.saturnRoute;
    if (typeof candidate !== "string" || !/^[0-9a-f-]{36}$/.test(candidate)) return;
    const id = candidate;
    Notifications.clearLastNotificationResponse();
    cancel?.();
    const queried = new Map<string, object>();
    let target: { hub: string; environment: string | null; session: string } | undefined;
    let active = true;
    const stop = subscribe(check);
    const timer = setTimeout(() => cancel?.(), 30000);
    cancel = () => {
      active = false;
      clearTimeout(timer);
      stop();
    };
    function check() {
      if (!active) return;
      const machines = getState().machines;
      for (const [hub, hello] of queried) {
        if (machines[hub]?.conn !== "open" || machines[hub]?.hello !== hello) queried.delete(hub);
      }
      if (target) {
        const { hub, environment, session } = target;
        const match = Object.entries(machines).find(([name, m]) =>
          environment === null ? !m.via && name === hub : m.via?.hub === hub && m.via.environment === environment,
        );
        if (!match) return;
        cancel?.();
        router.push({ pathname: "/session/[machine]/[id]", params: { machine: match[0], id: session } });
        return;
      }
      for (const [hub, m] of Object.entries(machines)) {
        if (m.via || m.conn !== "open" || !m.hello || queried.has(hub)) continue;
        queried.set(hub, m.hello);
        void call(hub, "push.resolve", { id })
          .then((route) => {
            if (
              active &&
              route &&
              !target &&
              queried.get(hub) === m.hello &&
              typeof route.session === "string" &&
              (route.environment === null || typeof route.environment === "string")
            ) {
              target = { hub, environment: route.environment, session: route.session };
              check();
            }
          })
          .catch(() => {});
      }
    }
    check();
  }
  Notifications.addNotificationResponseReceivedListener(open);
  open(Notifications.getLastNotificationResponse());
}

export async function deviceToken(ask: boolean) {
  const settings = await (ask ? Notifications.requestPermissionsAsync() : Notifications.getPermissionsAsync());
  if (!settings.granted) throw new Error("Allow Saturn notifications in iOS Settings.");
  const token = await Notifications.getDevicePushTokenAsync();
  if (token.type !== "ios") throw new Error("APNs device token unavailable.");
  return token.data;
}
