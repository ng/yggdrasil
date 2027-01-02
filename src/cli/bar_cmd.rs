//! `ygg bar` — status-bar line generator. Reads Claude Code's statusline
//! JSON from stdin (`{session_id, transcript_path, workspace: {current_dir},
//! ...}`), parses the session transcript for token totals + context size, and
//! appends this agent's Yggdrasil state (state, locks held, other active
//! agents) joined from the DB.
//!
//! Format (per user feedback — match the liked shell statusline, then add ygg):
//!   ↑<in> ↓<out> cache:<X> │ ctx:<N> (pct%) │ ygg:<agent> <state> · N locks · M agents
//!
//! - ↑/↓/cache are summed across every assistant turn (session totals);
//!   ctx is the last turn's window occupancy (input + cache), like CC's own bar.
//! - The ygg segment is best-effort: if this session has no matching agent
//!   row (e.g. a plain `claude` session that never ran a ygg hook), it's
//!   omitted and the token line still renders.
//!
//! Claude Code runs this every few seconds in every open session, so it must
//! not open a connection each time: against a remote database that alone moved
//! gigabytes a day. All sessions on a machine share one small snapshot file,
//! and one of them refreshes it every [`REFRESH_SECS`].

use crate::config::AppConfig;
use chrono::Utc;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Read, Write};
use std::path::Path;

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const CYAN: &str = "\x1b[36m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";
const BOLD: &str = "\x1b[1m";

/// Context-window size used to compute the ctx percentage. The 1M window is
/// the tier this user runs; the liked shell statusline hard-codes the same.
const CTX_LIMIT: i64 = 1_000_000;

/// An agent counts as "active" (toward the M-agents tally) when it is not
/// shut down *and* was touched within this window — drops stale idle rows.
const ACTIVE_WINDOW_MINS: i32 = 15;

/// How long a snapshot serves every session before one of them refreshes it.
const REFRESH_SECS: i64 = 30;
/// Past this age, say nothing rather than show an old state as current.
const EXPIRED_SECS: i64 = 300;

/// What the status line needs from the database, shared between sessions.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Snapshot {
    /// Last refresh attempt, so an unreachable server isn't retried every draw.
    tried_at: i64,
    /// Last refresh that worked.
    read_at: i64,
    agents: Vec<AgentLine>,
}

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
struct AgentLine {
    name: String,
    state: String,
    locks: i64,
    active: bool,
}

pub async fn execute(config: &AppConfig) -> Result<(), anyhow::Error> {
    // Read Claude Code's JSON payload from stdin. Non-fatal if absent.
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let j: serde_json::Value = serde_json::from_str(&input).unwrap_or(serde_json::Value::Null);

    // ── Token segment (matches the liked shell statusline) ──────────────────
    let transcript = j.get("transcript_path").and_then(|v| v.as_str());
    let Totals { ti, to, tc, ctx } = transcript
        .map(|p| transcript_totals(std::path::Path::new(p)))
        .unwrap_or_default();

    let pct = if CTX_LIMIT > 0 {
        (ctx * 100 / CTX_LIMIT).clamp(0, 100)
    } else {
        0
    };
    let ctx_color = if pct < 50 {
        GREEN
    } else if pct <= 80 {
        YELLOW
    } else {
        RED
    };

    let mut line = format!(
        "{CYAN}↑{}{RESET} {GREEN}↓{}{RESET} {DIM}cache:{}{RESET} {DIM}│{RESET} \
         {ctx_color}ctx:{} ({pct}%){RESET}",
        fmt_k(ti),
        fmt_k(to),
        fmt_k(tc),
        fmt_k(ctx),
    );

    // ── ygg state segment (best-effort) ─────────────────────────────────────
    if let Some(seg) = ygg_segment(config, &j).await {
        line.push_str(&format!(" {DIM}│{RESET} {seg}"));
    }

    println!("{line}");
    Ok(())
}

