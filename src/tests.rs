use super::*;
use crate::{git::*, recovery::*, scan::*};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};
thread_local! {pub static STATE:TempDir=tempdir().unwrap();}
struct Fixture {
    _tmp: TempDir,
    root: PathBuf,
    repo: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let repo = root.join("repo");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]).unwrap();
        git(&repo, &["config", "user.name", "Fixture"]).unwrap();
        git(&repo, &["config", "user.email", "fixture@example.invalid"]).unwrap();
        git(&repo, &["config", "commit.gpgsign", "false"]).unwrap();
        fs::write(repo.join(".gitignore"), "cache/\n").unwrap();
        fs::write(repo.join("file"), "base").unwrap();
        git(&repo, &["add", "."]).unwrap();
        git(&repo, &["commit", "-m", "base"]).unwrap();
        Self {
            _tmp: tmp,
            root,
            repo,
        }
    }
    fn tree(&self, name: &str) -> PathBuf {
        let p = self.root.join(name);
        git(
            &self.repo,
            &["worktree", "add", "--detach", path(&p).unwrap()],
        )
        .unwrap();
        p
    }
    fn items(&self) -> Vec<Item> {
        scan_repo(
            &self.repo.join(".git"),
            std::slice::from_ref(&self.root),
            &Options::default(),
            Some(&[]),
        )
        .unwrap()
    }
    fn get(&self, p: &Path) -> Item {
        self.items()
            .into_iter()
            .find(|i| Path::new(&i.name) == p)
            .unwrap()
    }
    fn apply(&self, item: &Item) -> Result<Run> {
        apply(
            std::slice::from_ref(item),
            std::slice::from_ref(&self.root),
            &Options::default(),
        )
    }
}
#[test]
fn preview_escapes_names_and_refuses_a_replaced_directory() {
    let f = Fixture::new();
    let p = f.tree("linked");
    let cache = p.join("cache");
    fs::create_dir(&cache).unwrap();
    for name in ["note.txt", "line\n\x1b[2J"] {
        fs::write(cache.join(name), "private").unwrap();
    }
    let row = f.get(&p);
    let names = ignored_preview(&row).unwrap();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"cache/note.txt".into()));
    assert!(names.iter().all(|name| !name.chars().any(char::is_control)));
    assert!(!serde_json::to_string(&row).unwrap().contains("note.txt"));
    fs::rename(&p, f.root.join("original")).unwrap();
    fs::create_dir(&p).unwrap();
    assert!(ignored_preview(&row).is_err());
}

#[test]
fn squash_with_matching_files_does_not_allow_deletion() {
    let f = Fixture::new();
    let p = f.tree("notes");
    fs::write(p.join("file"), "new").unwrap();
    git(&p, &["commit", "-am", "note"]).unwrap();
    git(
        &f.repo,
        &["merge", "--squash", &resolve(&p, "HEAD").unwrap()],
    )
    .unwrap();
    git(&f.repo, &["commit", "-m", "squash"]).unwrap();
    let row = f.get(&p);
    git(&p, &["diff", "--exit-code", "main", "HEAD"]).unwrap();
    assert_eq!(row.action, Action::Keep);
    assert_eq!(row.reason, "tip outside base");
    assert!(!row.deletable_tree());
}

