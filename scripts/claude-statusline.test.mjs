import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { setTimeout as delay } from "node:timers/promises";

const script = fileURLToPath(new URL("./claude-statusline.js", import.meta.url));

test("the line follows the displayed session and reports each connection state", async t => {
  const home = mkdtempSync(join(tmpdir(), "ygg-claude-"));
  t.after(() => rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }));
  // No git, no ygg and no WSL distro: every real lookup must come back offline.
  const env = { ...process.env, CLAUDE_CONFIG_DIR: home, YGG_WSL_DISTRO: "ygg-test-missing", YGG_BIN: "ygg-test-missing", PATH: "" };
  const name = id => "ride@pc-claude-" + id;
  const bind = id => execFileSync(process.execPath, [script, "--bind", name(id)],
    { env: { ...env, CLAUDE_CODE_SESSION_ID: id } });
  const draw = (id, used) => execFileSync(process.execPath, [script], { env, encoding: "utf8",
    input: JSON.stringify({ session_id: id, cwd: "/x/ride", model: { display_name: "Opus" },
      context_window: { used_percentage: used } }) }).trim();
  const cache = (id, data) => writeFileSync(join(home, "ygg", id + ".json"),
    JSON.stringify({ name: name(id), at: Date.now(), ...data }));
  ["one", "two", "three"].forEach(bind);

  assert.equal(draw("one", 17.9), "⚪ ygg:ride@pc-claude-one checking │ ride │ Opus │ context 18%");
  assert.equal(draw("nobody", 0), "⚪ ygg:unbound │ ride │ Opus │ context 0%");
  assert.equal(draw("../one"), "⚪ ygg:unbound │ ride │ Opus");

  cache("two", { state: "ok", unread: 0, locks: 0 });
  assert.equal(draw("two"), "🟢 ygg:ride@pc-claude-two │ ride │ Opus");
  cache("two", { state: "ok", unread: 2, locks: 1 });
  assert.match(draw("two"), /two\x1b\[33m ✉ 2\x1b\[0m\x1b\[33m 🔒 1\x1b\[0m │ ride/);
  cache("two", { state: "unknown" });
  assert.equal(draw("two"), "🟡 ygg:ride@pc-claude-two unknown │ ride │ Opus");
  cache("three", { state: "ok", name: "someone@else" });
  assert.match(draw("three"), /^⚪ ygg:ride@pc-claude-three checking/);

  for (let n = 0; n < 100 && !draw("one").includes("offline"); n++) await delay(100);
  assert.equal(draw("one"), "🔴 ygg:ride@pc-claude-one offline │ ride │ Opus");
});
