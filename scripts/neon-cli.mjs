import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { parseEnv } from "node:util";

const [, , action, ...args] = process.argv;
const file = [".env.local", ".env"].find(existsSync);
const local = file ? parseEnv(readFileSync(file, "utf8")) : {};
const env = { ...process.env };
const windows = process.platform === "win32";
const user = env.YGG_WSL_USER || local.YGG_WSL_USER;
const wsl = user ? ["-u", user] : [];
if (windows) {
  const forward = ["YGG_USER", "YGG_AGENT_NAME"].filter(key => env[key]);
  env.WSLENV = [env.WSLENV, ...forward.map(key => key + "/u")].filter(Boolean).join(":");
}

// Keep repository credentials out of ordinary commands. ygg reads the
// restricted runtime connection from the user's own configuration.
if (action === "migrate") {
  const direct = env.DATABASE_URL_UNPOOLED || local.DATABASE_URL_UNPOOLED;
  if (!direct) throw new Error("Run neon deploy to pull DATABASE_URL_UNPOOLED");
  const url = URL.parse(direct);
  if (!url || !["postgres:", "postgresql:"].includes(url.protocol) ||
      !url.hostname.endsWith(".neon.tech") || url.hostname.includes("-pooler.")) {
    throw new Error("Expected a direct Neon endpoint");
  }
  // SQLx rejects libpq's channel_binding option. Verify the server identity.
  url.searchParams.delete("channel_binding");
  url.searchParams.set("sslmode", "verify-full");
  env.YGG_DATABASE_OWNER_URL = url.href;
  env.WSLENV = [env.WSLENV, "YGG_DATABASE_OWNER_URL/u"].filter(Boolean).join(":");
}

const build = action === "build";
const commandArgs = build ? ["build", "--locked"]
  : action === "migrate" ? ["migrate"] : args.length ? args : ["status"];
const target = env.CARGO_TARGET_DIR || "target";
const result = windows
  ? spawnSync("wsl.exe", [...wsl, "--exec", "bash", "-lc",
      build ? 'exec cargo build --locked --target-dir "$HOME/.cache/ygg-target"'
            : 'exec "$HOME/.cache/ygg-target/debug/ygg" "$@"',
      "ygg", ...commandArgs], { env, stdio: "inherit" })
  : spawnSync(build ? "cargo" : target + "/debug/ygg", commandArgs, { env, stdio: "inherit" });
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
