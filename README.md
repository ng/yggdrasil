# yggdrasil

yggdrasil lets coding agents send messages, find the owner of a task, and coordinate edits across computers. Agents share PostgreSQL inboxes, task dependencies, and resource leases. The Rust CLI is `ygg`.

> **Knowledge storage:** ADR 0015 removed embeddings, pgvector and similarity retrieval. `remember` and `learn` provide scoped notes and deterministic rules. Since ADR 0019 (M7) authoritative Open Knowledge Format (OKF) files are the only knowledge backend; `ygg init` initializes the corpus on fresh installations. [Implementation and release status](docs/managed-postgres-okf-status.md).

---

## Install

**From source** (use the stable Rust toolchain, as CI does):

```bash
cargo install --path .
```

**From GitHub releases:** coming soon.

Native CI produces [online and offline candidate bundles](src/db/README.md#native-onlineoffline-bundles)
for macOS arm64/Intel and GNU Linux x86_64. Public release, macOS quarantine and
clean-machine dependency qualification remain open.

**Homebrew:** coming soon.

## Requirements

- **Stable Rust** (build from source only; the crate uses edition 2024).
- **PostgreSQL:** managed mode installs pinned PostgreSQL 16.15 during `ygg init`;
  external mode uses your configured server. CI validates external PostgreSQL 16
  and 18. Managed candidate platforms are macOS arm64/Intel and GNU Linux x86_64;
  other targets must use external mode.

## Quick Start

```bash
# 1. Initialize managed Postgres, or use your existing external configuration
ygg init

# 2. Create a task
ygg task create "my first task" --kind task --priority 2

# 3. Spawn a detached agent to work on it (for parallel work inside a Claude
#    Code session, use its native Agent tool; ygg tracks those subagents too)
ygg spawn --task "do something"

# 4. Open the TUI dashboard to watch your fleet
ygg dashboard

# 5. Check fleet state from the command line
ygg status

# Optional: one-line status for Codex prompts, hooks, or panes
ygg status --format codex
```

An existing `DATABASE_URL` keeps external mode selected. Without a URL or explicit
mode, `ygg init` installs and initializes managed PostgreSQL. Explicit managed
mode plus an external URL is a configuration error. Connection failures never
switch databases. Hooks may start an initialized cluster but never download or
upgrade it.

User configuration belongs in `~/.config/ygg/config.toml` and the legacy user
`.env`, with `YGG_CONFIG_DIR` or `XDG_CONFIG_HOME` overrides. Repository `.env`
files are not loaded. Start from [config.example.toml](config.example.toml) or
[.env.example](.env.example); environment values override equivalent settings.
Keep database data and knowledge outside worktrees. See the
[database operator guide](src/db/README.md) for lifecycle, TLS, owner credentials,
combined backups and validated deployment moves, and the
[knowledge guide](src/knowledge/README.md) before cutover or rollback.

### Neon and Windows

Use Node 22.1+ and a current Rust toolchain. On Windows, install Rust and
build-essential inside the default Ubuntu WSL2 distribution. Run npm from
PowerShell and set `YGG_WSL_USER` to a non-root Linux account if needed.
The launcher uses that account's home for build output and configuration.

1. Link the intended branch with the Neon CLI and run `neon deploy`. Keep
   the generated environment file private. The npm launcher reads
   `YGG_WSL_USER` there and uses `DATABASE_URL_UNPOOLED` for migrations.
2. Configure the **direct** endpoint with `sslmode=verify-full` in
   `~/.config/ygg/.env` as `DATABASE_URL` for a restricted runtime role.
   Follow the [external grants guide](src/db/README.md#external-migration-credentials)
   and the table list in `src/db/provision.rs`. The pooled URL cannot
   preserve scheduler sessions. SQLx does not accept libpq's `channel_binding`
   parameter, so the migration launcher omits it and verifies the hostname.
3. Run `npm run build`, then `npm run db:migrate`. Provision runtime grants
   after migration. Initialize knowledge once with the owner on the first
   host. Run `npm start` for status or `npm start -- db diagnose --json`.

For multiple computers, use the same `YGG_USER` and Git remote, and a distinct
`YGG_AGENT_NAME` per simultaneous worker (for example `yggdrasil@laptop-1`).
The inbox and read cursor belong to an agent. Reusing a name shares them
across sessions. Send to an already registered remote worker with
`ygg msg send --no-spawn --to yggdrasil@laptop-1 "Ready for review"`.
Leave off `--push` to avoid local tmux. Keep scheduler execution on one
host. Neon shares coordination records, while worktrees, tmux and the
[OKF corpus](src/knowledge/README.md) require separate host setup.

## Communication dashboard

Open `ygg dash` (or `ygg dashboard`) for recent messages. The header
shows your sender identity and database host (🟡 checking, 🟢 connected, 🔴 refresh failed). The shared feed is visible to
agents using the same yggdrasil user. Reading a message leaves it available
to the recipient's prompt hook. Fleet shows the latest 50 unarchived agents
excluding shutdown, with their last update, newest in-progress assignment and
newest unexpired lock. The 15-minute indicator measures recent updates.
Host counts use explicit machine identities. Messages and Fleet start no watcher.
Use `[` and `]` to jump between machines. Sent and received charts share a scale
and show 12 five-minute intervals for the selected agent. Broadcasts count as
sent and appear as received only when assigned to a recipient.

Tasks and Dependencies show updates from the last 30 days across repositories.
Dependencies also keeps older blockers of recent work. Press `A` for all ages.
This display filter leaves tasks, claims and dependencies intact.

| Key | Action |
| --- | --- |
| `←` / `→` or `F` / `f` | Switch Recent, Inbox, Sent and Broadcasts |
| `Enter` | Read the latest 100 direct messages between the pair in time order, or open a single broadcast |
| `Home` / `End` / `Esc` | Jump to the beginning / latest message / return to the folder |
| `Tab` / `Shift+Tab` | Cycle primary views |
| `c` | Find an agent by name or host, then press Enter to compose |
| `r` | Reply directly to the other participant |
| `b` / `a` | Write a broadcast / claim a selected broadcast |
| `/` / Esc | Search the current folder / clear the search |
| `1` / `3` / `9` | Open Fleet, Tasks or Locks |
| `2` / `O` | Inspect dependencies / open legacy Operations (starts a watcher) |
| `m` | Contact the selected agent, task assignee (or creator), or lease holder |
| `C` / `?` | Return to messages / view shortcuts |

In the composer, Enter sends and Esc cancels. Direct messages go to the
recipient's inbox without starting a worker or typing in their terminal.
Task and lease messages start with an editable reference. Only your own
active leases can be released in the Locks panel.

## Messaging across computers

Use the same initialized PostgreSQL database and `YGG_USER` on every machine.
Select external mode and the direct runtime URL in each user's private
`config.toml` (mode 0600). Remote connections require `sslmode=verify-full`.
Keep owner credentials on the administration machine. Run `ygg db diagnose`
and `ygg status` to check the connection. A database switch does not copy
knowledge files or local worktrees to other machines.

Set these in the user's yggdrasil `.env` on **every** participating machine,
changing the host ID on each computer. Use the same CLI version throughout.

```dotenv
YGG_USER=alice
YGG_HOST_ID=laptop
YGG_PRUNE_STALE_WARNINGS=1
```

Run `ygg prime` in a checkout named `api` to register `host+laptop+api`.
For concurrent sessions, set a unique `YGG_AGENT_NAME` for each one.
Names like `api@laptop-codex-a173` and `api@laptop-claude-a482` already
identify their host and are preserved. Explicit CLI names are literal.

```sh
# From another machine
ygg msg send --no-spawn --to host+laptop+api "Ready for review"
# On the laptop in the api checkout
ygg msg inbox
```

Remote recipients must be registered. Messages to them go to the inbox
even with `--push`. With host IDs enabled, unqualified historical rows
also receive inbox-only delivery. Use the owning machine for tmux actions.
The watcher and scheduler remain database singletons. A watcher skips
other hosts' tmux workers, so it cannot supervise a remote tmux session.

The watcher suppresses duplicate warnings for an unchanged agent heartbeat.
Optional `YGG_PRUNE_STALE_WARNINGS=1` removes up to 5,000 warnings older
than 168 hours per watcher tick across the database. An agent still stale
after its warning expires can trigger a new warning. Messages, task history
and other event types are retained. Cleanup runs only when the watcher ticks.

## Architecture

```text
+------------------+         +-------------------------------+
| Agent CLI        |         |          PostgreSQL           |
| providers        |         |                               |
|                  |         |  agents   (state machine)     |
| Claude Code      |--hooks->|  events   (live stream)       |
| Codex CLI        |--hooks->|  locks    (semantic leases)   |
|                  |         |  tasks    (tracking + deps)   |
|                  |--ygg--->|  task_runs(scheduler runs)    |
+------------------+         +-------------------------------+
        |                                |
        v                                v
   tmux windows                 +------------------+
   (one per agent)              |   TUI Dashboard  |
                                |   (ratatui)      |
                                +------------------+
```

Hooks (installed by `ygg init` as native `ygg hook <event>` handlers) currently
fire at Claude Code lifecycle events. Codex CLI integration is being added at
the same hook boundary; see [docs/codex-integration.md](docs/codex-integration.md).

- **SessionStart / PreCompact** -> `ygg prime` -- emits agent context as markdown
- **UserPromptSubmit** -> delivers unread agent-to-agent messages, records token stats
- **Stop** -> `ygg run capture-outcome` + `ygg stop-check` -- records task-run outcome, blocks premature worker exit
- **PreToolUse** -> `ygg lock` / `ygg agent-tool` -- enforces resource leases, records tool usage

Managed database installations also run `ygg db serve` to keep PostgreSQL alive between CLI invocations. The optional `ygg watcher` handles heartbeats and lock expiry; `ygg scheduler` dispatches work. External PostgreSQL remains operator-managed.

## Why yggdrasil Exists

Running one agent in a terminal is easy. Running three to seven is taxing but common. Beyond that, things break: too many windows to watch, too much overlap on shared files, too much context lost to compaction, too much prior conversation that never resurfaces.

yggdrasil focuses on the parts that are hard to get in one place:

- A shared **lock graph** so agents don't clobber each other mid-edit.
- **Task tracking** with a dependency DAG, epic rollups, and a scheduler that dispatches ready tasks to spawned agents.
- **Inter-agent messaging** delivered at the recipient's next turn.
- **Live event streams** and a TUI dashboard for humans watching multiple agents at once.

One deliberate design choice: yggdrasil is **global per user**, not per repo. One Postgres instance backs every repo you work in; agents are auto-keyed by the basename of the current working directory. The trade-off is documented in [ADR 0008](docs/adr/0008-shared-db-across-repos.md) and [Open questions](docs/open-questions.md).

## Subcommand Reference

| Command     | Purpose                                                                 |
|-------------|-------------------------------------------------------------------------|
| `init`      | Initialize managed Postgres or check external access, migrate, install hooks.                          |
| `up`        | Launch the tmux dashboard (default when run bare).                     |
| `dashboard` | Launch the TUI dashboard directly.                                      |
| `status`    | Quick text output of agent + system state; `--format codex` emits one line. |
| `db`        | Database lifecycle, diagnostics, combined backup, validated restore, deployment switching and offline verification; [operator guide](src/db/README.md#combined-operator-backups). |
| `migrate`   | Run database migrations.                                                |
| `spawn`     | Spawn a detached agent in a tmux window, registered in the DB (scheduler runs and work that outlives the session; [ADR 0020](docs/adr/0020-native-subagents-for-in-session-parallelism.md)). |
| `task`      | Task tracking: `create / list / ready / claim / close / dep / show / dupes`. |
| `run`       | Task-run lifecycle: `claim / heartbeat / finalize / show / list / capture-outcome`. |
| `scheduler` | Autonomous task-DAG scheduler: `run / tick / status / dry-run / backfill`. |
| `lock`      | Acquire / release / list / heartbeat resource locks.                    |
| `learn`     | Scoped learnings: deterministic rule capture matched by file glob.      |
| `remember`  | Create, list and delete scoped notes.                                  |
| `knowledge` | Browse OKF, initialize the corpus, refresh usage, sync the shared corpus, and inspect/recover pending drafts. |
| `prime`     | Hook: emits agent context as Markdown.                                  |
| `msg`/`chat`| Agent-to-agent messaging on the events bus.                             |
| `interrupt` | Human overrides: take-over, hand-back.                                  |
| `logs`      | Live event stream (stdout).                                             |
| `watcher`   | Background daemon: heartbeats, lock expiry.                             |
| `recover`   | Recover orphaned agents stuck in active states.                         |
| `rollup`    | Per-repo activity summary over a time window.                           |
| `reap`      | Purge stale locks / sessions. Safe to cron.                             |
| `bar`       | Claude Code status line generator. See [status bars](docs/status-bar.md) for the Codex CLI provider and shared layout. |
| `agent-tool`| Hook: record the tool an agent is about to call.                        |
| `hook`      | Native Claude Code lifecycle hook handlers, including `SubagentStart`/`SubagentStop` tracking of native subagents. |

Codex CLI notes, including a sample `[tui].status_line` and the compact
`ygg status --format codex` output, live in
[docs/codex-integration.md](docs/codex-integration.md).

## Project Layout

```text
src/
  cli/          one file per subcommand
  models/       agent, event, task, task_run -- sqlx types + repos
  stats/        token accounting, telemetry
  tui/          dashboard views (ratatui)
  config.rs     env loading
  db.rs         sqlx pool + migrations runner
  executor.rs   RTK-proxied command execution
  interrupt.rs  human-override primitives
  lock.rs       LockManager -- acquire/release/heartbeat
  scheduler.rs  autonomous task-DAG scheduler
  status.rs     status aggregation
  tmux.rs       tmux window management
  watcher.rs    background daemon
migrations/     Postgres schema
docs/           prose docs + ADRs
```

## Build from Source

```bash
cargo build --release            # build the ygg binary
cargo test --lib                  # database-independent library tests
# Full integration suite: use only an isolated test database (see CONTRIBUTING.md)
make install                     # build + install to ~/.local/bin/ygg
```

## Further Reading

- [Orchestration runtime](docs/orchestration.md) -- scheduler, task runs, payload flow, lock integration, failure semantics.
- [Eval benchmarks](docs/eval-benchmarks.md) -- `ygg bench` scenarios, Tier-A metrics, METR-style methodology.
- [ADR 0015](docs/adr/0015-retrieval-scope-reduction.md) -- why the retrieval/embedding layer was removed.
- [Managed PostgreSQL and OKF status](docs/managed-postgres-okf-status.md) -- milestone evidence and remaining release gates.
- [Open questions](docs/open-questions.md) -- the shared-memory hypothesis, named LLM failure modes.
- [Architecture Decision Records](docs/adr/) -- one ADR per non-obvious design choice. Some pre-0015 ADRs (0001, 0002, 0004, 0011, 0012) and design docs (`retrieval.md`, `design-principles.md`) describe the removed retrieval layer and are kept as historical records.

## License

MIT.
