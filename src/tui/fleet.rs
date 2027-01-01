//! Read-only activity for the current user. Recent updates are evidence of
//! activity, not proof that an agent process is still alive.
use ratatui::{
    prelude::*,
    widgets::{Block, List, ListItem, ListState},
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(sqlx::FromRow)]
struct Member {
    id: Uuid,
    name: String,
    state: String,
    age: i64,
    task: Option<String>,
    resource: Option<String>,
}
#[derive(Default)]
pub(super) struct Fleet {
    members: Vec<Member>,
    state: ListState,
    refreshed: Option<Instant>,
}

impl Fleet {
    pub fn selected(&self) -> Option<String> {
        self.members
            .get(self.state.selected()?)
            .map(|m| m.name.clone())
    }
    pub fn step(&mut self, delta: isize) {
        if !self.members.is_empty() {
            let next = (self.state.selected().unwrap_or(0) as isize + delta)
                .rem_euclid(self.members.len() as isize);
            self.state.select(Some(next as usize));
        }
    }
    pub async fn refresh(&mut self, pool: &sqlx::PgPool, force: bool) -> Result<(), sqlx::Error> {
        if !force
            && self
                .refreshed
                .is_some_and(|t| t.elapsed() < Duration::from_secs(30))
        {
            return Ok(());
        }
        let rows = sqlx::query_as::<_,Member>(
            "SELECT a.agent_id id, a.agent_name name, a.current_state::text state,
              greatest(0,extract(epoch from now()-a.updated_at)::bigint) age,
              (SELECT left(t.title,120) FROM tasks t WHERE t.assignee=a.agent_id AND t.status='in_progress' ORDER BY t.updated_at DESC LIMIT 1) task,
              (SELECT left(l.resource_key,120) FROM locks l WHERE l.agent_id=a.agent_id AND l.expires_at>now() ORDER BY l.acquired_at DESC LIMIT 1) resource
             FROM agents a WHERE a.user_id=$1 AND a.archived_at IS NULL AND a.current_state<>'shutdown'
             ORDER BY a.updated_at DESC,a.agent_id LIMIT 50")
            .bind(crate::db::user_id()).fetch_all(pool).await?;
        let pin = self
            .state
            .selected()
            .and_then(|i| self.members.get(i))
            .map(|m| m.id);
        let index = rows.iter().position(|m| Some(m.id) == pin).unwrap_or(0);
        self.state.select((!rows.is_empty()).then_some(index));
        self.members = rows;
        self.refreshed = Some(Instant::now());
        Ok(())
    }
    pub fn summary(&self) -> Line<'static> {
        if self.refreshed.is_none() {
            return Line::from(" Fleet  ·  Checking activity…").dark_gray();
        }
        let recent: Vec<_> = self.members.iter().filter(|m| m.age < 900).collect();
        let hosts = recent
            .iter()
            .filter_map(|m| crate::host::owner(&m.name))
            .collect::<HashSet<_>>();
        let mut parts = vec![
            Span::raw(" ◆ Fleet  ").cyan().bold(),
            Span::raw(format!(
                "{}{} seen in 15m",
                recent.len(),
                if recent.len() == 50 { "+" } else { "" }
            ))
            .bold(),
        ];
        if !hosts.is_empty() {
            parts.push(
                Span::raw(format!(
                    "  ·  {} known host{}",
                    hosts.len(),
                    if hosts.len() == 1 { "" } else { "s" }
                ))
                .gray(),
            )
        }
        if let Some(m) = recent.first() {
            parts.push(Span::raw("   /   ").dark_gray());
            parts.push(Span::raw(m.name.clone()).cyan());
            parts.push(
                Span::raw(format!(
                    "  {}",
                    m.task
                        .as_deref()
                        .or(m.resource.as_deref())
                        .unwrap_or(&m.state)
                ))
                .gray(),
            );
        }
        Line::from(parts)
    }
    pub fn render(&mut self, frame: &mut Frame, area: Rect) {
        let [summary, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        frame.render_widget(self.summary(), summary);
        let block = Block::bordered()
            .title(" Latest 50 agents  /  Last update · State · Current assignment and lock ");
        if self.members.is_empty() {
            frame.render_widget(
                ratatui::widgets::Paragraph::new(if self.refreshed.is_some() {
                    " No recent agents. Press C to view messages."
                } else {
                    " Checking fleet…"
                })
                .block(block),
                body,
            );
            return;
        }
        let items = self.members.iter().map(|m| {
            let age = match m.age {
                0..=59 => "<1m".into(),
                60..=3599 => format!("{}m", m.age / 60),
                3600..=86399 => format!("{}h", m.age / 3600),
                _ => format!("{}d", m.age / 86400),
            };
            let seen = if m.age < 900 {
                Span::raw(" ● ").cyan()
            } else {
                Span::raw(" ○ ").dark_gray()
            };
            let mut detail = vec![Span::raw("           "), Span::raw(m.state.clone()).gray()];
            if let Some(title) = &m.task {
                detail.push(Span::raw(format!("  ·  {title}")));
            }
            if let Some(key) = &m.resource {
                detail.push(Span::raw(format!("  ·  Lock  {key}")).yellow());
            }
            ListItem::new(vec![
                Line::from(vec![
                    seen,
                    Span::raw(format!("{age:>5}   ")).gray(),
                    Span::raw(&m.name).bold(),
                ]),
                Line::from(detail),
            ])
        });
        frame.render_stateful_widget(
            List::new(items)
                .block(block)
                .highlight_symbol("▌")
                .highlight_style(Style::default().bg(Color::Rgb(34, 58, 78))),
            body,
            &mut self.state,
        );
    }
}
