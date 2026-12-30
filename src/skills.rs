use anyhow::{Context, Result, ensure};
use clap::{Subcommand, ValueEnum};
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};
use tempfile::NamedTempFile;

#[derive(Subcommand)]
pub enum Skills {
    /// Install for your account, or just the current directory with --project
    Install {
        #[arg(value_enum, default_value = "both")]
        agent: Agent,
        /// Write under the current directory instead of your home directory
        #[arg(long)]
        project: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Agent {
    Codex,
    Claude,
    Both,
}

const CODEX: &str = include_str!("../.agents/skills/woodbin/SKILL.md");
const CLAUDE: &str = include_str!("../.claude/skills/woodbin/SKILL.md");
const METADATA: &str = include_str!("../.agents/skills/woodbin/agents/openai.yaml");

fn check(root: &Path, file: &str, contents: &str) -> Result<bool> {
    let mut path = root.to_owned();
    for component in Path::new(file).components() {
        path.push(component);
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(e) => return Err(e.into()),
            Ok(meta) if meta.is_dir() => continue,
            Ok(meta) => {
                ensure!(
                    path == root.join(file)
                        && meta.is_file()
                        && meta.len() == contents.len() as u64
                        && fs::read(&path)? == contents.as_bytes(),
                    "won't overwrite {}",
                    path.display()
                );
                return Ok(false);
            }
        }
    }
    anyhow::bail!("expected a file at {}", path.display())
}

pub fn run(Skills::Install { agent, project }: Skills) -> Result<()> {
    let root = if project {
        env::current_dir()?
    } else {
        env::var_os("HOME").context("HOME is unset")?.into()
    };
    ensure!(root.is_absolute(), "expected an absolute install directory");
    let mut files = vec![];
    if matches!(agent, Agent::Codex | Agent::Both) {
        files.push((".agents/skills/woodbin/agents/openai.yaml", METADATA));
        files.push((".agents/skills/woodbin/SKILL.md", CODEX));
    }
    if matches!(agent, Agent::Claude | Agent::Both) {
        files.push((".claude/skills/woodbin/SKILL.md", CLAUDE));
    }
    // Check both destinations before writing either skill.
    let mut pending = vec![];
    for (file, contents) in files {
        if check(&root, file, contents)? {
            pending.push((root.join(file), contents));
        }
    }
    for (path, contents) in pending {
        let dir = path.parent().context("missing skill directory")?;
        fs::create_dir_all(dir)?;
        let mut temp = NamedTempFile::new_in(dir)?;
        temp.write_all(contents.as_bytes())?;
        temp.persist_noclobber(&path)?;
    }
    let mut out = io::stdout().lock();
    if matches!(agent, Agent::Codex | Agent::Both) {
        writeln!(
            out,
            "Codex       $woodbin   {}",
            root.join(".agents/skills/woodbin").display()
        )?;
    }
    if matches!(agent, Agent::Claude | Agent::Both) {
        writeln!(
            out,
            "Claude Code /woodbin   {}",
            root.join(".claude/skills/woodbin").display()
        )?;
    }
    Ok(())
}
