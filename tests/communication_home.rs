use crossterm::event::KeyCode::{self, *};
use ratatui::{Terminal, backend::TestBackend};
use uuid::Uuid;
use ygg::{
    cli::msg_cmd,
    db,
    lock::LockManager,
    models::agent::AgentRepo,
    tui::{chat_view::ChatView, locks_view::LocksView},
};

fn paint(view: &mut ChatView, me: &str, width: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, 20)).unwrap();
    term.draw(|f| view.render(f, f.area(), Default::default(), me))
        .unwrap();
    let buf = term.backend().buffer();
    (0..20)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn communication_home_keeps_replies_direct_and_leases_owned() {
    let pool = db::create_pool(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    let repo = AgentRepo::new(&pool, db::user_id());
    let me = format!("home-{}", Uuid::new_v4());
    let other = format!("peer-{}", Uuid::new_v4());
    let a = repo.register(&me).await.unwrap();
    let b = repo.register(&other).await.unwrap();
    msg_cmd::deliver(&pool, &other, Some(&me), "First note")
        .await
        .unwrap();
    let mut view = ChatView::new();
    view.refresh(&pool, &me).await;
    assert_eq!(view.unread_count(), 1);
    for width in [80, 132] {
        let text = paint(&mut view, &me, width);
        assert!(
            text.contains("First note") && text.contains("→ You"),
            "{text}"
        );
    }
    view.key(Right, &pool, &me).await;
    view.refresh(&pool, &me).await;
    assert!(paint(&mut view, &me, 80).contains("Inbox · 1"));
    for k in [Enter, Char('r'), Char('o'), Char('k'), Enter] {
        assert!(view.key(k, &pool, &me).await);
    }
    assert_eq!(
        msg_cmd::inbox(&pool, &other, false).await.unwrap()[0].body,
        "ok"
    );
    assert_eq!(msg_cmd::inbox(&pool, &me, false).await.unwrap().len(), 1);
    view.refresh(&pool, &me).await;
    for width in [80, 162] {
        let thread = paint(&mut view, &me, width);
        assert!(
            thread.contains("Conversation")
                && thread.find("First note").unwrap() < thread.find("   ok").unwrap()
        );
    }
    view.key(Esc, &pool, &me).await;
    view.key(Left, &pool, &me).await;
    view.refresh(&pool, &me).await;
    assert!(paint(&mut view, &me, 80).contains("Recent ·"));
    view.key(Char('c'), &pool, &me).await;
    for c in other.chars() {
        view.key(KeyCode::Char(c), &pool, &me).await;
    }
    view.key(Enter, &pool, &me).await;
    assert!(paint(&mut view, &me, 132).contains(&format!("To {other}")));
    view.key(Esc, &pool, &me).await;
    let mgr = LockManager::new(&pool, 300, db::user_id());
    let old = mgr.acquire(&me, b.agent_id).await.unwrap();
    let mut locks = LocksView::new();
    locks.locks = vec![old.clone()];
    locks.release_selected(&pool, 300, &me).await;
    assert!(mgr.acquire(&me, a.agent_id).await.is_err());
    sqlx::query("UPDATE locks SET expires_at=now()-interval '1 second' WHERE id=$1")
        .bind(old.id)
        .execute(&pool)
        .await
        .unwrap();
    let new = mgr.acquire(&me, b.agent_id).await.unwrap();
    assert_ne!(old.id, new.id);
    locks.release_selected(&pool, 300, &other).await;
    assert!(mgr.acquire(&me, a.agent_id).await.is_err());
    mgr.release(&me, b.agent_id).await.unwrap();
    for id in [a.agent_id, b.agent_id] {
        sqlx::query("DELETE FROM events WHERE agent_id=$1 OR recipient_agent_id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM agents WHERE agent_id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }
}
