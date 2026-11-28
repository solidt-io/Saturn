import { ActivityIndicator, Pressable, StyleSheet, Text, View } from "react-native";
import { useColors } from "./theme.ts";

export function HeaderButton(p: { label: string; onPress: () => void; disabled?: boolean; bold?: boolean }) {
  const c = useColors();
  return (
    <Pressable onPress={p.onPress} disabled={p.disabled} hitSlop={10} accessibilityRole="button">
      <Text style={{ color: p.disabled ? c.ter : c.acc, fontSize: 17, fontWeight: p.bold ? "600" : "400" }}>{p.label}</Text>
    </Pressable>
  );
}

export function Button(p: { label: string; onPress: () => void; kind?: "primary" | "plain" | "danger"; disabled?: boolean; busy?: boolean }) {
  const c = useColors();
  const kind = p.kind ?? "primary";
  const bg = kind === "primary" ? c.acc : c.fill;
  const fg = kind === "primary" ? c.onAcc : kind === "danger" ? c.red : c.text;
  return (
    <Pressable
      onPress={p.onPress}
      disabled={p.disabled || p.busy}
      accessibilityRole="button"
      style={({ pressed }) => [s.button, { backgroundColor: bg, opacity: p.disabled ? 0.45 : pressed ? 0.75 : 1 }]}
    >
      {p.busy ? <ActivityIndicator color={fg} /> : <Text style={{ color: fg, fontSize: 16, fontWeight: "600" }}>{p.label}</Text>}
    </Pressable>
  );
}

export function Banner(p: { text: string; tone: "info" | "error" }) {
  const c = useColors();
  return (
    <View style={[s.banner, { backgroundColor: p.tone === "error" ? c.red + "22" : c.fill }]} accessibilityRole="alert">
      <Text style={{ color: p.tone === "error" ? c.red : c.sec, fontSize: 14 }}>{p.text}</Text>
    </View>
  );
}

/** One of a few options, as a row of pills. */
export function Choice<T extends string>(p: { options: { value: T; label: string }[]; value: T; onChange: (v: T) => void }) {
  const c = useColors();
  return (
    <View style={s.choice}>
      {p.options.map((o) => {
        const on = o.value === p.value;
        return (
          <Pressable
            key={o.value}
            onPress={() => p.onChange(o.value)}
            accessibilityRole="radio"
            accessibilityState={{ selected: on }}
            style={[s.pill, { backgroundColor: on ? c.acc : c.fill }]}
          >
            <Text style={{ color: on ? c.onAcc : c.text, fontSize: 15 }}>{o.label}</Text>
          </Pressable>
        );
      })}
    </View>
  );
}

export function Label(p: { text: string }) {
  const c = useColors();
  return <Text style={[s.label, { color: c.sec }]}>{p.text}</Text>;
}

const s = StyleSheet.create({
  button: { borderRadius: 12, paddingVertical: 13, paddingHorizontal: 22, alignItems: "center", justifyContent: "center", minHeight: 48 },
  banner: { paddingHorizontal: 16, paddingVertical: 9 },
  choice: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  pill: { borderRadius: 18, paddingVertical: 8, paddingHorizontal: 14 },
  label: { fontSize: 13, fontWeight: "600", textTransform: "uppercase", letterSpacing: 0.4, marginTop: 18, marginBottom: 8 },
});
