/** Detached `saturn update --apply` / `--apply-rollback` for the Bun daemon. */
import { saturnPaths } from "./home.ts";
import { applyLocal, apply, parseChannel, rollback, updateSettings } from "./updates.ts";
import { readConfig } from "./config.ts";

const paths = saturnPaths();
const args = process.argv.slice(2);

try {
  if (args[0] === "update" && args[1] === "--local") {
    if (args.length > 3 || args[2]?.startsWith("-")) throw new Error("usage: saturn update --local [dir]");
    const restarted = applyLocal(paths, args[2] ?? process.cwd());
    console.log(restarted ? "Installed and restarted saturnd." : "Installed. Restart saturnd to switch.");
    console.log("Reopen Saturn to load the new desktop.");
  } else if (args[0] === "update" && args[1] === "--apply-rollback") {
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