/// This agent's Yggdrasil state: `ygg:<name> <state> · N locks · M agents`.
/// Returns None when the current session has no matching agent row, so the
/// token line renders alone rather than erroring.
async fn ygg_segment(config: &AppConfig, j: &serde_json::Value) -> Option<String> {
    let name = crate::host::local_name(current_agent_name(j));
    let inputs = crate::config::database::process_environment();
    let dir = crate::config::database::config_dir(&inputs).ok()?;
    let snapshot = shared_snapshot(&dir, || async {
        let pool = crate::db::connect(&config.database).await?;
        Ok(read_agents(&pool).await?)
    })
    .await;
    render_segment(&snapshot, &name, Utc::now().timestamp())
}

fn render_segment(snapshot: &Snapshot, name: &str, now: i64) -> Option<String> {
    if now - snapshot.read_at > EXPIRED_SECS {
        return None;
    }
    let me = snapshot.agents.iter().position(|a| a.name == name)?;
    let others = snapshot
        .agents
        .iter()
        .enumerate()
        .filter(|(i, a)| *i != me && a.active)
        .count();
    let AgentLine { state, locks, .. } = &snapshot.agents[me];
    Some(format!(
        "{DIM}ygg:{RESET}{BOLD}{name}{RESET} {DIM}{state}{RESET} {DIM}· {locks} locks · {others} agents{RESET}"
    ))
}

/// The snapshot on disk, refreshed first if it is due and no other session is
/// already doing so. Any failure leaves the previous snapshot in use.
async fn shared_snapshot<F, Fut>(dir: &Path, fetch: F) -> Snapshot
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = anyhow::Result<Vec<AgentLine>>>,
{
    let user = crate::db::user_id().replace(|c: char| !c.is_alphanumeric(), "_");
    let path = dir.join(format!("status-bar-{user}.json"));
    let load = || -> Snapshot {
        std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    };
    let due = |s: &Snapshot| Utc::now().timestamp() - s.tried_at >= REFRESH_SECS;
    let snapshot = load();
    if !due(&snapshot) {
        return snapshot;
    }
    let Ok(lock) = std::fs::File::create(dir.join("status-bar.lock")) else {
        return snapshot;
    };
    if lock.try_lock_exclusive().is_err() {
        return snapshot;
    }
    // Another session may have refreshed between the read and the lock.
    let mut snapshot = load();
    if !due(&snapshot) {
        return snapshot;
    }
    // Recorded before connecting: Claude Code may kill a slow status line.
    snapshot.tried_at = Utc::now().timestamp();
    if save(dir, &path, &snapshot).is_err() {
        return snapshot;
    }
    if let Ok(agents) = fetch().await {
        snapshot.agents = agents;
        snapshot.read_at = Utc::now().timestamp();
        let _ = save(dir, &path, &snapshot);
    }
    snapshot
}

fn save(dir: &Path, path: &Path, snapshot: &Snapshot) -> anyhow::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&serde_json::to_vec(snapshot)?)?;
    tmp.persist(path)?;
    Ok(())
}

/// Only the columns shown, and only agents seen this week.
async fn read_agents(pool: &sqlx::PgPool) -> Result<Vec<AgentLine>, sqlx::Error> {
    sqlx::query_as(
        "SELECT a.agent_name AS name, a.current_state::text AS state,
                (SELECT count(*) FROM locks l WHERE l.agent_id = a.agent_id) AS locks,
                (a.current_state <> 'shutdown'
                 AND a.updated_at >= now() - make_interval(mins => $2)) AS active
         FROM agents a
         WHERE a.user_id = $1 AND a.archived_at IS NULL
           AND a.updated_at > now() - interval '7 days'
         ORDER BY (a.persona IS NOT NULL), a.updated_at DESC",
    )
    .bind(crate::db::user_id())
    .bind(ACTIVE_WINDOW_MINS)
    .fetch_all(pool)
    .await
}

/// Resolve this session's agent name the same way the hooks do
/// (`$YGG_AGENT_NAME`, else the working-directory basename). For the
/// statusLine we prefer the cwd reported in the JSON payload, falling back to
/// the process cwd.
fn current_agent_name(j: &serde_json::Value) -> String {
    if let Ok(name) = std::env::var("YGG_AGENT_NAME")
        && !name.is_empty()
    {
        return name;
    }
    let cwd = j
        .pointer("/workspace/current_dir")
        .and_then(|v| v.as_str())
        .or_else(|| j.get("cwd").and_then(|v| v.as_str()))
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    cwd.as_deref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "ygg".to_string())
}

