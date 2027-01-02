# Native Claude Code and Codex CLI hooks

Use an installed Rust binary with a configured runtime database. Hook setup
does not need npm, owner credentials or a database migration. The optional
[status bars](status-bar.md) have separate installation steps.

```sh
ygg hook install --claude --codex
ygg hook status
ygg hook uninstall --codex
```

Omit the client flags to target both. Rerun install after moving the binary.
The installer updates user-level `~/.claude/settings.json` and
`~/.codex/hooks.json`, replaces the earlier Node inbox commands and keeps
unrelated hooks, footers and session names. Uninstall removes registrations
and leaves identity files and database history intact. `ygg prime` registers
the current agent and prints context. It doesn't install hooks.

## Windows and WSL

Windows Subsystem for Linux (WSL) lets you run Linux programs from Windows.
When you install hooks from WSL, the installer writes to the Windows user's
configuration files by default. Claude Code and Codex then call `wsl.exe`
automatically to run the Linux binary. You can close the Ubuntu terminal.

If PowerShell says `ygg` is unrecognized, it cannot find the command on
your Windows PATH. The hooks can still work. To check them from PowerShell,
run the first command below. Run the second to install or refresh both clients.
Replace `Ubuntu-24.04`, `ng` and the binary path to match your installation.

```powershell
wsl.exe -d Ubuntu-24.04 -u ng --exec /home/ng/.cargo/bin/ygg hook status
wsl.exe -d Ubuntu-24.04 -u ng --exec /home/ng/.cargo/bin/ygg hook install --claude --codex
```

Use `--windows-home /mnt/c/Users/NAME` for an alternate Windows profile or
`--local` for Linux clients inside WSL. Native Unix installs respect
`CLAUDE_CONFIG_DIR` and `CODEX_HOME`. Use the same Yggdrasil user on all
machines, and unique hostnames.

## Verify the hooks

Each client supplies a session ID. The hook
reuses `ygg/<session-id>.name` under its client directory, or creates a
unique name such as `ride@ng-codex-7f3c9a021b39`. Set the same
`YGG_AGENT_NAME` when issuing commands for that agent.

Restart the clients. Review the exact commands under [Codex /hooks](https://developers.openai.com/codex/hooks/)
and check [Claude Code hooks](https://code.claude.com/docs/en/hooks)
in a trusted project. A 7/7 result reports configuration only. Codex will
skip untrusted commands. Confirm the displayed identity with
`ygg status --agent NAME`.

| Event | Behavior |
| --- | --- |
| SessionStart | Register the agent and session, report the identity and unread count. |
| UserPromptSubmit | Emit unread messages as untrusted data, then acknowledge just the emitted IDs. |
| PreToolUse | Update activity and running task heartbeats. Acquire leases for structured file edits. Deny a conflicting edit. |
| PostToolUse | Record execution state and renew live automatic leases. |
| PreCompact | Save a session checkpoint with repository, last tool, running task IDs and lock keys. Return it on resume or the next prompt. Preserve manual handoffs. |
| Stop | Set idle, release automatic leases and report unread messages and remaining locks. |
| SessionEnd | End the session and clean up any remaining automatic leases. |

The native dispatcher reads client JSON locally. It does not persist prompts,
transcripts, tool output or patch bodies. It derives lock keys such as
`ride:src/main.rs` from Git root and relative path. Use the same key for
manual coordination. Claude Edit, Write, MultiEdit, NotebookEdit and Codex
apply_patch are covered. Shell writes and opaque tools still need manual
locks. Database failure or timeout is best effort and cannot guarantee
exclusion. Check connectivity before concurrent work.

Delivery is bounded to one page of 200 messages and about 6 KB of context.
Inspect oversized messages with `ygg msg inbox` before marking the page
read. The hook acknowledges successful output, not model processing.
Retries can repeat messages if acknowledgment fails. Use `ygg msg inbox --all`
for history. Upgrade all readers together because older clients only track
timestamps. The status bars never acknowledge messages.
