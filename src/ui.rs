use crate::{
    recovery::{Run, State},
    scan::{Action, Item, Kind},
};
use anyhow::{Result, ensure};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        MouseButton, MouseEventKind,
    },
    execute,
};
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Cell, List, ListState, Paragraph, Row, Table, TableState, Wrap},
};
use std::{
    collections::BTreeSet,
    io::{self, IsTerminal},
    path::Path,
};

const ACCENT: Color = Color::LightCyan;

pub fn progress(message: &str, done: bool) {
    if io::stderr().is_terminal() {
        let mark = match (done, std::env::var_os("NO_COLOR").is_none()) {
            (true, true) => "\x1b[92m✓\x1b[0m",
            (false, true) => "\x1b[96m➤\x1b[0m",
            (true, false) => "✓",
            (false, false) => ">",
        };
        eprintln!("{mark} {message}");
    }
}

fn banner(f: &mut Frame, area: Rect) -> Rect {
    if area.height < 17 || area.width < 68 {
        return area;
    }
    let [brand, rest] = Layout::vertical([Constraint::Length(4), Constraint::Fill(1)]).areas(area);
    let [logo, info] =
        Layout::horizontal([Constraint::Length(13), Constraint::Fill(1)]).areas(brand);
    f.render_widget(
        Paragraph::new("█   █  █▀▄\n█ █ █  █▀▄\n▀▄▀▄▀  ▀▀ ")
            .fg(Color::LightGreen)
            .bold(),
        logo,
    );
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                "Woodbin  ".bold(),
                concat!("v", env!("CARGO_PKG_VERSION")).fg(ACCENT),
            ]),
            Line::from("Git worktrees and local branches").fg(Color::Gray),
            Line::from("github.com/mattenarle10/woodbin").fg(ACCENT),
        ]),
        info,
    );
    rest
}

const TABS: [(Kind, &str); 3] = [
    (Kind::Worktree, "Worktrees"),
    (Kind::Branch, "Branches"),
    (Kind::Stale, "Missing"),
];

pub enum Choice {
    Cancel,
    Undo(Run),
    Review(Vec<Item>),
}

fn terminal<T>(run: impl FnOnce(&mut ratatui::DefaultTerminal) -> Result<T>) -> Result<T> {
    ensure!(
        io::stdout().is_terminal() && io::stdin().is_terminal(),
        "review requires a terminal"
    );
    let mut term = ratatui::try_init()?;
    let result = execute!(io::stdout(), EnableMouseCapture)
        .map_err(anyhow::Error::from)
        .and_then(|_| run(&mut term));
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

pub fn pick(items: &[Item]) -> Result<Choice> {
    terminal(|term| select(term, items))
}

pub fn choose_run() -> Result<Option<Run>> {
    terminal(history)
}

pub fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut amount = bytes as f64;
    for unit in ["KiB", "MiB", "GiB", "TiB"] {
        amount /= 1024.;
        if amount < 1024. || unit == "TiB" {
            return format!("{amount:.1} {unit}");
        }
    }
    unreachable!()
}

fn name(item: &Item) -> &str {
    if item.kind == Kind::Branch {
        return &item.name;
    }
    Path::new(&item.name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&item.name)
}

pub(crate) fn reason(item: &Item) -> &str {
    match item.reason.as_str() {
        "ignored files will move, purge blocked" => "Includes ignored files",
        "clean and integrated" => "Clean and merged",
        "tip outside base" => "Not merged",
        "checked out" => "Checked out",
        "primary checkout" => "Main checkout",
        "locked worktree" => "Locked",
        "integrated, backup required" => "Merged",
        "unmerged, individual confirmation required" => "Review separately",
        "already moved" => "Already moved",
        "missing directory, clean index" => "Folder missing",
        _ => item.reason.trim_end_matches(" · purge blocked"),
    }
}

fn toggle(selected: &mut BTreeSet<usize>, index: usize, items: &[Item]) -> String {
    let item = &items[index];
    if !item.selectable() {
        return format!("Can't select · {}", reason(item));
    }
    if !selected.remove(&index) {
        if !selected.is_empty()
            && (item.action == Action::Unmerged
                || selected
                    .iter()
                    .any(|&i| items[i].action == Action::Unmerged))
        {
            return "Review unmerged branches individually.".into();
        }
        selected.insert(index);
    }
    if item.edits.is_some() && selected.contains(&index) {
        return "Your edits move too. You can undo this.".into();
    }
    String::new()
}

