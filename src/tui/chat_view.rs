//! Communication home. Reading a message here never consumes the hook inbox.
use crate::{cli::msg_cmd, db::user_id};
use chrono::{DateTime, Local, Utc};
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow)]
struct Message {
    id: Uuid,
    sender: String,
    recipient: Option<String>,
    body: String,
    created_at: DateTime<Utc>,
    pending: bool,
}

#[derive(Default)]
enum Mode {
    #[default]
    Browse,
    Search,
    Read,
    Directory,
    Write(Option<String>),
}

#[derive(Default)]
pub struct ChatView {
    messages: Vec<Message>,
    thread: Vec<Message>,
    follow_latest: bool,
    anchor: Option<Uuid>,
    max_scroll: u16,
    contacts: Vec<(String, DateTime<Utc>)>,
    mode: Mode,
    folder: usize,
    filter: String,
    draft: String,
    query: String,
    selection: ListState,
    contact: ListState,
    scroll: u16,
    notice: String,
    pub(super) loaded: bool,
    pub(super) offline: bool,
    dirty: bool,
    // Message identities plus MVCC row versions catch claims and edits.
    revision: Option<(String, i64)>,
}

const FOLDERS: [&str; 4] = ["Recent", "Inbox", "Sent", "Broadcasts"];
impl ChatView {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn unread_count(&self) -> usize {
        self.revision.as_ref().map_or(0, |r| r.1 as usize)
    }
    pub fn needs_refresh(&self) -> bool {
        self.dirty
    }