#[derive(Default)]
struct Totals {
    /// Σ input_tokens across assistant turns.
    ti: i64,
    /// Σ output_tokens across assistant turns.
    to: i64,
    /// Σ (cache_creation + cache_read) across assistant turns.
    tc: i64,
    /// Last turn's window occupancy: input + cache_creation + cache_read.
    ctx: i64,
}

/// Stream the transcript JSONL once, summing per-turn usage for the totals and
/// keeping the last turn's occupancy for ctx. Mirrors the liked shell
/// statusline's `jq` reducer. Reads line-by-line to bound memory on large
/// transcripts.
fn transcript_totals(path: &std::path::Path) -> Totals {
    let mut t = Totals::default();
    let Ok(file) = std::fs::File::open(path) else {
        return t;
    };
    let reader = std::io::BufReader::new(file);
    for line in reader.lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if v.get("type").and_then(|x| x.as_str()) != Some("assistant") {
            continue;
        }
        let Some(u) = v.pointer("/message/usage").or_else(|| v.pointer("/usage")) else {
            continue;
        };
        let field = |k: &str| u.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
        let inp = field("input_tokens");
        let out = field("output_tokens");
        let cache = field("cache_creation_input_tokens") + field("cache_read_input_tokens");
        t.ti += inp;
        t.to += out;
        t.tc += cache;
        // Last assistant turn wins for the live context occupancy.
        t.ctx = inp + cache;
    }
    t
}

/// Compact token formatting: `340` → `340`, `45230` → `45.2k`, `1_500_000` →
/// `1.5M` (one decimal). Cumulative totals — especially summed cache reads —
/// routinely cross 1M over a long session, so step up to `M` rather than
/// printing an unreadable `1500.0k`.
fn fmt_k(n: i64) -> String {
    if n >= 1_000_000 {
        format!("{}.{}M", n / 1_000_000, (n % 1_000_000) / 100_000)
    } else if n >= 1000 {
        format!("{}.{}k", n / 1000, (n % 1000) / 100)
    } else {
        format!("{n}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn agent(name: &str, active: bool) -> AgentLine {
        AgentLine {
            name: name.into(),
            state: "idle".into(),
            locks: 2,
            active,
        }
    }

    #[tokio::test]
    async fn sessions_share_one_fetch() {
        let dir = tempfile::tempdir().unwrap();
        let fetches = Cell::new(0);
        for _ in 0..5 {
            let snapshot = shared_snapshot(dir.path(), || async {
                fetches.set(fetches.get() + 1);
                Ok(vec![agent("me", true)])
            })
            .await;
            assert_eq!(snapshot.agents.len(), 1);
        }
        assert_eq!(fetches.get(), 1);
    }

    #[tokio::test]
    async fn a_failed_fetch_waits_before_retrying_and_keeps_the_last_state() {
        let dir = tempfile::tempdir().unwrap();
        let old = Snapshot {
            tried_at: 0,
            read_at: 7,
            agents: vec![agent("me", true)],
        };
        // Any refresh reveals the per-user file name.
        shared_snapshot(dir.path(), || async { Ok(vec![]) }).await;
        let path = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "json"))
            .unwrap();
        save(dir.path(), &path, &old).unwrap();
        let fetches = Cell::new(0);
        for _ in 0..3 {
            let snapshot = shared_snapshot(dir.path(), || async {
                fetches.set(fetches.get() + 1);
                anyhow::bail!("offline")
            })
            .await;
            assert_eq!((snapshot.read_at, snapshot.agents.len()), (7, 1));
        }
        assert_eq!(fetches.get(), 1);
    }

    #[test]
    fn segment_counts_other_active_agents_and_hides_old_data() {
        let snapshot = Snapshot {
            tried_at: 1000,
            read_at: 1000,
            agents: vec![agent("me", true), agent("b", true), agent("c", false)],
        };
        let text = render_segment(&snapshot, "me", 1010).unwrap();
        assert!(text.contains("2 locks · 1 agents"), "{text}");
        assert!(render_segment(&snapshot, "stranger", 1010).is_none());
        assert!(render_segment(&snapshot, "me", 1000 + EXPIRED_SECS + 1).is_none());
    }
}
