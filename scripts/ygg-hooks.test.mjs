import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./ygg-hooks.mjs", import.meta.url));
for (const [client, filename] of [["claude", "settings.json"], ["codex", "hooks.json"]]) {
  test(client + " preserves existing hooks and settings across install, reinstall and removal", t => {
    const root = mkdtempSync(join(tmpdir(), "ygg hook test "));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    const path = join(root, filename);
    const env = { ...process.env, CLAUDE_CONFIG_DIR: root, CODEX_HOME: root };
    const run = action => execFileSync(process.execPath, [script, action, client], { env });
    const read = () => JSON.parse(readFileSync(path, "utf8"));
    const settings = { statusLine: { command: "existing" }, hooks: {
      UserPromptSubmit: [{ hooks: [{ type: "command", command: "existing" }] }],
    } };
    writeFileSync(path, JSON.stringify(settings));
    run("install");
    const first = read();
    run("install");
    assert.deepEqual(read(), first);
    assert.equal(first.hooks.UserPromptSubmit.length, 2);
    for (const event of ["SessionStart", "UserPromptSubmit", "Stop"]) {
      assert.ok(first.hooks[event].at(-1).hooks[0].command.endsWith("run " + client));
    }
    run("remove");
    assert.deepEqual(read(), settings);
    writeFileSync(path, "invalid");
    assert.throws(() => run("install"));
    assert.equal(readFileSync(path, "utf8"), "invalid");
  });
}
