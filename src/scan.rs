use crate::{Options, git::*, github::Checks};
use anyhow::{Context, Result, bail, ensure};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Worktree,
    Stale,
    Branch,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Keep,
    Inventory,
    Move,
    Archive,
    Delete,
    Unmerged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edits {
    pub tracked: usize,
    pub untracked: usize,
    // Recheck the same paths at write time without storing filenames in journals.
    #[serde(skip)]
    pub(crate) listing: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub repo: PathBuf,
    pub common: PathBuf,
    pub kind: Kind,
    pub name: String,
    pub branch: Option<String>,
    pub oid: String,
    pub base: String,
    pub base_oid: String,
    pub action: Action,
    pub reason: String,
    pub ignored: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pr_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<Edits>,
    pub size_bytes: Option<u64>,
    pub admin: Option<PathBuf>,
    pub identity: Option<(u64, u64)>,
}
impl Item {
    pub fn selectable(&self) -> bool {
        !matches!(self.action, Action::Keep | Action::Inventory)
    }
    pub fn deletable_tree(&self) -> bool {
        self.kind == Kind::Worktree
            && self.action == Action::Move
            && self.edits.is_none()
            && !self.ignored
            && !self.pr_only
    }
    pub fn same(&self, other: &Self) -> bool {
        let mut item = self.clone();
        item.size_bytes = other.size_bytes;
        item == *other
    }
}
#[derive(Debug, PartialEq, Eq)]
struct Tree {
    path: PathBuf,
    oid: String,
    branch: Option<String>,
    locked: bool,
    prunable: bool,
    bare: bool,
}
fn parse(s: &[u8]) -> Result<Vec<Tree>> {
    let mut rows = vec![];
    for rec in std::str::from_utf8(s)?
        .split("\0\0")
        .filter(|s| !s.is_empty())
    {
        let mut fields = rec.split('\0');
        let p = PathBuf::from(
            fields
                .next()
                .and_then(|s| s.strip_prefix("worktree "))
                .context("bad worktree record")?,
        );
        path(&p)?;
        ensure!(
            p.is_absolute()
                && !p
                    .components()
                    .any(|x| matches!(x, std::path::Component::ParentDir)),
            "relative or ambiguous worktree path"
        );
        let mut t = Tree {
            path: p,
            oid: String::new(),
            branch: None,
            locked: false,
            prunable: false,
            bare: false,
        };
        for field in fields {
            match field.split_once(' ').unwrap_or((field, "")) {
                ("HEAD", v) => t.oid = v.into(),
                ("branch", v) => {
                    t.branch = Some(
                        v.strip_prefix("refs/heads/")
                            .context("unexpected branch")?
                            .into(),
                    )
                }
                ("locked", _) => t.locked = true,
                ("prunable", _) => t.prunable = true,
                ("bare", _) => t.bare = true,
                ("detached" | "", _) => (),
                _ => bail!("unknown Git worktree field"),
            }
        }
        if let Some(branch) = &t.branch {
            ensure!(
                !branch.chars().any(char::is_control),
                "control character in ref"
            );
        }
        rows.push(t);
    }
    ensure!(!rows.is_empty(), "no worktrees");
    Ok(rows)
}

// Resolve linked checkouts from Git's pointer files. Running rev-parse once
// per sibling costs more than the rest of a large inventory.
fn git_dir(p: &Path) -> Result<PathBuf> {
    let link = p.join(".git");
    if link.is_dir() {
        return Ok(link.canonicalize()?);
    }
    ensure!(
        link.symlink_metadata()?.is_file(),
        "unexpected .git pointer"
    );
    let raw = fs::read_to_string(&link)?;
    let dir = p.join(
        raw.trim_end_matches(['\n', '\r'])
            .strip_prefix("gitdir: ")
            .context("invalid Git pointer")?,
    );
    Ok(dir.canonicalize()?)
}
fn discover_common(p: &Path) -> Result<PathBuf> {
    let dir = git_dir(p)?;
    if dir == p.join(".git") {
        return Ok(dir);
    }
    let pointer = dir.join("commondir");
    if pointer.try_exists()? {
        let rel = fs::read_to_string(pointer)?;
        if rel.trim_end() == "../.."
            && let Some(root) = dir.ancestors().nth(2)
        {
            return Ok(root.to_owned());
        }
        Ok(dir
            .join(rel.trim_end_matches(['\n', '\r']))
            .canonicalize()?)
    } else {
        common(p)
    }
}

