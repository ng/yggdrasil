use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};
use uuid::Uuid;

#[tokio::test]
async fn lifecycle_tracks_sessions_and_only_owns_automatic_leases() {
    let url = std::env::var("DATABASE_URL").unwrap();
    let pool = ygg::db::create_pool(&url).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let sid = Uuid::new_v4().to_string();
    let key = format!("fixture:{sid}");
    let event = |client: &str, event: &str| {
        let mut process = Command::new(env!("CARGO_BIN_EXE_ygg"))
            .args(["hook", "dispatch", "--client", client, "--bindings"])
            .arg(dir.path().join(client))
            .env_remove("YGG_AGENT_NAME")
            .env("YGG_USER", "hook-test")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tool, input) = if client == "claude" {
            ("Edit", json!({"file_path":format!("/fixture/{sid}")}))
        } else {
            (
                "apply_patch",
                json!({"command":format!("*** Begin Patch\n*** Update File: {sid}\n*** End Patch")}),
            )
        };
        let payload = json!({"hook_event_name":event,"cwd":"/fixture","tool_name":tool,
            "session_id":sid,"tool_input":input,"prompt":"private sentinel"});
        writeln!(process.stdin.take().unwrap(), "{payload}").unwrap();
        let output = process.wait_with_output().unwrap();
        assert!(
            output.status.success()
                && !String::from_utf8_lossy(&output.stderr).contains("hook unavailable"),
            "{event}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    for client in ["claude", "codex"] {
        assert!(event(client, "SessionStart").contains(&format!("-{client}-")));
    }
    let (agent, session): (Uuid, Uuid) =
        sqlx::query_as("SELECT agent_id,session_id FROM sessions WHERE cc_session_id LIKE $1")
            .bind(format!("claude:%:{sid}"))
            .fetch_one(&pool)
            .await
            .unwrap();
    let manual = format!("manual-{sid}");
    let locks = ygg::lock::LockManager::new(&pool, 300, "hook-test");
    locks.acquire(&manual, agent).await.unwrap();
    assert!(event("claude", "PreToolUse").is_empty());
    assert!(
        locks
            .list_agent_locks(agent)
            .await
            .unwrap()
            .iter()
            .any(|l| l.resource_key == key)
    );
    let denial: Value = serde_json::from_str(&event("codex", "PreToolUse")).unwrap();
    assert_eq!(denial["hookSpecificOutput"]["permissionDecision"], "deny");
    event("claude", "PostToolUse");
    event("claude", "PreCompact");
    let note = event("claude", "UserPromptSubmit");
    assert!(
        note.contains("Pre-compaction checkpoint")
            && note.contains(&manual)
            && !note.contains("private sentinel")
    );
    assert!(!event("claude", "UserPromptSubmit").contains("checkpoint"));
    event("claude", "Stop");
    let left = locks.list_agent_locks(agent).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].resource_key, manual);
    assert!(event("codex", "PreToolUse").is_empty());
    event("codex", "SessionEnd");
    event("claude", "SessionEnd");
    let ended: bool =
        sqlx::query_scalar("SELECT ended_at IS NOT NULL FROM sessions WHERE session_id=$1")
            .bind(session)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(ended);
    locks.release(&manual, agent).await.unwrap();
}
