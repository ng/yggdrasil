// Local Codex CLI statusline provider. Only explicit --bind writes a mapping.
import { execFile } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, join, isAbsolute } from "node:path";
import { createInterface } from "node:readline";

const dir = join(process.env.CODEX_HOME || join(homedir(), ".codex"), "ygg");
const validId = id => typeof id === "string" && /^[\w-]{1,128}$/.test(id);
const validName = name => typeof name === "string" && /^[\w][\w.@:-]{0,159}$/.test(name);
const mapping = id => join(dir, id + ".name");
if (process.argv[2] === "--bind") {
  const id = process.env.CODEX_THREAD_ID;
  const name = process.argv[3];
  if (!validId(id) || !validName(name)) throw Error("Expected CODEX_THREAD_ID and an agent name");
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  writeFileSync(mapping(id), name, { mode: 0o600 });
  process.exit(0);
}

function identity(id) {
  if (!validId(id)) return;
  try {
    const name = readFileSync(mapping(id), "utf8").trim();
    if (validName(name)) return name;
  } catch { /* New or unbound thread. */ }
}

// Never wait for Neon in resources/read. Cache by actual identity, not cwd.
const cache = new Map();
function cached(key, ttl, pending, refresh) {
  const now = Date.now();
  let entry = cache.get(key);
  if (!entry) {
    if (cache.size >= 128) cache.delete(cache.keys().next().value);
    entry = { value: pending, at: 0 };
    cache.set(key, entry);
  }
  if (!entry.busy && now - entry.at >= ttl) {
    entry.busy = true;
    refresh(value => Object.assign(entry, { value, at: Date.now(), busy: false }));
  }
  return now - entry.at > 3 * ttl ? pending : entry.value;
}

function connection(name) {
  if (!name) return "⚪ ygg:unbound";
  const label = " ygg:" + name;
  return cached("agent:" + name, 30000, "⚪" + label + " checking", done => {
    const args = ["status", "--agent", name];
    const win = process.platform === "win32";
    const command = win ? "wsl.exe" : "ygg";
    const user = process.env.YGG_USER || "ng";
    const argv = win ? ["-d", process.env.YGG_WSL_DISTRO || "Ubuntu-24.04",
      "-u", process.env.YGG_WSL_USER || "ng", "--exec", "env", "YGG_USER=" + user,
      process.env.YGG_BIN || "/home/ng/.cargo/bin/ygg", ...args] : args;
    execFile(command, argv, { timeout: 10000, windowsHide: true,
      env: { ...process.env, YGG_USER: user } }, (error, out, err) => {
      const unread = Number(out.match(/^  Unread:\s*(\d+)/m)?.[1] || 0);
      if (!error && out.split(/\r?\n/).includes("Agent: " + name)) done("🟢" + label + (unread ? " ✉ " + unread : ""));
      else if (err.includes("agent '" + name + "' not found")) done("🟡" + label + " unknown");
      else done("🔴" + label + " offline");
    });
  });
}

function workspace(cwd) {
  if (typeof cwd !== "string" || !isAbsolute(cwd)) return "";
  return cached("git:" + cwd, 5000, basename(cwd), done => {
    execFile("git", ["-C", cwd, "rev-parse", "--show-toplevel", "--abbrev-ref", "HEAD"],
      { timeout: 1500, windowsHide: true }, (error, out) => {
        const [root, branch] = out.trim().split(/\r?\n/);
        done(error ? basename(cwd) : [basename(root), branch].filter(Boolean).join(" "));
      });
  });
}

function render(thread) {
  const used = thread?.usage?.context?.used_percentage;
  const parts = [connection(identity(thread?.id)), workspace(thread?.workspace?.cwd),
    thread?.model?.display_name || "Codex",
    Number.isFinite(used) ? "context " + Math.round(used) + "%" : ""];
  return { type: "text", children: [parts.filter(Boolean).join(" │ ")
    .replace(/[\x00-\x1f\x7f]/g, " ").slice(0, 1024)] };
}

const uri = "ui://ygg-status/footer";
const tool = { name: "statusline", title: "Yggdrasil", description: "Show the local Yggdrasil footer",
  inputSchema: { type: "object", properties: {} },
  _meta: { "openai/ui": { entrypoints: [{ type: "statusline", resourceUri: uri }] } } };
function respond(method, params) {
  switch (method) {
    case "initialize": return { protocolVersion: "2025-06-18", capabilities: { tools: {}, resources: {} },
      serverInfo: { name: "ygg-status", version: "1.0.0" } };
    case "ping": return {};
    case "tools/list": return { tools: [tool] };
    case "tools/call":
      if (params.name === tool.name) return { content: [{ type: "text", text: uri }] };
      break;
    case "resources/list": return { resources: [{ name: "footer", uri, mimeType: "application/json" }] };
    case "resources/templates/list": return { resourceTemplates: [] };
    case "resources/read":
      if (params.uri === uri) return { contents: [{ uri, mimeType: "application/json",
        text: JSON.stringify(render(params._meta?.["com.openai/codex-statusline-state"]?.thread)) }] };
      break;
    default: throw Error("Unknown method");
  }
  throw Error("Invalid parameters");
}

for await (const line of createInterface({ input: process.stdin })) {
  const reply = { jsonrpc: "2.0", id: null };
  try {
    const request = JSON.parse(line);
    if (request.id === undefined) continue;
    reply.id = request.id;
    reply.result = respond(request.method, request.params || {});
  } catch (error) {
    const code = error instanceof SyntaxError ? -32700 : error.message === "Unknown method" ? -32601 : -32602;
    reply.error = { code, message: "Invalid statusline request" };
  }
  console.log(JSON.stringify(reply));
}