// uv puts an empty .git file in its source cache to stop Git walking upward.
// Recognize it only during workspace discovery, never for an explicit checkout.
fn uv_cache_marker(dir: &Path) -> bool {
    let Some(version) = dir
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("sdists-v"))
    else {
        return false;
    };
    if version.is_empty()
        || !version.bytes().all(|b| b.is_ascii_digit())
        || !dir
            .join(".git")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == 0)
    {
        return false;
    }
    let Some(parent) = dir.parent() else {
        return false;
    };
    let tag = parent.join("CACHEDIR.TAG");
    const SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
    use std::io::Read;
    let mut header = [0; SIGNATURE.len()];
    tag.symlink_metadata().is_ok_and(|m| m.is_file())
        && fs::File::open(tag)
            .and_then(|mut f| f.read_exact(&mut header))
            .is_ok()
        && header == SIGNATURE
}

pub fn discover(roots: &[PathBuf], opts: &Options) -> Result<Vec<PathBuf>> {
    let mut repos = HashSet::new();
    let mut candidates = Vec::new();
    for root in roots {
        let root = root.canonicalize()?;
        path(&root)?;
        ensure!(root.is_dir(), "expected project directory");
        if let Some(top) = root.ancestors().find(|p| p.join(".git").exists()) {
            repos.insert(discover_common(top)?);
            continue;
        }
        let mut iter = WalkDir::new(&root).follow_links(false).into_iter();
        while let Some(entry) = iter.next() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    opts.problem(format!("discovery: {e}"))?;
                    continue;
                }
            };
            if !entry.file_type().is_dir() {
                continue;
            }
            let p = entry.path();
            if matches!(
                entry.file_name().to_str(),
                Some(
                    ".git"
                        | "target"
                        | "node_modules"
                        | ".venv"
                        | "vendor"
                        | "dist"
                        | "build"
                        | ".cache"
                        | ".woodbin"
                        | "Pods"
                        | ".terraform"
                        | ".build"
                )
            ) {
                iter.skip_current_dir();
                continue;
            }
            if p.join(".git").try_exists()? {
                iter.skip_current_dir();
                if !uv_cache_marker(p) {
                    candidates.push(p.to_owned());
                }
            }
        }
    }
    let resolved: Vec<_> = candidates.par_iter().map(|p| discover_common(p)).collect();
    for (candidate, res) in candidates.iter().zip(resolved) {
        match res {
            Ok(repo) => {
                repos.insert(repo);
            }
            Err(e) => opts.problem(format!("{}: {e:#}", candidate.display()))?,
        }
    }
    let mut result = repos.into_iter().collect::<Vec<_>>();
    result.sort();
    Ok(result)
}

pub fn identity(p: &Path) -> Result<(u64, u64)> {
    let stat = p.symlink_metadata()?;
    ensure!(
        stat.is_dir() && p.canonicalize()? == p,
        "unexpected path or symlink"
    );
    Ok((stat.dev(), stat.ino()))
}
pub(crate) fn sizes(p: &Path) -> Result<u64> {
    let mut total = 0;
    for e in WalkDir::new(p).same_file_system(true) {
        let e = e?;
        if e.file_type().is_file() {
            total += e.metadata()?.len();
        }
    }
    Ok(total)
}

// Only the picker requests names. Keep them out of scan reports and recovery journals.
pub(crate) fn ignored_preview(item: &Item) -> Result<Vec<String>> {
    let p = Path::new(&item.name);
    ensure!(
        item.kind == Kind::Worktree
            && item.ignored
            && Some(identity(p)?) == item.identity
            && Some(&git_dir(p)?) == item.admin.as_ref(),
        "worktree changed"
    );
    let out = crate::child::capture(
        command(p).args([
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
        ]),
        5,
    )?;
    ensure!(out.status.success(), "could not list ignored files");
    Ok(preview_names(&out.stdout))
}

fn preview_names(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .take(101)
        .map(|name| match std::str::from_utf8(name) {
            Ok(s) => s.escape_debug().to_string(),
            Err(_) => name.escape_ascii().to_string(),
        })
        .collect()
}

#[test]
fn preview_limits_long_lists_and_escapes_invalid_bytes() {
    let names = preview_names(&b"raw\xff\0".repeat(10_000));
    assert_eq!(names.len(), 101);
    assert_eq!(names[0], r"raw\xff");
}

