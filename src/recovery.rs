use crate::{Options, git::*, scan::*};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
pub enum State {
    Planned,
    Pending,
    UndoPending,
    PurgePending,
    Done,
    Undone,
    Purged,
}
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Entry {
    pub item: Item,
    pub storage: PathBuf,
    pub state: State,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Run {
    pub id: String,
    pub entries: Vec<Entry>,
}

#[cfg(test)]
pub fn home() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("WOODBIN_TEST_HOME") {
        return Ok(PathBuf::from(p).join("woodbin"));
    }
    crate::tests::STATE.with(|p| Ok(p.path().join("woodbin")))
}
#[cfg(not(test))]
pub fn home() -> Result<PathBuf> {
    let root = if let Some(state) = std::env::var_os("XDG_STATE_HOME") {
        PathBuf::from(state)
    } else {
        PathBuf::from(std::env::var_os("HOME").context("HOME is unset")?).join(".local/state")
    };
    ensure!(root.is_absolute(), "state directory must be absolute");
    Ok(root.join("woodbin"))
}

fn private(dir: &Path) -> Result<()> {
    if !dir.try_exists()? {
        DirBuilder::new().mode(0o700).recursive(true).create(dir)?;
    }
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 == 0,
        "insecure directory {}",
        dir.display()
    );
    Ok(())
}
// Serialize writers across terminals. The OS releases the lock after a crash.
struct Writer(File);
impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
fn writer_lock() -> Result<Writer> {
    let root = home()?;
    private(&root)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("writer.lock"))?;
    lock.try_lock()
        .context("another Woodbin cleanup is running")?;
    Ok(Writer(lock))
}
fn valid(id: &str) -> Result<()> {
    ensure!(
        id.starts_with("run-") && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "invalid run ID"
    );
    Ok(())
}
// Fault injection is compiled only in the unit-test binary. The parent owns
// the fixture, so an abrupt exit leaves the journal available to a fresh reader.
#[cfg(test)]
fn checkpoint(label: &str) {
    if std::env::var("WOODBIN_TEST_STOP").as_deref() == Ok(label) {
        std::process::exit(75);
    }
}
#[cfg(not(test))]
fn checkpoint(_: &str) {}

fn persist(dir: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&serde_json::to_vec(value)?)?;
    file.as_file().sync_all()?;
    file.persist(dir.join(name))?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

impl Run {
    fn new() -> Result<Self> {
        let root = home()?;
        private(&root)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .prefix(&format!("run-{now}-"))
            .tempdir_in(root)?
            .keep();
        let id = dir.file_name().unwrap().to_str().unwrap().into();
        Ok(Self {
            id,
            entries: vec![],
        })
    }
    fn dir(&self) -> Result<PathBuf> {
        valid(&self.id)?;
        Ok(home()?.join(&self.id))
    }
    // The immutable manifest is written once. Replace only one small state
    // record per transition. Existing v0.1 journals need no conversion.
    fn save(&self) -> Result<()> {
        let dir = self.dir()?;
        checkpoint("before-plan");
        persist(&dir, "run.json", self)?;
        File::open(home()?)?.sync_all()?;
        checkpoint("after-plan");
        Ok(())
    }
    pub(crate) fn transition(&mut self, index: usize, state: State) -> Result<()> {
        checkpoint(&format!("before-{state:?}"));
        persist(&self.dir()?, &format!("state-{index}.json"), &state)?;
        self.entries[index].state = state;
        checkpoint(&format!("after-{state:?}"));
        Ok(())
    }
    pub fn load(id: &str) -> Result<Self> {
        valid(id)?;
        let root = home()?;
        let dir = root.join(id);
        ensure!(dir.join("run.json").is_file(), "unknown run");
        private(&root)?;
        private(&dir)?;
        let mut run: Self = serde_json::from_slice(&fs::read(dir.join("run.json"))?)?;
        for (index, entry) in run.entries.iter_mut().enumerate() {
            let state = dir.join(format!("state-{index}.json"));
            if state.try_exists()? {
                ensure!(state.symlink_metadata()?.is_file(), "invalid journal entry");
                entry.state = serde_json::from_slice(&fs::read(&state)?)
                    .with_context(|| format!("invalid journal state {index}"))?;
            }
        }
        ensure!(run.id == id, "mismatched run");
        Ok(run)
    }
    pub fn history() -> Result<Vec<Self>> {
        let root = home()?;
        if !root.try_exists()? {
            return Ok(vec![]);
        }
        let mut runs = vec![];
        for d in fs::read_dir(root)? {
            let d = d?;
            if d.path().join("run.json").is_file() {
                runs.push(Self::load(d.file_name().to_str().context("bad run ID")?)?);
            }
        }
        runs.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(runs)
    }
}

