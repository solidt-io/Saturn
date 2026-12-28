import { Alert, FlatList, Pressable, StyleSheet, Text, View } from "react-native";
import { Stack, router } from "expo-router";
import { forget, pushSummary, pushSupported, usePush } from "../src/push.ts";
import { repository } from "../src/githubUpdates.ts";
import { connected, canAutomate, setAutomatic, installedBuild, useUpdates, chooseUpdates, checkUpdates, installUpdate } from "../src/updates.ts";
import { useStore } from "../src/store.ts";
import { useColors, usePreference, chooseTheme, type ThemePreference } from "../src/theme.ts";
import { Button, Choice, HeaderButton } from "../src/ui.tsx";

export default function Machines() {
  const c = useColors();
  const theme = usePreference();
  const machines = useStore((s) => s.machines);
  const updates = useUpdates();
  const list = Object.values(machines);
  const notificationStatus = pushSummary(usePush());
  return (
    <View style={{ flex: 1, backgroundColor: c.bg }}>
      <Stack.Screen options={{ headerRight: () => <HeaderButton label="Pair" onPress={() => router.push("/pair")} /> }} />
      <FlatList
        data={list}
        keyExtractor={(m) => m.pairing.name}
        contentContainerStyle={{ padding: 16, gap: 12 }}
        ListHeaderComponent={
          <View style={{ gap: 12 }}>
            <View style={[s.card, { backgroundColor: c.card, gap: 12 }]}>
              <Text style={{ color: c.text, fontSize: 17 }}>Appearance</Text>
              <Choice<ThemePreference> value={theme} options={[{value:"dark",label:"Dark"},{value:"light",label:"Light"},{value:"system",label:"System"}]}
                onChange={value => void chooseTheme(value).catch(e=>Alert.alert("Could not save theme",String(e)))}/>
            </View>
            {!!installedBuild && (
              <View style={[s.card, { backgroundColor: c.card }]}>
                <Text style={{ color: c.text, fontSize: 17 }}>Android updates · Build {installedBuild}</Text>
                <Text style={{ color: c.sec }}>
                  {updates.source
                    ? updates.source.name + " · " + updates.message
                    : "Choose GitHub Releases or a paired server below."}
                </Text>
                {!updates.source?.github && (
                  <Button kind="plain" label="Use GitHub Releases" disabled={updates.busy} onPress={() =>
                    Alert.alert("Download from GitHub?", "Check " + repository + " hourly while Saturn is open, including on mobile data. Install updates manually or enable automatic installation separately.", [
                      { text: "Cancel", style: "cancel" },
                      { text: "Enable", onPress: () => void chooseUpdates(undefined, true) },
                    ])
                  } />
                )}
                {updates.source?.github && <Button kind="plain" disabled={updates.busy}
                  label={updates.source.nightly ? "Switch to Stable" : "Try Nightly"}
                  onPress={() => {
                    if (updates.source?.nightly) void chooseUpdates(undefined, true);
                    else Alert.alert("Switch to Nightly?", "Nightly builds may break. Android cannot downgrade. Switching back waits for a newer stable build.", [
                      { text: "Cancel", style: "cancel" },
                      { text: "Switch", onPress: () => void chooseUpdates(undefined, true, true) },
                    ]);
                  }} />}
                {!!updates.source && (
                  <>
                    {updates.ready && (
                      <Button label={"Install build " + updates.ready.versionCode} disabled={updates.busy} onPress={() => void installUpdate()} />
                    )}
                    <Button
                      label="Check now"
                      kind="plain"
                      busy={updates.busy}
                      disabled={!connected(updates.source)}
                      onPress={() => void checkUpdates(true)}
                    />
                    {canAutomate && (
                      <Button
                        kind="plain"
                        disabled={updates.busy}
                        label={updates.source.automatic ? "Disable automatic installation" : "Enable automatic installation"}
                        onPress={() =>
                          updates.source?.automatic
                            ? void setAutomatic(false)
                            : Alert.alert(
                                "Install when you leave Saturn?",
                                "When a signed update is ready, Saturn will ask Android to install it in the background. This can close the app and discard unsent drafts. Android may still require confirmation.",
                                [
                                  { text: "Cancel", style: "cancel" },
                                  { text: "Enable", onPress: () => void setAutomatic(true) },
                                ],
                              )
                        }
                      />
                    )}
                    <Button label="Turn off updates" kind="plain" disabled={updates.busy} onPress={() => void chooseUpdates()} />
                  </>
                )}
              </View>
            )}
            {pushSupported ? (
              <Pressable
                onPress={() => router.push("/notifications")}
                accessibilityRole="button"
                style={({ pressed }) => [s.card, s.link, { backgroundColor: c.card, opacity: pressed ? 0.7 : 1 }]}
              >
                <Text style={{ color: c.text, fontSize: 17, flex: 1 }}>Notifications</Text>
                <Text style={{ color: c.sec, fontSize: 15 }}>{notificationStatus} ›</Text>
              </Pressable>
            ) : undefined}
          </View>
        }
        ListEmptyComponent={<Text style={{ color: c.sec, textAlign: "center", padding: 24 }}>No machines yet.</Text>}
        renderItem={({ item: m }) => {
          const state = m.conn === "open" ? "Connected" : m.conn === "connecting" ? "Connecting…" : (m.error ?? "Offline");
          return (
            <View style={[s.card, { backgroundColor: c.card }]}>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
                <View style={[s.dot, { backgroundColor: m.conn === "open" ? c.green : m.conn === "connecting" ? c.orange : c.red }]} />
                <Text style={{ color: c.text, fontSize: 17, fontWeight: "600", flex: 1 }}>{m.pairing.name}</Text>
                {m.hello && <Text style={{ color: c.ter, fontSize: 13 }}>saturnd {m.hello.version}</Text>}
              </View>
              <Text selectable style={{ color: c.sec, fontSize: 14 }}>
                {m.pairing.url}
              </Text>
              <Text style={{ color: m.conn === "open" ? c.sec : c.red, fontSize: 14 }}>{state}</Text>
              <Button
                kind="plain"
                label="Usage"
                disabled={m.conn !== "open"}
                onPress={() => router.push({ pathname: "/usage", params: { machine: m.pairing.name } })}
              />
              {!m.via && (
                <Button
                  kind="plain"
                  label="Shared tasks"
                  disabled={m.conn !== "open"}
                  onPress={() => router.push({ pathname: "/issues", params: { hub: m.pairing.name } })}
                />
              )}
              {!!installedBuild && !m.via && updates.source?.url !== m.pairing.url && (
                <Button
                  kind="plain"
                  label="Use for Android updates"
                  disabled={updates.busy || m.conn !== "open"}
                  onPress={() =>
                    Alert.alert(
                      "Download Saturn updates?",
                      "Automatically download signed builds from " +
                        m.pairing.name +
                        " while Saturn is open, including on mobile data. You choose when to install.",
                      [
                        { text: "Cancel", style: "cancel" },
                        { text: "Enable", onPress: () => void chooseUpdates(m.pairing.name) },
                      ],
                    )
                  }
                />
              )}
              {m.via ? (
                <Button label="Saved chats" onPress={() => router.push({ pathname: "/history", params: { ...m.via } })} />
              ) : (
                <Button
                  kind="danger"
                  label="Forget"
                  onPress={() =>
                    Alert.alert(`Forget ${m.pairing.name}?`, "The phone drops its token. Pair again from Settings › Phone or with saturn pair.", [
                      { text: "Cancel", style: "cancel" },
                      { text: "Forget", style: "destructive", onPress: () => void forget(m.pairing.name) },
                    ])
                  }
                />
              )}
            </View>
          );
        }}
      />
    </View>
  );
}

const s = StyleSheet.create({
  card: { borderRadius: 14, padding: 14, gap: 8 },
  dot: { width: 9, height: 9, borderRadius: 5 },
  link: { flexDirection: "row", alignItems: "center" },
});
