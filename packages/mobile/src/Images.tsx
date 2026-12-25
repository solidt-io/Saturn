import { useEffect, useState } from "react";
import { Image, Modal, Pressable, Text, View } from "react-native";
import type { ImageUpload } from "@saturn/protocol";
import { call } from "./store.ts";
import { useColors } from "./theme.ts";

/** The message a file is shown in. An agent may write a new picture over the old one, so each message keeps its own. */
export interface FileSource {
  machine: string;
  session: string;
  item: string;
}

/** Data URIs are big, so only the last few stay in memory. */
const MAX_KEPT = 24;
const RETRY_MS = 5000;
const kept = new Map<string, Promise<string>>();

function load(key: string, fetch: () => Promise<ImageUpload>): Promise<string> {
  const known = kept.get(key);
  if (known) return known;
  const uri = fetch().then((img) => `data:${img.mediaType};base64,${img.data}`);
  uri.catch(() => setTimeout(() => kept.delete(key), RETRY_MS));
  kept.set(key, uri);
  if (kept.size > MAX_KEPT) kept.delete(kept.keys().next().value!);
  return uri;
}

function Picture(p: { id: string; fetch: () => Promise<ImageUpload>; alt: string; width: number | "100%"; height: number }) {
  const c = useColors();
  const [uri, setUri] = useState<string | null>();
  const [open, setOpen] = useState(false);
  useEffect(() => {
    let active = true;
    load(p.id, p.fetch).then(
      (u) => active && setUri(u),
      () => active && setUri(null),
    );
    return () => {
      active = false;
    };
  }, [p.id]);
  if (uri === null) return <Text style={{ color: c.sec, fontSize: 13 }}>Image not found{p.alt ? `: ${p.alt}` : ""}</Text>;
  const size = { width: p.width, height: p.height, borderRadius: 8 };
  if (!uri) return <View style={[size, { backgroundColor: c.fill }]} />;
  return (
    <>
      <Pressable onPress={() => setOpen(true)} accessibilityRole="imagebutton" accessibilityLabel={p.alt || "Open image"}>
        <Image source={{ uri }} style={[size, { backgroundColor: c.fill }]} resizeMode={p.width === "100%" ? "contain" : "cover"} />
      </Pressable>
      <Modal visible={open} transparent animationType="fade" onRequestClose={() => setOpen(false)}>
        <Pressable onPress={() => setOpen(false)} accessibilityRole="button" accessibilityLabel="Close image" style={{ flex: 1, backgroundColor: "#000d" }}>
          <Image source={{ uri }} style={{ flex: 1 }} resizeMode="contain" />
        </Pressable>
      </Modal>
    </>
  );
}

export function FileImage({ from, path, alt }: { from: FileSource; path: string; alt: string }) {
  return (
    <Picture
      id={`${from.machine}:${from.session}:${from.item}:${path}`}
      fetch={() => call(from.machine, "images.file", { id: from.session, path })}
      alt={alt || path}
      width="100%"
      height={220}
    />
  );
}

export function StoredImages({ machine, ids }: { machine: string; ids: string[] }) {
  return (
    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
      {ids.map((id, i) => (
        <Picture key={i} id={`${machine}:${id}`} fetch={() => call(machine, "images.get", { id })} alt="" width={112} height={84} />
      ))}
    </View>
  );
}
