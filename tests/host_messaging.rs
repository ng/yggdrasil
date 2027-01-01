use std::process::Command;
use uuid::Uuid;

#[tokio::test]
async fn two_hosts_share_inboxes_without_local_tmux() {
    let user = format!("host-test-{}", Uuid::new_v4());
    let config = tempfile::tempdir().unwrap();
    let run = |host: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ygg"))
            .args(args)
            .env("YGG_USER", &user)
            .env("YGG_HOST_ID", host)
            .env("YGG_AGENT_NAME", "repo")
            .env("YGG_CONFIG_DIR", config.path())
            .env("YGG_DB_MODE", "external")
            .env_remove("YGG_AGENT_PERSONA")
            .env("PATH", config.path())
            .output()
            .unwrap()
    };
    for host in ["left", "right"] {
        assert!(run(host, &["agent-tool", "Read"]).status.success());
    }
    assert!(
        run(
            "left",
            &["msg", "send", "--to", "host+right+repo", "--push", "hello"]
        )
        .status
        .success()
    );
    let inbox = run("right", &["msg", "inbox"]);
    let text = String::from_utf8(inbox.stdout).unwrap();
    assert!(text.contains("host+left+repo") && text.contains("hello"));
    assert!(
        !run(
            "left",
            &["msg", "send", "--to", "host+right+missing", "hello"]
        )
        .status
        .success()
    );
    assert!(
        !run(
            "left",
            &["interrupt", "take-over", "--agent", "host+right+repo"]
        )
        .status
        .success()
    );
    let pool = ygg::db::create_pool(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM events WHERE agent_id IN (SELECT agent_id FROM agents WHERE user_id=$1)",
    )
    .bind(&user)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM agents WHERE user_id=$1")
        .bind(&user)
        .execute(&pool)
        .await
        .unwrap();
}