pub fn status(p: &Path) -> Result<(bool, Option<Edits>)> {
    let result = bytes(
        p,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
            "--ignored=matching",
            "--ignore-submodules=none",
        ],
    )?;
    let (mut tracked, mut untracked, mut ignored) = (0, 0, false);
    let mut entries = result.split(|b| *b == 0).filter(|s| !s.is_empty());
    while let Some(entry) = entries.next() {
        if entry.starts_with(b"!! ") {
            ignored = true;
        } else if entry.starts_with(b"?? ") {
            untracked += 1;
        } else {
            tracked += 1;
            // A rename or copy has a second NUL-delimited path in porcelain v1.
            if entry
                .get(..2)
                .is_some_and(|xy| xy.contains(&b'R') || xy.contains(&b'C'))
            {
                entries.next();
            }
        }
    }
    Ok((
        ignored,
        (tracked + untracked > 0).then_some(Edits {
            tracked,
            untracked,
            listing: result,
        }),
    ))
}
// Recognize only the plain SHA-1 v2 layout in gitformat-index(5).
// A miss delegates to Git, including split/sparse indexes and long names.
// This only saves ls-files in previews. Git still runs status on every
// candidate and reads the index itself before any mutation.
fn plain_v2(data: &[u8]) -> Option<()> {
    let header = data.strip_prefix(b"DIRC\0\0\0\x02")?;
    let count = u32::from_be_bytes(header.get(..4)?.try_into().ok()?);
    let mut rest = header.get(4..header.len().checked_sub(20)?)?;
    for _ in 0..count {
        // 40 stat bytes, 20 object ID bytes, 2 flag bytes, name and NUL padding.
        let mode = u32::from_be_bytes(rest.get(24..28)?.try_into().ok()?);
        let flags = u16::from_be_bytes(rest.get(60..62)?.try_into().ok()?);
        if !matches!(mode, 0o100644 | 0o100755 | 0o120000) || !(1..0xfff).contains(&flags) {
            return None;
        }
        let end = 62 + usize::from(flags);
        let padded = (end + 1).next_multiple_of(8);
        if rest.get(62..end)?.contains(&0) || rest.get(end..padded)?.iter().any(|&b| b != 0) {
            return None;
        }
        rest = rest.get(padded..)?;
    }
    // Accept no extensions except a single cache-tree.
    if !rest.is_empty() {
        let tree = rest.strip_prefix(b"TREE")?;
        let len = u32::from_be_bytes(tree.get(..4)?.try_into().ok()?);
        if tree.len() - 4 != len as usize {
            return None;
        }
    }
    Some(())
}

pub(crate) fn plain_index(file: &Path) -> Result<bool> {
    use std::io::Read;
    const MAX_BYTES: u64 = 256 * 1024;
    let handle = fs::File::open(file)?;
    let len = handle.metadata()?.len();
    if len > MAX_BYTES {
        return Ok(false);
    }
    let mut data = Vec::with_capacity(len as usize);
    handle.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    Ok(data.len() as u64 == len && plain_v2(&data).is_some())
}

pub fn index_check(repo: &Path, admin: &Path, missing: bool) -> Result<()> {
    inspect_index(repo, admin, missing, false)
}

fn inspect_index(repo: &Path, admin: &Path, missing: bool, preview: bool) -> Result<()> {
    for file in [
        "MERGE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "REVERT_HEAD",
        "CHERRY_PICK_HEAD",
        "BISECT_LOG",
        "sequencer",
        "index.lock",
        "HEAD.lock",
        "AUTO_MERGE",
        "refs/bisect",
        "refs/rewritten",
    ] {
        ensure!(!admin.join(file).try_exists()?, "operation in progress");
    }
    ensure!(
        admin.join("index").symlink_metadata()?.is_file(),
        "missing index"
    );
    // Live checkouts already get both index and working tree checks from status.
    if missing {
        let diff = output(admin_command(repo, admin).args([
            "diff-index",
            "--cached",
            "--name-only",
            "-z",
            "HEAD",
            "--",
        ]))?;
        ensure!(
            diff.is_empty(),
            "staged changes ({} paths)",
            diff.iter().filter(|b| **b == 0).count()
        );
    }
    if preview && !missing && plain_index(&admin.join("index"))? {
        return Ok(());
    }
    let entries = output(admin_command(repo, admin).args(["ls-files", "-v", "--stage", "-z"]))?;
    for f in entries.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        ensure!(
            f.starts_with(b"H ") && !f.starts_with(b"H 160000"),
            "hidden index flags, conflict or submodule"
        );
    }
    Ok(())
}

// Resolve backlinks without requiring the missing checkout itself to exist.
fn admin_index(dirs: &[PathBuf]) -> Result<HashMap<PathBuf, Option<PathBuf>>> {
    let mut index = HashMap::new();
    for dir in dirs {
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "unexpected registration directory"
        );
        let raw = fs::read_to_string(dir.join("gitdir"))?;
        let link = dir.join(raw.trim_end_matches(['\r', '\n']));
        ensure!(
            link.file_name().is_some_and(|s| s == ".git"),
            "unexpected gitdir backlink"
        );
        let Some(p) = link.parent() else { continue };
        let Some((parent, name)) = p.parent().zip(p.file_name()) else {
            continue;
        };
        let parent = match parent.canonicalize() {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        index
            .entry(parent.join(name))
            .and_modify(|v| *v = None)
            .or_insert_with(|| Some(dir.clone()));
    }
    Ok(index)
}

