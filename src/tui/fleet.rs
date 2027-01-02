//! Read-only activity for the current user. Recent updates are evidence of
//! activity, not proof that an agent process is still alive.
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, List, ListItem, ListState, Paragraph, Wrap},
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
    sent: Vec<i64>,
    received: Vec<i64>,
}
#[derive(Default)]
pub(super) struct Fleet {
    members: Vec<Member>,
    state: ListState,
    refreshed: Option<Instant>,
}

impl Member {
    fn host(&self) -> &str {
        crate::host::owner(&self.name).unwrap_or("Unassigned host")
    }
    fn seen(&self) -> String {
        match self.age {
            0..=59 => "<1m".into(),
            60..=3599 => format!("{}m", self.age / 60),
            3600..=86399 => format!("{}h", self.age / 3600),
            _ => format!("{}d", self.age / 86400),
        }
    }
    fn signal(&self) -> Span<'static> {
        if self.state == "error" {
            Span::raw(" ! ").red().bold()
        } else if self.age < 900 {
            Span::raw(" ● ").cyan()
        } else {
            Span::raw(" ○ ").dark_gray()
        }
    }
}

fn wave(series: &[i64], peak: i64) -> String {
    let levels = ['·', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    series
        .iter()
        .map(|v| levels[((v * 8 + peak - 1) / peak) as usize])
        .collect()
}

impl Fleet {
    pub fn jump_host(&mut self, forward: bool) {
        let Some(i) = self.state.selected() else {
            return;
        };
        let n = self.members.len();
        if let Some(j) = (1..n)
            .map(|d| {
                if forward {
                    (i + d) % n
                } else {
                    (i + n - d) % n
                }
            })
            .find(|&j| self.members[j].host() != self.members[i].host())
        {
            self.state.select(
                self.members
                    .iter()
                    .position(|m| m.host() == self.members[j].host()),
            );
        }
    }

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
        let mut rows = sqlx::query_as::<_,Member>(
            "WITH recent AS MATERIALIZED (
                SELECT e.agent_id sender,e.recipient_agent_id recipient,
                    floor(extract(epoch FROM now()-e.created_at)/300)::int bucket
                FROM events e WHERE e.event_kind='message' AND e.created_at>now()-interval '1 hour'
                  AND e.created_at<=now() AND (e.user_id=$1 OR nullif(e.user_id,'') IS NULL)
             ), traffic AS (
                SELECT actor,bucket,count(*) FILTER(WHERE outgoing) sent,count(*) FILTER(WHERE NOT outgoing) received
                FROM recent CROSS JOIN LATERAL (VALUES(sender,true),(recipient,false)) endpoints(actor,outgoing)
                WHERE actor IS NOT NULL GROUP BY actor,bucket
             )
             SELECT a.agent_id id, a.agent_name name, a.current_state::text state,
              greatest(0,extract(epoch from now()-a.updated_at)::bigint) age,
              (SELECT left(t.title,120) FROM tasks t WHERE t.assignee=a.agent_id AND t.status='in_progress' ORDER BY t.updated_at DESC LIMIT 1) task,
              (SELECT left(l.resource_key,120) FROM locks l WHERE l.agent_id=a.agent_id AND l.expires_at>now() ORDER BY l.acquired_at DESC LIMIT 1) resource,
              stats.sent, stats.received
             FROM (SELECT * FROM agents WHERE user_id=$1 AND archived_at IS NULL AND current_state<>'shutdown'
                   ORDER BY updated_at DESC,agent_id LIMIT 50) a
             CROSS JOIN LATERAL (
               SELECT array_agg(coalesce(t.sent,0) ORDER BY b DESC) sent,
                      array_agg(coalesce(t.received,0) ORDER BY b DESC) received
               FROM generate_series(0,11) b LEFT JOIN traffic t ON t.actor=a.agent_id AND t.bucket=b
             ) stats ORDER BY a.updated_at DESC,a.agent_id")
            .bind(crate::db::user_id()).fetch_all(pool).await?;
        // Preserve recency within each host and put the most recently seen host first.
        let mut hosts = Vec::new();
        for m in &rows {
            if !hosts.iter().any(|h| h == m.host()) {
                hosts.push(m.host().to_owned());
            }
        }
        rows.sort_by_key(|m| hosts.iter().position(|h| h == m.host()));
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
        if self.members.is_empty() {
            frame.render_widget(
                Paragraph::new(if self.refreshed.is_some() {
                    " No agents to show. Press C for messages."
                } else {
                    " Checking fleet…"
                })
                .block(Block::bordered().title(" Fleet ")),
                body,
            );
            return;
        }
        let [roster, detail] = if body.width >= 100 {
            Layout::horizontal([Constraint::Percentage(52), Constraint::Percentage(48)]).areas(body)
        } else {
            Layout::vertical([
                Constraint::Min(4),
                Constraint::Length(body.height.saturating_sub(5).min(12)),
            ])
            .areas(body)
        };
        let active = self.state.selected().unwrap_or(0);
        let agent = &self.members[active];
        let mut items = Vec::new();
        for (i, m) in self.members.iter().enumerate() {
            let mut lines = Vec::new();
            if i == 0 || self.members[i - 1].host() != m.host() {
                let group = &self.members[i..];
                let total = group
                    .iter()
                    .take_while(|other| other.host() == m.host())
                    .count();
                let recent = group[..total]
                    .iter()
                    .filter(|other| other.age < 900)
                    .count();
                lines.push(Line::from(vec![
                    Span::raw(format!(" ◈  {}  ", m.host())).bold().cyan(),
                    Span::raw(format!("{recent}/{total} seen in 15m")).gray(),
                ]));
            }
            let glyph = if m.resource.is_some() {
                "◆"
            } else if m.task.is_some() {
                "▸"
            } else {
                " "
            };
            let style = if i == active {
                Style::default().bg(Color::Rgb(34, 58, 78)).bold()
            } else {
                Style::default()
            };
            lines.push(
                Line::from(vec![
                    Span::raw(if i == active { "▌" } else { " " }).cyan(),
                    m.signal(),
                    Span::raw(format!("{:>4}  ", m.seen())).gray(),
                    Span::raw(format!("{glyph} ")).yellow(),
                    Span::raw(&m.name),
                ])
                .style(style),
            );
            items.push(ListItem::new(lines));
        }
        let panel = |title: &'static str| {
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::default().dark_gray())
                .title(Span::raw(title).gray())
        };
        frame.render_stateful_widget(
            List::new(items).block(panel(" Roster  /  Latest 50 ")),
            roster,
            &mut self.state,
        );
        let peak = *agent
            .sent
            .iter()
            .chain(&agent.received)
            .max()
            .unwrap_or(&0)
            .max(&1);
        let mut lines = vec![
            Line::from(vec![agent.signal(), Span::raw(&agent.name).bold()]),
            Line::from(format!(
                "   {}  ·  {}  ·  seen {} ago",
                agent.host(),
                agent.state,
                agent.seen()
            ))
            .gray(),
        ];
        if detail.height > 15 {
            lines.push(Line::raw(""));
        }
        lines.extend([
            Line::from("   MESSAGES   /   60m ago → now   ·   5m bins")
                .cyan()
                .bold(),
            Line::from(vec![
                Span::raw("   ↑ Sent     "),
                Span::raw(wave(&agent.sent, peak)).cyan(),
                Span::raw(format!("  {}", agent.sent.iter().sum::<i64>())).bold(),
            ]),
            Line::from(vec![
                Span::raw("   ↓ Received "),
                Span::raw(wave(&agent.received, peak)).magenta(),
                Span::raw(format!("  {}", agent.received.iter().sum::<i64>())).bold(),
            ]),
        ]);
        if detail.height > 15 {
            lines.push(Line::raw(""));
        }
        for (label, value) in [
            ("▸ Assignment", agent.task.as_deref()),
            ("◆ Lock", agent.resource.as_deref()),
        ] {
            lines.push(Line::from(format!("   {label}")).cyan().bold());
            lines.push(Line::from(format!("   {}", value.unwrap_or("None"))).fg(
                if value.is_some() {
                    Color::White
                } else {
                    Color::DarkGray
                },
            ));
        }
        frame.render_widget(
            Paragraph::new(lines).wrap(Wrap { trim: false }).block(
                panel(" Agent  /  m Message ").title_bottom(Span::raw(" [ ] Switch host ").cyan()),
            ),
            detail,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn message_bins_and_host_navigation() {
        assert_eq!(wave(&[0, 1, 4, 8], 8), "·▁▄█");
        let mut fleet = Fleet::default();
        for name in ["host+mac+one", "host+mac+two", "host+pc+three"] {
            fleet.members.push(Member {
                id: Uuid::new_v4(),
                name: name.into(),
                age: 30,
                state: "idle".into(),
                task: None,
                resource: None,
                sent: vec![0; 12],
                received: vec![0; 12],
            });
        }
        fleet.state.select(Some(1));
        fleet.jump_host(true);
        assert_eq!(fleet.state.selected(), Some(2));
        fleet.jump_host(false);
        assert_eq!(fleet.state.selected(), Some(0));
        for width in [80, 162] {
            let mut term =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 22)).unwrap();
            term.draw(|f| fleet.render(f, f.area())).unwrap();
            let body = term
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            for text in [
                "Roster",
                "host+mac+one",
                "Received",
                "Assignment",
                "Switch host",
            ] {
                assert!(body.contains(text), "{text} at {width}");
            }
        }
    }
}