fn bulk_item(item: &Item) -> bool {
    matches!(item.action, Action::Move | Action::Delete | Action::Archive)
}

fn bulk(
    selected: &mut BTreeSet<usize>,
    key: char,
    matched: &[usize],
    items: &[Item],
    all_here: bool,
    note: &mut String,
) {
    note.clear();
    if key == 'x' {
        selected.clear();
    } else if selected
        .iter()
        .any(|&idx| items[idx].action == Action::Unmerged)
    {
        *note = "Press x to clear the unmerged branch first.".into();
    } else if key == 'A' {
        selected.extend(
            items
                .iter()
                .enumerate()
                .filter(|(_, item)| bulk_item(item))
                .map(|(idx, _)| idx),
        );
    } else if all_here {
        for idx in matched {
            selected.remove(idx);
        }
    } else if matched.is_empty() {
        *note = "Nothing here to select in bulk.".into();
    } else {
        selected.extend(matched);
    }
}

fn tint(item: &Item) -> Color {
    if !item.selectable() {
        Color::Gray
    } else if item.edits.is_some() || item.ignored {
        Color::Yellow
    } else {
        match item.action {
            Action::Delete | Action::Unmerged => Color::LightRed,
            Action::Archive => Color::LightMagenta,
            _ => Color::LightGreen,
        }
    }
}

fn highlight() -> Style {
    Style::default().bg(Color::DarkGray)
}

fn input() -> Result<Event> {
    loop {
        let event = event::read()?;
        if !matches!(event, Event::Mouse(m) if matches!(m.kind,
            MouseEventKind::Moved | MouseEventKind::Drag(_) | MouseEventKind::Up(_)))
        {
            return Ok(event);
        }
    }
}

fn key(event: Event) -> Option<KeyCode> {
    match event {
        Event::Key(k) if k.kind != KeyEventKind::Release => {
            if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
                Some(KeyCode::Char('\x03'))
            } else {
                Some(k.code)
            }
        }
        Event::Mouse(m) if m.kind == MouseEventKind::ScrollUp => Some(KeyCode::Up),
        Event::Mouse(m) if m.kind == MouseEventKind::ScrollDown => Some(KeyCode::Down),
        _ => None,
    }
}

