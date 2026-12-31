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
    collections::{BTreeSet, HashMap},
    io::{self, IsTerminal},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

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

fn content(area: Rect) -> Rect {
    area.inner(Margin {
        horizontal: 1.max(area.width.saturating_sub(134) / 2),
        vertical: 0,
    })
}

// Keep the distinguishing suffix of long names without splitting a grapheme.
fn fit(text: &str, columns: u16) -> String {
    let width = usize::from(columns);
    if text.width() <= width {
        return text.into();
    }
    if width == 0 {
        return String::new();
    }
    let mut left = 0;
    let mut right = text.len();
    let mut room = (width - 1) / 2;
    for g in text.graphemes(true) {
        if g.width() > room {
            break;
        }
        room -= g.width();
        left += g.len();
    }
    room += width / 2;
    for g in text.graphemes(true).rev() {
        if g.width() > room {
            break;
        }
        room -= g.width();
        right -= g.len();
    }
    format!("{}…{}", &text[..left], &text[right..])
}

fn banner(f: &mut Frame, area: Rect) -> Rect {
    if area.height < 20 || area.width < 74 {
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
    DeleteTrees(Vec<Item>),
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

pub fn pick(items: &mut [Item]) -> Result<Choice> {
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
        "tip outside base" => "Not in base",
        "clean and integrated" | "integrated, backup required" if item.pr_only => "Merged PR",
        "checked out" => "Checked out",
        "primary checkout" => "Main checkout",
        "locked worktree" => "Locked",
        "clean and integrated" | "integrated, backup required" => "Merged",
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

fn base(item: &Item) -> &str {
    item.base
        .strip_prefix("refs/remotes/")
        .or_else(|| item.base.strip_prefix("refs/heads/"))
        .unwrap_or(&item.base)
}

// The age is the tip's commit date, never a signal that a checkout is safe to remove.
fn commit_ages(items: &[Item]) -> HashMap<String, String> {
    let mut ages = HashMap::new();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for group in items.chunk_by(|a, b| a.repo == b.repo) {
        let tips: BTreeSet<_> = group
            .iter()
            .map(|i| i.oid.as_str())
            .filter(|oid| crate::git::oid_ok(oid))
            .collect();
        for batch in tips.into_iter().collect::<Vec<_>>().chunks(512) {
            let mut args = vec![
                "log",
                "--no-walk=unsorted",
                "--format=%H %ct",
                "--no-show-signature",
            ];
            args.extend_from_slice(batch);
            args.push("--");
            if let Ok(log) = crate::git::git(&group[0].repo, &args) {
                for line in log.lines() {
                    if let Some((oid, date)) = line.split_once(' ')
                        && let Ok(seconds) = date.parse::<u64>()
                    {
                        let days = now.saturating_sub(seconds) / 86400;
                        ages.insert(
                            oid.to_owned(),
                            if days == 0 {
                                "<1d".into()
                            } else {
                                format!("{days}d")
                            },
                        );
                    }
                }
            }
        }
    }
    ages
}

fn inspect_ignored(term: &mut ratatui::DefaultTerminal, item: &Item) -> Result<()> {
    term.draw(|f| f.render_widget(Line::from("Listing ignored files…"), content(f.area())))?;
    let files = crate::scan::ignored_preview(item);
    let (title, files) = match &files {
        Ok(files) if files.is_empty() => ("No ignored files now. Rescan.", &[][..]),
        Ok(files) if files.len() > 100 => ("Ignored files · first 100", &files[..100]),
        Ok(files) => ("Ignored files · Delete blocked", files.as_slice()),
        Err(_) => ("Could not list files. Rescan.", &[][..]),
    };
    let mut offset = 0usize;
    loop {
        let mut page = 1;
        term.draw(|f| {
            let [heading, path, list, keys] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
            ])
            .areas(content(f.area()));
            page = usize::from(list.height).max(1);
            offset = offset.min(files.len().saturating_sub(page));
            f.render_widget(Line::from(title).fg(Color::Yellow).bold(), heading);
            f.render_widget(
                Line::from(fit(&item.name, path.width)).fg(Color::Gray),
                path,
            );
            let rows = files
                .iter()
                .skip(offset)
                .take(page)
                .map(|file| fit(file, list.width));
            f.render_widget(List::new(rows), list);
            let help = if files.len() > page {
                "Esc back   ↑↓ scroll"
            } else {
                "Esc back"
            };
            f.render_widget(Line::from(help).fg(ACCENT), keys);
        })?;
        match key(input()?) {
            Some(KeyCode::Esc | KeyCode::Char('i' | 'q' | '\x03')) => return Ok(()),
            Some(KeyCode::Up | KeyCode::Char('k')) => offset = offset.saturating_sub(1),
            Some(KeyCode::Down | KeyCode::Char('j')) => offset += 1,
            Some(KeyCode::PageUp) => offset = offset.saturating_sub(page),
            Some(KeyCode::PageDown) => offset += page,
            _ => (),
        }
    }
}

fn select(term: &mut ratatui::DefaultTerminal, items: &mut [Item]) -> Result<Choice> {
    let ages = commit_ages(items);
    // Large ignored folders can take seconds. Let people use the picker while sizes arrive.
    let (tx, rx) = std::sync::mpsc::channel();
    for (idx, item) in items.iter().enumerate() {
        if item.kind == Kind::Worktree && item.identity.is_some() && item.size_bytes.is_none() {
            let path = item.name.clone();
            let tx = tx.clone();
            rayon::spawn(move || {
                let _ = tx.send((idx, crate::scan::sizes(Path::new(&path)).ok()));
            });
        }
    }
    drop(tx);
    let mut measuring = true;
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
        while measuring {
            match rx.try_recv() {
                Ok((idx, bytes)) => items[idx].size_bytes = bytes,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => measuring = false,
            }
        }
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
                            reason(i)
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
        let mut delete_button = Rect::default();
        let mut buttons = Vec::new();
        let matched: Vec<_> = visible
            .iter()
            .filter(|(_, item)| bulk_item(item))
            .map(|(idx, _)| *idx)
            .collect();
        let all_here = !matched.is_empty() && matched.iter().all(|idx| selected.contains(idx));
        let trees_only = !selected.is_empty()
            && selected
                .iter()
                .all(|&idx| items[idx].kind == Kind::Worktree);
        let can_delete = selected
            .iter()
            .filter(|&&idx| items[idx].deletable_tree())
            .count();
        let ignored = visible.get(pos).filter(|(_, item)| item.ignored);
        let mut inspect_button = Rect::default();
        let selected_size = selected
            .iter()
            .filter(|&&idx| items[idx].kind == Kind::Worktree)
            .map(|&idx| items[idx].size_bytes)
            .sum::<Option<u64>>();
        let deletes = selected
            .iter()
            .filter(|&&idx| items[idx].kind == Kind::Branch)
            .count();
        term.draw(|f| {
            let area = content(f.area());
            if area.width < 30 || area.height < 8 {
                f.render_widget(
                    Paragraph::new("Enlarge to 32×8 or press q.").wrap(Wrap { trim: true }),
                    area,
                );
                return;
            }
            let area = banner(f, area);
            let narrow = area.width < 68;
            let short = area.height < 12;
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
            let summary = if trees_only
                && !narrow
                && let Some(bytes) = selected_size
            {
                format!("{} selected  ·  {} in files", selected.len(), size(bytes))
            } else if narrow {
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
            f.render_widget(
                Line::from(fit(&heading_text, left.width.saturating_sub(1))).bold(),
                left,
            );
            f.render_widget(Line::from(summary).right_aligned().fg(ACCENT), right);
            let mut x = bar.x;
            for (n, (_, label)) in TABS.iter().enumerate() {
                let text = if counts
                    .iter()
                    .map(|v| v.to_string().len() as u16 + 1)
                    .sum::<u16>()
                    + 30
                    > area.width
                {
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
            // Hidden columns take no space, including their gutters.
            let gap = if area.width < 76 { 1 } else { 2 };
            let action_width = if tab == 0 && area.width >= 48 { 13 } else { 7 };
            let reason_width = if area.width >= 56 {
                (area.width / 4).clamp(17, 32)
            } else {
                0
            };
            let age_width = if area.width >= 88 && tab != 2 { 6 } else { 0 };
            let size_width = if area.width >= 68 && tab == 0 { 10 } else { 0 };
            let mut widths = [3, 1, action_width, reason_width, age_width, size_width];
            let gaps = widths.iter().filter(|&&w| w > 0).count() as u16 - 1;
            // The cursor occupies two cells to the left of the checkbox.
            widths[1] = area.width - 1 - widths.iter().sum::<u16>() - gaps * gap;
            let row = |cells: [Cell<'static>; 6]| {
                Row::new(
                    cells
                        .into_iter()
                        .zip(widths)
                        .filter_map(|(cell, w)| (w > 0).then_some(cell)),
                )
            };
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
                let age = ages.get(&item.oid).map(String::as_str).unwrap_or("");
                let action = match item.action {
                    Action::Unmerged => "Review".to_owned(),
                    Action::Move if item.deletable_tree() && action_width == 7 => "M / D".into(),
                    Action::Move if item.deletable_tree() => "Move / Delete".into(),
                    _ => format!("{:?}", item.action),
                };
                let name_color = if item.selectable() {
                    Color::White
                } else {
                    Color::Gray
                };
                row([
                    Cell::from(marker).fg(if selected.contains(idx) {
                        ACCENT
                    } else {
                        name_color
                    }),
                    Cell::from(fit(&label, widths[1])).fg(name_color),
                    Cell::from(action).style(if item.selectable() {
                        Style::new().fg(color).bold()
                    } else {
                        Style::new().fg(color)
                    }),
                    Cell::from(fit(
                        if item.ignored
                            && item.edits.is_none()
                            && item.action == Action::Move
                            && reason_width < 22
                        {
                            "Ignored files"
                        } else {
                            reason(item)
                        },
                        reason_width,
                    ))
                    .fg(if item.edits.is_some() || item.ignored {
                        Color::Yellow
                    } else {
                        Color::Gray
                    }),
                    Cell::from(Line::from(age.to_owned()).right_aligned()).fg(Color::Gray),
                    Cell::from(Line::from(size).right_aligned()).fg(Color::Gray),
                ])
            });
            let mut table = Table::new(
                rows,
                widths
                    .into_iter()
                    .filter(|&w| w > 0)
                    .map(Constraint::Length),
            )
            .column_spacing(gap)
            .highlight_symbol("› ")
            .row_highlight_style(highlight());
            body = list;
            if !short {
                table = table.header(
                    row([
                        "".into(),
                        "Name".into(),
                        "Action".into(),
                        "Reason".into(),
                        Line::from("Age").right_aligned().into(),
                        Line::from("Size").right_aligned().into(),
                    ])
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
                let warning = if !note.is_empty() {
                    note.as_str()
                } else if i.reason == "tip outside base" || i.action == Action::Unmerged {
                    if detail.width < 46 {
                        "Tip absent · squash merge?"
                    } else if narrow {
                        "Tip outside base. Was this a squash merge?"
                    } else {
                        "Base lacks this commit. A squash merge can keep the same files."
                    }
                } else if i.pr_only && i.action == Action::Move && i.edits.is_none() && !i.ignored {
                    if narrow {
                        "Merged PR · Move only"
                    } else {
                        "Merged PR. Original commit missing from base. Move only."
                    }
                } else if i.deletable_tree() {
                    if narrow {
                        "M keeps files · D deletes them"
                    } else {
                        "Move keeps files on disk. Delete removes files and keeps branches."
                    }
                } else {
                    reason(i)
                };
                let tint = if i.edits.is_some()
                    || i.ignored
                    || !note.is_empty()
                    || i.action == Action::Unmerged
                {
                    Color::Yellow
                } else {
                    ACCENT
                };
                let mut lines = vec![Line::from(fit(warning, detail.width)).fg(tint)];
                if !short {
                    let path = if i.kind == Kind::Branch {
                        format!("{}  /  {}", i.repo.display(), i.name)
                    } else {
                        i.name.clone()
                    };
                    lines.push(Line::from(fit(&path, detail.width)));
                }
                let mut meta = format!("Base {}", base(i));
                if let Some(age) = ages.get(&i.oid) {
                    if narrow {
                        meta.push_str(&format!(" · {age}"));
                    } else {
                        meta.push_str(&format!("  ·  commit age {age}"));
                    }
                }
                if narrow && let Some(bytes) = i.size_bytes {
                    meta.push_str(&format!(" · {}", size(bytes)));
                }
                if !narrow {
                    let oid = i.oid.get(..10).unwrap_or("-");
                    let free =
                        usize::from(detail.width).saturating_sub(meta.width() + 7 + oid.len());
                    if free >= 6 {
                        let branch = fit(i.branch.as_deref().unwrap_or("detached"), free as u16);
                        meta.push_str(&format!("  ·  {branch}  {oid}"));
                    }
                }
                lines.push(Line::from(fit(&meta, detail.width)).fg(Color::Gray));
                let mut info = Paragraph::new(lines);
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
                let move_label = format!(" M Move {} ", selected.len());
                let (label, color) = if trees_only {
                    (move_label.as_str(), ACCENT)
                } else if deletes == selected.len() {
                    (" Enter  Delete ", Color::LightRed)
                } else {
                    (" Enter  Review ", ACCENT)
                };
                let button = Rect::new(footer.x, footer.y, label.len() as u16, 1);
                review_button = button;
                f.render_widget(
                    Line::from(label).bg(color).fg(Color::Black).bold(),
                    review_button,
                );
                let mut end = button.right();
                if trees_only {
                    let label = format!(" D Delete {can_delete} ");
                    delete_button = Rect::new(end + 1, button.y, label.len() as u16, 1);
                    end = delete_button.right();
                    f.render_widget(
                        Line::from(label)
                            .fg(if can_delete > 0 {
                                Color::LightRed
                            } else {
                                Color::Gray
                            })
                            .bold(),
                        delete_button,
                    );
                }
                keys = if narrow {
                    Rect::new(footer.x, footer.y + 1, footer.width, 1)
                } else {
                    Rect::new(end + 2, footer.y, footer.right().saturating_sub(end + 2), 1)
                };
            }
            if ignored.is_some() && !filter {
                let label = " i Files ";
                let width = label.len() as u16;
                inspect_button = Rect::new(keys.x, keys.y, width, 1);
                f.render_widget(
                    Line::from(label).bg(Color::Yellow).fg(Color::Black).bold(),
                    inspect_button,
                );
                keys.x += width + 1;
                keys.width = keys.width.saturating_sub(width + 1);
            }
            let help = if filter && narrow {
                "Filter  Enter done  Esc clear"
            } else if filter {
                "Type to filter   Enter done   Esc clear"
            } else if ignored.is_some() && narrow && selected.is_empty() {
                "Space select  a all\nTab  / find  q quit"
            } else if ignored.is_some() && keys.width < 41 {
                "x clear  q quit"
            } else if narrow && !selected.is_empty() {
                "x clear  Tab switch  q quit"
            } else if narrow {
                "Space select  a all  A tabs\nTab  / find  h undo  q quit"
            } else if available == 0 && selected.is_empty() {
                "Tab switch   / filter   h undo   q quit"
            } else if keys.width < 65 {
                "Space select  Tab  / find  h undo  q quit"
            } else {
                "↑↓ move   Space select   Tab switch   / filter   h undo   q quit"
            };
            f.render_widget(Paragraph::new(help).fg(Color::Gray), keys);
        })?;
        if measuring && !event::poll(Duration::from_millis(120))? {
            continue;
        }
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
        let clicked_inspect = matches!(event, Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) && inspect_button.contains(Position::new(m.column,m.row)));
        let clicked_review = matches!(event, Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) && review_button.contains(Position::new(m.column,m.row)));
        let clicked_delete = matches!(event, Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) && delete_button.contains(Position::new(m.column,m.row)));
        if !clicked_inspect
            && !clicked_review
            && !clicked_delete
            && let Event::Mouse(m) = event
        {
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
        let Some(code) = (if clicked_inspect {
            Some(KeyCode::Char('i'))
        } else if clicked_delete {
            Some(KeyCode::Char('d'))
        } else if clicked_review {
            Some(KeyCode::Enter)
        } else {
            key(event)
        }) else {
            continue;
        };
        if code == KeyCode::Char('\x03') {
            return Ok(Choice::Cancel);
        }
        if body.is_empty() && !matches!(code, KeyCode::Char('q') | KeyCode::Esc) {
            continue;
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
            KeyCode::Char('i') => {
                if let Some((_, item)) = ignored {
                    inspect_ignored(term, item)?;
                }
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
            KeyCode::Char('m' | 'M') if !trees_only => note = "Select worktrees to move.".into(),
            KeyCode::Char('d' | 'D')
                if !trees_only && (selected.is_empty() || deletes != selected.len()) =>
            {
                note = "Select only worktrees or only branches to delete.".into();
            }
            KeyCode::Enter | KeyCode::Char('m' | 'M' | 'd' | 'D') if !selected.is_empty() => {
                let permanent = trees_only && matches!(code, KeyCode::Char('d' | 'D'));
                let chosen: Vec<_> = selected
                    .iter()
                    .map(|i| &items[*i])
                    .filter(|i| !permanent || i.deletable_tree())
                    .cloned()
                    .collect();
                if chosen.is_empty() {
                    note = "Move only. Delete needs clean files and a commit in the base.".into();
                } else if review(term, &chosen, permanent, selected.len() - chosen.len())? {
                    return Ok(if permanent {
                        Choice::DeleteTrees(chosen)
                    } else {
                        Choice::Review(chosen)
                    });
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
            .areas(content(f.area()));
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
                        .map(|e| {
                            if e.state == State::Purged {
                                format!("Deleted  {}", name(&e.item))
                            } else {
                                format!("{:?}  {}", e.item.action, name(&e.item))
                            }
                        })
                        .unwrap_or_default();
                    let count = if pending > 0 {
                        format!("{pending} to review")
                    } else {
                        "Finished".into()
                    };
                    let width = list_area.width.saturating_sub(17);
                    let text = if width >= 27 + run.id.len() as u16 {
                        format!("{:<25}  {}", fit(&label, 25), run.id)
                    } else {
                        fit(&label, width)
                    };
                    Line::from(format!("{count:<13}  {text}"))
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
                        "{}\n{}\n{}",
                        fit(&run.id, info.width),
                        fit(&path, info.width),
                        if pending(run) == 0 {
                            "Nothing left to restore."
                        } else {
                            "Review changes before restoring."
                        }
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

fn review(
    term: &mut ratatui::DefaultTerminal,
    chosen: &[Item],
    permanent: bool,
    skipped: usize,
) -> Result<bool> {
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
    let label = if permanent {
        format!("Delete {}", crate::counted(n, "worktree", "worktrees"))
    } else if unmerged {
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
    let color = if deletes > 0 || permanent {
        Color::LightRed
    } else if edits || ignored {
        Color::Yellow
    } else {
        Color::LightGreen
    };
    let mut lines = Vec::new();
    for item in chosen {
        lines.push(
            Line::from(format!(
                "{}  {}",
                if permanent {
                    "Delete".into()
                } else {
                    format!("{:?}", item.action)
                },
                name(item)
            ))
            .fg(if permanent {
                Color::LightRed
            } else {
                tint(item)
            })
            .bold(),
        );
        if item.kind != Kind::Branch {
            lines.push(Line::from(item.name.clone()));
        }
        let location = if item.kind == Kind::Branch {
            item.repo.display().to_string()
        } else {
            item.branch.as_deref().unwrap_or("detached").to_owned()
        };
        lines.push(
            Line::from(format!(
                "  {location}  ·  {}  ·  {}",
                item.oid.get(..10).unwrap_or("-"),
                base(item)
            ))
            .fg(Color::Gray),
        );
        if item.edits.is_some() || item.ignored || item.pr_only || item.action == Action::Archive {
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
    if permanent {
        if let Some(bytes) = chosen
            .iter()
            .map(|item| item.size_bytes)
            .sum::<Option<u64>>()
        {
            warnings.push(Line::from(format!("{} in selected folders", size(bytes))).fg(ACCENT));
        }
        if skipped > 0 {
            warnings.push(
                Line::from(format!(
                    "Skipping {} · move only",
                    crate::counted(skipped, "worktree", "worktrees")
                ))
                .yellow(),
            );
        }
        warnings.push(
            Line::from("No undo. Branches stay. Press → to choose Delete.")
                .light_red()
                .bold(),
        );
    } else if count(Action::Move) > 0 {
        warnings
            .push(Line::from("Move keeps files in .woodbin and frees no disk space.").fg(ACCENT));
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
    dialog(
        term,
        &label,
        color,
        lines,
        warnings,
        !unmerged && !permanent,
    )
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
            let area = content(f.area());
            let warning_height = notice.line_count(area.width.max(1)) as u16;
            let compact = area.width < label.len() as u16 + 20;
            let action = if compact {
                format!(" ↵ {label} ")
            } else {
                format!(" Enter  {label} ")
            };
            let header_height = if area.height >= 8 + warning_height {
                2
            } else {
                1
            };
            if area.width < 11 + action.width() as u16 || area.height < 4 + warning_height {
                f.render_widget(
                    Paragraph::new("Enlarge terminal or press Esc.").wrap(Wrap { trim: true }),
                    area,
                );
                return;
            }
            can_confirm = true;
            let [header, body, warning, buttons] = Layout::vertical([
                Constraint::Length(header_height),
                Constraint::Min(2),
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
            // A double-click on Review should land on Back, never on Delete.
            let [back, _, submit] = Layout::horizontal([
                Constraint::Length(10),
                Constraint::Min(1),
                Constraint::Length(action.width() as u16),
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
                if confirm {
                    return Ok(true);
                }
                confirm = true;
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

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn compact_names_fit_real_terminal_cells() {
        for name in [
            "project/feature-20261230",
            "古い作業ディレクトリ",
            "a👩🏽‍💻e\u{301}xyz",
        ] {
            for w in 0..=name.width() as u16 {
                let shortened = fit(name, w);
                assert!(shortened.width() <= usize::from(w));
                if let Some((left, right)) = shortened.split_once('…') {
                    assert!(name.starts_with(left) && name.ends_with(right));
                    assert!(name.grapheme_indices(true).any(|(i, _)| i == left.len()));
                    assert!(
                        right.is_empty()
                            || name
                                .grapheme_indices(true)
                                .any(|(i, _)| i == name.len() - right.len())
                    );
                }
            }
        }
        assert_eq!(fit("project-2026", 9), "proj…2026");
    }
}
