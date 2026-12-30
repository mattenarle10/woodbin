mod child;
mod git;
mod github;
mod recovery;
mod scan;
mod ui;
use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use rayon::prelude::*;
use recovery::{Run, State};
use scan::{Action, Item, Kind};
use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

// Rust's println! panics when a downstream reader closes early.
macro_rules! say {
    ($($arg:tt)*) => { writeln!(io::stdout().lock(), $($arg)*)? };
}
#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "Run without arguments for interactive cleanup. Nothing is preselected."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}
#[derive(Subcommand)]
enum Cmd {
    /// Inspect local worktrees and branches without changing anything
    Scan(Options),
    /// Interactively review and confirm cleanup
    Clean(Options),
    /// List recovery journals
    History {
        #[arg(long)]
        json: bool,
    },
    /// Restore a run without overwriting paths or branches
    Undo { run_id: String },
    /// Permanently remove eligible quarantined checkouts
    Purge { run_id: String },
}
#[derive(Args, Default, Clone)]
struct Options {
    #[arg(skip)]
    only: Option<(Kind, String)>,
    #[arg(skip)]
    diagnostics: Arc<Mutex<Vec<String>>>,
    #[arg(skip)]
    progress: bool,
    /// Repository or workspace directories (default: current directory)
    roots: Vec<PathBuf>,
    /// Inventory only, skip safety checks
    #[arg(long, conflicts_with = "github")]
    quick: bool,
    /// Estimate logical file sizes
    #[arg(long)]
    sizes: bool,
    /// Ref to check for integration instead of origin/HEAD or main/master
    #[arg(long)]
    base: Option<String>,
    /// Check GitHub using read-only gh requests
    #[arg(long)]
    github: bool,
    /// Print a versioned JSON report
    #[arg(long, conflicts_with = "markdown")]
    json: bool,
    /// Print a Markdown report
    #[arg(long)]
    markdown: bool,
}
#[derive(serde::Serialize)]
struct Report {
    schema_version: u8,
    quick: bool,
    github_requested: bool,
    items: Vec<Item>,
    errors: Vec<String>,
}

fn confirm(expected: &str) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "confirmation requires a terminal"
    );
    write!(
        io::stdout(),
        "Type {expected} to confirm, or press Enter to cancel: "
    )?;
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    ensure!(line.trim_end() == expected, "cancelled");
    Ok(())
}
impl Options {
    fn problem(&self, message: String) -> Result<()> {
        // A write must abort immediately if fresh evidence is incomplete.
        if self.only.is_some() {
            anyhow::bail!("{message}");
        }
        self.diagnostics.lock().unwrap().push(message);
        Ok(())
    }
}