fn select(term: &mut ratatui::DefaultTerminal, items: &[Item]) -> Result<Choice> {
    let counts = TABS.map(|(kind, _)| items.iter().filter(|i| i.kind == kind).count());
    let multi = items.windows(2).any(|w| w[0].repo != w[1].repo);
    let mut tab = 0;
    let mut query = String::new();
    let mut filter = false;
    let mut selected = BTreeSet::<usize>::new();
    let mut state = TableState::default();
    let mut pos = 0usize;
    let mut note = String::new();
    loop {
        let needle = query.to_lowercase();
        let mut visible: Vec<_> = items
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                i.kind == TABS[tab].0
                    && (needle.is_empty()
                        || format!(
                            "{} {} {} {}",
                            i.name,
                            i.repo.display(),
                            i.branch.as_deref().unwrap_or_default(),
                            i.reason
                        )
                        .to_lowercase()
                        .contains(&needle))
            })
            .collect();
        visible.sort_by_key(|(_, i)| {
            (
                !i.selectable(),
                i.action == Action::Unmerged,
                i.edits.is_some(),
            )
        });
        let available = visible.iter().take_while(|(_, i)| i.selectable()).count();
        pos = pos.min(visible.len().saturating_sub(1));
        state.select((!visible.is_empty()).then_some(pos));
        let mut tabs = [Rect::default(); 3];
        let mut body = Rect::default();
        let mut review_button = Rect::default();
        let mut buttons = Vec::new();
        let matched: Vec<_> = visible
            .iter()
            .filter(|(_, item)| bulk_item(item))
            .map(|(idx, _)| *idx)
            .collect();
        let all_here = !matched.is_empty() && matched.iter().all(|idx| selected.contains(idx));
        let deletes = selected
            .iter()
            .filter(|&&idx| items[idx].kind == Kind::Branch)
            .count();
        term.draw(|f| {
            let area = f.area().inner(Margin {
                horizontal: 1,
                vertical: 0,
            });
            let area = banner(f, area);
            let narrow = area.width < 68;
            let short = area.height < 13;
            let [heading, bar, list, detail, footer] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(if short { 1 } else { 2 }),
                Constraint::Min(1),
                Constraint::Length(if short { 2 } else { 4 }),
                Constraint::Length(if narrow { 2 } else { 1 }),
            ])
            .areas(area);
            let heading_text = if filter || !query.is_empty() {
                format!("/ {query}")
            } else if multi {
                "All projects".into()
            } else {
                items
                    .first()
                    .and_then(|i| i.repo.file_name())
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            };
            let summary = if narrow {
                format!("{} selected", selected.len())
            } else {
                format!(
                    "{} ready   {} protected   {} selected",
                    available,
                    visible.len() - available,
                    selected.len()
                )
            };
            let [left, right] = Layout::horizontal([
                Constraint::Fill(1),
                Constraint::Length(summary.chars().count() as u16),
            ])
            .areas(heading);
            f.render_widget(Line::from(heading_text).bold(), left);
            f.render_widget(Line::from(summary).right_aligned().fg(ACCENT), right);
            let mut x = bar.x;
            for (n, (_, label)) in TABS.iter().enumerate() {
                let text = if area.width < 40 {
                    format!(" {label} ")
                } else {
                    format!(" {label} {} ", counts[n])
                };
                let w = (text.len() as u16).min(bar.right().saturating_sub(x));
                let rect = Rect::new(x, bar.y, w, bar.height.min(1));
                tabs[n] = rect;
                let style = if tab == n {
                    Style::default().bg(ACCENT).fg(Color::Black).bold()
                } else {
                    Style::default().fg(Color::Gray)
                };
                f.render_widget(Line::styled(text, style), rect);
                x += w;
            }
            if !filter && !narrow {
                let mut end = bar.right();
                for (key, label) in [
                    ('x', " x Clear "),
                    (
                        'A',
                        if area.width >= 84 {
                            " Shift+A All tabs "
                        } else {
                            " A All tabs "
                        },
                    ),
                    (
                        'a',
                        if all_here {
                            " a Uncheck "
                        } else {
                            " a All here "
                        },
                    ),
                ] {
                    if (key == 'A'
                        && (!query.is_empty() || area.width < 78 && !selected.is_empty()))
                        || (key == 'x' && selected.is_empty())
                    {
                        continue;
                    }
                    let width = label.len() as u16;
                    if end < x + width + 1 {
                        continue;
                    }
                    let rect = Rect::new(end - width, bar.y, width, 1);
                    buttons.push((key, rect));
                    f.render_widget(Line::from(label).fg(ACCENT).bold(), rect);
                    end -= width + 1;
                }
            }
            let rows = visible.iter().map(|(idx, item)| {
                let marker = if selected.contains(idx) {
                    "[x]"
                } else if item.selectable() {
                    "[ ]"
                } else {
                    " - "
                };
                let mut label = name(item).to_owned();
                if multi && let Some(repo) = item.repo.file_name() {
                    label = format!("{}/{}", repo.to_string_lossy(), label);
                }
                let color = tint(item);
                let size = item.size_bytes.map(size).unwrap_or_default();
                let action = match item.action {
                    Action::Unmerged => "Review".to_owned(),
                    _ => format!("{:?}", item.action),
                };
                let name_color = if item.selectable() {
                    Color::White
                } else {
                    Color::Gray
                };
                Row::new([
                    Cell::from(marker).fg(if selected.contains(idx) {
                        ACCENT
                    } else {
                        name_color
                    }),
                    Cell::from(label).fg(name_color),
                    Cell::from(action).style(if item.selectable() {
                        Style::new().fg(color).bold()
                    } else {
                        Style::new().fg(color)
                    }),
                    Cell::from(reason(item)).fg(if item.edits.is_some() || item.ignored {
                        Color::Yellow
                    } else {
                        Color::Gray
                    }),
                    Cell::from(size).fg(Color::Gray),
                ])
            });
            let sizes = !narrow && visible.iter().any(|(_, i)| i.size_bytes.is_some());
            let mut table = Table::new(
                rows,
                [
                    Constraint::Length(3),
                    if narrow {
                        Constraint::Fill(1)
                    } else {
                        Constraint::Percentage(42)
                    },
                    Constraint::Length(9),
                    if narrow {
                        Constraint::Length(0)
                    } else {
                        Constraint::Fill(1)
                    },
                    Constraint::Length(if sizes { 10 } else { 0 }),
                ],
            )
            .column_spacing(2)
            .highlight_symbol("› ")
            .row_highlight_style(highlight());
            body = list;
            if !short {
                table = table.header(
                    Row::new(["", "Name", "Action", "Reason", "Size"])
                        .fg(ACCENT)
                        .bold(),
                );
                body.y += 1;
                body.height = body.height.saturating_sub(1);
            }
            f.render_stateful_widget(table, list, &mut state);
            if visible.is_empty() {
                let msg = if !query.is_empty() {
                    "No matches"
                } else {
                    "No entries here"
                };
                f.render_widget(Line::from(msg).fg(Color::Gray), body);
            }
            if let Some((_, i)) = visible.get(pos) {
                let warning = if note.is_empty() { reason(i) } else { &note };
                let mut lines = vec![Line::from(warning).fg(
                    if i.edits.is_some()
                        || i.ignored
                        || !note.is_empty()
                        || i.action == Action::Unmerged
                    {
                        Color::Yellow
                    } else {
                        ACCENT
                    },
                )];
                if !short {
                    lines.push(Line::from(if i.kind == Kind::Branch {
                        format!("{}  /  {}", i.repo.display(), i.name)
                    } else {
                        i.name.clone()
                    }));
                }
                lines.push(
                    Line::from(format!(
                        "{}  {}  ·  base {}",
                        i.branch.as_deref().unwrap_or("detached"),
                        i.oid.get(..10).unwrap_or("-"),
                        i.base
                    ))
                    .fg(Color::Gray),
                );
                let mut info = Paragraph::new(lines).wrap(Wrap { trim: false });
                if !short {
                    info = info.block(
                        Block::default()
                            .borders(Borders::TOP)
                            .border_style(Style::default().fg(Color::DarkGray)),
                    );
                }
                f.render_widget(info, detail);
            }
            let mut keys = footer;
            if !filter && !selected.is_empty() {
                let (label, color) = if deletes == selected.len() {
                    (" Enter  Delete ", Color::LightRed)
                } else {
                    (" Enter  Review ", ACCENT)
                };
                let [button, rest] =
                    Layout::horizontal([Constraint::Length(17), Constraint::Fill(1)]).areas(footer);
                review_button = Rect::new(button.x, button.y, button.width, 1);
                f.render_widget(
                    Line::from(label).bg(color).fg(Color::Black).bold(),
                    review_button,
                );
                keys = rest;
            }
            let help = if filter {
                "Type to filter   Enter done   Esc clear"
            } else if narrow && !selected.is_empty() {
                "a All  x Clear\nTab view  q quit"
            } else if narrow {
                "Space select  a All  A All tabs\nTab view   / find   h undo   q quit"
            } else if available == 0 && selected.is_empty() {
                "Tab switch   / filter   h undo   q quit"
            } else if keys.width < 68 {
                "Space select  Tab switch  / find  h undo  q quit"
            } else {
                "↑↓ move   Space select   Tab switch   / filter   h undo   q quit"
            };
            f.render_widget(Paragraph::new(help).fg(Color::Gray), keys);
        })?;
        let event = input()?;
        if let Event::Mouse(m) = event
            && m.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((key, _)) = buttons
                .iter()
                .find(|(_, rect)| rect.contains(Position::new(m.column, m.row)))
        {
            bulk(&mut selected, *key, &matched, items, all_here, &mut note);
            continue;
        }
        let clicked_review = matches!(event, Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) && review_button.contains(Position::new(m.column,m.row)));
        if !clicked_review && let Event::Mouse(m) = event {
            if m.kind == MouseEventKind::Down(MouseButton::Left) && !filter {
                let point = Position::new(m.column, m.row);
                if let Some(n) = tabs.iter().position(|r| r.contains(point)) {
                    tab = n;
                    pos = 0;
                    query.clear();
                    note.clear();
                } else if body.contains(point) {
                    let row = state.offset() + usize::from(m.row - body.y);
                    if let Some((idx, _)) = visible.get(row) {
                        pos = row;
                        note = toggle(&mut selected, *idx, items);
                    }
                }
                continue;
            }
            if !matches!(
                m.kind,
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp
            ) {
                continue;
            }
        }
        let Some(code) = (if clicked_review {
            Some(KeyCode::Enter)
        } else {
            key(event)
        }) else {
            continue;
        };
        if code == KeyCode::Char('\x03') {
            return Ok(Choice::Cancel);
        }
        if filter {
            match code {
                KeyCode::Esc => {
                    query.clear();
                    filter = false;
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
        match code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(Choice::Cancel),
            KeyCode::Tab | KeyCode::Right | KeyCode::BackTab | KeyCode::Left => {
                let delta = if matches!(code, KeyCode::Left | KeyCode::BackTab) {
                    2
                } else {
                    1
                };
                tab = (tab + delta) % 3;
                pos = 0;
                query.clear();
            }
            KeyCode::Char('A') if !query.is_empty() => note = "Clear the filter first.".into(),
            KeyCode::Char(key @ ('a' | 'A' | 'x')) => {
                bulk(&mut selected, key, &matched, items, all_here, &mut note)
            }
            KeyCode::Char('h') => {
                if let Some(run) = history(term)? {
                    return Ok(Choice::Undo(run));
                }
            }
            KeyCode::Char('/') => filter = true,
            KeyCode::Up | KeyCode::Char('k') => pos = pos.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => pos += 1,
            KeyCode::Char(' ') => {
                if let Some(&(idx, _)) = visible.get(pos) {
                    note = toggle(&mut selected, idx, items);
                }
            }
            KeyCode::Enter if !selected.is_empty() => {
                let chosen: Vec<_> = selected.iter().map(|i| items[*i].clone()).collect();
                if review(term, &chosen)? {
                    return Ok(Choice::Review(chosen));
                }
            }
            KeyCode::Enter if available == 0 => note = "Press Tab to switch lists.".into(),
            KeyCode::Enter => note = "Select a [ ] row with Space first.".into(),
            _ => (),
        }
    }
}

