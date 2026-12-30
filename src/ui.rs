use crate::scan::{Action, Item, Kind};
use anyhow::{Result, ensure};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    prelude::*,
    widgets::{Block, Paragraph, Row, Table, TableState, Wrap},
};
use std::{
    collections::BTreeSet,
    io::{self, IsTerminal},
    path::Path,
};

pub fn pick(items: &[Item]) -> Result<Vec<Item>> {
    ensure!(
        io::stdout().is_terminal() && io::stdin().is_terminal(),
        "interactive review requires a terminal"
    );
    let mut term = ratatui::try_init()?;
    let choice = select(&mut term, items);
    ratatui::restore();
    choice
}
fn select(term: &mut ratatui::DefaultTerminal, items: &[Item]) -> Result<Vec<Item>> {
    let kinds = [Kind::Worktree, Kind::Branch, Kind::Stale];
    let mut tab = 0;
    let mut query = String::new();
    let mut filter = false;
    let mut selected = BTreeSet::<usize>::new();
    let mut state = TableState::default();
    let mut pos: usize = 0;
    let mut note = String::new();
    loop {
        let mut visible: Vec<_> = items
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                i.kind == kinds[tab]
                    && format!(
                        "{} {} {} {}",
                        i.name,
                        i.repo.display(),
                        i.branch.as_deref().unwrap_or_default(),
                        i.reason
                    )
                    .to_lowercase()
                    .contains(&query.to_lowercase())
            })
            .collect();
        visible.sort_by_key(|(_, i)| (!i.selectable(), i.action == Action::Unmerged));
        pos = pos.min(visible.len().saturating_sub(1));
        state.select(Some(pos));
        let accent = Color::LightCyan;
        let mut title = vec![Span::styled(" wb  ", Style::default().fg(accent).bold())];
        for (n, k) in kinds.iter().enumerate() {
            let style = if n == tab {
                Style::default().bg(accent).fg(Color::Black)
            } else {
                Style::default()
            };
            let count = items.iter().filter(|i| i.kind == *k).count();
            title.push(Span::styled(format!(" {k:?} {count} "), style));
        }
        title.push(Span::raw(format!(
            "  {} selected   /{}",
            selected.len(),
            query
        )));
        let rows = visible.iter().map(|(idx, item)| {
            let tag = if selected.contains(idx) {
                "[x]"
            } else if item.selectable() {
                "[ ]"
            } else {
                " - "
            };
            let name = Path::new(&item.name)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let repo = item
                .repo
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let color = if item.ignored || item.action == Action::Unmerged {
                Color::Yellow
            } else if item.selectable() {
                Color::LightGreen
            } else {
                Color::Gray
            };
            let size = item
                .size_bytes
                .map(|b| format!("{:.1} MiB", b as f64 / 1048576.))
                .unwrap_or_default();
            Row::new([
                tag.into(),
                repo,
                if item.kind == Kind::Branch {
                    item.name.clone()
                } else {
                    name
                },
                format!("{:?}", item.action),
                item.reason.clone(),
                size,
            ])
            .fg(color)
        });
        let show_sizes = visible.iter().any(|(_, item)| item.size_bytes.is_some());
        let table = Table::new(
            rows,
            [
                Constraint::Length(3),
                Constraint::Percentage(16),
                Constraint::Percentage(24),
                Constraint::Length(10),
                Constraint::Fill(1),
                Constraint::Length(if show_sizes { 10 } else { 0 }),
            ],
        )
        .header(Row::new(["", "Repo", "Name", "Action", "Reason", "Size"]).bold())
        .row_highlight_style(Style::default().bg(Color::DarkGray).bold());
        let detail = visible
            .get(pos)
            .map(|(_, i)| {
                format!(
                    "{}   {}\n{}   {}   base {}   {}",
                    i.repo.display(),
                    i.name,
                    i.branch.as_deref().unwrap_or("detached"),
                    i.oid.get(..10).unwrap_or("-"),
                    i.base,
                    i.reason
                )
            })
            .unwrap_or_else(|| "No matches".into());
        let help = if filter {
            "Type to filter · Enter finish · Esc clear".to_string()
        } else {
            format!(
                "Tab view  ↑↓ move  Space select  / filter  h history  Enter review  q quit\n{note}"
            )
        };
        term.draw(|f| {
            let areas = Layout::vertical([
                Constraint::Length(2),
                Constraint::Min(2),
                Constraint::Length(5),
                Constraint::Length(2),
            ])
            .split(f.area());
            f.render_widget(Paragraph::new(Line::from(title)), areas[0]);
            f.render_stateful_widget(table, areas[1], &mut state);
            f.render_widget(
                Paragraph::new(detail)
                    .wrap(Wrap { trim: false })
                    .block(Block::bordered().title(" Details ")),
                areas[2],
            );
            f.render_widget(Paragraph::new(help).fg(accent), areas[3]);
        })?;
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Ok(vec![]);
        }
        if filter {
            match key.code {
                KeyCode::Esc => {
                    query.clear();
                    filter = false
                }
                KeyCode::Enter => filter = false,
                KeyCode::Char(c) => query.push(c),
                KeyCode::Backspace => {
                    query.pop();
                }
                _ => (),
            }
            pos = 0;
            continue;
        }
        note.clear();
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(vec![]),
            KeyCode::Tab | KeyCode::Right => {
                tab = (tab + 1) % 3;
                pos = 0;
                query.clear()
            }
            KeyCode::BackTab | KeyCode::Left => {
                tab = (tab + 2) % 3;
                pos = 0;
                query.clear()
            }
            KeyCode::Char('h') => history(term)?,
            KeyCode::Char('/') => filter = true,
            KeyCode::Up | KeyCode::Char('k') => pos = pos.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => pos += 1,
            KeyCode::Char(' ') => {
                if let Some(&(idx, i)) = visible.get(pos) {
                    if !i.selectable() {
                        note = i.reason.clone();
                    } else if !selected.remove(&idx) {
                        if !selected.is_empty()
                            && (i.action == Action::Unmerged
                                || selected
                                    .iter()
                                    .any(|&n| items[n].action == Action::Unmerged))
                        {
                            note = "Review unmerged branches individually.".into()
                        } else {
                            selected.insert(idx);
                        }
                    }
                }
            }
            KeyCode::Enter if !selected.is_empty() => {
                return Ok(selected.iter().map(|i| items[*i].clone()).collect());
            }
            KeyCode::Enter => note = "Select at least one entry with Space.".into(),
            _ => (),
        }
    }
}

fn history(term: &mut ratatui::DefaultTerminal) -> Result<()> {
    let mut lines = vec![];
    for run in crate::recovery::Run::history()? {
        lines.push(Line::from(format!("wb undo {}", run.id)).fg(Color::LightCyan));
        for entry in run.entries {
            lines.push(Line::from(format!(
                "  {:?}  {:?}  {}   {}",
                entry.state,
                entry.item.action,
                entry.item.repo.display(),
                entry.item.name
            )));
        }
    }
    if lines.is_empty() {
        lines.push(Line::from("No previous runs."));
    }
    let mut top = 0;
    loop {
        term.draw(|f| {
            let area = f.area();
            let block = Block::bordered().title(" Recovery history · ↑↓ scroll · Esc back ");
            let rows = lines
                .iter()
                .skip(top)
                .take(area.height as usize)
                .cloned()
                .collect::<Vec<_>>();
            f.render_widget(Paragraph::new(rows).block(block), area);
        })?;
        if let Event::Key(k) = event::read()? {
            match k.code {
                KeyCode::Up | KeyCode::Char('k') => top = top.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => top = (top + 1).min(lines.len() - 1),
                _ => return Ok(()),
            }
        }
    }
}