#[test]
fn ignored_files_survive_and_block_purge() {
    let f = Fixture::new();
    let p = f.tree("has spaces");
    fs::create_dir(p.join("cache")).unwrap();
    fs::write(p.join("cache/local"), "preserved").unwrap();
    let row = f.get(&p);
    assert_eq!(row.action, Action::Move, "{}", row.reason);
    assert!(row.ignored);
    let mut run = f.apply(&row).unwrap();
    assert!(!p.exists());
    assert!(recover(&mut run, true).is_err());
    fs::create_dir(&p).unwrap();
    assert!(recover(&mut run, false).is_err());
    fs::remove_dir(&p).unwrap();
    let mut run = Run::load(&run.id).unwrap();
    recover(&mut run, false).unwrap();
    assert_eq!(
        fs::read_to_string(p.join("cache/local")).unwrap(),
        "preserved"
    );
    assert_eq!(run.entries[0].state, State::Undone);
}
#[test]
fn interrupted_move_and_clean_purge() {
    let f = Fixture::new();
    let p = f.tree("clean");
    let mut run = f.apply(&f.get(&p)).unwrap();
    run.transition(0, State::Pending).unwrap();
    recover(&mut run, false).unwrap();
    assert!(p.is_dir());
    let mut run = f.apply(&f.get(&p)).unwrap();
    recover(&mut run, true).unwrap();
    assert_eq!(run.entries[0].state, State::Purged);
    assert!(!run.entries[0].storage.exists());
    assert_eq!(
        f.items()
            .iter()
            .filter(|x| x.kind == Kind::Worktree)
            .count(),
        1
    );
}
#[test]
fn missing_indexes_and_existing_directories() {
    let f = Fixture::new();
    for count in [28, 38] {
        let p = f.tree(&format!("staged-{count}"));
        for n in 0..count {
            fs::write(p.join(n.to_string()), "edit").unwrap();
        }
        git(&p, &["add", "."]).unwrap();
        fs::remove_dir_all(&p).unwrap();
        let i = f.get(&p);
        assert_eq!(i.action, Action::Keep);
        assert!(i.reason.contains(&count.to_string()), "{}", i.reason);
    }
    let p = f.tree("still here");
    fs::remove_file(p.join(".git")).unwrap();
    assert_eq!(f.get(&p).action, Action::Keep);
    let gone = f.tree("gone");
    fs::remove_dir_all(&gone).unwrap();
    let row = f.get(&gone);
    assert_eq!(row.action, Action::Archive, "{}", row.reason);
    let mut run = f.apply(&row).unwrap();
    assert_eq!(
        f.items().iter().filter(|x| x.kind == Kind::Stale).count(),
        3
    );
    recover(&mut run, false).unwrap();
    assert_eq!(f.get(&gone).action, Action::Archive);
}
#[test]
fn primary_dirty_locked_active_and_hidden() {
    let f = Fixture::new();
    assert!(!f.get(&f.repo).selectable());
    let p = f.tree("working");
    let clean = f.get(&p);
    let checked = scan_repo(
        &f.repo.join(".git"),
        std::slice::from_ref(&f.root),
        &Options::default(),
        Some(&[p.join("src")]),
    )
    .unwrap();
    assert!(
        checked
            .iter()
            .any(|i| i.reason == "active working directory")
    );
    fs::write(p.join("file"), "changed").unwrap();
    assert_eq!(f.get(&p).action, Action::Move);
    assert!(f.get(&p).edits.is_some());
    assert!(f.apply(&clean).is_err());
    git(&p, &["update-index", "--assume-unchanged", "file"]).unwrap();
    assert!(!f.get(&p).selectable());
    git(&f.repo, &["worktree", "lock", path(&p).unwrap()]).unwrap();
    assert_eq!(f.get(&p).reason, "locked worktree");
}
#[test]
fn unique_reflog_and_nested_repo() {
    let f = Fixture::new();
    let p = f.tree("unique");
    git(&p, &["commit", "--allow-empty", "-m", "unique"]).unwrap();
    git(&p, &["checkout", "--detach", "main"]).unwrap();
    assert_eq!(f.get(&p).reason, "unique reflog history");
    let p = f.tree("nested");
    let row = f.get(&p);
    fs::create_dir_all(p.join("cache/.git")).unwrap();
    assert!(f.apply(&row).is_err());
}
#[test]
fn restores_verified_branches_without_overwriting() {
    let f = Fixture::new();
    git(&f.repo, &["branch", "done"]).unwrap();
    let b = f.get(Path::new("done"));
    assert_eq!(b.action, Action::Delete, "{}", b.reason);
    let mut run = f.apply(&b).unwrap();
    assert!(resolve(&f.repo, "refs/heads/done").is_err());
    git(&f.repo, &["branch", "done"]).unwrap();
    assert!(recover(&mut run, false).is_err());
    git(&f.repo, &["branch", "-d", "done"]).unwrap();
    recover(&mut run, false).unwrap();
    assert_eq!(resolve(&f.repo, "refs/heads/done").unwrap(), b.oid);
    git(&f.repo, &["switch", "-c", "unmerged"]).unwrap();
    git(&f.repo, &["commit", "--allow-empty", "-m", "local"]).unwrap();
    git(&f.repo, &["switch", "main"]).unwrap();
    let b = f.get(Path::new("unmerged"));
    assert_eq!(b.action, Action::Unmerged, "{}", b.reason);
    let mut run = f.apply(&b).unwrap();
    git(&f.repo, &["reflog", "expire", "--expire=now", "--all"]).unwrap();
    git(&f.repo, &["gc", "--prune=now"]).unwrap();
    assert!(resolve(&f.repo, &b.oid).is_err());
    recover(&mut run, false).unwrap();
    assert_eq!(resolve(&f.repo, "unmerged").unwrap(), b.oid);
}
#[test]
fn stash_and_branch_races() {
    let f = Fixture::new();
    git(&f.repo, &["switch", "-c", "stash-test"]).unwrap();
    fs::write(f.repo.join("file"), "changed").unwrap();
    git(&f.repo, &["stash", "push"]).unwrap();
    git(&f.repo, &["switch", "main"]).unwrap();
    assert_eq!(f.get(Path::new("stash-test")).reason, "associated stash");
    git(&f.repo, &["branch", "race"]).unwrap();
    let b = f.get(Path::new("race"));
    git(&f.repo, &["switch", "race"]).unwrap();
    assert!(f.apply(&b).is_err());
    assert_eq!(resolve(&f.repo, "race").unwrap(), b.oid);
}

