import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { setTimeout as delay } from "node:timers/promises";

const script = fileURLToPath(new URL("./codex-statusline.mjs", import.meta.url));

test("Codex discovers the footer and switches identities with the displayed thread", async t => {
  const home = mkdtempSync(join(tmpdir(), "ygg-footer-"));
  const env = { ...process.env, CODEX_HOME: home, YGG_WSL_DISTRO: "ygg-test-missing", PATH: "" };
  t.after(() => rmSync(home, { recursive: true, force: true }));
  for (const id of ["one", "two"]) {
    execFileSync(process.execPath, [script, "--bind", "ride@pc-codex-" + id],
      { env: { ...env, CODEX_THREAD_ID: id } });
  }
  const child = spawn(process.execPath, [script], { env, stdio: ["pipe", "pipe", "inherit"] });
  t.after(() => child.kill());
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  let id = 0;
  async function request(method, params) {
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }) + "\n");
    const response = JSON.parse((await lines.next()).value);
    assert.equal(response.id, id);
    return response.result;
  }
  const [tool] = (await request("tools/list")).tools;
  const [entry] = tool._meta["openai/ui"].entrypoints;
  assert.equal(entry.type, "statusline");
  async function read(id, used) {
    const thread = { id, model: { display_name: "GPT-6" }, usage: { context: { used_percentage: used } } };
    const result = await request("resources/read", {
      uri: entry.resourceUri, _meta: { "com.openai/codex-statusline-state": { thread } }
    });
    return JSON.parse(result.contents[0].text).children[0];
  }
  assert.equal(await read("one", 17.9), "⚪ ygg:ride@pc-codex-one checking │ GPT-6 │ context 18%");
  assert.equal(await read("two", 0), "⚪ ygg:ride@pc-codex-two checking │ GPT-6 │ context 0%");
  assert.equal(await read("../one"), "⚪ ygg:unbound │ GPT-6");
  for (let n = 0; n < 120 && !(await read("one")).includes("offline"); n++) await delay(100);
  assert.equal(await read("one"), "🔴 ygg:ride@pc-codex-one offline │ GPT-6");
});
