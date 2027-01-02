# Yggdrasil status bar

Keep the inbox identity visible before the checkout, model and percentage of context used.

```text
🟢 ygg:ride@ng-claude-7f3c9a │ ride main │ Opus 5.6 │ context 18%
🟢 ygg:ride@ng-codex-ca54977293 │ ride main │ GPT-6 │ context 18%
```

The examples use illustrative model and context values. Read both fields from
the displayed thread. Omit missing context and preserve zero. Use the Git root
name and current branch, falling back to the directory name outside Git.

| Indicator | Meaning | Action |
| --- | --- | --- |
| 🟢 | A recent lookup succeeded for this exact agent. | Use the displayed name for messages. |
| ⚪ unbound | This thread has no valid name mapping. | Bind its existing agent name. |
| ⚪ checking | No recent result is available. | Wait for the background lookup. |
| 🟡 unknown | Yggdrasil could not find that agent. | Check user and spelling, then run `ygg prime` under that identity. |
| 🔴 offline | The CLI or database check failed or timed out. | Check WSL and run `ygg status --agent NAME` under the same user. |

Green confirms a recent read. It cannot establish exclusive ownership of an
inbox, a live session hook or a valid task claim. Give simultaneous workers
different names. Never infer identity from the directory or latest active
agent. Rendering must not register agents, claim tasks or mark messages read.

## Codex CLI on Windows

Tested with Codex CLI 0.180, Node 24 and Ubuntu-24.04 under WSL2. The local
stdio provider receives the Codex thread snapshot. It reads only the thread
ID, working directory, model name and context usage. It does not log snapshots
or read project credentials. It probes `ygg status --agent NAME` asynchronously
at most once every 30 seconds per name per provider process. Git refreshes
every five seconds. The first paint may show the directory while Git resolves.

From the repository root, install a private copy so switching branches does
not change the running provider. Run the copy step again after updates.

```powershell
New-Item -ItemType Directory -Force "$HOME/.codex/ygg" | Out-Null
Copy-Item scripts/codex-statusline.mjs "$HOME/.codex/ygg/statusline.mjs"
codex mcp add ygg-status -- (Get-Command node.exe).Source "$HOME/.codex/ygg/statusline.mjs"
```

The Windows defaults are `YGG_WSL_DISTRO=Ubuntu-24.04`, `YGG_WSL_USER=ng`,
`YGG_USER=ng` and `YGG_BIN=/home/ng/.cargo/bin/ygg`. Override them for other
hosts. Start a fresh Codex CLI, then select **Yggdrasil** in
`/statusline` under **Choose a status line provider**. Choosing **Default
status line** restores the built-in items. This affects the terminal footer,
not the Codex desktop interface.

From inside each Codex thread, run `ygg prime` with its unique agent name,
then bind that same name once. Replace NAME with the exact value.

```powershell
node "$HOME/.codex/ygg/statusline.mjs" --bind NAME
```

The binding is stored under `$CODEX_HOME/ygg/<thread-id>.name` (default
`~/.codex/ygg`). It only tells the footer which agent to check. Continue
passing the same `YGG_AGENT_NAME` to every CLI command.

## Claude Code on Windows

Tested with Node 24 and Ubuntu-24.04 under WSL2. Claude Code starts the
script afresh on every draw, so it prints from a cache file and refreshes in a
detached process, about every 30 seconds per session. It uses the same
environment overrides as the Codex provider. On other systems it calls `ygg`
from `PATH`, which is untested.

After the name it adds two counts, each shown only when above zero: `✉` unread
messages and `🔒` locks held by this agent.

From the repository root, install a private copy. Run this again after updates.

```powershell
Copy-Item scripts/claude-statusline.js "$HOME/.claude/statusline.js"
```

Add this to `~/.claude/settings.json`, with the full path to your home folder:

```json
"statusLine": {
  "type": "command",
  "command": "node C:/Users/NAME/.claude/statusline.js",
  "refreshInterval": 30
}
```

From inside each Claude Code session, run `ygg prime` with its unique agent
name, then bind that same name once:

```powershell
node "$HOME/.claude/statusline.js" --bind NAME
```

The binding is stored under `~/.claude/ygg/<session-id>.name`, independent of
Codex. The standalone Rust `ygg bar` command has its own output format. Its
sessions share one snapshot per machine, read from the database at most every
30 seconds, so agent state and lock counts can lag by that much.
For either client, switch between two sessions in one checkout and verify
that the name and connection state follow the displayed session.