#[test]
fn batch_backup_is_shared_and_verified() {
    let f = Fixture::new();
    for name in ["one", "two"] {
        git(&f.repo, &["branch", name]).unwrap();
    }
    let branches: Vec<_> = f
        .items()
        .into_iter()
        .filter(|x| x.action == Action::Delete)
        .collect();
    assert_eq!(branches.len(), 2);
    let mut run = apply(
        &branches,
        std::slice::from_ref(&f.root),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(run.entries[0].storage, run.entries[1].storage);
    recover(&mut run, false).unwrap();
    for branch in branches {
        assert_eq!(resolve(&f.repo, &branch.name).unwrap(), branch.oid);
    }
}

#[test]
fn relative_pointers_and_discovery() {
    let f = Fixture::new();
    let p = f.root.join("relative checkout");
    let help = command(&f.repo)
        .args(["worktree", "add", "-h"])
        .output()
        .unwrap();
    let relative = [help.stdout, help.stderr]
        .concat()
        .windows(b"relative-paths".len())
        .any(|s| s == b"relative-paths");
    let mut args = vec!["worktree", "add", "--detach"];
    if relative {
        args.push("--relative-paths");
    }
    args.push(path(&p).unwrap());
    git(&f.repo, &args).unwrap();
    let pointer = fs::read_to_string(p.join(".git")).unwrap();
    assert_eq!(!pointer.starts_with("gitdir: /"), relative);
    assert_eq!(
        discover(&[f.root.clone(), p.clone()], &Options::default()).unwrap(),
        vec![f.repo.join(".git")]
    );
    let row = f.get(&p);
    assert_eq!(row.action, Action::Move, "{}", row.reason);
    let mut run = f.apply(&row).unwrap();
    recover(&mut run, false).unwrap();
    assert_eq!(common(&p).unwrap(), f.repo.join(".git"));
}

#[test]
fn move_with_edits_preserves_index_working_files_and_untracked_files() {
    let f = Fixture::new();
    let p = f.tree("edits");
    fs::write(p.join("extra"), "extra").unwrap();
    let first = f.get(&p);
    assert_eq!(first.edits.as_ref().unwrap().untracked, 1);
    fs::rename(p.join("extra"), p.join("note")).unwrap();
    assert!(final_guard(&first).is_err());
    assert!(f.apply(&first).is_err());
    git(&p, &["mv", "file", "renamed"]).unwrap();
    fs::write(p.join("renamed"), "staged").unwrap();
    git(&p, &["add", "renamed"]).unwrap();
    fs::write(p.join("renamed"), "unstaged").unwrap();
    fs::create_dir(p.join("cache")).unwrap();
    fs::write(p.join("cache/local"), "ignored").unwrap();
    let row = f.get(&p);
    assert_eq!(row.action, Action::Move);
    assert!(row.ignored && row.reason.contains("purge blocked"));
    let before = git(&p, &["status", "--porcelain=v1"]).unwrap();
    let run = f.apply(&row).unwrap();
    assert!(!p.exists());
    let mut reload = Run::load(&run.id).unwrap();
    assert!(recover(&mut reload, true).is_err());
    recover(&mut reload, false).unwrap();
    assert_eq!(git(&p, &["status", "--porcelain=v1"]).unwrap(), before);
    assert_eq!(git(&p, &["show", ":renamed"]).unwrap(), "staged");
    assert_eq!(fs::read(p.join("renamed")).unwrap(), b"unstaged");
    assert_eq!(fs::read(p.join("note")).unwrap(), b"extra");
    assert_eq!(fs::read(p.join("cache/local")).unwrap(), b"ignored");
}

#[test]
fn edited_move_cannot_be_purged_even_if_cleaned_in_quarantine() {
    let f = Fixture::new();
    let p = f.tree("edit");
    git(&p, &["mv", "file", "renamed"]).unwrap();
    let row = f.get(&p);
    assert_eq!(row.edits.as_ref().unwrap().tracked, 1);
    let mut run = f.apply(&row).unwrap();
    git(&run.entries[0].storage, &["mv", "renamed", "file"]).unwrap();
    assert!(recover(&mut run, true).is_err());
    recover(&mut run, false).unwrap();
    assert!(p.join("file").exists());
}

#[test]
fn a_new_file_blocks_purge_after_quarantine() {
    let f = Fixture::new();
    let p = f.tree("clean");
    let mut run = f.apply(&f.get(&p)).unwrap();
    fs::write(run.entries[0].storage.join("after"), "local work").unwrap();
    assert!(recover(&mut run, true).is_err());
    recover(&mut run, false).unwrap();
    assert!(p.join("after").exists());
}

#[test]
fn a_second_recovery_cannot_replay_an_old_journal() {
    let f = Fixture::new();
    let p = f.tree("test");
    let mut first = f.apply(&f.get(&p)).unwrap();
    let mut stale = Run::load(&first.id).unwrap();
    recover(&mut first, false).unwrap();
    assert!(recover(&mut stale, true).is_err());
    assert!(p.exists());
}

#[test]
fn lsof_record_boundaries() {
    for raw in [
        b"p1\0\nn/tmp/woodbin\0\n".as_slice(),
        b"p1\0\nfcwd\0n/tmp/woodbin\0\n",
    ] {
        assert_eq!(parse_active(raw), vec![PathBuf::from("/tmp/woodbin")]);
    }
}

#[test]
fn restart_after_forced_exit() {
    // The worker exits without unwinding. Only this parent owns the temp dirs.
    if let Some(root) = std::env::var_os("WOODBIN_TEST_FIXTURE") {
        let root = PathBuf::from(root);
        let mode = std::env::var("WOODBIN_TEST_MODE").unwrap();
        let opts = Options::default();
        let roots = std::slice::from_ref(&root);
        let rows = scan_repo(&root.join("repo/.git"), roots, &opts, Some(&[])).unwrap();
        let row = rows.iter().find(|i| i.selectable()).unwrap();
        let mut run = apply(std::slice::from_ref(row), roots, &opts).unwrap();
        if mode != "apply" {
            recover(&mut run, mode == "purge").unwrap();
        }
        panic!("checkpoint was not hit")
    }
    let mut scenarios = vec![];
    for (mode, markers) in [
        ("apply", &["plan", "Pending", "apply", "Done"][..]),
        ("undo", &["UndoPending", "undo", "Undone"][..]),
        ("purge", &["PurgePending", "purge", "Purged"][..]),
    ] {
        for label in markers {
            for side in ["before", "after"] {
                scenarios.push((Kind::Worktree, mode, format!("{side}-{label}")));
            }
        }
    }
    for kind in [Kind::Stale, Kind::Branch] {
        for (mode, marker) in [("apply", "after-apply"), ("undo", "after-undo")] {
            scenarios.push((kind, mode, marker.to_string()));
        }
    }
    for point in ["before-backup", "after-backup"] {
        scenarios.push((Kind::Branch, "apply", point.into()));
    }
    for (kind, mode, point) in scenarios {
        let f = Fixture::new();
        let p = f.root.join("linked");
        let oid = resolve(&f.repo, "main").unwrap();
        if kind == Kind::Branch {
            git(&f.repo, &["branch", "topic"]).unwrap();
        } else {
            f.tree("linked");
            if kind == Kind::Stale {
                fs::remove_dir_all(&p).unwrap();
            }
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::restart_after_forced_exit", "--nocapture"])
            .env("WOODBIN_TEST_FIXTURE", &f.root)
            .env("WOODBIN_TEST_HOME", STATE.with(|p| p.path().to_owned()))
            .env("WOODBIN_TEST_STOP", &point)
            .env("WOODBIN_TEST_MODE", mode)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(75),
            "{point}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let journal = Run::history()
            .unwrap()
            .into_iter()
            .find(|r| r.entries[0].item.repo == f.repo);
        if let Some(mut run) = journal {
            recover(&mut run, false).unwrap_or_else(|e| panic!("{point} failed: {e:#}"));
            let mut again = Run::load(&run.id).unwrap();
            recover(&mut again, false).unwrap();
            assert_eq!(run, again);
        } else {
            assert_eq!(point, "before-plan");
        }
        assert_eq!(resolve(&f.repo, "main").unwrap(), oid);
        match kind {
            Kind::Branch => assert_eq!(resolve(&f.repo, "topic").unwrap(), oid),
            Kind::Stale => assert_eq!(f.get(&p).kind, Kind::Stale),
            Kind::Worktree
                if matches!(
                    point.as_str(),
                    "after-purge" | "before-Purged" | "after-Purged"
                ) =>
            {
                assert!(!p.exists())
            }
            Kind::Worktree => assert_eq!(fs::read_to_string(p.join("file")).unwrap(), "base"),
        }
    }
}

#[test]
fn legacy_journal_and_damaged_bundle() {
    let f = Fixture::new();
    git(&f.repo, &["branch", "saved"]).unwrap();
    let b = f.get(Path::new("saved"));
    let run = f.apply(&b).unwrap();
    let dir = home().unwrap().join(&run.id);
    fs::write(
        dir.join("run.json"),
        serde_json::to_vec_pretty(&run).unwrap(),
    )
    .unwrap();
    fs::remove_file(dir.join("state-0.json")).unwrap();
    let mut legacy = Run::load(&run.id).unwrap();
    assert_eq!(legacy, run);
    let file = &run.entries[0].storage;
    let backup = fs::read(file).unwrap();
    fs::write(file, b"bad bundle").unwrap();
    assert!(recover(&mut legacy, false).is_err());
    assert!(resolve(&f.repo, "saved").is_err());
    fs::write(file, backup).unwrap();
    recover(&mut legacy, false).unwrap();
    assert_eq!(resolve(&f.repo, "saved").unwrap(), b.oid);
}

#[test]
fn indexed_registration_refuses_duplicate_and_moved_paths() {
    let f = Fixture::new();
    let p = f.tree("gone");
    fs::remove_dir_all(&p).unwrap();
    let entry = f.get(&p);
    fs::create_dir(&p).unwrap();
    fs::write(p.join("new"), "mine").unwrap();
    assert!(f.apply(&entry).is_err());
    assert_eq!(fs::read_to_string(p.join("new")).unwrap(), "mine");
}

#[test]
fn hidden_index_flags_sparse_and_submodules() {
    let f = Fixture::new();
    let p = f.tree("sparse");
    git(&p, &["update-index", "--skip-worktree", "file"]).unwrap();
    fs::write(p.join("file"), "hidden change").unwrap();
    assert!(!f.get(&p).selectable());
    let sub = f.tree("submodule");
    let oid = resolve(&sub, "HEAD").unwrap();
    git(
        &sub,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{oid},nested"),
        ],
    )
    .unwrap();
    assert!(f.get(&sub).reason.contains("submodule"));
    assert!(f.get(&sub).action == Action::Keep);
}

#[test]
fn blocked_after_parent_or_checkout_substitution() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let p = f.tree("phase one");
    let row = f.get(&p);
    let other = f.root.join("unrelated");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("mine"), "do not move").unwrap();
    fs::rename(&p, f.root.join("aside")).unwrap();
    symlink(&other, &p).unwrap();
    assert!(f.apply(&row).is_err());
    assert_eq!(
        fs::read_to_string(other.join("mine")).unwrap(),
        "do not move"
    );
}