fn nested_paths(trees: &[Tree]) -> HashSet<PathBuf> {
    let mut nested = HashSet::new();
    let mut paths = HashSet::new();
    for t in trees {
        if !paths.insert(t.path.as_path()) {
            nested.insert(t.path.clone());
        }
    }
    for t in trees {
        for p in t.path.ancestors().skip(1) {
            if paths.contains(p) {
                nested.insert(p.to_owned());
            }
        }
    }
    nested
}

pub fn no_nested(p: &Path) -> Result<()> {
    let dev = p.metadata()?.dev();
    for e in WalkDir::new(p).min_depth(1) {
        let e = e?;
        ensure!(
            e.file_name() != ".git" || e.depth() == 1,
            "nested repository"
        );
        if e.file_type().is_dir() {
            ensure!(e.metadata()?.dev() == dev, "nested mount");
            ensure!(
                !(e.path().join("HEAD").exists() && e.path().join("objects").is_dir()),
                "nested bare repository"
            );
        }
    }
    Ok(())
}

struct ContextData<'a> {
    roots: &'a [PathBuf],
    active: Option<&'a [PathBuf]>,
    github: Option<Checks>,
    options: &'a Options,
    default: String,
    stashes: Vec<String>,
    merged: HashSet<(String, String)>,
    unsafe_repo: bool,
    file_logs: bool,
    nested: HashSet<PathBuf>,
    stale: HashMap<PathBuf, Option<PathBuf>>,
    ancestors: HashMap<String, OnceLock<Option<bool>>>,
}
impl ContextData<'_> {
    fn guard(&self, item: &Item) -> Result<()> {
        ensure!(
            !self.unsafe_repo,
            "operation in progress, shallow history or grafts"
        );
        ensure!(
            oid_ok(&item.oid) && oid_ok(&item.base_oid),
            "unknown tip or base (use --base)"
        );
        if self.options.github {
            let gh = self.github.as_ref().context("GitHub check failed")?;
            ensure!(
                !gh.open(&item.name, &item.oid)
                    && !gh.open(item.branch.as_deref().unwrap_or(""), &item.oid),
                "open issue or pull request"
            );
        }
        if let Some(branch) = &item.branch {
            ensure!(format!("refs/heads/{branch}") != item.base, "base branch");
            ensure!(
                ![
                    "main",
                    "master",
                    "develop",
                    "trunk",
                    &self.default,
                    &item.base
                ]
                .contains(&branch.as_str()),
                "protected branch"
            );
            ensure!(
                !self
                    .stashes
                    .iter()
                    .any(|s| s.contains(&format!("on {branch}:"))),
                "associated stash"
            );
        }
        Ok(())
    }
    fn exclusive_history(&self, item: &Item, admin: &Path, reference: &str) -> Result<bool> {
        let kept = [item.base_oid.as_str(), item.oid.as_str()];
        if self.file_logs && self.options.only.is_none() && trivial_log(admin, reference, &kept)? {
            return Ok(false);
        }
        unique_log(&item.repo, admin, reference, &kept)
    }
    fn integrated(&self, item: &mut Item) -> Result<bool> {
        if item.oid == item.base_oid {
            return Ok(true);
        }
        if let Some(b) = &item.branch {
            if self.merged.contains(&(b.clone(), item.oid.clone())) {
                return Ok(true);
            }
            item.pr_only = self.github.as_ref().is_some_and(|g| g.merged(b, &item.oid));
            Ok(item.pr_only)
        } else {
            self.ancestors[&item.oid]
                .get_or_init(|| ancestor(&item.repo, &item.oid, &item.base_oid).ok())
                .context("ancestry unavailable")
        }
    }
    fn tree(&self, item: &mut Item, t: &Tree, main: bool) -> Result<()> {
        let p = &t.path;
        ensure!(!main && !t.bare, "primary checkout");
        ensure!(!t.locked, "locked worktree");
        ensure!(!self.nested.contains(p), "contains another worktree");
        ensure!(
            !p.components().any(|s| s.as_os_str() == ".woodbin"),
            "already moved"
        );
        ensure!(
            self.roots.iter().any(|root| p.starts_with(root)),
            "outside scan roots"
        );
        if t.prunable {
            ensure!(
                matches!(p.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
                "path exists or is inaccessible"
            );
            ensure!(
                p.parent()
                    .is_some_and(|parent| parent.canonicalize().is_ok_and(|x| x == parent)),
                "missing or unsafe parent"
            );
        } else {
            item.identity = Some(identity(p)?);
            if self.options.sizes {
                match sizes(p) {
                    Ok(n) => item.size_bytes = Some(n),
                    Err(e) => {
                        self.options
                            .problem(format!("{}: size check failed: {e}", p.display()))?;
                        bail!("size unavailable")
                    }
                }
            }
        }
        if self.options.quick {
            item.action = Action::Inventory;
            item.reason = "unchecked".into();
            return Ok(());
        }
        let admin = if t.prunable {
            let d = self
                .stale
                .get(p)
                .and_then(Clone::clone)
                .context("missing or ambiguous worktree metadata")?;
            item.identity = Some(identity(&d)?);
            d
        } else {
            ensure!(
                !self
                    .active
                    .context("active directories unknown (check lsof)")?
                    .iter()
                    .any(|a| a.starts_with(p)),
                "active working directory"
            );
            ensure!(
                p.join(".git").symlink_metadata()?.is_file(),
                "unexpected Git metadata"
            );
            git_dir(p)?
        };
        ensure!(
            admin.parent() == Some(item.common.join("worktrees").as_path())
                && admin.canonicalize()? == admin,
            "invalid worktree registration"
        );
        if !t.prunable {
            let backlink = fs::read_to_string(admin.join("gitdir"))?;
            ensure!(
                admin
                    .join(backlink.trim_end_matches(['\n', '\r']))
                    .canonicalize()?
                    == p.join(".git"),
                "mismatched gitdir"
            );
        }
        item.admin = Some(admin.clone());
        inspect_index(
            &item.repo,
            &admin,
            t.prunable,
            self.options.only.is_none() && item.oid.len() == 40,
        )?;
        if !t.prunable {
            (item.ignored, item.edits) = status(p)?;
        }
        self.guard(item)?;
        ensure!(self.integrated(item)?, "tip outside base");
        ensure!(
            !self.exclusive_history(item, &admin, "HEAD")?,
            "unique reflog history"
        );
        if t.prunable {
            ensure!(
                ancestor(&item.repo, &item.oid, &item.base_oid)?,
                "missing worktree with unmerged tip"
            );
            item.action = Action::Archive;
            item.reason = "missing directory, clean index".into();
        } else {
            item.action = Action::Move;
            item.reason = if let Some(edits) = &item.edits {
                let changes = match (edits.tracked, edits.untracked) {
                    (0, n) => crate::counted(n, "untracked entry", "untracked entries"),
                    (n, 0) => crate::counted(n, "tracked change", "tracked changes"),
                    (n, m) => format!("{n} tracked, {m} untracked"),
                };
                let extra = if item.ignored { " + ignored files" } else { "" };
                format!("{changes}{extra} · purge blocked")
            } else if item.ignored {
                "ignored files will move, purge blocked".into()
            } else {
                "clean and integrated".into()
            };
        }
        Ok(())
    }
    fn branch(&self, item: &mut Item, busy: bool) -> Result<()> {
        ensure!(
            self.roots.iter().any(|root| item.repo.starts_with(root)),
            "primary checkout outside scan roots"
        );
        ensure!(!busy, "checked out");
        if self.options.quick {
            item.action = Action::Inventory;
            item.reason = "unchecked".into();
            return Ok(());
        }
        self.guard(item)?;
        let reference = format!("refs/heads/{}", item.name);
        ensure!(
            !self.exclusive_history(item, &item.common, &reference)?,
            "unique reflog history"
        );
        if self.integrated(item)? {
            item.action = Action::Delete;
            item.reason = "integrated, backup required".into();
        } else {
            item.action = Action::Unmerged;
            item.reason = "unmerged, individual confirmation required".into();
        }
        Ok(())
    }
}

