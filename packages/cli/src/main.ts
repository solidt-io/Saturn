import { ctxFromEnv, run } from "./cli.ts";

const argv = process.argv.slice(2);
try {
  const code = await run(argv, ctxFromEnv(), process.stdout);
  process.exit(code);
} catch (e) {
  const message = e instanceof Error ? e.message : String(e);
  console.error(`saturn: ${message}`);
  process.exit(1);
}
