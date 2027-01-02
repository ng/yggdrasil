//! Shared client lifecycle. No prompts, transcripts, tool arguments or outputs
//! are persisted. Only structured file editors participate in automatic locking.
use super::hook_install::{Client, EVENTS};
use crate::{config::AppConfig, models::agent::AgentRepo};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

fn slug(value: &str) -> String {
    value
        .chars()
        .take(50)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

fn identity(dir: &Path, id: &str, client: Client, repo: &str, host: &str) -> Result<String> {
    ensure!(
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "invalid session id"
    );
    let path = dir.join(format!("{id}.name"));
    if !path.try_exists()? {
        fs::create_dir_all(dir)?;
        let name = std::env::var("YGG_AGENT_NAME")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{repo}@{host}-{}-{}",
                    client.name(),
                    &Uuid::new_v4().simple().to_string()[..12]
                )
            });
        validate(&name)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        std::io::Write::write_all(&mut tmp, name.as_bytes())?;
        if let Err(e) = tmp.persist_noclobber(&path)
            && e.error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.error.into());
        }
    }
    ensure!(
        !path.is_symlink() && fs::metadata(&path)?.len() <= 256,
        "invalid binding"
    );
    let name = fs::read_to_string(path)?.trim().to_owned();
    validate(&name)?;
    Ok(name)
}

fn validate(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 160
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.@:-+".contains(&b)),
        "invalid agent name"
    );
    Ok(())
}

fn local_path(raw: &str) -> PathBuf {
    let s = raw.replace('\\', "/");
    if s.as_bytes().get(1..3) == Some(b":/") && s.as_bytes()[0].is_ascii_alphabetic() {
        PathBuf::from(format!("/mnt/{}/{}", s[..1].to_lowercase(), &s[3..]))
    } else {
        PathBuf::from(s)
    }
}

fn resources(payload: &Value, root: &Path, cwd: &Path, repo: &str) -> BTreeSet<String> {
    let input = &payload["tool_input"];
    let mut paths = Vec::new();
    match payload["tool_name"].as_str() {
        Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit") => {
            paths.extend(
                ["file_path", "path", "notebook_path"]
                    .iter()
                    .filter_map(|key| input[*key].as_str()),
            );
        }
        Some("apply_patch") => {
            if let Some(patch) = input["command"]
                .as_str()
                .or_else(|| input["patch"].as_str())
                .or_else(|| input.as_str())
            {
                for line in patch.lines() {
                    if let Some(path) = [
                        "*** Update File: ",
                        "*** Add File: ",
                        "*** Delete File: ",
                        "*** Move to: ",
                    ]
                    .iter()
                    .find_map(|prefix| line.strip_prefix(prefix))
                    {
                        paths.push(path.trim());
                    }
                }
            }
        }
        _ => {}
    }
    paths
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| {
            let full = cwd.join(local_path(s));
            let mut normal = PathBuf::new();
            for part in full.components() {
                if part == std::path::Component::ParentDir {
                    normal.pop();
                } else {
                    normal.push(part);
                }
            }
            match normal.strip_prefix(root) {
                Ok(relative) => format!("{repo}:{}", relative.display()),
                Err(_) => normal.display().to_string(),
            }
        })
        .collect()
}

