use assert_cmd::{Command, cargo::cargo_bin};
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command as Process, Stdio},
};
use tempfile::tempdir;

fn git(dir: &Path, args: &[&str]) {
    assert!(
        Process::new("git")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=QA",
                "-c",
                "user.email=qa@example.invalid",
                "-c",
                "commit.gpgsign=false"
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap()
            .status
            .success()
    );
}
fn fixture() -> tempfile::TempDir {
    let d = tempdir().unwrap();
    git(d.path(), &["init", "-b", "main"]);
    git(d.path(), &["commit", "--allow-empty", "-m", "base"]);
    git(d.path(), &["branch", "done"]);
    d
}
fn report(c: &mut Command) -> Value {
    let a = c.assert().code(1);
    let r: Value = serde_json::from_slice(&a.get_output().stdout).unwrap();
    assert_eq!(r["schema_version"], 1);
    assert!(!r["errors"].as_array().unwrap().is_empty());
    r
}
#[test]
fn missing_mixed_and_invalid_base() {
    let d = fixture();
    for exe in ["wb", "woodbin"] {
        let cmd = || {
            let mut c = Command::new(cargo_bin(exe));
            c.current_dir(d.path()).args(["scan", "--json"]);
            c
        };
        report(cmd().arg("missing"));
        let mixed = report(cmd().args([".", "missing"]));
        assert_eq!(mixed["items"].as_array().unwrap().len(), 3);
        let invalid = report(cmd().args(["--base", "no-such-branch"]));
        assert!(invalid["errors"][0].as_str().unwrap().contains("base"));
        cmd().args(["--quick", "--github"]).assert().code(2);
    }
}
#[test]
fn requested_github_failure_is_incomplete() {
    let d = fixture();
    let bin = d.path().join("bin");
    fs::create_dir(&bin).unwrap();
    for name in ["git", "lsof"] {
        let path = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|p| p.join(name))
            .find(|p| p.is_file())
            .unwrap();
        std::os::unix::fs::symlink(path, bin.join(name)).unwrap();
    }
    let out = report(
        Command::new(cargo_bin("wb"))
            .current_dir(d.path())
            .env("PATH", bin)
            .args(["scan", "--json", "--github"]),
    );
    assert!(out["errors"].to_string().contains("GitHub"));
    assert!(
        out["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["action"] == "keep")
    );
}
#[test]
fn closed_pipes_are_normal() {
    let d = fixture();
    for args in [
        vec!["scan", "--quick"],
        vec!["scan", "--quick", "--json"],
        vec!["scan", "--quick", "--markdown"],
        vec!["history", "--json"],
    ] {
        let mut child = Process::new(cargo_bin("wb"))
            .args(args)
            .current_dir(d.path())
            .env("XDG_STATE_HOME", d.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn paginated_github_checks_and_rate_limits() {
    use std::os::unix::fs::PermissionsExt;
    let d = fixture();
    git(d.path(), &["branch", "fix-42"]);
    let gh = d.path().join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
case "$*" in
  'repo view --json nameWithOwner') echo '{"nameWithOwner":"fixture/repo"}' ;;
  'api --method GET --paginate --slurp repos/fixture/repo/issues?'*)
    [ "$LIMIT" = "1" ] && exit 1
    echo '[[],[{"number":42}]]' ;;
  'api --method GET --paginate --slurp repos/fixture/repo/pulls?'*) echo '[[]]' ;;
  *) exit 5 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    let mut c = Command::new(cargo_bin("wb"));
    let mut paths = vec![d.path().to_path_buf()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    c.current_dir(d.path())
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("LIMIT", "0")
        .args(["scan", "--github", "--json"]);
    let success = c.assert().success();
    let data: Value = serde_json::from_slice(&success.get_output().stdout).unwrap();
    assert!(
        data["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "fix-42" && x["reason"] == "open issue or pull request")
    );
    let failed = report(c.env("LIMIT", "1"));
    assert!(failed["errors"].to_string().contains("GitHub"));
}

#[test]
fn broken_checkout_does_not_hide_valid_siblings() {
    let d = fixture();
    let workspace = tempdir().unwrap();
    fs::rename(d.path(), workspace.path().join("good")).unwrap();
    let broken = workspace.path().join("broken");
    fs::create_dir(&broken).unwrap();
    fs::write(broken.join(".git"), "gitdir: ../missing\n").unwrap();
    let out = report(
        Command::new(cargo_bin("wb"))
            .args(["scan", "--quick", "--json"])
            .arg(workspace.path()),
    );
    assert!(
        out["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "done")
    );
    assert!(out["errors"].to_string().contains("broken"));
}

#[test]
fn scripts_cannot_apply_or_confirm_by_pipe() {
    let d = fixture();
    let mut cmd = Command::new(cargo_bin("wb"));
    cmd.env("XDG_STATE_HOME", d.path().join("state"))
        .current_dir(d.path())
        .arg("clean")
        .write_stdin("apply 1\n")
        .assert()
        .failure();
    assert!(!d.path().join("state").exists());
    git(d.path(), &["show-ref", "--verify", "refs/heads/done"]);
}

#[test]
fn shortcuts_keep_pipes_read_only_and_allow_command_named_paths() {
    let repo = fixture();
    let root = tempdir().unwrap();
    let path = root.path().join("undo");
    fs::rename(repo.path(), &path).unwrap();
    let cmd = |args: &[&str]| {
        let mut command = Command::new(cargo_bin("wb"));
        command
            .current_dir(root.path())
            .env("XDG_STATE_HOME", root.path().join("state"))
            .args(args);
        command
    };
    let short = cmd(&["--quick", "--json", "--", "undo"]).assert().success();
    let explicit = cmd(&["scan", "--quick", "--json", "undo"])
        .assert()
        .success();
    assert_eq!(short.get_output().stdout, explicit.get_output().stdout);
    let piped = cmd(&["./undo"]).write_stdin("apply 1\n").assert().success();
    assert!(String::from_utf8_lossy(&piped.get_output().stdout).contains("1 repository"));
    cmd(&["undo"]).write_stdin("undo\n").assert().failure();
    cmd(&["purge"]).assert().code(2);
    cmd(&["--quick", "--github"]).assert().code(2);
    assert!(!root.path().join("state").exists());
    git(&path, &["show-ref", "--verify", "refs/heads/done"]);
}

#[test]
fn skills_are_embedded_scoped_and_never_overwrite_user_files() {
    let home = tempdir().unwrap();
    let project = tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(cargo_bin("wb"));
        cmd.current_dir(project.path())
            .env("HOME", home.path())
            .args(["skills", "install"])
            .args(args);
        cmd
    };
    let codex = ".agents/skills/woodbin/SKILL.md";
    let claude = ".claude/skills/woodbin/SKILL.md";
    run(&["claude", "--project"]).assert().success();
    assert!(!project.path().join(codex).exists());
    assert!(!home.path().join(claude).exists());
    fs::write(project.path().join(claude), "custom").unwrap();
    run(&["--project"]).assert().failure();
    assert!(!project.path().join(codex).exists());
    assert_eq!(fs::read(project.path().join(claude)).unwrap(), b"custom");
    std::os::unix::fs::symlink(home.path(), project.path().join(".agents")).unwrap();
    run(&["--project", "codex"]).assert().failure();
    assert!(!home.path().join("skills").exists());
    run(&["codex"]).assert().success();
    assert!(!home.path().join(claude).exists());
    run(&[]).assert().success();
    run(&["both"]).assert().success();
    for file in [codex, claude, ".agents/skills/woodbin/agents/openai.yaml"] {
        assert_eq!(
            fs::read(home.path().join(file)).unwrap(),
            fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap()
        );
    }
}

#[test]
fn workspace_skips_only_the_empty_uv_sdist_marker() {
    let root = tempdir().unwrap();
    let repo = fixture();
    fs::rename(repo.path(), root.path().join("good")).unwrap();
    let cache = root.path().join("cache");
    let bucket = cache.join("sdists-v9");
    fs::create_dir_all(&bucket).unwrap();
    let marker = bucket.join(".git");
    fs::write(&marker, "").unwrap();
    let scan = |path: &Path| {
        let mut cmd = Command::new(cargo_bin("wb"));
        cmd.args(["scan", "--quick", "--json"]).arg(path);
        cmd
    };
    scan(root.path()).assert().failure();
    fs::write(
        cache.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n# uv",
    )
    .unwrap();
    scan(root.path()).assert().success();
    scan(&bucket).assert().failure();
    fs::write(&marker, "gitdir: ../missing").unwrap();
    scan(root.path()).assert().failure();
    fs::write(&marker, "").unwrap();
    fs::rename(bucket, cache.join("project")).unwrap();
    scan(root.path()).assert().failure();
}

#[test]
fn update_shows_only_newer_stable_versions() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempdir().unwrap();
    let gh = temp.path().join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
test "$1" = api && test "$5" = GET || exit 2
printf '%s' "$RELEASES"
"#,
    )
    .unwrap();
    fs::set_permissions(gh, fs::Permissions::from_mode(0o700)).unwrap();
    let check = |json: &str| {
        let out = Command::new(cargo_bin("wb"))
            .arg("update")
            .env("PATH", temp.path())
            .env("RELEASES", json)
            .assert()
            .success();
        String::from_utf8(out.get_output().stdout.clone()).unwrap()
    };
    assert!(check("[]").contains("No stable release"));
    let msg = check(
        r#"[{"tag_name":"v8.0.0","draft":true,"prerelease":false},{"tag_name":"v6.0.0","draft":false,"prerelease":true},{"tag_name":"v1.10.0","draft":false,"prerelease":false},{"tag_name":"v1.9.9","draft":false,"prerelease":false}]"#,
    );
    assert!(msg.contains("/releases/tag/v1.10.0"));
    assert!(
        check(r#"[{"tag_name":"v0.1.0","draft":false,"prerelease":false}]"#).contains("No newer")
    );
}

#[test]
fn analyze_orders_linked_worktrees_without_changing_them() {
    let d = fixture();
    let workspace = tempdir().unwrap();
    let repo = workspace.path().join("main");
    fs::rename(d.path(), &repo).unwrap();
    for (name, size) in [("small", 50), ("large", 4096)] {
        git(
            &repo,
            &[
                "worktree",
                "add",
                "--detach",
                workspace.path().join(name).to_str().unwrap(),
            ],
        );
        fs::write(workspace.path().join(name).join("sample"), vec![1u8; size]).unwrap();
    }
    let state = workspace.path().join("state");
    let result = Command::new(cargo_bin("wb"))
        .arg("analyze")
        .arg(&repo)
        .env("XDG_STATE_HOME", &state)
        .write_stdin("A\r\r")
        .assert()
        .success();
    let text = String::from_utf8_lossy(&result.get_output().stdout);
    assert!(text.contains("2 worktrees measured"), "{text}");
    assert!(text.find("/large").unwrap() < text.find("/small").unwrap());
    assert!(!state.exists());
    assert!(workspace.path().join("large/sample").exists());
    git(&repo, &["show-ref", "--verify", "refs/heads/done"]);
}
