"""Small disposable Git workloads shared by load tests and benchmarks."""
import concurrent.futures
import os
from pathlib import Path
import subprocess


def isolated(base):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "GH_"))}
    env.update(HOME=str(base), XDG_CONFIG_HOME=str(base / "config"),
               XDG_STATE_HOME=str(base / "state"), GIT_CONFIG_GLOBAL=os.devnull,
               GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0")
    return env


def fixture(base, count, repositories, mixed=False, files=0):
    if not 1 <= repositories <= count:
        raise ValueError("need at least one registration per repo")
    root = base / "workspace"
    root.mkdir()
    env = isolated(base)

    def git(repo, *args):
        return subprocess.check_output(["git", *args], env=env, cwd=repo, timeout=60).strip()

    def create(i):
        parent = root / f"project-{i}"
        main = parent / "main"
        main.mkdir(parents=True)
        git(main, "init", "-q", "-b", "main")
        git(main, "config", "user.name", "Fixture")
        git(main, "config", "user.email", "qa@example.invalid")
        (main / "file").write_text("base")
        (main / ".gitignore").write_text("node_modules/\n")
        git(main, "add", ".")
        git(main, "commit", "-qm", "base")
        git(main, "clone", "-q", "--bare", ".", base / f"remote-{i}.git")
        git(main, "remote", "add", "origin", base / f"remote-{i}.git")
        git(main, "update-ref", "refs/remotes/origin/main", "HEAD")
        git(main, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
        if mixed:
            git(main, "branch", "integrated")
            git(main, "switch", "-q", "-c", "unique")
            git(main, "commit", "-q", "--allow-empty", "-m", "unique")
            git(main, "switch", "-q", "main")
        return main

    def add(pair):
        main, n = pair
        case = n % 10 if mixed else 0
        tree = main.parent / f"linked-{n}"
        args = ["-b", f"branch-{n}"] if case in (6, 7) else ["--detach"]
        git(main, "worktree", "add", "-q", *args, tree, "HEAD")
        if case == 1:
            (tree / "file").write_text("edited")
        elif case == 2:
            (tree / "new").write_text("untracked")
        elif case == 3:
            (tree / "staged").write_text("staged")
            git(tree, "add", "staged")
        elif case == 4:
            git(main, "worktree", "lock", tree)
        elif case == 5:
            cache = tree / "node_modules" / "pkg" / "nested"
            cache.mkdir(parents=True)
            for j in range(max(files, 1)):
                (cache / str(j)).write_bytes(b"x" * 256)
        elif case == 6:
            git(tree, "commit", "-q", "--allow-empty", "-m", "divergent")
        elif case == 8:
            tree.rename(base / f"absent-{main.parent.name}-{n}")
        elif case == 9:
            git(tree, "commit", "-q", "--allow-empty", "-m", "local")
            git(tree, "checkout", "-q", "--detach", "main")
        return str(tree), {0: "move", 1: "move", 2: "move", 3: "move", 5: "move", 7: "move", 8: "archive"}.get(case, "keep")

    def add_group(group):
        # Concurrent worktree adds can read a sibling's half-written commondir.
        return dict(map(add, group))

    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        mains = list(pool.map(create, range(repositories)))
        jobs = [(mains[k % repositories], k // repositories) for k in range(repositories, count)]
        groups = (jobs[i::repositories] for i in range(repositories))
        expected = {}
        for group in pool.map(add_group, groups):
            expected.update(group)
    expected.update({str(main): "keep" for main in mains})
    branches = {(str(main), "main"): "keep" for main in mains}
    ignored = set()
    if mixed:
        for main in mains:
            branches[str(main), "integrated"] = "delete"
            branches[str(main), "unique"] = "unmerged"
        for main, n in jobs:
            if n % 10 in (6, 7):
                branches[str(main), f"branch-{n}"] = "keep"
            if n % 10 == 5:
                ignored.add(str(main.parent / f"linked-{n}"))
    return root, (expected, branches, ignored)


def verify(report, answers, quick=False, *, concurrent=False):
    expected, branches, ignored = answers
    if report["errors"] or report["schema_version"] != 1:
        raise RuntimeError(report["errors"][:2])
    trees = [item for item in report["items"] if item["kind"] != "branch"]
    actual = {item["name"]: item["action"] for item in trees}
    if len(trees) != len(expected) or actual.keys() != expected.keys():
        raise AssertionError("missing or duplicated worktrees")
    refs = [x for x in report["items"] if x["kind"] == "branch"]
    actions = {(x["repo"], x["name"]): x["action"] for x in refs}
    if len(refs) != len(branches) or actions.keys() != branches.keys():
        raise AssertionError("missing or duplicated branches")
    # lsof can catch another worker running git status in the checkout.
    # Only the concurrent soak may defer these rows to a strict solo scan.
    busy = set()
    if concurrent and not quick:
        busy = {x["name"] for x in trees
                if x["kind"] == "worktree" and expected[x["name"]] == "move"
                and x["action"] == "keep" and x["reason"] == "active working directory"}
        expected = expected | dict.fromkeys(busy, "keep")
    if quick:
        if any(row["action"] not in ("inventory", "keep") for row in report["items"]):
            raise AssertionError("quick scan offered an action")
    elif actual != expected:
        raise AssertionError([(Path(x["name"]).name, x["reason"], expected[x["name"]])
                              for x in trees if actual[x["name"]] != expected[x["name"]]][:3])
    elif actions != branches:
        raise AssertionError("unexpected branch decision")
    elif {x["name"] for x in trees if x["ignored"]} != ignored or any(
        "purge blocked" not in x["reason"] for x in trees if x["ignored"] and x["name"] not in busy
    ):
        raise AssertionError("wrong ignored-file warning")
    return busy