    fn selected(&self) -> Option<&Message> {
        self.visible()
            .get(self.selection.selected().unwrap_or(0))
            .copied()
    }
    fn visible(&self) -> Vec<&Message> {
        let q = self.filter.to_lowercase();
        self.messages
            .iter()
            .filter(|m| {
                q.is_empty()
                    || m.sender.to_lowercase().contains(&q)
                    || m.recipient
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
                    || m.body.to_lowercase().contains(&q)
            })
            .collect()
    }
    fn recipients(&self) -> Vec<&(String, DateTime<Utc>)> {
        let q = self.query.to_lowercase();
        self.contacts
            .iter()
            .filter(|(name, _)| name.to_lowercase().contains(&q))
            .collect()
    }
    pub fn write(&mut self, to: Option<String>, draft: String) {
        self.thread.clear();
        self.mode = Mode::Write(to);
        self.draft = draft;
        self.notice.clear();
    }
    fn reply(&mut self, me: &str) {
        if let Some(m) = self.selected() {
            let target = if m.sender == me {
                m.recipient.clone()
            } else {
                Some(m.sender.clone())
            };
            if let Some(name) = target {
                if !self.thread.is_empty() && (m.sender == me || m.recipient.as_deref() == Some(me))
                {
                    self.mode = Mode::Write(Some(name));
                    self.draft.clear();
                    self.notice.clear();
                } else {
                    self.write(Some(name), String::new())
                }
            } else {
                self.notice = "Use b for a new broadcast".into();
            }
        }
    }
    async fn load_thread(&mut self, pool: &PgPool) -> Result<(), sqlx::Error> {
        let Some(m) = self.selected() else {
            return Ok(());
        };
        let Some(to) = &m.recipient else {
            self.thread.clear();
            return Ok(());
        };
        let mut rows=sqlx::query_as::<_,Message>(
            "SELECT e.id,e.agent_name sender,a.agent_name recipient,COALESCE(e.payload->>'body','') body,e.created_at,false pending
             FROM events e JOIN agents a ON a.agent_id=e.recipient_agent_id
             LEFT JOIN agents s ON s.agent_id=e.agent_id
             WHERE e.event_kind='message' AND a.user_id=$1
             AND COALESCE(NULLIF(e.user_id,''),s.user_id,a.user_id)=$1
             AND ((e.agent_name=$2 AND a.agent_name=$3) OR (e.agent_name=$3 AND a.agent_name=$2))
             ORDER BY e.created_at DESC,e.id DESC LIMIT 100")
            .bind(user_id()).bind(&m.sender).bind(to).fetch_all(pool).await?;
        rows.reverse();
        self.thread = rows;
        Ok(())
    }

    fn reset(&mut self) {
        self.thread.clear();
        self.mode = Mode::Browse;
        self.selection.select(Some(0));
        self.scroll = 0;
        self.filter.clear();
        self.notice.clear();
    }

    // A small revision check avoids downloading unchanged bodies every tick.
    // A folder has its own limit so busy project traffic cannot evict the inbox.
    pub async fn refresh(&mut self, pool: &PgPool, me: &str) {
        self.dirty = false;
        self.offline = self.load(pool, me).await.is_err();
    }

    async fn load(&mut self, pool: &PgPool, me: &str) -> Result<(), sqlx::Error> {
        let head:(String,i64)=sqlx::query_as(
            "SELECT md5(COALESCE(string_agg(e.id::text || ':' || e.xmin::text, ',' ORDER BY e.id),'')),
             count(*) FILTER (WHERE a.agent_name=$2 AND a.user_id=$1 AND NOT (e.payload ? 'ygg_read_at') AND e.created_at>COALESCE(a.message_cursor,'-infinity'))
             FROM events e LEFT JOIN agents a ON a.agent_id=e.recipient_agent_id
             WHERE e.event_kind='message'")
            .bind(user_id()).bind(me).fetch_one(pool).await?;
        if self.revision.as_ref() == Some(&head) {
            return Ok(());
        }
        let old = self.selected().map(|m| m.id);
        let rows=sqlx::query_as::<_,Message>(
            "SELECT e.id,e.agent_name sender,a.agent_name recipient,COALESCE(e.payload->>'body','') body,e.created_at,
             COALESCE(a.agent_name=$2 AND NOT (e.payload ? 'ygg_read_at') AND e.created_at>COALESCE(a.message_cursor,'-infinity'),false) pending
             FROM events e LEFT JOIN agents a ON a.agent_id=e.recipient_agent_id
             LEFT JOIN agents s ON s.agent_id=e.agent_id
             WHERE e.event_kind='message'
             AND COALESCE(NULLIF(e.user_id,''),s.user_id,a.user_id)=$1
             AND CASE $3::int WHEN 1 THEN a.agent_name=$2 WHEN 2 THEN e.agent_name=$2 WHEN 3 THEN e.recipient_agent_id IS NULL ELSE true END
             ORDER BY e.created_at DESC,e.id DESC LIMIT 100")
            .bind(user_id()).bind(me).bind(self.folder as i32).fetch_all(pool).await?;
        self.messages = rows;
        self.loaded = true;

        let pos = old.and_then(|id| self.visible().iter().position(|m| m.id == id));
        if old.is_some() && pos.is_none() && matches!(self.mode, Mode::Read) {
            self.mode = Mode::Browse;
            self.notice = "Message no longer in this folder".into();
        }
        self.selection.select(Some(pos.unwrap_or(0)));
        if matches!(self.mode, Mode::Read) {
            self.load_thread(pool).await?;
        }
        self.revision = Some(head);
        Ok(())
    }

    pub async fn key(&mut self, code: KeyCode, pool: &PgPool, me: &str) -> bool {
        use KeyCode::*;
        if matches!(self.mode, Mode::Browse | Mode::Read)
            && matches!(code, Left | Right | Char('f') | Char('F'))
        {
            let n = FOLDERS.len();
            self.folder = (self.folder
                + if matches!(code, Left | Char('F')) {
                    n - 1
                } else {
                    1
                })
                % n;
            self.reset();
            self.invalidate();
            self.messages.clear();
            self.loaded = false;
            return true;
        }
        match &self.mode {
            Mode::Write(to) => {
                let to = to.clone();
                match code {
                    Esc => {
                        self.mode = if self.thread.is_empty() {
                            Mode::Browse
                        } else {
                            Mode::Read
                        };
                        self.notice.clear()
                    }
                    Backspace => {
                        self.draft.pop();
                    }
                    Char(c) => self.draft.push(c),
                    Enter if !self.draft.trim().is_empty() => {
                        match msg_cmd::deliver(pool, me, to.as_deref(), self.draft.trim()).await {
                            Ok(_) => {
                                if !self.thread.is_empty() {
                                    self.mode = Mode::Read;
                                    self.draft.clear();
                                    self.follow_latest = true;
                                    self.anchor = None;
                                    self.notice = "Reply sent".into();
                                    self.invalidate();
                                    return true;
                                }
                                self.folder = if to.is_some() { 2 } else { 3 };
                                self.reset();
                                self.messages.clear();
                                self.draft.clear();
                                self.notice = to
                                    .map(|t| format!("Sent to {t}"))
                                    .unwrap_or_else(|| "Broadcast sent".into());
                                self.invalidate();
                            }
                            Err(_) => {
                                self.notice =
                                    "Send failed. Check recipient and connection. Draft kept."
                                        .into()
                            }
                        }
                    }
                    _ => {}
                }
            }
            Mode::Directory => match code {
                Esc => self.mode = Mode::Browse,
                Char(c) => {
                    self.query.push(c);
                    self.contact.select(Some(0))
                }
                Backspace => {
                    self.query.pop();
                    self.contact.select(Some(0))
                }
                Up | Down => {
                    let len = self.recipients().len();
                    move_by(&mut self.contact, code, len)
                }
                Enter => {
                    if let Some((name, _)) =
                        self.recipients().get(self.contact.selected().unwrap_or(0))
                    {
                        self.write(Some(name.clone()), String::new());
                    }
                }
                _ => {}
            },
            Mode::Search => {
                match code {
                    Esc => {
                        self.filter.clear();
                        self.mode = Mode::Browse
                    }
                    Enter => self.mode = Mode::Browse,
                    Char(c) => self.filter.push(c),
                    Backspace => {
                        self.filter.pop();
                    }
                    _ => {}
                }
                self.selection.select(Some(0));
            }
            Mode::Read => match code {
                Esc | Enter => {
                    self.thread.clear();
                    self.mode = Mode::Browse;
                }
                Tab | BackTab | Char('q' | '?' | 'C' | '1' | '2' | '3' | '9') => {
                    self.thread.clear();
                    self.mode = Mode::Browse;
                    return false;
                }
                Char('r') => self.reply(me),
                Down | PageDown | End => {
                    let step = match code {
                        End => u16::MAX,
                        PageDown => 10,
                        _ => 1,
                    };
                    self.scroll = self.scroll.saturating_add(step).min(self.max_scroll);
                    self.follow_latest = self.scroll == self.max_scroll;
                }
                Up | PageUp | Home => {
                    self.follow_latest = false;
                    self.scroll = self.scroll.saturating_sub(match code {
                        Home => u16::MAX,
                        PageUp => 10,
                        _ => 1,
                    });
                }
                _ => {}
            },
            Mode::Browse => {
                self.notice.clear();
                match code {
                    Char('c') => {
                        let contacts=sqlx::query_as("SELECT agent_name,max(updated_at) FROM agents WHERE user_id=$1 AND archived_at IS NULL GROUP BY agent_name ORDER BY max(updated_at) DESC,agent_name")
                            .bind(user_id()).fetch_all(pool).await;
                        match contacts {
                            Ok(rows) => {
                                self.contacts = rows;
                                self.query.clear();
                                self.contact.select(Some(0));
                                self.mode = Mode::Directory;
                            }
                            Err(_) => self.notice = "Unable to load agent directory".into(),
                        }
                    }
                    Char('b') => self.write(None, String::new()),
                    Char('r') => self.reply(me),
                    Char('a') => {
                        if let Some(m) = self.selected().filter(|m| m.recipient.is_none()) {
                            self.notice = match msg_cmd::claim_inbox(pool, m.id, me).await {
                                Ok(()) => "Broadcast claimed".into(),
                                Err(_) => {
                                    "Could not claim broadcast. Check your agent registration."
                                        .into()
                                }
                            };
                            self.invalidate()
                        }
                    }
                    Char('/') => self.mode = Mode::Search,
                    Esc => self.reset(),
                    Enter if self.selected().is_some() => {
                        self.mode = Mode::Read;
                        self.scroll = 0;
                        self.follow_latest = false;
                        self.anchor = self.selected().map(|m| m.id);
                        self.thread.clear();
                        if self.load_thread(pool).await.is_err() {
                            self.notice =
                                "Conversation unavailable · showing selected message".into();
                        }
                    }
                    Up | Down => {
                        let len = self.visible().len();
                        move_by(&mut self.selection, code, len);
                    }
                    _ => return false,
                }
            }
        }
        true
    }
    fn invalidate(&mut self) {
        self.revision = None;
        self.dirty = true;
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, keys: Rect, me: &str) {
        let [folders, main, status] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(area);
        frame.render_widget(
            Line::from(
                FOLDERS
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let label = format!(" {name} ");
                        if i == self.folder {
                            Span::raw(label).cyan().underlined().bold()
                        } else {
                            Span::raw(label).gray()
                        }
                    })
                    .chain(std::iter::once(
                        Span::raw("  ← → Folders   Tab Views").gray(),
                    ))
                    .collect::<Vec<_>>(),
            ),
            folders,
        );

        let visible = self.visible();
        let selected = self.selected().cloned();
        let count = visible.len();
        let list_width = if area.width >= 94 {
            area.width * 2 / 5
        } else {
            area.width
        };
        let [list_area, preview] =
            Layout::horizontal([Constraint::Length(list_width), Constraint::Min(0)]).areas(main);
        let items = visible
            .iter()
            .map(|m| {
                let recipient = m.recipient.as_deref().unwrap_or("Everyone");
                let from = if m.sender == me { "You" } else { &m.sender };
                let to = if recipient == me { "You" } else { recipient };
                let budget = (list_width as usize).saturating_sub(23);
                let left = (budget / 2)
                    .max(budget.saturating_sub(to.chars().count()))
                    .min(from.chars().count());
                let name = format!(
                    "{} → {}",
                    compact_name(from, left),
                    compact_name(to, budget - left)
                );
                let mark = if m.pending {
                    "● "
                } else if m.recipient.is_none() {
                    "◈ "
                } else {
                    "  "
                };
                ListItem::new(vec![
                    Line::from(vec![
                        Span::raw(mark).cyan(),
                        Span::raw(
                            m.created_at
                                .with_timezone(&Local)
                                .format("%m/%d %H:%M  ")
                                .to_string(),
                        )
                        .dark_gray(),
                        Span::raw(name).bold(),
                    ]),
                    Line::from(format!(
                        "  {}",
                        m.body.split_whitespace().collect::<Vec<_>>().join(" ")
                    ))
                    .gray(),
                ])
            })
            .collect::<Vec<_>>();
        let block = Block::bordered()
            .title(format!(" {} · {} ", FOLDERS[self.folder], count))
            .border_style(Style::default().fg(Color::DarkGray));
        if count == 0 {
            let hint = if !self.loaded {
                "Connecting…"
            } else if !self.filter.is_empty() {
                "No matches. Esc clears search."
            } else {
                "No messages here. Press c to choose an agent."
            };
            frame.render_widget(
                Paragraph::new(hint).wrap(Wrap { trim: true }).block(block),
                list_area,
            );
        } else {
            let list = List::new(items)
                .block(block)
                .highlight_style(Style::default().bg(Color::Rgb(34, 58, 78)))
                .highlight_symbol("▌");
            frame.render_stateful_widget(list, list_area, &mut self.selection);
        }
        let replying = matches!(self.mode, Mode::Write(_)) && !self.thread.is_empty();
        let [history, composer] = Layout::vertical([
            Constraint::Min(0),
            Constraint::Length(if replying { 5 } else { 0 }),
        ])
        .areas(main);
        if !self.thread.is_empty() && (matches!(self.mode, Mode::Read) || replying) {
            frame.render_widget(Clear, history);
            let mut lines = Vec::new();
            let width = history.width.saturating_sub(2).max(1);
            let wrap = Wrap { trim: false };
            for msg in &self.thread {
                if self.anchor == Some(msg.id) {
                    self.scroll = Paragraph::new(lines.clone())
                        .wrap(wrap)
                        .line_count(width)
                        .saturating_sub(2)
                        .min(u16::MAX as usize) as u16;
                    self.anchor = None;
                }
                let mine = msg.sender == me;
                let sender = if mine { "You" } else { &msg.sender };
                let mark = if selected.as_ref().is_some_and(|m| m.id == msg.id) {
                    " ▸ "
                } else {
                    "   "
                };
                lines.push(Line::from(vec![
                    Span::raw(mark).cyan(),
                    Span::raw(sender)
                        .bold()
                        .fg(if mine { Color::Green } else { Color::Cyan }),
                    Span::raw(
                        msg.created_at
                            .with_timezone(&Local)
                            .format("   %d %b %H:%M")
                            .to_string(),
                    )
                    .gray(),
                ]));
                lines.extend(msg.body.lines().map(|s| Line::raw(format!("   {s}"))));
                lines.push(Line::raw(""));
            }
            let paragraph = Paragraph::new(lines).wrap(wrap);
            self.max_scroll = paragraph
                .line_count(width)
                .saturating_sub(history.height.saturating_sub(2) as usize)
                .min(u16::MAX as usize) as u16;
            self.scroll = if self.follow_latest {
                self.max_scroll
            } else {
                self.scroll.min(self.max_scroll)
            };
            let first = &self.thread[0];
            let title = format!(
                " Conversation · {} ↔ {} · Latest {} ",
                first.sender,
                first.recipient.as_deref().unwrap_or_default(),
                self.thread.len()
            );
            frame.render_widget(
                paragraph
                    .scroll((self.scroll, 0))
                    .block(Block::bordered().title(title)),
                history,
            );
        } else if preview.width > 0 || matches!(self.mode, Mode::Read) {
            let full = matches!(self.mode, Mode::Read);
            let rect = if full { main } else { preview };
            frame.render_widget(Clear, rect);
            if let Some(m) = selected {
                let text = vec![
                    Line::from(format!(" From  {}", m.sender)).cyan().bold(),
                    Line::from(format!(
                        " To    {}",
                        m.recipient.as_deref().unwrap_or("Everyone")
                    ))
                    .yellow(),
                    Line::from(format!(
                        " {}",
                        m.created_at
                            .with_timezone(&Local)
                            .format("%a %d %b  %H:%M %Z")
                    ))
                    .dark_gray(),
                    Line::raw(""),
                ];
                let mut lines = text;
                lines.extend(m.body.lines().map(|s| Line::raw(format!(" {s}"))));
                frame.render_widget(
                    Paragraph::new(lines)
                        .block(Block::bordered().title(" Message "))
                        .scroll((if full { self.scroll } else { 0 }, 0))
                        .wrap(Wrap { trim: false }),
                    rect,
                );
            } else {
                frame.render_widget(Paragraph::new("\n Select a message to read it here.\n\n c   Find an agent\n b   Broadcast to everyone").block(Block::bordered().title(" Message ")),rect);
            }
        }
        let hint = match &self.mode {
            Mode::Directory => {
                frame.render_widget(Clear, main);
                let contacts = self.recipients();
                let rows = contacts
                    .iter()
                    .map(|(name, ts)| {
                        ListItem::new(format!(
                            " {}  {}",
                            ts.with_timezone(&Local).format("%m/%d %H:%M"),
                            name
                        ))
                    })
                    .collect::<Vec<_>>();
                let title = format!(" Find agent · {} matches · last activity ", rows.len());
                frame.render_stateful_widget(
                    List::new(rows)
                        .block(Block::bordered().title(title))
                        .highlight_style(Style::default().black().on_cyan()),
                    main,
                    &mut self.contact,
                );
                " ↑↓ Select    Enter Write    Esc Cancel"
            }
            Mode::Write(to) => {
                let main = if replying { composer } else { main };
                frame.render_widget(Clear, main);
                let title = to
                    .as_ref()
                    .map(|n| format!(" To {n} "))
                    .unwrap_or_else(|| " Broadcast to everyone ".into());
                let text = format!("{}▌", self.draft);
                let width = main.width.saturating_sub(2).max(1) as usize;
                let height = main.height.saturating_sub(2) as usize;
                let scroll = Span::raw(text.as_str())
                    .width()
                    .div_ceil(width)
                    .saturating_sub(height) as u16;
                frame.render_widget(
                    Paragraph::new(text)
                        .scroll((scroll, 0))
                        .wrap(Wrap { trim: false })
                        .block(Block::bordered().title(title).cyan()),
                    main,
                );
                " Enter Send    Esc Cancel"
            }
            Mode::Read => " ↑↓ Scroll   Home Start   End Latest   r Reply   Esc Back",
            Mode::Search => " Enter Apply    Esc Clear",
            Mode::Browse => {
                if area.width >= 93 {
                    " ↑↓ Select   Enter Thread   c New   r Reply   b Broadcast   a Claim   / Search   q Quit"
                } else {
                    " ↕ Move  Enter Thread  c New  r Reply  b All  / Find  ? Help  q Quit"
                }
            }
        };
        let message = match self.mode {
            Mode::Directory => format!(" Agent  {}▌", self.query),
            Mode::Search => format!(" Search  {}▌", self.filter),
            _ if self.offline => " Connection lost · retrying".into(),
            _ if !self.notice.is_empty() => format!(" {}", self.notice),
            _ if !self.filter.is_empty() => format!(" Matching “{}” · Esc clear", self.filter),
            _ => format!(
                " ● {} pending delivery to your agent   ·   Latest 100 per folder",
                self.unread_count()
            ),
        };
        frame.render_widget(Line::from(message).gray(), status);
        frame.render_widget(Line::from(hint).cyan(), keys);
    }
}
// Keep the session suffix visible when several agents share a repo.
fn compact_name(name: &str, width: usize) -> String {
    let len = name.chars().count();
    if len <= width {
        return name.to_owned();
    }
    if width < 7 {
        return name.chars().take(width).collect();
    }
    format!(
        "{}…{}",
        name.chars().take(width - 5).collect::<String>(),
        name.chars().skip(len - 4).collect::<String>()
    )
}
fn move_by(state: &mut ListState, key: KeyCode, len: usize) {
    let old = state.selected().unwrap_or(0);
    state.select(if len == 0 {
        None
    } else if key == KeyCode::Up {
        Some(old.saturating_sub(1))
    } else {
        Some((old + 1).min(len - 1))
    });
}
