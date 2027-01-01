// Windows host adapter for the WSL ygg binary. Never forward prompts or transcripts.
import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { homedir, hostname } from "node:os";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";

const clients = {
  claude: [process.env.CLAUDE_CONFIG_DIR || join(homedir(), ".claude"), "settings.json"],
  codex: [process.env.CODEX_HOME || join(homedir(), ".codex"), "hooks.json"],
};
const events = ["SessionStart", "UserPromptSubmit", "Stop"];
const [action, client] = process.argv.slice(2);
const read = path => readFileSync(path, "utf8");
const safe = value => value.toLowerCase().replace(/[^a-z0-9_-]/g, "-").slice(0, 50);

function publish(path, content) {
  if (existsSync(path) && read(path) === content) return;
  const tmp = path + "." + randomUUID();
  writeFileSync(tmp, content, { flag: "wx", mode: 0o600 });
  renameSync(tmp, path);
}

function configure(which) {
  const [root, file] = clients[which];
  const path = join(root, file);
  const script = join(root, "ygg", "ygg-hooks.mjs");
  if (action === "remove" && !existsSync(path)) return;
  const original = existsSync(path) ? read(path) : "{}";
  const settings = JSON.parse(original.replace(/^\uFEFF/, ""));
  const hooks = settings.hooks ??= {};
  const executable = process.execPath.replaceAll("\\", "/");
  const command = (/^[\w.:/-]+$/.test(executable) ? executable : '"' + executable + '"') + ' "' +
    script.replaceAll("\\", "/") + '" run ' + which;
  for (const event of events) {
    const kept = [];
    for (const group of hooks[event] || []) {
      const remaining = group.hooks.filter(h => !h.command?.endsWith('/ygg/ygg-hooks.mjs" run ' + which));
      if (remaining.length) kept.push({ ...group, hooks: remaining });
    }
    if (action === "install") {
      if (kept.some(g => g.hooks.some(h => /\bygg(?:\.exe)?["']?\s+hook\s+(prompt-submit|session-start|inbox)\b/.test(h.command)))) {
        throw Error("Existing native Yggdrasil hook in " + path + ". Resolve it before installing.");
      }
      kept.push({ hooks: [{ type: "command", command, timeout: 15 }] });
    }
    if (kept.length) hooks[event] = kept;
    else delete hooks[event];
  }
  if (action === "install") {
    mkdirSync(join(root, "ygg"), { recursive: true, mode: 0o700 });
    publish(script, read(fileURLToPath(import.meta.url)));
  }
  if (existsSync(path) && read(path) !== original) throw Error("Concurrent edit to " + path);
  publish(path, JSON.stringify(settings, null, 2) + "\n");
  console.log(which + " inbox hooks " + (action === "install" ? "installed" : "removed"));
}

function run() {
  const input = JSON.parse(read(0));
  const { session_id: id, hook_event_name: event } = input;
  if (!events.includes(event) || typeof id !== "string" || !/^[\w-]{1,128}$/.test(id) ||
      input.agent_id || input.subagent_id) return;
  const dir = join(clients[client][0], "ygg");
  const file = join(dir, id + ".name");
  if (!existsSync(file)) {
    if (event === "Stop") return;
    const repo = safe(basename(input.cwd || process.cwd())) || "agent";
    const host = safe(process.env.YGG_HOST_ID || hostname());
    const name = process.env.YGG_AGENT_NAME || repo + "@" + host + "-" + client + "-" + randomUUID().slice(0, 12);
    try { writeFileSync(file, name, { mode: 0o600, flag: "wx" }); }
    catch (error) { if (error.code !== "EEXIST") throw error; }
  }
  const name = read(file).trim();
  if (!/^\w[\w.@:-]{0,159}$/.test(name)) return;
  const env = { ...process.env, YGG_USER: process.env.YGG_USER || "ng", YGG_AGENT_NAME: name };
  const win = process.platform === "win32";
  const args = win ? ["-d", env.YGG_WSL_DISTRO || "Ubuntu-24.04", "-u", env.YGG_WSL_USER || "ng",
    "--exec", "timeout", "10", "env", "YGG_USER=" + env.YGG_USER, "YGG_AGENT_NAME=" + name,
    env.YGG_BIN || "/home/ng/.cargo/bin/ygg"] : [];
  const result = spawnSync(win ? "wsl.exe" : env.YGG_BIN || "ygg", [...args, "hook", "inbox"], {
    env, timeout: 12000, windowsHide: true, stdio: ["pipe", "inherit", "ignore"],
    input: JSON.stringify({ hook_event_name: event }),
  });
  if (result.status !== 0) console.error("Yggdrasil inbox check unavailable");
}

if (action === "run" && Object.hasOwn(clients, client)) {
  try { run(); } catch { console.error("Yggdrasil hook skipped"); }
} else if (["install", "remove"].includes(action) && (!client || Object.hasOwn(clients, client))) {
  for (const which of client ? [client] : Object.keys(clients)) configure(which);
} else {
  throw Error("Usage: node scripts/ygg-hooks.mjs install|remove [claude|codex]");
}