fn git_trees(dir: &Path) -> Result<Vec<Tree>> {
    parse(&bytes(dir, &["worktree", "list", "--porcelain", "-z"])?)
}

// Inventory only. Recognize ordinary file-backed registrations with absolute
// two-way links. A single unfamiliar entry sends the whole list back to Git.
fn quick_trees(dir: &Path, refs: &HashMap<String, String>) -> Option<Vec<Tree>> {
    fn line(file: PathBuf) -> Option<String> {
        let meta = file.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > 8192 {
            return None;
        }
        let mut text = fs::read_to_string(file).ok()?;
        if text.pop()? != '\n' || text.chars().any(char::is_control) {
            return None;
        }
        Some(text)
    }

    let registrations = dir.join("worktrees");
    if dir.file_name()? != ".git" || !registrations.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let repo = dir.parent()?;
    let layout = git(
        repo,
        &[
            "rev-parse",
            "--show-ref-format",
            "--show-toplevel",
            "--show-object-format",
            "--is-bare-repository",
        ],
    )
    .ok()?;
    let width = match layout.split('\n').collect::<Vec<_>>().as_slice() {
        ["files", top, fmt, "false"] if Path::new(top) == repo => match *fmt {
            "sha1" => 40,
            "sha256" => 64,
            _ => return None,
        },
        _ => return None,
    };
    let tree = |admin: &Path, path: PathBuf| {
        let head = line(admin.join("HEAD"))?;
        let branch = head.strip_prefix("ref: refs/heads/").map(str::to_owned);
        let oid = match &branch {
            Some(b) => refs.get(b)?.clone(),
            None => head,
        };
        if oid.len() != width || !oid_ok(&oid) {
            return None;
        }
        Some(Tree {
            path,
            oid,
            branch,
            bare: false,
            prunable: false,
            locked: false,
        })
    };
    let main = tree(dir, repo.to_owned())?;
    let admins = fs::read_dir(registrations)
        .ok()?
        .collect::<std::io::Result<Vec<_>>>()
        .ok()?;
    let mut linked: Vec<Tree> = admins
        .par_iter()
        .map(|entry| {
            let admin = entry.path();
            if !entry.file_type().ok()?.is_dir()
                || admin.join("locked").try_exists().ok()?
                || line(admin.join("commondir"))? != "../.."
            {
                return None;
            }
            let link = PathBuf::from(line(admin.join("gitdir"))?);
            let p = link.parent()?;
            if !link.is_absolute()
                || link.file_name()? != ".git"
                || p.canonicalize().ok()? != p
                || line(link.clone())? != format!("gitdir: {}", path(&admin).ok()?)
            {
                return None;
            }
            tree(&admin, p.to_owned())
        })
        .collect::<Option<_>>()?;
    linked.sort_unstable_by(|a, b| a.path.as_os_str().cmp(b.path.as_os_str()));
    linked.insert(0, main);
    Some(linked)
}

