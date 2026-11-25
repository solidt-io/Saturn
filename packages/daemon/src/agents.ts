import { accessSync, constants } from "node:fs";
import { delimiter, isAbsolute, join } from "node:path";
import type { AgentDef } from "@saturn/protocol";
import { splitWords } from "./argv.ts";

export function agentBinary(run: string): string | null {
  let words: string[];
  try {
    words = splitWords(run);
  } catch {
    return null;
  }
  let i = 0;
  if (words[i] === "env") {
    i++;
    while (words[i]?.startsWith("-")) i += /^-[uCS]$|^--(unset|chdir|split-string)$/.test(words[i]) ? 2 : 1;
  }
  while (words[i] !== undefined && /^\w+=/.test(words[i])) i++;
  return words[i] ?? null;
}

function executable(file: string): boolean {
  try {
    accessSync(file, constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

export function onPath(bin: string, path: string = process.env.PATH ?? ""): boolean {
  if (bin.includes("/")) return executable(isAbsolute(bin) ? bin : join(process.cwd(), bin));
  return path.split(delimiter).some((dir) => dir !== "" && executable(join(dir, bin)));
}

export function withInstalled(agents: AgentDef[], path?: string): AgentDef[] {
  return agents.map((a) => {
    const bin = agentBinary(a.run);
    return { ...a, installed: bin !== null && onPath(bin, path) };
  });
}
