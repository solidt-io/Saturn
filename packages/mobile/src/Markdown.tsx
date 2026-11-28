import { memo } from "react";
import type { ReactNode } from "react";
import { Linking, ScrollView, StyleSheet, Text, View } from "react-native";
import { blocks, spans } from "@saturn/protocol/markdown";
import type { Block, Span } from "@saturn/protocol/markdown";
import { mono, useColors } from "./theme.ts";
import type { Colors } from "./theme.ts";

function inline(text: string, c: Colors): ReactNode[] {
  const draw = (s: Span, i: number): ReactNode => {
    switch (s.t) {
      case "text":
        return s.text;
      case "code":
        return (
          <Text key={i} style={{ fontFamily: mono, backgroundColor: c.fill, fontSize: 14 }}>
            {s.text}
          </Text>
        );
      case "strong":
        return (
          <Text key={i} style={{ fontWeight: "700" }}>
            {s.kids.map(draw)}
          </Text>
        );
      case "em":
        return (
          <Text key={i} style={{ fontStyle: "italic" }}>
            {s.kids.map(draw)}
          </Text>
        );
      case "link":
        return (
          <Text key={i} style={{ color: c.acc }} onPress={() => /^https?:/.test(s.href) && void Linking.openURL(s.href)}>
            {s.kids.map(draw)}
          </Text>
        );
    }
  };
  return spans(text).map(draw);
}

function block(b: Block, i: number, c: Colors): ReactNode {
  const body = { color: c.text, fontSize: 16, lineHeight: 23 };
  switch (b.t) {
    case "code":
      return (
        <ScrollView key={i} horizontal style={[s.code, { backgroundColor: c.code, borderColor: c.sep }]} contentContainerStyle={{ padding: 10 }}>
          <Text selectable style={{ fontFamily: mono, fontSize: 13, lineHeight: 19, color: c.text }}>
            {b.text}
          </Text>
        </ScrollView>
      );
    case "h":
      return (
        <Text key={i} style={[body, { fontWeight: "700", fontSize: b.level === 1 ? 21 : b.level === 2 ? 19 : 17, marginTop: 4 }]}>
          {inline(b.text, c)}
        </Text>
      );
    case "hr":
      return <View key={i} style={{ height: StyleSheet.hairlineWidth, backgroundColor: c.sep, marginVertical: 6 }} />;
    case "list":
      return (
        <View key={i} style={{ gap: 4 }}>
          {b.items.map((it, j) => (
            <View key={j} style={{ flexDirection: "row", gap: 8 }}>
              <Text style={[body, { color: c.sec, minWidth: b.ordered ? 20 : 10 }]}>{b.ordered ? `${j + 1}.` : "•"}</Text>
              <Text selectable style={[body, { flex: 1 }]}>
                {inline(it, c)}
              </Text>
            </View>
          ))}
        </View>
      );
    case "quote":
      return (
        <View key={i} style={{ borderLeftWidth: 3, borderLeftColor: c.fill, paddingLeft: 10 }}>
          <Text selectable style={[body, { color: c.sec }]}>
            {inline(b.text, c)}
          </Text>
        </View>
      );
    case "table":
      return (
        <ScrollView key={i} horizontal style={[s.code, { borderColor: c.sep }]}>
          <View>
            {[b.head, ...b.rows].map((r, j) => (
              <View key={j} style={{ flexDirection: "row", borderTopWidth: j ? StyleSheet.hairlineWidth : 0, borderColor: c.sep }}>
                {r.map((cell, k) => (
                  <Text key={k} style={[body, { fontSize: 14, minWidth: 90, maxWidth: 220, padding: 6, fontWeight: j ? "400" : "600" }]}>
                    {inline(cell, c)}
                  </Text>
                ))}
              </View>
            ))}
          </View>
        </ScrollView>
      );
    case "p":
      return (
        <Text key={i} selectable style={body}>
          {inline(b.text, c)}
        </Text>
      );
  }
}

export const Markdown = memo(function Markdown(p: { text: string }) {
  const c = useColors();
  return <View style={{ gap: 10 }}>{blocks(p.text).map((b, i) => block(b, i, c))}</View>;
});

const s = StyleSheet.create({
  code: { borderRadius: 8, borderWidth: StyleSheet.hairlineWidth, flexGrow: 0 },
});