fn pending(run: &Run) -> usize {
    run.entries
        .iter()
        .filter(|e| {
            matches!(
                e.state,
                State::Done | State::Pending | State::UndoPending | State::PurgePending
            )
        })
        .count()
}

fn history(term: &mut ratatui::DefaultTerminal) -> Result<Option<Run>> {
    let mut runs = Run::history()?;
    runs.sort_by_key(|run| pending(run) == 0);
    let mut state = ListState::default().with_selected((!runs.is_empty()).then_some(0));
    let mut pos = 0usize;
    loop {
        let current = runs.get(pos);
        let mut list_area = Rect::default();
        term.draw(|f| {
            let [header, list, info, footer] = Layout::vertical([
                Constraint::Length(2),
                Constraint::Min(1),
                Constraint::Length(3),
                Constraint::Length(1),
            ])
            .areas(f.area().inner(Margin {
                horizontal: 1,
                vertical: 0,
            }));
            list_area = list;
            f.render_widget(
                Line::from("wb  /  Recovery history").fg(ACCENT).bold(),
                header,
            );
            if runs.is_empty() {
                f.render_widget(Line::from("No previous runs."), list);
            } else {
                let lines = runs.iter().map(|run| {
                    let pending = pending(run);
                    let label = run
                        .entries
                        .first()
                        .map(|e| format!("{:?}  {}", e.item.action, name(&e.item)))
                        .unwrap_or_default();
                    let count = if pending > 0 {
                        format!("{pending} to review")
                    } else {
                        "Finished".into()
                    };
                    Line::from(format!("{count:<13}  {label:<25}  {}", run.id))
                });
                f.render_stateful_widget(
                    List::new(lines)
                        .highlight_symbol("> ")
                        .highlight_style(highlight()),
                    list,
                    &mut state,
                );
            }
            if let Some(run) = current {
                let path = run
                    .entries
                    .first()
                    .map(|e| e.item.repo.display().to_string())
                    .unwrap_or_default();
                f.render_widget(
                    Paragraph::new(format!(
                        "{}\n{}\nReview every change before restoring this run.",
                        run.id, path
                    )),
                    info,
                );
            }
            f.render_widget(
                Line::from("↑↓ move   Enter review   Esc back").fg(ACCENT),
                footer,
            );
        })?;
        let event = input()?;
        if let Event::Mouse(m) = event
            && m.kind == MouseEventKind::Down(MouseButton::Left)
            && list_area.contains(Position::new(m.column, m.row))
        {
            pos = (state.offset() + usize::from(m.row - list_area.y))
                .min(runs.len().saturating_sub(1));
        }
        match key(event) {
            Some(KeyCode::Esc | KeyCode::Char('q' | 'h' | '\x03')) => return Ok(None),
            Some(KeyCode::Up | KeyCode::Char('k')) => pos = pos.saturating_sub(1),
            Some(KeyCode::Down | KeyCode::Char('j')) => {
                pos = (pos + 1).min(runs.len().saturating_sub(1))
            }
            Some(KeyCode::Enter) => {
                if let Some(run) = current
                    && pending(run) > 0
                    && review_undo(term, run)?
                {
                    return Ok(runs.into_iter().nth(pos));
                }
            }
            _ => {}
        }
        state.select((!runs.is_empty()).then_some(pos));
    }
}