// Acquire a whole patch atomically. A manually held lease is never adopted.
// Keep exact lease IDs so cleanup cannot release replacement or manual locks.
async fn acquire(
    pool: &PgPool,
    session: Uuid,
    agent: Uuid,
    keys: BTreeSet<String>,
    ttl: u64,
) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    let keys: Vec<_> = keys.into_iter().collect();
    let ids:Vec<(String,Uuid)>=sqlx::query_as(
        "INSERT INTO locks(resource_key,agent_id,expires_at,user_id)
         SELECT k,$2,now()+make_interval(secs=>$3),$4 FROM unnest($1::text[]) k ORDER BY k
         ON CONFLICT(resource_key) DO UPDATE SET id=excluded.id,agent_id=excluded.agent_id,
         user_id=excluded.user_id,acquired_at=now(),heartbeat_at=now(),expires_at=excluded.expires_at
         WHERE locks.expires_at<=now() RETURNING resource_key,id")
        .bind(&keys).bind(agent).bind(ttl as f64).bind(crate::db::user_id()).fetch_all(&mut *tx).await?;
    if ids.len() != keys.len() {
        let conflict:Option<String>=sqlx::query_scalar("SELECT resource_key FROM locks WHERE resource_key=ANY($1) AND agent_id<>$2 AND expires_at>now() LIMIT 1")
            .bind(&keys).bind(agent).fetch_optional(&mut *tx).await?;
        if let Some(key) = conflict {
            tx.rollback().await?;
            println!(
                "{}",
                json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":format!("Yggdrasil lock held by another agent: {key}. Check ygg lock list.")}})
            );
            return Ok(());
        }
    }
    if !ids.is_empty() {
        let leases: Vec<_> = ids.iter().map(|(_, id)| id.to_string()).collect();
        sqlx::query("UPDATE sessions SET metadata=jsonb_set(metadata,'{hook_leases}',coalesce(metadata->'hook_leases','[]'::jsonb)||to_jsonb($2::text[])) WHERE session_id=$1")
            .bind(session).bind(leases).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn dispatch(client: Client, dir: &Path, payload: &Value) -> Result<()> {
    let event = payload["hook_event_name"].as_str().unwrap_or("");
    if !EVENTS.contains(&event)
        || payload["agent_id"].is_string()
        || payload["subagent_id"].is_string()
    {
        return Ok(());
    }
    let id = payload["session_id"]
        .as_str()
        .context("missing session id")?;
    let cwd = payload["cwd"]
        .as_str()
        .map(local_path)
        .unwrap_or(std::env::current_dir()?);
    let root = cwd
        .ancestors()
        .find(|d| d.join(".git").exists())
        .unwrap_or(&cwd);
    let repo = slug(root.file_name().and_then(|n| n.to_str()).unwrap_or("agent"));
    let host = slug(
        std::env::var("YGG_HOST_ID")
            .or_else(|_| fs::read_to_string("/etc/hostname"))
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "local".into())
            .trim(),
    );
    let name = identity(dir, id, client, &repo, &host)?;
    let sid = format!("{}:{host}:{id}", client.name());
    let config = AppConfig::from_env()?;
    let pool = crate::db::connect(&config.database).await?;
    let agents = AgentRepo::new(&pool, crate::db::user_id());
    let agent = match agents.get_by_name(&name).await? {
        Some(a) => a,
        None if matches!(event, "Stop" | "SessionEnd") => return Ok(()),
        None => agents.register(&name).await?,
    };
    let tool = payload["tool_name"].as_str().map(slug);
    let state = match event {
        "PreToolUse" => "waiting_tool",
        "PostToolUse" | "UserPromptSubmit" => "executing",
        "PreCompact" => "context_flush",
        _ => "idle",
    };
    let ending = matches!(event, "Stop" | "SessionEnd");
    let (session,metadata,last):(Uuid,Value,Option<String>)=sqlx::query_as(
        "WITH tracked AS (
         INSERT INTO sessions (cc_session_id,agent_id,current_state,last_tool,user_id,ended_at)
         VALUES ($1,$2,$3::agent_state,$4,$5,CASE WHEN $6 THEN now() END)
         ON CONFLICT(cc_session_id) DO UPDATE SET updated_at=now(), current_state=excluded.current_state,
         last_tool=coalesce(excluded.last_tool,sessions.last_tool),ended_at=excluded.ended_at
         WHERE sessions.agent_id=excluded.agent_id
         RETURNING session_id,metadata,last_tool),
         activity AS (UPDATE agents SET current_state=$3::agent_state,updated_at=now(),
            metadata=metadata||jsonb_build_object('last_tool',$4::text)
            WHERE agent_id=$2 AND EXISTS(SELECT 1 FROM tracked)),
         heartbeat AS (UPDATE task_runs SET heartbeat_at=now(),updated_at=now()
            WHERE agent_id=$2 AND state='running' AND EXISTS(SELECT 1 FROM tracked))
         SELECT session_id,metadata,last_tool FROM tracked")
        .bind(sid).bind(agent.agent_id).bind(state).bind(tool).bind(crate::db::user_id()).bind(event=="SessionEnd").fetch_one(&pool).await?;
    if let Some(ids) = metadata["hook_leases"].as_array().filter(|a| !a.is_empty()) {
        let ids: Vec<_> = ids
            .iter()
            .filter_map(|v| v.as_str()?.parse::<Uuid>().ok())
            .collect();
        if ending {
            sqlx::query(
                "WITH released AS (DELETE FROM locks WHERE agent_id=$1 AND id=ANY($2))
                UPDATE sessions SET metadata=metadata-'hook_leases' WHERE session_id=$3",
            )
            .bind(agent.agent_id)
            .bind(&ids)
            .bind(session)
            .execute(&pool)
            .await?;
        } else {
            sqlx::query(
                "UPDATE locks SET heartbeat_at=now(),expires_at=now()+make_interval(secs=>$3)
               WHERE agent_id=$1 AND id=ANY($2) AND expires_at>now()",
            )
            .bind(agent.agent_id)
            .bind(ids)
            .bind(config.lock_ttl_secs as f64)
            .execute(&pool)
            .await?;
        }
    }
    match event {
        "PreToolUse" => {
            acquire(
                &pool,
                session,
                agent.agent_id,
                resources(payload, root, &cwd, &repo),
                config.lock_ttl_secs,
            )
            .await?
        }
        "PreCompact" => {
            // Preserve manual handoffs. Only save coordination metadata.
            sqlx::query("UPDATE sessions SET metadata=metadata||jsonb_build_object('hook_checkpoint',
                jsonb_build_object('repo',$2::text,'last_tool',$3::text,'at',now(),
                'runs',(SELECT jsonb_agg(run_id) FROM task_runs WHERE agent_id=$4 AND state='running'),
                'locks',(SELECT jsonb_agg(resource_key) FROM locks WHERE agent_id=$4 AND expires_at>now())))
                WHERE session_id=$1")
                .bind(session).bind(repo).bind(last).bind(agent.agent_id).execute(&pool).await?;
        }
        "SessionStart" | "UserPromptSubmit" | "Stop" => {
            let note = metadata
                .get("hook_checkpoint")
                .map(|v| v.to_string().chars().take(1500).collect::<String>());
            super::hook_cmd::emit_inbox(
                &pool,
                &agent,
                event,
                config.lock_ttl_secs,
                note.as_deref(),
            )
            .await?;
            if note.is_some() && event == "UserPromptSubmit" {
                sqlx::query("UPDATE sessions SET metadata=metadata-'hook_checkpoint' WHERE session_id=$1 AND metadata->'hook_checkpoint'=$2")
                    .bind(session).bind(&metadata["hook_checkpoint"]).execute(&pool).await?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patch_and_edit_share_keys() {
        let root = Path::new("/mnt/c/code/ride");
        let edit = json!({"tool_name":"Edit","tool_input":{"file_path":"C:\\code\\ride\\foo.rs"}});
        let patch = json!({"tool_name":"apply_patch","tool_input":{"command":"*** Begin Patch\n*** Update File: foo.rs\n*** Move to: bar.rs\n*** End Patch"}});
        assert!(resources(&edit, root, root, "ride").contains("ride:foo.rs"));
        assert_eq!(
            resources(&patch, root, root, "ride"),
            BTreeSet::from(["ride:foo.rs".into(), "ride:bar.rs".into()])
        );
    }
}