fn stored_path(run: &Run, item: &Item, i: usize) -> Result<PathBuf> {
    let key = format!("{}-{i}", run.id);
    Ok(match item.kind {
        Kind::Branch => {
            let first = run
                .entries
                .iter()
                .position(|e| e.item.kind == Kind::Branch && e.item.common == item.common)
                .unwrap_or(i);
            run.dir()?.join(format!("{first}.bundle"))
        }
        Kind::Worktree => Path::new(&item.name)
            .parent()
            .context("no parent")?
            .join(".woodbin")
            .join(key),
        Kind::Stale => item.common.join("woodbin").join(key),
    })
}

fn absent(p: &Path) -> Result<()> {
    ensure!(
        matches!(p.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
        "destination exists or inaccessible: {}",
        p.display()
    );
    Ok(())
}
fn check_repo(item: &Item) -> Result<()> {
    ensure!(common(&item.repo)? == item.common, "repository changed");
    Ok(())
}
// Share objects across the selected branches in each repository. A separate
// self-contained bundle per branch would duplicate the entire base history.
fn backup(repo: &Path, branches: &[&Item], file: &Path) -> Result<()> {
    let refs: Vec<_> = branches
        .iter()
        .map(|b| format!("refs/heads/{}", b.name))
        .collect();
    let fmt = git(repo, &["rev-parse", "--show-object-format"])?;
    let temp = tempfile::tempdir_in(file.parent().unwrap())?;
    output(
        command(repo)
            .args(["bundle", "create"])
            .arg(file)
            .args(&refs),
    )?;
    File::open(file)?.sync_all()?;
    let tmp = temp.path();
    git(
        tmp,
        &[
            "init",
            "--bare",
            "--quiet",
            &format!("--object-format={fmt}"),
        ],
    )?;
    git(tmp, &["bundle", "verify", path(file)?])?;
    git(
        tmp,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            path(file)?,
            "refs/heads/*:refs/heads/*",
        ],
    )?;
    for (branch, r) in branches.iter().zip(refs) {
        ensure!(resolve(tmp, &r)? == branch.oid, "backup tip mismatch");
    }
    git(tmp, &["fsck", "--full", "--no-dangling"])?;
    Ok(())
}

fn recheck(item: &Item, roots: &[PathBuf], opts: &Options) -> Result<()> {
    ensure!(item.selectable() && !opts.quick, "unchecked selection");
    check_repo(item)?;
    let active = if item.kind == Kind::Worktree {
        active_paths().ok()
    } else {
        None
    };
    let target = Options {
        only: Some((item.kind, item.name.clone())),
        sizes: false,
        ..opts.clone()
    };
    let rows = scan_repo(&item.common, roots, &target, active.as_deref())?;
    let fresh = rows
        .iter()
        .find(|r| r.kind == item.kind && r.name == item.name)
        .context("selection disappeared")?;
    ensure!(
        item.same(fresh),
        "selection changed: {}. Scan again.",
        fresh.reason
    );
    Ok(())
}

fn move_tree(repo: &Path, src: &Path, dest: &Path) -> Result<()> {
    absent(dest)?;
    ensure!(
        src.metadata()?.dev() == dest.parent().context("no parent")?.metadata()?.dev(),
        "cross-device move"
    );
    git(repo, &["worktree", "move", "--", path(src)?, path(dest)?])?;
    Ok(())
}