fn review_undo(term: &mut ratatui::DefaultTerminal, run: &Run) -> Result<bool> {
    let mut lines = vec![Line::from(run.id.as_str()).fg(ACCENT), Line::default()];
    for entry in &run.entries {
        if matches!(entry.state, State::Planned | State::Undone | State::Purged) {
            continue;
        }
        let item = &entry.item;
        lines.push(
            Line::from(format!("Restore  {}", item.name))
                .light_green()
                .bold(),
        );
        if item.kind == Kind::Branch {
            lines.push(Line::from(format!(
                "  {}  ·  {}",
                item.repo.display(),
                item.oid
            )));
        }
        lines.push(Line::from(format!("  From {}", entry.storage.display())).fg(Color::Gray));
        lines.push(Line::default());
    }
    dialog(term, "Undo run", Color::LightGreen, lines, vec![], true)
}

fn review(term: &mut ratatui::DefaultTerminal, chosen: &[Item]) -> Result<bool> {
    let count = |action| chosen.iter().filter(|i| i.action == action).count();
    let unmerged = count(Action::Unmerged) > 0;
    ensure!(
        !unmerged || chosen.len() == 1,
        "review unmerged branches individually"
    );
    let deletes = count(Action::Delete) + count(Action::Unmerged);
    let edits = chosen.iter().any(|i| i.edits.is_some());
    let ignored = chosen.iter().any(|i| i.ignored);
    let n = chosen.len();
    let label = if unmerged {
        "Delete unmerged".into()
    } else if deletes == n {
        format!("Delete {}", crate::counted(n, "branch", "branches"))
    } else if count(Action::Move) == n {
        format!("Move {}", crate::counted(n, "worktree", "worktrees"))
    } else if count(Action::Archive) == n {
        format!(
            "Archive {}",
            crate::counted(n, "registration", "registrations")
        )
    } else {
        format!("Apply {n} changes")
    };
    let color = if deletes > 0 {
        Color::LightRed
    } else if edits || ignored {
        Color::Yellow
    } else {
        Color::LightGreen
    };
    let mut lines = Vec::new();
    for item in chosen {
        lines.push(
            Line::from(format!("{:?}  {}", item.action, item.name))
                .fg(tint(item))
                .bold(),
        );
        let location = if item.kind == Kind::Branch {
            item.repo.display().to_string()
        } else {
            item.branch.as_deref().unwrap_or("detached").to_owned()
        };
        lines.push(
            Line::from(format!("  {location}  ·  {}  ·  {}", item.oid, item.base)).fg(Color::Gray),
        );
        if item.edits.is_some() || item.action == Action::Archive {
            lines.push(Line::from(format!("  {}", reason(item))).fg(tint(item)));
        }
        lines.push(Line::default());
    }
    let mut warnings = vec![];
    if deletes != n && count(Action::Move) != n && count(Action::Archive) != n {
        let totals = [
            (count(Action::Move), "Move"),
            (deletes, "Delete"),
            (count(Action::Archive), "Archive"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, verb)| format!("{verb} {n}"))
        .collect::<Vec<_>>()
        .join("    ");
        warnings.push(Line::from(totals).fg(ACCENT).bold());
    }
    if edits || ignored {
        let warning = match (edits, ignored) {
            (true, true) => "Edits and ignored files move too. You can undo this.",
            (true, _) => "Your edits move too. You can undo this.",
            _ => "Ignored files move too. You can undo this.",
        };
        warnings.push(Line::from(warning).yellow().bold());
    }
    if deletes > 0 {
        warnings.push(
            Line::from(format!(
                "{} · Woodbin checks the backup before deletion.",
                crate::counted(deletes, "local branch", "local branches")
            ))
            .light_red(),
        );
    }
    if unmerged {
        warnings.push(
            Line::from("Unmerged branch. Press → to choose Delete.")
                .light_red()
                .bold(),
        );
    }
    dialog(term, &label, color, lines, warnings, !unmerged)
}

