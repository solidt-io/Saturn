import { useEffect, useState } from "react";
import { AppState, Linking, ScrollView, StyleSheet, Switch, Text, View } from "react-native";
import {
  applePush,
  localTest,
  usesHub,
  distributor,
  distributors,
  pickDistributor,
  pushSupported,
  sendTest,
  setPush,
  usePush,
} from "../src/push.ts";
import { SaturnPush, type Distributor } from "../modules/saturn-push/index.ts";
import { useStore } from "../src/store.ts";
import { useColors } from "../src/theme.ts";
import { Banner, Button, Choice, Label } from "../src/ui.tsx";

const GUIDE = "https://unifiedpush.org/users/distributors/";

/** The distributors installed, read again when the user comes back from installing one. */
function useDistributors(): { list: Distributor[]; current: string | null; refresh: () => void } {
  const read = () => ({ list: distributors(), current: distributor() });
  const [d, setD] = useState(read);
  useEffect(() => {
    const sub = AppState.addEventListener("change", (s) => s === "active" && setD(read()));
    return () => sub.remove();
  }, []);
  return { ...d, refresh: () => setD(read()) };
}

export default function Notifications() {
  const c = useColors();
  const push = usePush();
  const machines = useStore((s) => s.machines);
  const { list, current, refresh } = useDistributors();
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState<string | null>(null);
  const [tested, setTested] = useState<Record<string, string>>({});

  useEffect(() => {
    if (!Object.values(tested).includes("Waiting for delivery…")) return;
    const timeout = setTimeout(() => {
      setTested((t) =>
        Object.fromEntries(
          Object.entries(t).map(([name, text]) => [
            name,
            text === "Waiting for delivery…" ? "No confirmation yet. Check the connection and try again." : text,
          ]),
        ),
      );
    }, 20000);
    return () => clearTimeout(timeout);
  }, [tested]);

  useEffect(() => {
    const listener = SaturnPush?.addListener("testReceived", ({ instance }) =>
      setTested((t) => ({ ...t, [instance]: "Received on this phone." })),
    );
    return () => listener?.remove();
  }, []);

  if (!pushSupported) {
    return (
      <View style={{ flex: 1, padding: 24, backgroundColor: c.bg }}>
        <Text style={{ color: c.sec, fontSize: 16 }}>Notifications are unavailable on this platform.</Text>
      </View>
    );
  }

  const change = (next: Parameters<typeof setPush>[0]) => {
    setError(null);
    setTested({});
    setPush(next)
      .catch((e: Error) => setError(e.message))
      .finally(refresh);
  };
  const test = (name: string) => {
    setTesting(name);
    setTested((t) => ({ ...t, [name]: "Waiting for delivery…" }));
    sendTest(name)
      .then(() => {
        if (applePush) setTested((t) => ({ ...t, [name]: "Accepted by Apple." }));
      })
      .catch((e: Error) => setTested((t) => ({ ...t, [name]: e.message })))
      .finally(() => setTesting(null));
  };
  const s = push.settings;
  const direct = usesHub(s);
  const paired = Object.values(machines)
    .filter((m) => !m.via)
    .map((m) => m.pairing.name);
  const hubs = [...new Set(Object.values(machines).flatMap((m) => (m.via ? [m.via.hub] : [])))];
  const selected = s.hub || (hubs.length === 1 ? hubs[0] : paired.length === 1 ? paired[0] : "");
  const name = applePush ? "Apple" : (list.find((d) => d.id === current)?.name ?? "the distributor");

  return (
    <ScrollView style={{ backgroundColor: c.bg }} contentContainerStyle={{ padding: 16, paddingBottom: 40 }}>
      {error && <Banner tone="error" text={error} />}
      <View style={[st.card, { backgroundColor: c.card }]}>
        {!applePush && (
          <Choice<"hub" | "unified">
            options={[
              { value: "hub", label: "Direct from Hub" },
              { value: "unified", label: "UnifiedPush" },
            ]}
            value={s.delivery}
            onChange={(delivery) => {
              if (delivery !== s.delivery) change({ delivery, on: false });
            }}
          />
        )}
        <Row
          label="Notifications"
          value={s.on}
          onChange={(on) => change(direct ? { on, hub: selected } : { on })}
          disabled={!s.on && !applePush && (direct ? !paired.includes(selected) : !current)}
        />
        <Text style={{ color: c.sec, fontSize: 14 }}>
          {direct ? (
            "Your phone listens to one paired Hub and creates alerts locally. Android shows an ongoing connection notification. This can use more battery."
          ) : applePush ? (
            "Apple delivers a generic alert when a chat needs your attention or finishes. Configure APNs on your paired Saturn server. Message content stays on your machines."
          ) : (
            <>
              Saturn tells you when a chat waits for you or is done, through UnifiedPush and a push server you pick, such as your own ntfy.
              Each message is encrypted for this phone, so the push server never reads it.
            </>
          )}
        </Text>
      </View>

      {direct && (
        <>
          <Label text="Notification Hub" />
          <View style={[st.card, { backgroundColor: c.card }]}>
            {paired.length ? (
              paired.map((n) => (
                <Button
                  key={n}
                  kind={selected === n ? "primary" : "plain"}
                  label={n + (hubs.includes(n) ? " · Hub" : "")}
                  onPress={() => change({ hub: n })}
                />
              ))
            ) : (
              <Text style={{ color: c.sec }}>Pair your Hub in Machines first.</Text>
            )}
            <Text style={{ color: c.sec }}>Enable hosting on the Hub to include its other environments. Use a private network or WSS.</Text>
            {s.on && (
              <>
                <Text accessibilityLiveRegion="polite" style={{ color: push.hubStatus === "Connected" ? c.green : c.sec }}>
                  {selected} · {push.hubStatus}
                </Text>
                {tested[selected] && <Text style={{ color: c.sec }}>{tested[selected]}</Text>}
                {push.hubStatus === "Connected" ? (
                  <Button kind="plain" label="Send a test from Hub" busy={testing === selected} onPress={() => test(selected)} />
                ) : (
                  <Button kind="plain" label="Reconnect" onPress={() => change({ on: true, hub: selected })} />
                )}
              </>
            )}
          </View>
        </>
      )}

      {!applePush && (
        <View style={[st.card, { backgroundColor: c.card, marginTop: 12 }]}>
          {push.blocked.length > 0 && <Banner tone="error" text={"Blocked by Android · " + push.blocked.join(", ")} />}
          <Button
            kind="plain"
            label="Test local notification"
            onPress={() => {
              setError(null);
              void localTest().catch((e: Error) => setError(e.message));
            }}
          />
          <Button kind="plain" label="Android settings" onPress={() => void Linking.openSettings()} />
        </View>
      )}

      {!direct && !applePush && list.length === 0 && (
        <View style={[st.card, { backgroundColor: c.card, marginTop: 12 }]}>
          <Text style={{ color: c.text, fontSize: 15 }}>
            Install a UnifiedPush distributor first. The ntfy app is one; point it at your own ntfy server or use ntfy.sh.
          </Text>
          <Button kind="plain" label="Find a distributor" onPress={() => void Linking.openURL(GUIDE)} />
        </View>
      )}

      {!direct && list.length > 1 && (
        <>
          <Label text="Delivered by" />
          <Choice
            options={list.map((d) => ({ value: d.id, label: d.name }))}
            value={current ?? ""}
            onChange={(id) => {
              pickDistributor(id);
              refresh();
            }}
          />
        </>
      )}

      {s.on && (
        <>
          <Label text="Tell me when" />
          <View style={[st.card, { backgroundColor: c.card }]}>
            <Row label="A chat waits for you" value={s.approvals} onChange={(approvals) => change({ approvals })} />
            <View style={[st.sep, { backgroundColor: c.sep }]} />
            <Row label="A chat is done" value={s.done} onChange={(done) => change({ done })} />
          </View>

          {!applePush && (
            <>
              <Label text="Privacy" />
              <View style={[st.card, { backgroundColor: c.card }]}>
                <Row label="Show chat titles and messages" value={s.previews} onChange={(previews) => change({ previews })} />
                <Text style={{ color: c.sec }}>
                  Off hides machine names, commands and replies on this phone. Updated servers also omit chat content after the phone
                  reconnects.
                </Text>
              </View>
            </>
          )}
          {!direct && (
            <>
              <Label text="Machines" />
              <View style={{ gap: 12 }}>
                {Object.values(machines)
                  .filter((m) => !m.via)
                  .map((m) => {
                    const n = m.pairing.name;
                    const status =
                      push.errors[n] ??
                      (push.confirmed[n]
                        ? m.conn === "open"
                          ? "Sends notifications to this phone."
                          : `Registered. ${n} is offline now.`
                        : m.conn !== "open"
                          ? `Registers when ${n} is online.`
                          : `Waiting for ${name}…`);
                    return (
                      <View key={n} style={[st.card, { backgroundColor: c.card }]}>
                        <Text style={{ color: c.text, fontSize: 17, fontWeight: "600" }}>{n}</Text>
                        <Text style={{ color: push.errors[n] ? c.red : c.sec, fontSize: 14 }}>{status}</Text>
                        {tested[n] && <Text style={{ color: c.sec, fontSize: 14 }}>{tested[n]}</Text>}
                        <Button
                          kind="plain"
                          label="Send a test"
                          busy={testing === n}
                          disabled={m.conn !== "open" || !push.confirmed[n]}
                          onPress={() => test(n)}
                        />
                      </View>
                    );
                  })}
                <Button kind="plain" label="Retry registration" onPress={() => change({ on: true })} />
              </View>
            </>
          )}
        </>
      )}
    </ScrollView>
  );
}

function Row(p: { label: string; value: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  const c = useColors();
  return (
    <View style={st.row}>
      <Text style={{ color: p.disabled ? c.ter : c.text, fontSize: 16, flex: 1 }}>{p.label}</Text>
      <Switch
        value={p.value}
        onValueChange={p.onChange}
        disabled={p.disabled}
        trackColor={{ true: c.acc, false: c.fill }}
        accessibilityLabel={p.label}
      />
    </View>
  );
}

const st = StyleSheet.create({
  card: { borderRadius: 14, padding: 14, gap: 10 },
  row: { flexDirection: "row", alignItems: "center", minHeight: 36 },
  sep: { height: StyleSheet.hairlineWidth },
});