#[test]
fn base_and_reflog_changes_prevent_removal() {
    let f = Fixture::new();
    let p = f.tree("équipe 友");
    let item = f.get(&p);
    let mut run = f.apply(&item).unwrap();
    git(&f.repo, &["commit", "--allow-empty", "-m", "advance"]).unwrap();
    assert!(recover(&mut run, true).is_err());
    recover(&mut run, false).unwrap();
    assert!(p.is_dir());
    git(&p, &["commit", "--allow-empty", "-m", "unpublished"]).unwrap();
    git(&p, &["checkout", "--detach", "main"]).unwrap();
    fs::remove_dir_all(&p).unwrap();
    assert_eq!(f.get(&p).reason, "unique reflog history");
}

#[test]
fn locked_writer_and_replaced_bundle_are_rejected() {
    let f = Fixture::new();
    git(&f.repo, &["branch", "saved"]).unwrap();
    let b = f.get(Path::new("saved"));
    let root = home().unwrap();
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let file = fs::File::create(root.join("writer.lock")).unwrap();
    file.lock().unwrap();
    assert!(f.apply(&b).is_err());
    assert_eq!(resolve(&f.repo, "saved").unwrap(), b.oid);
    file.unlock().unwrap();
    let mut run = f.apply(&b).unwrap();
    let other = root.join("wrong.bundle");
    git(
        &f.repo,
        &["bundle", "create", path(&other).unwrap(), "refs/heads/main"],
    )
    .unwrap();
    fs::rename(other, &run.entries[0].storage).unwrap();
    assert!(recover(&mut run, false).is_err());
    assert!(resolve(&f.repo, "saved").is_err());
}