// A missing checkout can still have a live index. Preserve its complete admin
// directory atomically, without invoking a repo-wide prune.
fn move_admin(src: &Path, dst: &Path) -> Result<()> {
    use std::ffi::CString;
    let a = CString::new(path(src)?)?;
    let b = CString::new(path(dst)?)?;
    #[cfg(target_os = "macos")]
    let rc = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

// Recheck the narrow set of facts that could have changed while syncing
// the journal. Git also compares the expected object ID on ref deletion.
pub(crate) fn final_guard(item: &Item) -> Result<()> {
    let repo = &item.repo;
    ensure!(
        resolve(repo, &item.base)? == item.base_oid,
        "base changed during cleanup"
    );
    if item.kind == Kind::Branch {
        let reference = format!("refs/heads/{}", item.name);
        let current = git(
            repo,
            &[
                "for-each-ref",
                "--format=%(objectname)%00%(worktreepath)%00%(symref)",
                &reference,
            ],
        )?;
        ensure!(
            current == format!("{}\0\0", item.oid),
            "branch checked out or changed"
        );
        return Ok(());
    }
    let admin = item.admin.as_deref().context("missing registration")?;
    ensure!(
        !admin.join("locked").try_exists()?,
        "worktree locked during cleanup"
    );
    let tree = Path::new(&item.name);
    let stale = item.kind == Kind::Stale;
    ensure!(
        Some(identity(if stale { admin } else { tree })?) == item.identity,
        "worktree replaced"
    );
    index_check(repo, admin, stale)?;
    if stale {
        absent(tree)?;
    } else {
        ensure!(
            PathBuf::from(git(tree, &["rev-parse", "--absolute-git-dir"])?) == admin,
            "registration changed"
        );
        let (ignored, edits) = status(tree)?;
        ensure!(
            ignored == item.ignored && edits == item.edits,
            "checkout changes differ from review"
        );
    }
    let head = String::from_utf8(output(admin_command(repo, admin).args([
        "rev-parse",
        "--verify",
        "HEAD",
    ]))?)?;
    ensure!(head.trim_end() == item.oid, "worktree tip changed");
    Ok(())
}

fn bundle_stamp(file: &Path) -> Result<(u64, u64, u64, i64, i64)> {
    let m = file.symlink_metadata()?;
    ensure!(m.is_file(), "bundle is not a regular file");
    Ok((m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec()))
}

// Keep the same journal and final Git checks as a move followed by wb purge.
pub fn delete_trees(items: &[Item], roots: &[PathBuf], opts: &Options) -> Result<()> {
    ensure!(
        items.iter().all(Item::deletable_tree),
        "select only clean, merged worktrees"
    );
    let mut run = apply(items, roots, opts)?;
    recover(&mut run, true).with_context(|| {
        format!(
            "Deletion incomplete. Check wb history and use wb undo {} for remaining moves.",
            run.id
        )
    })
}

pub fn apply(items: &[Item], roots: &[PathBuf], opts: &Options) -> Result<Run> {
    ensure!(!items.is_empty(), "nothing selected");
    ensure!(
        items.len() == 1 || !items.iter().any(|x| x.action == Action::Unmerged),
        "unmerged branches require individual review"
    );
    for item in items {
        ensure!(
            !items.iter().any(|b| b.kind == Kind::Branch
                && b.repo == item.repo
                && (format!("refs/heads/{}", b.name) == item.base || b.name == item.base)),
            "cannot remove the base branch"
        );
    }
    let _lock = writer_lock()?;
    let mut run = Run::new()?;
    eprintln!("Recovery ID: {}", run.id);
    let mut verified = std::collections::HashMap::new();
    let mut batches = std::collections::HashMap::<&Path, Vec<&Item>>::new();
    for (i, item) in items.iter().enumerate() {
        if item.kind == Kind::Branch {
            batches.entry(&item.common).or_default().push(item);
        }
        let storage = stored_path(&run, item, i)?;
        let mut recorded = item.clone();
        if let Some(edits) = &mut recorded.edits {
            edits.listing = Vec::new();
        }
        run.entries.push(Entry {
            item: recorded,
            storage,
            state: State::Planned,
        });
    }
    run.save()?;
    for (i, item) in items.iter().enumerate() {
        let file = run.entries[i].storage.clone();
        let repo = &item.repo;
        check_repo(item)?;
        let dir = file.parent().context("missing parent")?;
        private(dir)?;
        if item.kind != Kind::Branch {
            absent(&file)?;
        } else if let Some(branches) = batches.remove(item.common.as_path()) {
            absent(&file)?;
            checkpoint("before-backup");
            crate::ui::progress("Checking the branch backup…", false);
            backup(repo, &branches, &file)?;
            crate::ui::progress("Branch backup verified", true);
            File::open(dir)?.sync_all()?;
            verified.insert(file.clone(), bundle_stamp(&file)?);
            checkpoint("after-backup");
        }
        if item.kind == Kind::Branch {
            let r = format!("refs/heads/{}", item.name);
            ensure!(
                git(repo, &["bundle", "list-heads", path(&file)?, &r])?
                    == format!("{} {r}", item.oid),
                "backup changed"
            );
        }
        if item.kind == Kind::Worktree {
            no_nested(Path::new(&item.name))?;
        }
        recheck(item, roots, opts)?;
        run.transition(i, State::Pending)?;
        checkpoint("before-apply");
        final_guard(item)?;
        match item.kind {
            Kind::Worktree => move_tree(repo, Path::new(&item.name), &file)?,
            Kind::Stale => {
                absent(Path::new(&item.name))?;
                move_admin(item.admin.as_ref().context("missing registration")?, &file)?;
            }
            Kind::Branch => {
                let r = format!("refs/heads/{}", item.name);
                ensure!(
                    verified.get(&file) == Some(&bundle_stamp(&file)?),
                    "verified bundle replaced"
                );
                git(repo, &["update-ref", "--no-deref", "-d", &r, &item.oid])?;
            }
        }
        checkpoint("after-apply");
        run.transition(i, State::Done)?;
        let verb = match item.kind {
            Kind::Branch => "Deleted local branch",
            Kind::Worktree => "Moved",
            Kind::Stale => "Archived",
        };
        crate::ui::progress(&format!("{verb}  {}", item.name), true);
    }
    Ok(run)
}

fn validate(entry: &Entry) -> Result<()> {
    let item = &entry.item;
    check_repo(item)?;
    let p = &entry.storage;
    private(p.parent().context("missing storage")?)?;
    if item.kind != Kind::Branch {
        ensure!(
            Some(identity(p)?) == item.identity,
            "stored directory identity changed"
        );
    } else {
        ensure!(p.symlink_metadata()?.is_file(), "missing backup");
    }
    Ok(())
}
fn restore(entry: &Entry) -> Result<()> {
    let item = &entry.item;
    let p = &entry.storage;
    let repo = &item.repo;
    match item.kind {
        Kind::Worktree => {
            let dest = Path::new(&item.name);
            ensure!(
                dest.parent().context("no parent")?.canonicalize()? == dest.parent().unwrap(),
                "parent changed"
            );
            ensure!(common(p)? == item.common, "wrong repository");
            ensure!(
                !active_paths()?.iter().any(|cwd| cwd.starts_with(p)),
                "active checkout"
            );
            move_tree(repo, p, dest)?;
        }
        Kind::Stale => {
            absent(Path::new(&item.name))?;
            let admin = item.admin.as_ref().context("missing admin directory")?;
            ensure!(
                admin.parent() == Some(item.common.join("worktrees").as_path()),
                "bad registration path"
            );
            ensure!(
                resolve(repo, &item.oid)? == item.oid,
                "missing original tip"
            );
            if let Some(branch) = &item.branch {
                ensure!(
                    resolve(repo, &format!("refs/heads/{branch}"))? == item.oid,
                    "branch changed"
                );
                let checked = git(repo, &["worktree", "list", "--porcelain", "-z"])?;
                ensure!(
                    !checked
                        .split('\0')
                        .any(|s| s == format!("branch refs/heads/{branch}")),
                    "branch now checked out"
                );
            }
            move_admin(p, admin)?;
        }
        Kind::Branch => {
            let r = format!("refs/heads/{}", item.name);
            git(repo, &["bundle", "verify", path(p)?])?;
            let head = git(repo, &["bundle", "list-heads", path(p)?, &r])?;
            ensure!(head == format!("{} {r}", item.oid), "bundle mismatch");
            if resolve(repo, &item.oid).is_err() {
                git(repo, &["bundle", "unbundle", path(p)?])?;
            }
            git(
                repo,
                &[
                    "update-ref",
                    "--no-deref",
                    &r,
                    &item.oid,
                    &"0".repeat(item.oid.len()),
                ],
            )?;
        }
    }
    Ok(())
}

fn check_purge(entry: &Entry) -> Result<()> {
    ensure!(
        entry.item.edits.is_none(),
        "moved with edits. Restore with wb undo first"
    );
    let item = &entry.item;
    let p = &entry.storage;
    ensure!(
        item.kind == Kind::Worktree,
        "only moved worktrees can be deleted"
    );
    ensure!(
        common(p)? == item.common && resolve(p, "HEAD")? == item.oid,
        "checkout changed"
    );
    let current = git(p, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    ensure!(
        current == item.branch.as_deref().unwrap_or("HEAD"),
        "checked out branch changed"
    );
    let admin = PathBuf::from(git(p, &["rev-parse", "--absolute-git-dir"])?);
    ensure!(Some(&admin) == item.admin.as_ref(), "registration changed");
    ensure!(
        resolve(&item.repo, &item.base)? == item.base_oid
            && ancestor(&item.repo, &item.oid, &item.base_oid)?,
        "base changed or tip outside base"
    );
    ensure!(!admin.join("locked").try_exists()?, "locked checkout");
    no_nested(p)?;
    index_check(&item.repo, &admin, true)?;
    ensure!(
        !unique_log(&item.repo, &admin, "HEAD", &[&item.base_oid])?,
        "unique reflog history"
    );
    ensure!(
        !active_paths()?.iter().any(|cwd| cwd.starts_with(p)),
        "active checkout"
    );
    let (ignored, edits) = status(p)?;
    ensure!(edits.is_none(), "local changes remain");
    ensure!(!ignored, "ignored files remain");
    let extra = bytes(p, &["ls-files", "--others", "-z"])?;
    ensure!(extra.is_empty(), "extra files remain");
    Ok(())
}

// Only repair a state marker if both Git and the filesystem agree. If the
// operation is ambiguous, leave all data in place for manual review.
fn reconciled(e: &Entry) -> Result<Option<State>> {
    let item = &e.item;
    if !matches!(
        e.state,
        State::Pending | State::UndoPending | State::PurgePending
    ) {
        return Ok(None);
    }
    check_repo(item)?;
    if item.kind == Kind::Branch {
        let reference = format!("refs/heads/{}", item.name);
        if let Ok(oid) = resolve(&item.repo, &reference) {
            ensure!(oid == item.oid, "branch now has a different tip");
            return Ok(Some(State::Undone));
        }
        return Ok(None);
    }
    if e.storage.try_exists()? {
        return Ok(None);
    }
    absent(&e.storage)?;
    let original = if item.kind == Kind::Stale {
        item.admin.as_deref().context("missing admin path")?
    } else {
        Path::new(&item.name)
    };
    if original.try_exists()? {
        ensure!(
            Some(identity(original)?) == item.identity,
            "original path was replaced"
        );
        if item.kind == Kind::Worktree {
            ensure!(
                common(original)? == item.common
                    && Some(PathBuf::from(git(
                        original,
                        &["rev-parse", "--absolute-git-dir"]
                    )?)) == item.admin,
                "registration changed"
            );
        }
        return Ok(Some(State::Undone));
    }
    if e.state == State::PurgePending && item.kind == Kind::Worktree {
        absent(item.admin.as_deref().context("missing registration path")?)?;
        return Ok(Some(State::Purged));
    }
    anyhow::bail!("missing storage and original path, inspect journal")
}

fn recover_one(run: &mut Run, i: usize, permanent: bool) -> Result<()> {
    let e = &run.entries[i];
    ensure!(
        stored_path(run, &e.item, i)? == e.storage,
        "unexpected storage path"
    );
    if let Some(state) = reconciled(e)? {
        return run.transition(i, state);
    }
    validate(e)?;
    if permanent {
        check_purge(e)?;
        run.transition(i, State::PurgePending)?;
        checkpoint("before-purge");
        let e = &run.entries[i];
        validate(e)?;
        // Journal sync can block while another process changes the checkout.
        check_purge(e)?;
        git(
            &e.item.repo,
            &["worktree", "remove", "--", path(&e.storage)?],
        )?;
        checkpoint("after-purge");
        run.transition(i, State::Purged)
    } else {
        if e.item.kind == Kind::Branch {
            let r = format!("refs/heads/{}", e.item.name);
            ensure!(resolve(&e.item.repo, &r).is_err(), "branch already exists");
        }
        run.transition(i, State::UndoPending)?;
        checkpoint("before-undo");
        restore(&run.entries[i])?;
        checkpoint("after-undo");
        run.transition(i, State::Undone)
    }
}

pub fn recover(run: &mut Run, permanent: bool) -> Result<()> {
    let _lock = writer_lock()?;
    ensure!(
        Run::load(&run.id)? == *run,
        "run changed, review history again"
    );
    let mut errors = vec![];
    for i in (0..run.entries.len()).rev() {
        let e = &run.entries[i];
        if matches!(e.state, State::Planned | State::Purged | State::Undone)
            || permanent
                && (e.item.kind != Kind::Worktree
                    || !matches!(e.state, State::Done | State::PurgePending))
        {
            continue;
        }
        if let Err(err) = recover_one(run, i, permanent) {
            errors.push(format!("{}: {err:#}", run.entries[i].item.name));
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}
