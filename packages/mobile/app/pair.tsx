import { useEffect, useRef, useState } from "react";
import { Linking, ScrollView, StyleSheet, Text, TextInput, View } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import { CameraView, useCameraPermissions } from "expo-camera";
import * as Clipboard from "expo-clipboard";
import { parsePairLink } from "../src/pairing.ts";
import { pair } from "../src/store.ts";
import { mono, useColors } from "../src/theme.ts";
import { Banner, Button, HeaderButton, Label } from "../src/ui.tsx";

/** Opened from the QR code's saturn://pair link with url and token, or by hand to scan or type them. */
export default function Pair() {
  const c = useColors();
  const params = useLocalSearchParams<{ url?: string; token?: string }>();
  const [url, setUrl] = useState(params.url ?? "");
  const [token, setToken] = useState(params.token ?? "");
  const [scanning, setScanning] = useState(!params.url);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [perm, ask] = useCameraPermissions();
  const seen = useRef(false);

  const go = async (u: string, t: string) => {
    setBusy(true);
    setError(null);
    try {
      await pair(u.trim(), t.trim());
      router.dismissTo("/");
    } catch (e) {
      setError(`Could not reach saturnd at ${u.trim()}: ${(e as Error).message}`);
      setBusy(false);
      seen.current = false;
    }
  };

  useEffect(() => {
    if (params.url && params.token) void go(params.url, params.token);
  }, [params.url, params.token]);

  const fromLink = (text: string): boolean => {
    const link = parsePairLink(text);
    if (!link) return false;
    setUrl(link.url);
    setToken(link.token);
    setScanning(false);
    void go(link.url, link.token);
    return true;
  };

  return (
    <View style={{ flex: 1, backgroundColor: c.bg }}>
      <Stack.Screen options={{ headerLeft: () => <HeaderButton label="Cancel" onPress={() => router.back()} /> }} />
      {error && <Banner tone="error" text={error} />}
      <ScrollView contentContainerStyle={{ padding: 16, gap: 12, paddingBottom: 48 }} keyboardShouldPersistTaps="handled">
        <Text style={{ color: c.sec, fontSize: 15, lineHeight: 21 }}>
          Open Settings › Phone in Saturn on your computer, or run <Text style={{ fontFamily: mono, color: c.text }}>saturn pair</Text> on the machine
          with saturnd. The phone must reach it, for example over Tailscale.
        </Text>
        {scanning &&
          (perm?.granted ? (
            <View style={[s.camera, { borderColor: c.sep }]}>
              <CameraView
                style={StyleSheet.absoluteFill}
                facing="back"
                barcodeScannerSettings={{ barcodeTypes: ["qr"] }}
                onBarcodeScanned={({ data }) => {
                  if (seen.current || busy) return;
                  if (fromLink(data)) seen.current = true;
                  else setError("That code is not a Saturn pairing code.");
                }}
              />
            </View>
          ) : (
            <Button
              label={perm?.canAskAgain === false ? "Allow the camera in Settings" : "Scan the code"}
              onPress={() => void (perm?.canAskAgain === false ? Linking.openSettings() : ask())}
            />
          ))}
        <Button
          kind="plain"
          label="Paste the link"
          onPress={() =>
            void Clipboard.getStringAsync().then((t) => {
              if (!fromLink(t)) setError("The clipboard has no saturn://pair link.");
            })
          }
        />
        <Label text="Or type it in" />
        <TextInput
          value={url}
          onChangeText={setUrl}
          placeholder="ws://thor:7317"
          placeholderTextColor={c.ter}
          autoCapitalize="none"
          autoCorrect={false}
          keyboardType="url"
          style={[s.field, { color: c.text, backgroundColor: c.card, borderColor: c.sep }]}
          accessibilityLabel="Address"
        />
        <TextInput
          value={token}
          onChangeText={setToken}
          placeholder="Token (saturn token shows it)"
          placeholderTextColor={c.ter}
          autoCapitalize="none"
          autoCorrect={false}
          secureTextEntry
          style={[s.field, { color: c.text, backgroundColor: c.card, borderColor: c.sep }]}
          accessibilityLabel="Token"
        />
        <Button label="Pair" busy={busy} disabled={!/^wss?:\/\/./.test(url.trim()) || !token.trim()} onPress={() => void go(url, token)} />
      </ScrollView>
    </View>
  );
}

const s = StyleSheet.create({
  camera: { height: 280, borderRadius: 16, overflow: "hidden", borderWidth: StyleSheet.hairlineWidth },
  field: { borderRadius: 12, borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 12, paddingVertical: 12, fontSize: 16 },
});