#[test]
fn snapshot_cannot_delete_branch_after_tip_moves() {
    let f = Fixture::new();
    git(&f.repo, &["branch", "changing"]).unwrap();
    let item = f.get(Path::new("changing"));
    git(&f.repo, &["commit", "--allow-empty", "-m", "advance"]).unwrap();
    let tip = resolve(&f.repo, "main").unwrap();
    git(&f.repo, &["update-ref", "refs/heads/changing", &tip]).unwrap();
    assert!(f.apply(&item).is_err());
    assert_eq!(resolve(&f.repo, "changing").unwrap(), tip);
}

#[test]
fn real_process_directory_prevents_move() {
    let f = Fixture::new();
    let p = f.tree("active");
    let clean = f.get(&p);
    let mut process = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(&p)
        .spawn()
        .unwrap();
    let result = f.apply(&clean);
    let _ = process.kill();
    process.wait().unwrap();
    assert!(result.is_err());
    assert!(p.exists());
}

#[test]
fn unreadable_quarantine_and_missing_directory() {
    let f = Fixture::new();
    let tree = f.tree("test");
    let row = f.get(&tree);
    let bad = f.root.join(".woodbin");
    fs::write(&bad, "occupied").unwrap();
    assert!(f.apply(&row).is_err());
    assert!(tree.is_dir());
    assert_eq!(fs::read_to_string(&bad).unwrap(), "occupied");
}

