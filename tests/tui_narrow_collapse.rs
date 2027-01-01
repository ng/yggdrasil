use ratatui::{Terminal, backend::TestBackend};
use ygg::tui::app::{ActiveView::*, App};

#[test]
fn shared_navigation_fits_and_stays_put() {
    let mut app = App::new("test-agent".into());
    assert_eq!(app.active_view, Chat);
    for width in [80, 100, 162] {
        let mut term = Terminal::new(TestBackend::new(width, 24)).unwrap();
        for view in [
            Chat, Dashboard, Dag, Tasks, Locks, Logs, Runs, RunGrid, Nerdy, Knowledge, Chat,
        ] {
            app.active_view = view;
            term.draw(|frame| app.draw_for_test(frame)).unwrap();
            let buf = term.backend().buffer();
            let row = |y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>();
            assert!(row(0).contains("test-agent"));
            let nav = row(1);
            for label in [
                "Messages",
                "Agents",
                "Dependencies",
                "Tasks",
                "Locks",
                "? More",
            ] {
                assert!(nav.contains(label), "{view:?} {nav}");
            }
            assert!(!(0..24).any(|y| row(y).contains("orchestration")));
        }
    }
}

#[tokio::test]
async fn messages_dependencies_and_more_share_shortcuts() {
    use crossterm::event::{KeyCode::*, KeyModifiers};
    let mut app = App::new("test-agent".into());
    let pool = sqlx::postgres::PgPoolOptions::new().connect_lazy_with(Default::default());
    for (key, view) in [
        (Char('2'), Dag),
        (Char('C'), Chat),
        (Tab, Dashboard),
        (Tab, Dag),
        (Char('?'), Dag),
        (Char('K'), Knowledge),
        (Char('C'), Chat),
    ] {
        app.handle_key(&pool, key, KeyModifiers::NONE).await;
        assert_eq!(app.active_view, view);
        assert_eq!(app.help.open, key == Char('?'));
    }
}
