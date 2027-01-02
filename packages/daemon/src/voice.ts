import { execFileSync } from "node:child_process";
import { createWriteStream, existsSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { VoiceModelInfo, VoiceModelRole, VoiceModelsState } from "@saturn/protocol";
import type { SaturnPaths } from "./home.ts";

interface CatalogEntry {
  id: string;
  name: string;
  filename: string;
  description: string;
  sizeBytes: number;
  url: string;
  languages: string[];
  accuracy: { en: number; da: number; multi: number };
  speed: number;
  role?: VoiceModelRole;
}

const HF_BASE = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

export const VOICE_CATALOG: readonly CatalogEntry[] = [
  {
    id: "whisper-large-v3-turbo-q5_0",
    name: "Whisper Large v3 Turbo (Q5)",
    filename: "ggml-large-v3-turbo-q5_0.bin",
    description: "Best balance of speed and multilingual accuracy, strong on Danish and English.",
    sizeBytes: 574_041_195,
    url: `${HF_BASE}/ggml-large-v3-turbo-q5_0.bin`,
    languages: ["auto", "da", "en"],
    accuracy: { en: 96.4, da: 92.8, multi: 94.1 },
    speed: 14,
    role: "recommended",
  },
  {
    id: "whisper-large-v3-turbo",
    name: "Whisper Large v3 Turbo (Full)",
    filename: "ggml-large-v3-turbo.bin",
    description: "Full-precision turbo weights for highest accuracy without large-v3 latency.",
    sizeBytes: 1_624_555_275,
    url: `${HF_BASE}/ggml-large-v3-turbo.bin`,
    languages: ["auto", "da", "en"],
    accuracy: { en: 96.9, da: 93.6, multi: 94.8 },
    speed: 9,
    role: "accurate",
  },
  {
    id: "whisper-large-v3-q5_0",
    name: "Whisper Large v3 (Q5)",
    filename: "ggml-large-v3-q5_0.bin",
    description: "Maximum accuracy for accents, technical jargon and Danish/English code-switching.",
    sizeBytes: 1_081_140_203,
    url: `${HF_BASE}/ggml-large-v3-q5_0.bin`,
    languages: ["auto", "da", "en"],
    accuracy: { en: 97.1, da: 94.0, multi: 95.1 },
    speed: 5,
  },
  {
    id: "whisper-medium-q5_0",
    name: "Whisper Medium (Q5)",
    filename: "ggml-medium-q5_0.bin",
    description: "Solid multilingual accuracy with moderate memory footprint.",
    sizeBytes: 539_212_467,
    url: `${HF_BASE}/ggml-medium-q5_0.bin`,
    languages: ["auto", "da", "en"],
    accuracy: { en: 94.6, da: 88.5, multi: 90.8 },
    speed: 11,
  },
  {
    id: "whisper-small-q5_1",
    name: "Whisper Small (Q5)",
    filename: "ggml-small-q5_1.bin",
    description: "Compact and fast on CPU while staying accurate for everyday dictation.",
    sizeBytes: 190_085_487,
    url: `${HF_BASE}/ggml-small-q5_1.bin`,
    languages: ["auto", "da", "en"],
    accuracy: { en: 92.8, da: 83.2, multi: 86.9 },
    speed: 26,
    role: "faster",
  },
  {
    id: "whisper-base-q5_1",
    name: "Whisper Base (Q5)",
    filename: "ggml-base-q5_1.bin",
    description: "Lightweight model for quick English notes on low-power machines.",
    sizeBytes: 59_707_625,
    url: `${HF_BASE}/ggml-base-q5_1.bin`,
    languages: ["auto", "da", "en"],
    accuracy: { en: 89.2, da: 74.5, multi: 80.1 },
    speed: 48,
  },
  {
    id: "whisper-tiny-q5_1",
    name: "Whisper Tiny (Q5)",
    filename: "ggml-tiny-q5_1.bin",
    description: "Smallest possible footprint for instant drafts.",
    sizeBytes: 32_152_673,
    url: `${HF_BASE}/ggml-tiny-q5_1.bin`,
    languages: ["auto", "da", "en"],
    accuracy: { en: 84.5, da: 64.0, multi: 72.5 },
    speed: 80,
  },
];

interface DownloadState {
  progress: number;
  error?: string;
  active: boolean;
}

const downloads = new Map<string, DownloadState>();

function voiceRoot(paths: SaturnPaths): string {
  return join(paths.state, "voice");
}

function modelsDir(paths: SaturnPaths): string {
  return join(voiceRoot(paths), "models");
}

function activeFile(paths: SaturnPaths): string {
  return join(voiceRoot(paths), "active.json");
}

function readActiveId(paths: SaturnPaths): string | null {
  try {
    const raw = JSON.parse(readFileSync(activeFile(paths), "utf8")) as { id?: unknown };
    return typeof raw?.id === "string" && raw.id ? raw.id : null;
  } catch {
    return null;
  }
}

function writeActiveId(paths: SaturnPaths, id: string | null): void {
  mkdirSync(voiceRoot(paths), { recursive: true });
  writeFileSync(activeFile(paths), JSON.stringify({ id }, null, 2));
}

function modelFilePath(paths: SaturnPaths, entry: CatalogEntry): string {
  return join(modelsDir(paths), entry.filename);
}

function isDownloaded(paths: SaturnPaths, entry: CatalogEntry): boolean {
  const file = modelFilePath(paths, entry);
  if (!existsSync(file)) return false;
  try {
    return statSync(file).size > 1_000_000;
  } catch {
    return false;
  }
}

let whisperChecked: boolean | null = null;
export function hasWhisperCli(): boolean {
  if (whisperChecked !== null) return whisperChecked;
  try {
    execFileSync("whisper-cli", ["--help"], { stdio: "ignore", timeout: 5000 });
    whisperChecked = true;
  } catch (err) {
    const code = (err as NodeJS.ErrnoException)?.code;
    whisperChecked = code !== "ENOENT";
  }
  return whisperChecked;
}

export function resolveWhisperModelPath(paths: SaturnPaths): string | null {
  const selectedId = readActiveId(paths);
  if (selectedId) {
    const entry = VOICE_CATALOG.find((m) => m.id === selectedId);
    if (entry && isDownloaded(paths, entry)) return modelFilePath(paths, entry);
  }
  const env = process.env.SATURN_WHISPER_MODEL?.trim();
  if (env && existsSync(env)) return env;
  const fallback = VOICE_CATALOG.find((m) => isDownloaded(paths, m));
  return fallback ? modelFilePath(paths, fallback) : null;
}

export function listVoiceModels(paths: SaturnPaths): VoiceModelsState {
  const dir = modelsDir(paths);
  let active = readActiveId(paths);
  if (active) {
    const entry = VOICE_CATALOG.find((m) => m.id === active);
    if (!entry || !isDownloaded(paths, entry)) active = null;
  }
  const envOverride = process.env.SATURN_WHISPER_MODEL?.trim() || null;
  const models: VoiceModelInfo[] = VOICE_CATALOG.map((entry) => {
    const dl = downloads.get(entry.id);
    const downloaded = isDownloaded(paths, entry);
    return {
      id: entry.id,
      name: entry.name,
      filename: entry.filename,
      description: entry.description,
      sizeBytes: entry.sizeBytes,
      languages: entry.languages,
      accuracy: entry.accuracy,
      speed: entry.speed,
      ...(entry.role ? { role: entry.role } : {}),
      downloaded,
      active: downloaded && active === entry.id,
      ...(dl?.active ? { downloading: true, progress: dl.progress } : {}),
      ...(dl?.error ? { error: dl.error } : {}),
    };
  });
  return {
    active,
    envOverride,
    modelsDir: dir,
    whisperInstalled: hasWhisperCli(),
    models,
  };
}

export function selectVoiceModel(paths: SaturnPaths, id: string | null): VoiceModelsState {
  if (id === null) {
    writeActiveId(paths, null);
    return listVoiceModels(paths);
  }
  const entry = VOICE_CATALOG.find((m) => m.id === id);
  if (!entry) throw new Error(`Unknown voice model: ${id}`);
  if (!isDownloaded(paths, entry)) throw new Error(`Download ${entry.name} before selecting it`);
  writeActiveId(paths, entry.id);
  return listVoiceModels(paths);
}

export function removeVoiceModel(paths: SaturnPaths, id: string): VoiceModelsState {
  const entry = VOICE_CATALOG.find((m) => m.id === id);
  if (!entry) throw new Error(`Unknown voice model: ${id}`);
  rmSync(modelFilePath(paths, entry), { force: true });
  rmSync(modelFilePath(paths, entry) + ".part", { force: true });
  downloads.delete(entry.id);
  if (readActiveId(paths) === entry.id) writeActiveId(paths, null);
  return listVoiceModels(paths);
}

export function startVoiceModelDownload(paths: SaturnPaths, id: string): VoiceModelsState {
  const entry = VOICE_CATALOG.find((m) => m.id === id);
  if (!entry) throw new Error(`Unknown voice model: ${id}`);
  if (isDownloaded(paths, entry)) {
    if (!readActiveId(paths)) writeActiveId(paths, entry.id);
    return listVoiceModels(paths);
  }
  const existing = downloads.get(entry.id);
  if (existing?.active) return listVoiceModels(paths);

  mkdirSync(modelsDir(paths), { recursive: true });
  downloads.set(entry.id, { active: true, progress: 0 });

  void (async () => {
    const dest = modelFilePath(paths, entry);
    const part = `${dest}.part`;
    try {
      const res = await fetch(entry.url, { redirect: "follow" });
      if (!res.ok || !res.body) throw new Error(`Download failed with HTTP ${res.status}`);
      const total = Number(res.headers.get("content-length")) || entry.sizeBytes;
      let received = 0;
      const out = createWriteStream(part);
      const reader = res.body.getReader();
      try {
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          if (value) {
            received += value.byteLength;
            if (!out.write(value)) {
              await new Promise<void>((resolve) => out.once("drain", resolve));
            }
            downloads.set(entry.id, { active: true, progress: Math.min(99, Math.round((received / Math.max(1, total)) * 100)) });
          }
        }
      } finally {
        await new Promise<void>((resolve, reject) => out.end((err?: Error | null) => (err ? reject(err) : resolve())));
      }
      renameSync(part, dest);
      downloads.delete(entry.id);
      if (!readActiveId(paths)) writeActiveId(paths, entry.id);
    } catch (err) {
      rmSync(part, { force: true });
      downloads.set(entry.id, { active: false, progress: 0, error: err instanceof Error ? err.message : String(err) });
    }
  })();

  return listVoiceModels(paths);
}