#[test]
fn hidden_pending_work_blocks_archival() {
    let f = Fixture::new();
    let p = f.tree("pending");
    let admin = f.get(&p).admin.unwrap();
    fs::write(admin.join("MERGE_HEAD"), resolve(&f.repo, "main").unwrap()).unwrap();
    fs::remove_dir_all(p.clone()).unwrap();
    assert_eq!(f.get(&p).reason, "operation in progress");
}

#[test]
fn selected_branch_rechecked_at_write_boundary() {
    let f = Fixture::new();
    git(&f.repo, &["branch", "feature"]).unwrap();
    let row = f.get(Path::new("feature"));
    git(&f.repo, &["switch", "feature"]).unwrap();
    assert!(crate::recovery::final_guard(&row).is_err());
}

#[test]
fn stale_paths_without_metadata_and_missing_index() {
    let f = Fixture::new();
    let mut rows = vec![];
    for n in 0..3 {
        let p = f.tree(&format!("old-{n}"));
        fs::remove_file(p.join(".git")).unwrap();
        rows.push(p);
    }
    let missing = f.tree("missing-index");
    let dir = f.get(&missing).admin.unwrap();
    fs::remove_dir_all(&missing).unwrap();
    fs::remove_file(dir.join("index")).unwrap();
    assert!(rows.iter().all(|p| !f.get(p).selectable()));
    assert!(!f.get(&missing).selectable());
}