fn dialog(
    term: &mut ratatui::DefaultTerminal,
    label: &str,
    color: Color,
    lines: Vec<Line<'_>>,
    warnings: Vec<Line<'_>>,
    mut confirm: bool,
) -> Result<bool> {
    let details = Paragraph::new(lines).wrap(Wrap { trim: false });
    let notice = Paragraph::new(warnings).wrap(Wrap { trim: true });
    let mut offset = 0;

    loop {
        let mut yes = Rect::default();
        let mut no = Rect::default();
        let mut can_confirm = false;
        let mut page = 1;
        term.draw(|f| {
            let area = f.area().inner(Margin {
                horizontal: 1,
                vertical: 0,
            });
            let warning_height = notice.line_count(area.width.max(1)) as u16;
            if area.width < 34.max(label.len() as u16 + 20) || area.height < 6 + warning_height {
                f.render_widget(
                    Paragraph::new("Enlarge terminal or press Esc.").wrap(Wrap { trim: true }),
                    area,
                );
                return;
            }
            can_confirm = true;
            let [header, body, warning, buttons] = Layout::vertical([
                Constraint::Length(2),
                Constraint::Min(3),
                Constraint::Length(warning_height),
                Constraint::Length(1),
            ])
            .areas(area);
            let end = details
                .line_count(body.width)
                .saturating_sub(body.height as usize)
                .min(u16::MAX as usize) as u16;
            offset = offset.min(end);
            page = body.height.saturating_sub(1).max(1);
            let title = if end > 0 {
                format!(
                    "Review  ·  ↑↓ scroll  {}/{}",
                    offset as usize + 1,
                    end as usize + 1
                )
            } else {
                "Review selection".into()
            };
            f.render_widget(Line::from(title).fg(ACCENT).bold(), header);
            f.render_widget(details.clone().scroll((offset, 0)), body);
            f.render_widget(&notice, warning);
            let action = format!(" Enter  {label} ");
            // A double-click on Review should land on Back, never on Delete.
            let [back, _, submit] = Layout::horizontal([
                Constraint::Length(10),
                Constraint::Min(1),
                Constraint::Length(action.len() as u16),
            ])
            .areas(buttons);
            yes = submit;
            no = back;
            let style = |active: bool, tint| {
                if active {
                    Style::default().bg(tint).fg(Color::Black).bold()
                } else {
                    Style::default().fg(tint)
                }
            };
            f.render_widget(
                Line::styled(
                    if confirm { " Esc Back " } else { "Enter Back" },
                    style(!confirm, ACCENT),
                ),
                back,
            );
            f.render_widget(
                Line::styled(
                    if confirm {
                        action
                    } else {
                        format!(" {label} ")
                    },
                    style(confirm, color),
                ),
                submit,
            );
        })?;
        let event = input()?;
        if matches!(event, Event::Key(k) if k.kind == KeyEventKind::Repeat && k.code == KeyCode::Enter)
        {
            continue;
        }
        if let Event::Mouse(m) = event
            && m.kind == MouseEventKind::Down(MouseButton::Left)
        {
            let point = Position::new(m.column, m.row);
            if yes.contains(point) {
                return Ok(true);
            }
            if no.contains(point) {
                return Ok(false);
            }
        }
        match key(event) {
            Some(KeyCode::Esc | KeyCode::Char('q' | '\x03')) => return Ok(false),
            Some(KeyCode::Enter) if can_confirm => return Ok(confirm),
            Some(KeyCode::Left) => confirm = false,
            Some(KeyCode::Right) => confirm = true,
            Some(KeyCode::Tab | KeyCode::BackTab) => confirm = !confirm,
            Some(KeyCode::Up | KeyCode::Char('k')) => offset = offset.saturating_sub(1),
            Some(KeyCode::Down | KeyCode::Char('j')) => offset = offset.saturating_add(1),
            Some(KeyCode::PageUp) => offset = offset.saturating_sub(page),
            Some(KeyCode::PageDown) => offset = offset.saturating_add(page),
            _ => {}
        }
    }
}
