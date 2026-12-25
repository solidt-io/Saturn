import { useEffect, useState } from "react";
import { useIsFocused } from "expo-router/react-navigation";
import { Button } from "../src/ui.tsx";
import { Alert, FlatList, Pressable, Text } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import type { HistoryEntry, Result } from "@saturn/protocol";
import { Assistant, UserBubble } from "../src/chat.tsx";
import { call } from "../src/store.ts";
import { useColors } from "../src/theme.ts";

export default function History() {
  const { hub, environment, session } = useLocalSearchParams<{ hub: string; environment: string; session?: string }>();
  const c = useColors();
  const [entries, setEntries] = useState<HistoryEntry[]>();
  const [chat, setChat] = useState<Result<"hub.history.read">>();
  const [error, setError] = useState("");
  const focused = useIsFocused();
  const [refresh, setRefresh] = useState(0);
  function change(id: string, excluded: boolean) {
    Alert.alert(
      excluded ? "Delete this Hub copy?" : "Resume saving this chat?",
      excluded
        ? "The original stays on " + environment + ". The Hub will keep the session id to skip future copies on this connection."
        : "The Hub can copy this conversation again when " + environment + " is online.",
      [
        { text: "Cancel", style: "cancel" },
        {
          text: excluded ? "Delete and exclude" : "Resume saving",
          style: excluded ? "destructive" : "default",
          onPress: async () => {
            try {
              await call(hub, "hub.history.exclude", { name: environment, session: id, excluded });
              if (excluded) {
                setChat(undefined);
                router.back();
              } else setRefresh((n) => n + 1);
            } catch (e) {
              Alert.alert("Could not change saved chats", String(e));
            }
          },
        },
      ],
    );
  }
  useEffect(() => {
    if (!focused) return;
    let active = true;
    setError("");
    setEntries(undefined);
    setChat(undefined);
    const request = session
      ? call(hub, "hub.history.read", { name: environment, session }).then((data) => active && setChat(data))
      : call(hub, "hub.history.list", { name: environment, includeExcluded: true }).then((data) => active && setEntries(data));
    request.catch((e) => active && setError(String(e)));
    return () => {
      active = false;
    };
  }, [hub, environment, session, focused, refresh]);
  const content = { padding: 16, gap: 16 };
  return (
    <>
      <Stack.Screen options={{ title: session ? environment : "Saved chats" }} />
      {error || (!entries && !chat) ? (
        <Text style={{ color: error ? c.red : c.sec, padding: 16 }}>{error || "Loading…"}</Text>
      ) : chat ? (
        <FlatList
          data={chat.items}
          contentContainerStyle={content}
          ListFooterComponent={<Button kind="plain" label="Delete Hub copy" onPress={() => session && change(session, true)} />}
          ListHeaderComponent={<Text style={{ color: c.sec }}>Read only · Saved {new Date(chat.at).toLocaleString()}</Text>}
          renderItem={({ item }) =>
            item.kind === "user" ? <UserBubble item={item} /> : item.kind === "assistant" ? <Assistant text={item.text} /> : null
          }
        />
      ) : (
        <FlatList
          data={entries}
          ListHeaderComponent={<Button kind="plain" label="Refresh saved chats" onPress={() => setRefresh(n => n + 1)} />}
          contentContainerStyle={content}
          ListEmptyComponent={
            <Text style={{ color: c.sec }}>
              No saved chats from {environment}. Enable private chat history on {hub} to save completed conversations.
            </Text>
          }
          renderItem={({ item }) => (
            <Pressable
              accessibilityRole="button"
              style={{ backgroundColor: c.card, padding: 14, borderRadius: 14, gap: 6 }}
              onPress={() =>
                item.excluded ? change(item.id, false) : router.push({ pathname: "/history", params: { hub, environment, session: item.id } })
              }
            >
              <Text numberOfLines={2} style={{ color: c.text, fontSize: 17 }}>
                {item.title || item.id}
              </Text>
              <Text style={{ color: c.sec }}>{item.excluded ? "Excluded · Resume saving" : new Date(item.at).toLocaleString()}</Text>
            </Pressable>
          )}
        />
      )}
    </>
  );
}
