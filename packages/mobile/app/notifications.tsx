import { useEffect, useState } from "react";
import { AppState, Linking, ScrollView, StyleSheet, Switch, Text, View } from "react-native";
import { applePush, distributor, distributors, pickDistributor, pushSupported, sendTest, setPush, usePush } from "../src/push.ts";
import type { Distributor } from "../modules/saturn-push/index.ts";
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

  if (!pushSupported) {
    return (
      <View style={{ flex: 1, padding: 24, backgroundColor: c.bg }}>
        <Text style={{ color: c.sec, fontSize: 16 }}>Notifications are unavailable on this platform.</Text>
      </View>
    );
  }

  const change = (next: Parameters<typeof setPush>[0]) => {
    setError(null);
    setPush(next)
      .catch((e: Error) => setError(e.message))
      .finally(refresh);
  };
  const test = (name: string) => {
    setTesting(name);
    sendTest(name)
      .then(() => setTested((t) => ({ ...t, [name]: "Sent. It should show in a moment." })))
      .catch((e: Error) => setTested((t) => ({ ...t, [name]: e.message })))
      .finally(() => setTesting(null));
  };
  const s = push.settings;
  const name = applePush ? "Apple" : (list.find((d) => d.id === current)?.name ?? "the distributor");

  return (
    <ScrollView style={{ backgroundColor: c.bg }} contentContainerStyle={{ padding: 16, paddingBottom: 40 }}>
      {error && <Banner tone="error" text={error} />}
      <View style={[st.card, { backgroundColor: c.card }]}>
        <Row label="Notifications" value={s.on} onChange={(on) => change({ on })} disabled={!applePush && !current && !s.on} />
        <Text style={{ color: c.sec, fontSize: 14 }}>
          {applePush ? (
            "Apple delivers a generic alert when a chat needs your attention or finishes. Configure APNs on your paired Saturn server. Message content stays on your machines."
          ) : (
            <>
              Saturn tells you when a chat waits for you or is done, through UnifiedPush and a push server you pick, such as your own ntfy. Each
              message is encrypted for this phone, so the push server never reads it.
            </>
          )}
        </Text>
      </View>

      {!applePush && list.length === 0 && (
        <View style={[st.card, { backgroundColor: c.card, marginTop: 12 }]}>
          <Text style={{ color: c.text, fontSize: 15 }}>
            Install a UnifiedPush distributor first. The ntfy app is one; point it at your own ntfy server or use ntfy.sh.
          </Text>
          <Button kind="plain" label="Find a distributor" onPress={() => void Linking.openURL(GUIDE)} />
        </View>
      )}

      {list.length > 1 && (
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
                  Off hides machine names, commands and replies on this phone. Updated servers also omit chat content after the phone reconnects.
                </Text>
              </View>
            </>
          )}
          <Label text="Machines" />
          <View style={{ gap: 12 }}>
            {Object.values(machines)
              .filter((m) => !m.via)
              .map((m) => {
                const n = m.pairing.name;
                const e = push.endpoints[n];
                const status =
                  push.errors[n] ??
                  (s.sent[n] && e?.url === s.sent[n]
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
                    <Button kind="plain" label="Send a test" busy={testing === n} disabled={m.conn !== "open" || !e?.url} onPress={() => test(n)} />
                  </View>
                );
              })}
          </View>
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