pub fn scan_repo(
    common_dir: &Path,
    roots: &[PathBuf],
    opts: &Options,
    active: Option<&[PathBuf]>,
) -> Result<Vec<Item>> {
    // For small repos the parallel pair of Git commands is cheaper than
    // preparing a metadata walk, especially if a stale entry forces fallback.
    let large_inventory = opts.quick
        && fs::read_dir(common_dir.join("worktrees"))
            .is_ok_and(|mut entries| entries.nth(31).is_some());
    let (native, refs_out) = rayon::join(
        || (!large_inventory).then(|| git_trees(common_dir)),
        || {
            git(
                common_dir,
                &[
                    "for-each-ref",
                    "--format=%(objectname) %(refname) %(symref)",
                    "refs/heads",
                    "refs/remotes/origin/HEAD",
                ],
            )
        },
    );
    let mut refs = HashMap::new();
    let mut remote = None;
    for s in refs_out?.lines() {
        let mut f = s.splitn(3, ' ');
        let oid = f.next().context("invalid ref")?;
        let name = f.next().context("invalid ref")?;
        let sym = f.next().context("invalid ref")?;
        if name == "refs/remotes/origin/HEAD" && sym.starts_with("refs/remotes/origin/") {
            remote = Some((sym.to_owned(), oid.to_owned()));
        }
        if let Some(b) = name.strip_prefix("refs/heads/")
            && sym.is_empty()
        {
            refs.insert(b.to_owned(), oid.to_owned());
        }
    }
    let trees = match native {
        Some(result) => result?,
        None => match quick_trees(common_dir, &refs) {
            Some(rows) => rows,
            None => git_trees(common_dir)?,
        },
    };
    let repo = &trees[0].path;
    ensure!(
        !trees[0].bare
            && (if opts.quick {
                git_dir(repo)?
            } else {
                common(repo)?
            }) == common_dir,
        "unsupported or mismatched primary checkout"
    );
    if opts.progress && opts.only.is_none() {
        for t in trees.iter().take(6) {
            eprintln!("  Checking  {}", t.path.display());
        }
        if trees.len() > 6 {
            eprintln!("  … {} more", trees.len() - 6);
        }
    }
    let default = remote
        .as_ref()
        .and_then(|(s, _)| s.strip_prefix("refs/remotes/origin/"))
        .unwrap_or("")
        .to_owned();
    let (base, base_oid) = if let Some(base) = &opts.base {
        (base.clone(), resolve(repo, base).unwrap_or_default())
    } else if let Some(remote) = remote {
        remote
    } else {
        ["main", "master"]
            .iter()
            .find_map(|b| {
                refs.get(*b)
                    .map(|oid| (format!("refs/heads/{b}"), oid.clone()))
            })
            .unwrap_or_default()
    };
    if !oid_ok(&base_oid) && (!base.is_empty() || opts.base.is_some()) {
        opts.problem(format!(
            "{}: invalid or missing base {base}",
            repo.display()
        ))?;
    }
    let base_name = base
        .strip_prefix("refs/remotes/origin/")
        .or_else(|| base.strip_prefix("refs/heads/"))
        .or_else(|| base.strip_prefix("origin/"))
        .unwrap_or(&base);
    let mut merged = HashSet::new();
    if !opts.quick && !base_oid.is_empty() {
        for s in git(
            repo,
            &[
                "for-each-ref",
                &format!("--merged={base_oid}"),
                "--format=%(objectname) %(refname:strip=2)",
                "refs/heads",
            ],
        )?
        .lines()
        {
            if let Some((oid, b)) = s.split_once(' ') {
                merged.insert((b.into(), oid.into()));
            }
        }
    }
    let mut blocked = false;
    let mut stale = HashMap::new();
    if !opts.quick {
        let mut admins = vec![common_dir.to_owned()];
        if common_dir.join("worktrees").try_exists()? {
            for dir in fs::read_dir(common_dir.join("worktrees"))? {
                admins.push(dir?.path());
            }
        }
        if trees.iter().any(|t| t.prunable)
            && opts.only.as_ref().is_none_or(|(k, _)| *k == Kind::Stale)
        {
            stale = admin_index(&admins[1..])?;
        }
        for d in admins {
            for marker in [
                "rebase-merge",
                "rebase-apply",
                "BISECT_START",
                "sequencer",
                "HEAD.lock",
                "index.lock",
            ] {
                blocked |= d.join(marker).try_exists()?;
            }
        }
    }
    let ctx = ContextData {
        roots,
        nested: nested_paths(&trees),
        ancestors: trees
            .iter()
            .filter(|t| t.branch.is_none())
            .map(|t| (t.oid.clone(), OnceLock::new()))
            .collect(),
        stale,
        file_logs: !opts.quick
            && opts.only.is_none()
            && git(repo, &["rev-parse", "--show-ref-format"])? == "files",
        options: opts,
        active,
        default,
        unsafe_repo: blocked
            || !opts.quick
                && (common_dir.join("info/grafts").try_exists()?
                    || git(repo, &["rev-parse", "--is-shallow-repository"])? != "false"),
        github: if opts.github {
            let branch = opts
                .only
                .as_ref()
                .and_then(|(kind, name)| match kind {
                    Kind::Branch => Some(name.as_str()),
                    _ => trees
                        .iter()
                        .find(|t| t.path == Path::new(name))
                        .and_then(|t| t.branch.as_deref()),
                })
                .filter(|b| !merged.iter().any(|(branch, _)| branch == b));
            match Checks::load(repo, base_name, opts.only.is_some(), branch) {
                Ok(checks) => Some(checks),
                Err(e) => {
                    opts.problem(format!("{}: GitHub check failed: {e}", repo.display()))?;
                    None
                }
            }
        } else {
            None
        },
        merged,
        stashes: if opts.quick {
            vec![]
        } else {
            git(repo, &["stash", "list", "--format=%gs"])?
                .lines()
                .map(String::from)
                .collect()
        },
    };
    let make = |kind, name, branch, oid| Item {
        repo: repo.clone(),
        common: common_dir.to_owned(),
        kind,
        name,
        branch,
        oid,
        base: base.clone(),
        base_oid: base_oid.clone(),
        action: Action::Keep,
        reason: String::new(),
        ignored: false,
        pr_only: false,
        edits: None,
        size_bytes: None,
        admin: None,
        identity: None,
    };
    let mut items: Vec<_> = trees
        .par_iter()
        .enumerate()
        .filter(|(_, t)| {
            opts.only
                .as_ref()
                .is_none_or(|(k, n)| *k != Kind::Branch && t.path == Path::new(n))
        })
        .map(|(i, t)| {
            let mut item = make(
                if t.prunable {
                    Kind::Stale
                } else {
                    Kind::Worktree
                },
                t.path.display().to_string(),
                t.branch.clone(),
                t.oid.clone(),
            );
            if let Err(e) = ctx.tree(&mut item, t, i == 0) {
                if incomplete(&e) {
                    let _ = opts.problem(format!("{}: {e:#}", item.name));
                }
                item.reason = e.to_string();
            }
            item
        })
        .collect();
    let busy: HashSet<_> = trees.iter().filter_map(|t| t.branch.as_deref()).collect();
    let mut branches: Vec<_> = refs
        .into_par_iter()
        .filter(|(b, _)| {
            opts.only
                .as_ref()
                .is_none_or(|(k, n)| *k == Kind::Branch && b == n)
        })
        .map(|(b, oid)| {
            let mut item = make(Kind::Branch, b.clone(), Some(b.clone()), oid);
            if let Err(e) = ctx.branch(&mut item, busy.contains(b.as_str()) || b == base_name) {
                if incomplete(&e) {
                    let _ = opts.problem(format!("{}: {e:#}", item.name));
                }
                item.reason = e.to_string();
            }
            item
        })
        .collect();
    branches.sort_by(|a, b| a.name.cmp(&b.name));
    items.extend(branches);
    Ok(items)
}