fn scope(opts: &Options) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut roots = vec![];
    let mut repos = vec![];
    let default = [PathBuf::from(".")];
    for p in if opts.roots.is_empty() {
        &default[..]
    } else {
        &opts.roots
    } {
        let result = p
            .canonicalize()
            .map_err(anyhow::Error::from)
            .and_then(|root| {
                let found = scan::discover(std::slice::from_ref(&root), opts)?;
                ensure!(!found.is_empty(), "no Git repositories found");
                if let Some(parent) = root
                    .ancestors()
                    .find(|r| r.join(".git").exists())
                    .and_then(|r| r.parent())
                {
                    roots.push(parent.to_owned());
                }
                roots.push(root);
                repos.extend(found);
                Ok(())
            });
        if let Err(e) = result {
            opts.problem(format!("{}: {e:#}", p.display()))?;
        }
    }
    roots.sort();
    roots.dedup();
    repos.sort();
    repos.dedup();
    Ok((roots, repos))
}
fn print_row(item: &Item) -> Result<()> {
    say!(
        "{:<10?} {:<10?} {}  {}  {}{}",
        item.kind,
        item.action,
        item.name,
        item.branch
            .as_deref()
            .filter(|_| item.kind != Kind::Branch)
            .unwrap_or_default(),
        item.reason,
        item.size_bytes
            .map(|x| format!("  {} B", x))
            .unwrap_or_default()
    );
    Ok(())
}
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn inspect(opts: &Options, interactive: bool) -> Result<()> {
    ensure!(
        !interactive || !(opts.quick || opts.json || opts.markdown),
        "use scan for read-only reports"
    );
    let (roots, repos) = scope(opts)?;
    let plain = !interactive && !opts.json && !opts.markdown;
    let mut settings = opts.clone();
    settings.progress = interactive || (plain && io::stderr().is_terminal() && !opts.quick);
    let opts = &settings;
    if interactive {
        eprintln!(
            "Inspecting {}…",
            counted(repos.len(), "repository", "repositories")
        );
    }
    // lsof can be slower than an entire inventory. Do not emit or select
    // candidates until both the Git checks and the process snapshot finish.
    let reports = std::thread::scope(|scope| -> Result<Vec<Result<Vec<Item>>>> {
        let active = (!opts.quick && !repos.is_empty()).then(|| scope.spawn(git::active_paths));
        let mut reports: Vec<_> = repos
            .par_iter()
            .map(|dir| {
                let rows = scan::scan_repo(dir, &roots, opts, Some(&[]))
                    .with_context(|| dir.display().to_string());
                if interactive && let Ok(items) = &rows {
                    eprintln!("{} · {} entries", dir.display(), items.len());
                }
                rows
            })
            .collect();
        if let Some(worker) = active {
            let paths = match worker
                .join()
                .map_err(|_| anyhow::anyhow!("process check failed"))?
            {
                Ok(paths) => Some(paths),
                Err(e) => {
                    opts.problem(format!("active directory check: {e:#}"))?;
                    None
                }
            };
            for row in reports.iter_mut().filter_map(|r| r.as_mut().ok()).flatten() {
                if row.action == Action::Move
                    && paths
                        .as_ref()
                        .is_none_or(|list| list.iter().any(|p| p.starts_with(&row.name)))
                {
                    row.action = Action::Keep;
                    row.reason = if paths.is_some() {
                        "active working directory"
                    } else {
                        "active directories unknown (check lsof)"
                    }
                    .into();
                }
            }
        }
        Ok(reports)
    })?;
    let mut report = Report {
        schema_version: 1,
        quick: opts.quick,
        github_requested: opts.github,
        items: vec![],
        errors: std::mem::take(&mut *opts.diagnostics.lock().unwrap()),
    };
    for r in reports {
        match r {
            Ok(items) => {
                if plain && let Some(first) = items.first() {
                    say!(
                        "\n{}  base {} {}",
                        first.repo.display(),
                        first.base,
                        first.base_oid
                    );
                    for row in &items {
                        print_row(row)?;
                    }
                }
                report.items.extend(items);
            }
            Err(e) if broken_pipe(&e) => return Err(e),
            Err(e) => report.errors.push(format!("{e:#}")),
        }
    }
    report.errors.sort();
    report.errors.dedup();
    let rows = &report.items;
    if opts.json {
        say!("{}", serde_json::to_string_pretty(&report)?);
    } else if opts.markdown {
        say!(
            "# Woodbin scan\n\n| Repository | Kind | Item | Decision | Reason | Bytes |\n|---|---|---|---|---|---:|"
        );
        let escape = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('|', "&#124;")
        };
        for row in rows {
            say!(
                "| {} | {:?} | {} | {:?} | {} | {} |",
                escape(git::path(&row.repo)?),
                row.kind,
                escape(&row.name),
                row.action,
                escape(&row.reason),
                row.size_bytes.map(|s| s.to_string()).unwrap_or_default()
            );
        }
        for e in &report.errors {
            say!("\nError: {}", escape(e));
        }
    } else {
        for e in &report.errors {
            eprintln!("{e}")
        }
        say!(
            "{} · {} · {} · {} selectable",
            counted(repos.len(), "repository", "repositories"),
            counted(
                rows.iter().filter(|i| i.kind != Kind::Branch).count(),
                "registration",
                "registrations"
            ),
            counted(
                rows.iter().filter(|i| i.kind == Kind::Branch).count(),
                "branch",
                "branches"
            ),
            rows.iter().filter(|i| i.selectable()).count()
        );
    }
    ensure!(report.errors.is_empty(), "incomplete scan");
    if interactive {
        let chosen = ui::pick(rows)?;
        if chosen.is_empty() {
            return Ok(());
        }
        for r in &chosen {
            say!("{}  {}  base {}", r.repo.display(), r.oid, r.base);
            print_row(r)?;
        }
        if chosen.iter().any(|i| i.action == Action::Unmerged) {
            ensure!(chosen.len() == 1, "select one unmerged branch at a time");
            confirm(&format!("delete {}", chosen[0].name))?;
        }
        confirm(&format!("apply {}", chosen.len()))?;
        let run = recovery::apply(&chosen, &roots, opts)?;
        say!(
            "Completed {}. Restore with wb undo {}",
            counted(run.entries.len(), "action", "actions"),
            run.id
        );
    }
    Ok(())
}

fn show(run: &Run) -> Result<()> {
    say!("{}", run.id);
    for e in &run.entries {
        say!(
            "  {:?} {:?} {}  {}  {}",
            e.state,
            e.item.action,
            e.item.repo.display(),
            e.item.name,
            e.storage.display()
        );
    }
    Ok(())
}
fn broken_pipe(err: &anyhow::Error) -> bool {
    err.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}
pub fn run() -> Result<()> {
    match execute() {
        Err(e) if broken_pipe(&e) => Ok(()),
        r => r,
    }
}
fn execute() -> Result<()> {
    let cli = Cli::parse();
    rayon::ThreadPoolBuilder::new()
        .num_threads(std::thread::available_parallelism()?.get().min(8))
        .build_global()?;
    match cli.command.unwrap_or_else(|| {
        if io::stdout().is_terminal() && io::stdin().is_terminal() {
            Cmd::Clean(Options::default())
        } else {
            Cmd::Scan(Options::default())
        }
    }) {
        Cmd::Scan(o) => inspect(&o, false),
        Cmd::Clean(o) => inspect(&o, true),
        Cmd::History { json } => {
            let runs = Run::history()?;
            if json {
                say!("{}", serde_json::to_string_pretty(&runs)?)
            } else if runs.is_empty() {
                say!("No cleanup history.")
            } else {
                for r in runs {
                    show(&r)?;
                }
            }
            Ok(())
        }
        cmd @ (Cmd::Undo { .. } | Cmd::Purge { .. }) => {
            let purge = matches!(cmd, Cmd::Purge { .. });
            let (Cmd::Undo { run_id } | Cmd::Purge { run_id }) = cmd else {
                unreachable!()
            };
            let mut run = Run::load(&run_id)?;
            show(&run)?;
            if purge {
                ensure!(
                    run.entries.iter().any(|e| e.item.kind == Kind::Worktree
                        && matches!(e.state, State::Done | State::PurgePending)),
                    "no quarantined worktrees"
                );
                say!(
                    "Permanent removal of eligible quarantined worktrees. Branch backups and archived registrations stay."
                );
            }
            confirm(&format!(
                "{} {run_id}",
                if purge { "purge" } else { "undo" }
            ))?;
            recovery::recover(&mut run, purge)?;
            show(&run)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;
