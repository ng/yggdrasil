# Inbox hooks for Claude Code and Codex CLI

Run `npm run hooks:install` once per computer after installing a build that
supports `ygg hook inbox`. Verify with `ygg hook inbox --help`. On Windows
use Node 22+ and the [WSL setup](status-bar.md). The adapter runs the
installed binary, independent of the checkout. On Unix put `ygg` on PATH.
Set `YGG_USER` consistently across computers and use a distinct `YGG_HOST_ID`
per computer. Windows defaults to Ubuntu-24.04, user ng and
`/home/ng/.cargo/bin/ygg`. Set `YGG_WSL_DISTRO`, `YGG_WSL_USER` and `YGG_BIN`
in the client environment to override them. Use a user-owned runtime connection.

The installer copies the adapter into each client's configuration directory
and merges three command hooks into `~/.claude/settings.json` and
`~/.codex/hooks.json`. Existing settings and unrelated hooks are preserved.
Restart clients. In Codex, use [`/hooks`](https://developers.openai.com/codex/hooks/)
to review and trust the three commands before use. Inspect Claude's
[`/hooks`](https://code.claude.com/docs/en/hooks) for the same events.

| Event | Behavior |
| --- | --- |
| SessionStart | Reuse the status bar mapping or create a unique name. Register it and report unread count. |
| UserPromptSubmit | Include messages as untrusted JSON data in additional context. Acknowledge only the IDs written to stdout. |
| Stop | Report outstanding messages and locks to the user without blocking, consuming messages or releasing locks. |

The hook receives no prompt text in Rust. The adapter passes just the event
name and agent identity. Use the supplied identity for CLI commands.
`ygg prime` registers an agent and prints context. It does not install hooks.
Avoid combining the inbox adapter with a second native prompt delivery hook.

The hook reads at most 200 messages and limits the JSON message block to
about 6 KB. If the first message is too large, inspect `ygg msg inbox`
manually before marking the page read. Use `ygg msg inbox --all` for
history. An acknowledgment means output was emitted, not that the host
model acted on it. Failures between output and acknowledgment can cause a
retry. Upgrade all readers before sharing an inbox. Older clients only
understand the timestamp cursor and can redisplay acknowledged messages.

To install for one client use `npm run hooks:install -- codex` or
`npm run hooks:install -- claude`. Reinstall to update the local adapter.
`npm run hooks:remove` unregisters both and keeps the identity files.