#[cfg(test)]
mod properties {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn inventory_matches_git_and_defers_unusual_registrations() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let repo = root.join("main");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]).unwrap();
        git(
            &repo,
            &[
                "-c",
                "user.name=QA",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                "base",
            ],
        )
        .unwrap();
        let dir = repo.join(".git");
        let oid = resolve(&repo, "main").unwrap();
        let refs = HashMap::from([("main".into(), oid.clone()), ("topic".into(), oid)]);
        let topic = root.join("ñ branch");
        let detached = root.join("a space");
        git(
            &repo,
            &["worktree", "add", "-b", "topic", path(&topic).unwrap()],
        )
        .unwrap();
        git(
            &repo,
            &["worktree", "add", "--detach", path(&detached).unwrap()],
        )
        .unwrap();
        for n in 0..30 {
            let extra = root.join(format!("linked-{n}"));
            git(
                &repo,
                &["worktree", "add", "--detach", path(&extra).unwrap()],
            )
            .unwrap();
        }
        let expected = git_trees(&dir).unwrap();
        assert_eq!(quick_trees(&dir, &refs).unwrap(), expected);
        let opts = Options {
            quick: true,
            ..Default::default()
        };
        let check = || {
            let native = git_trees(&dir).unwrap();
            let rows = scan_repo(&dir, std::slice::from_ref(&root), &opts, None).unwrap();
            let found: Vec<_> = rows.iter().filter(|r| r.kind != Kind::Branch).collect();
            assert_eq!(found.len(), native.len());
            assert!(rows.iter().all(|r| !r.selectable()));
            for (r, t) in found.iter().zip(&native) {
                assert_eq!(Path::new(&r.name), t.path);
                assert_eq!(r.oid, t.oid);
                assert_eq!(r.branch, t.branch);
                assert_eq!(r.kind == Kind::Stale, t.prunable);
            }
        };
        check();
        git(&repo, &["worktree", "lock", path(&topic).unwrap()]).unwrap();
        assert!(quick_trees(&dir, &refs).is_none());
        check();
        git(&repo, &["worktree", "unlock", path(&topic).unwrap()]).unwrap();
        fs::rename(&detached, root.join("moved")).unwrap();
        assert!(quick_trees(&dir, &refs).is_none());
        check();
    }

    proptest! {
        #[test]
        fn malformed_input_never_panics(raw in prop::collection::vec(any::<u8>(),0..4096)){
            let _ = plain_v2(&[b"DIRC\0\0\0\x02\0\0\0\x01".as_slice(), &raw].concat());
            if let Ok(trees)=parse(&raw){
                prop_assert!(!trees.is_empty());
                prop_assert!(trees.iter().all(|t|t.path.is_absolute()));
            }
        }
        #[test]
        fn indexed_nesting_matches_pairwise_check(parts in prop::collection::vec(prop::collection::vec(0u8..12,1..6),1..90)){
            let paths:Vec<_>=parts.into_iter().map(|p| p.into_iter().fold(PathBuf::from("/test"),|p,n|p.join(n.to_string()))).collect();
            let records=paths.iter().map(|p|format!("worktree {}\0HEAD {}\0detached\0\0",p.display(),"a".repeat(40))).collect::<String>();
            let trees=parse(records.as_bytes()).unwrap();
            let blocked=nested_paths(&trees);
            for (i,p) in paths.iter().enumerate(){
                prop_assert_eq!(blocked.contains(p),paths.iter().enumerate().any(|(j,q)|i!=j&&q.starts_with(p)));
            }
        }
        #[test]
        fn unicode_and_spaces_are_preserved(name in "[a-z0-9ñ中é _-]{1,48}"){
            let raw=format!("worktree /project/{name}\0HEAD {}\0detached\0locked hold\0\0","e".repeat(64));
            let rows=parse(raw.as_bytes()).unwrap();
            prop_assert_eq!(rows[0].path.as_path(),Path::new("/project").join(name));
            prop_assert!(rows[0].locked);
        }
    }
}