#[test]
fn preview_matches_git_on_split_and_compressed_indexes() {
    let f = Fixture::new();
    for (name, flag) in [
        ("plain", "--index-version=2"),
        ("compressed", "--index-version=4"),
        ("split", "--split-index"),
    ] {
        let p = f.tree(name);
        git(&p, &["update-index", flag]).unwrap();
        let row = f.get(&p);
        assert_eq!(row.action, Action::Move, "{}", row.reason);
        let admin = row.admin.as_ref().unwrap();
        assert_eq!(plain_index(&admin.join("index")).unwrap(), name == "plain");
        index_check(&f.repo, admin, false).unwrap();
        git(&p, &["update-index", "--assume-unchanged", "file"]).unwrap();
        fs::write(p.join("file"), "hidden edit").unwrap();
        assert!(!plain_index(&admin.join("index")).unwrap());
        assert!(index_check(&f.repo, admin, false).is_err());
        assert_eq!(f.get(&p).action, Action::Keep);
        assert!(f.apply(&row).is_err());
        assert_eq!(fs::read_to_string(p.join("file")).unwrap(), "hidden edit");
    }
}

#[test]
#[ignore = "large recovery exercise for the stress suite"]
fn recover_253_branches_after_gc() {
    let f = Fixture::new();
    for i in 0..248 {
        git(&f.repo, &["branch", &format!("done-{i}")]).unwrap();
    }
    for i in 0..5 {
        git(&f.repo, &["switch", "-c", &format!("unique-{i}")]).unwrap();
        git(
            &f.repo,
            &["commit", "--allow-empty", "-m", &format!("unique {i}")],
        )
        .unwrap();
        git(&f.repo, &["switch", "main"]).unwrap();
    }
    let (merged, unique): (Vec<_>, Vec<_>) = f
        .items()
        .into_iter()
        .filter(Item::selectable)
        .partition(|i| i.action == Action::Delete);
    assert_eq!((merged.len(), unique.len()), (248, 5));
    assert!(unique.iter().all(|i| i.action == Action::Unmerged));
    let opts = Options::default();
    let roots = std::slice::from_ref(&f.root);
    assert!(apply(&unique, roots, &opts).is_err());
    let mut ids = vec![apply(&merged, roots, &opts).unwrap().id];
    for row in &unique {
        ids.push(f.apply(row).unwrap().id);
    }
    assert_eq!(
        git(
            &f.repo,
            &["for-each-ref", "--format=%(refname)", "refs/heads"]
        )
        .unwrap(),
        "refs/heads/main"
    );
    git(&f.repo, &["reflog", "expire", "--expire=now", "--all"]).unwrap();
    git(&f.repo, &["gc", "--prune=now"]).unwrap();
    for row in &unique {
        assert!(resolve(&f.repo, &row.oid).is_err());
    }
    for id in ids {
        recover(&mut Run::load(&id).unwrap(), false).unwrap();
    }
    for branch in merged.iter().chain(&unique) {
        assert_eq!(
            resolve(&f.repo, &format!("refs/heads/{}", branch.name)).unwrap(),
            branch.oid
        );
    }
    git(&f.repo, &["fsck", "--full"]).unwrap();
}

#[test]
fn delete_refuses_unsafe_selections_before_moving_anything() {
    let f = Fixture::new();
    let p = f.tree("clean");
    let q = f.tree("edited");
    fs::write(q.join("file"), "unfinished").unwrap();
    let clean = f.get(&p);
    let mut pr = clean.clone();
    pr.pr_only = true;
    let mut ignored = clean.clone();
    ignored.ignored = true;
    for blocked in [f.get(&q), pr, ignored, f.get(&f.repo)] {
        assert!(
            delete_trees(
                &[clean.clone(), blocked],
                std::slice::from_ref(&f.root),
                &Options::default()
            )
            .is_err()
        );
        assert!(p.exists() && q.exists());
    }
    fs::write(p.join("late"), "edited during review").unwrap();
    assert!(delete_trees(&[clean], std::slice::from_ref(&f.root), &Options::default()).is_err());
    assert_eq!(
        fs::read_to_string(p.join("late")).unwrap(),
        "edited during review"
    );
}
