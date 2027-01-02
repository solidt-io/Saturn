/** Detached `saturn update --apply` / `--apply-rollback` for the Bun daemon. */
import { saturnPaths } from "./home.ts";
import { apply, parseChannel, rollback, updateSettings } from "./updates.ts";
import { readConfig } from "./config.ts";

const paths = saturnPaths();
const args = process.argv.slice(2);

try {
  if (args[0] === "update" && args[1] === "--apply-rollback") {
    rollback(paths);
  } else if (args[0] === "update" && args[1] === "--apply") {
    const channel = parseChannel(args.slice(2).join(" "));
    const repo = updateSettings(readConfig(paths)).repo;
    apply(paths, repo, channel);
  } else {
    console.error("usage: update --apply <channel> | update --apply-rollback");
    process.exit(2);
  }
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
}
