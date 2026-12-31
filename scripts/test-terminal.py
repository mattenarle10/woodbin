"""Exercise Woodbin in a disposable pseudo-terminal with a real Git checkout."""
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import struct
import subprocess
import tempfile
import termios
import time
import signal
from workload import isolated


def rendered(data):
    # Ratatui emits absolute cursor moves and reuses unchanged cells.
    # Replay these writes so assertions can span several draw calls.
    rows = {}
    y = x = 1
    for token in re.findall(r"\x1b\[[0-9;?]*[A-Za-z]|[^\x1b]+", data.decode(errors="replace")):
        if token.startswith("\x1b["):
            if token.endswith("H") and ";" in token:
                y, x = map(int, token[2:-1].split(";"))
            elif token == "\x1b[2J":
                rows.clear()
            continue
        for ch in token:
            if ch == "\r":
                x = 1
            elif ch == "\n":
                y += 1
            else:
                rows.setdefault(y, {})[x] = ch
                x += 1
    return "\n".join("".join(row.get(i, " ") for i in range(1, max(row) + 1))
                     for row in rows.values()).encode()


wb = Path("target/release/wb").resolve(strict=True)
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp).resolve()
    repo, tree = root / "main", root / "linked"
    repo.mkdir()
    env = dict(isolated(root), TERM="xterm-256color")

    def git(*args):
        subprocess.run(["git", *args], cwd=repo, env=env, check=True)

    def terminal(args, steps, code=0, size=(30, 120)):
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", *size, 0, 0))
        proc = subprocess.Popen([wb, *args], cwd=repo, env=env, stdin=slave, stdout=slave, stderr=slave)
        try:
            previous = b""
            for expected, reply in steps:
                screen = b""
                stop = time.monotonic() + 15
                while expected not in screen and not (screen and expected in rendered(previous + screen)):
                    if time.monotonic() >= stop or proc.poll() is not None:
                        raise RuntimeError((expected, screen[:350]))
                    if select.select([master], [], [], 0.2)[0]:
                        screen += os.read(master, 8192)
                previous += screen
                if isinstance(reply, tuple):
                    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", *reply, 0, 0))
                    proc.send_signal(signal.SIGWINCH)
                else:
                    os.write(master, reply)
            stop = time.monotonic() + 15
            while proc.poll() is None and time.monotonic() < stop:
                if select.select([master], [], [], 0.1)[0]:
                    screen += os.read(master, 8192)
            assert proc.poll() == code, screen[-300:]
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            os.close(master)
            os.close(slave)

    git("init", "-q", "-b", "main")
    git("-c", "user.name=Fixture", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false",
        "commit", "--allow-empty", "-qm", "initial")
    git("worktree", "add", "-q", "--detach", str(tree))
    terminal([], [(b"Space", b"h"), (b"previous", b"h"), (b"Space", b"q")])
    assert tree.is_dir()
    terminal(["clean"], [(b"Space", b" \r"), (b"Move 1 worktree", b"\x1b"), (b"M Move", b"q")])
    terminal([], [(b"Space", b"\x03")])
    terminal([], [(b"Space", b"/"), (b"filter", b"missing\r"), (b"No matches", b"q")])
    terminal([], [(b"Worktrees", (30, 120)), (b"Space", b"q")], size=(9, 36))
    # Long paths must never push the base or action buttons out of view.
    terminal([], [(b"Base main", b" "), (b"D Delete", b"d"), (b"No undo", b"\r"),
                  (b"M Move", b"q")], size=(9, 36))
    terminal([], [(b"Space", b" "), (b"Base main", (12, 60)), (b"q quit", (22, 160)),
                  (b"commit age", b"q")], size=(18, 80))
    terminal([], [(b"Enlarge", b"q")], size=(6, 28))
    assert tree.is_dir()
    # SGR mouse coordinates start at one. Select and cancel via the first row.
    terminal(["."], [(b"Space", b"\x1b[<0;9;9M\x1b[<0;9;9m"), (b"[x]", b"\r"),
                     (b"Move 1 worktree", b"\x1b"), (b"M Move", b"q")])
    terminal([], [(b"Worktrees", b"\x1b[<0;18;6M\x1b[<0;18;6m"), (b"Checked out", b" "), (b"Can't select", b"q")])
    terminal(["undo"], [(b"No previous runs", b"q")])
    assert tree.is_dir() and not (root / "state").exists()
    terminal(["clean"], [(b"Space", b" \r"), (b"Move 1 worktree", b"\r")])
    assert not tree.exists()
    run = json.loads(subprocess.check_output([wb, "history", "--json"], cwd=repo, env=env))[0]
    terminal(["undo"], [(b"to review", b"\r"), (b"Undo run", b"\x1b"), (b"to review", b"q")])
    assert not tree.exists()
    terminal(["undo", run["id"]], [(b"Type undo", ("undo " + run["id"] + "\r").encode())])
    assert tree.is_dir()
    terminal(["."], [(b"Space", b"\x1b[<0;9;9M\x1b[<0;9;9m"),
                     (b"[x]", b"\x1b[<0;8;30M\x1b[<0;8;30m"),
                     (b"Move 1 worktree", b"\x1b[<0;112;30M\x1b[<0;112;30m")])
    assert not tree.exists()
    terminal(["undo"], [(b"to review", b"\r"), (b"Undo run", b"\r")])
    assert tree.is_dir()
    (tree / "note").write_text("unfinished")
    terminal([], [(b"untracked entry", b" \r"), (b"Your edits move too", b"\r")])
    assert not tree.exists()
    terminal(["undo"], [(b"to review", b"\r"), (b"Undo run", b"\r")])
    assert (tree / "note").read_text() == "unfinished"
    git("branch", "done-one")
    git("branch", "done-two")
    branches = [(b"Space", b"\t"), (b"done-one", b" j \r")]
    terminal([], branches + [(b"Delete 2 branches", b"\x1b[D\r"), (b"Enter  Delete", b"q")])
    git("show-ref", "--verify", "--quiet", "refs/heads/done-one")
    terminal([], branches + [(b"Delete 2 branches", b"\r")])
    assert subprocess.check_output(["git","branch","--list","done-*"], cwd=repo,env=env) == b""
    terminal(["undo"], [(b"to review", b"\r"), (b"Undo run", b"\r")])
    git("show-ref", "--verify", "--quiet", "refs/heads/done-one")
    git("show-ref", "--verify", "--quiet", "refs/heads/done-two")
    git("switch", "-q", "-c", "unique")
    git("-c", "user.name=Fixture", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false",
        "commit", "--allow-empty", "-qm", "unique")
    git("switch", "-q", "main")
    terminal([], [(b"Space", b"\t/unique\r"), (b"unique", b" \r"),
                  (b"Delete unmerged", b"\r"), (b"Enter  Delete", b"q")])
    git("show-ref", "--verify", "--quiet", "refs/heads/unique")
    # Mouse-only selection of the current tab. Click Clear to undo selection.
    terminal([], [(b"All here", b"\x1b[<0;95;6M\x1b[<0;95;6m"),
                  (b"1 selected", b"\x1b[<0;115;6M\x1b[<0;115;6m"), (b"0 selected", b"q")])
    # Bulk selection skips the main checkout and the unmerged branch.
    terminal([], [(b"Space", b"\t/done-one\r"), (b"done-one", b"a"),
                  (b"1 selected", b"x"), (b"0 selected", b"q")])
    terminal([], [(b"Space", b"A"), (b"3 selected", b"\r"),
                  (b"Apply 3 changes", b"\x1b"), (b"3 selected", b"x"),
                  (b"0 selected", b"q")])
    assert (tree / "note").read_text() == "unfinished"
    terminal([], [(b"Space", b"\ta"), (b"2 selected", b"a"), (b"0 selected", b"q")])
    terminal([], [(b"Space", b"A\r"), (b"Apply 3 changes", b"\r")])
    assert not tree.exists()
    git("show-ref", "--verify", "--quiet", "refs/heads/unique")
    assert subprocess.check_output(["git","branch","--list","done-*"], cwd=repo,env=env) == b""
    terminal(["undo"], [(b"to review", b"\r"), (b"Undo run", b"\r")])
    assert (tree / "note").read_text() == "unfinished"
    git("show-ref", "--verify", "--quiet", "refs/heads/done-one")
    git("show-ref", "--verify", "--quiet", "refs/heads/done-two")
    print("PASS: bulk selection and recovery")
    print("PASS: keyboard, mouse, filter, resize, cancellation, move, undo picker and explicit ID")

    # Worktree deletion is opt-in. Enter backs out unless Delete has focus.
    first, second, ignored = (root / name for name in ("first", "second", "ignored"))
    git("worktree", "add", "-q", "-b", "keep-this-branch", str(first))
    git("worktree", "add", "-q", "--detach", str(second))
    git("worktree", "add", "-q", "--detach", str(ignored))
    (repo / ".git/info/exclude").write_text("cache-file\n")
    (ignored / "cache-file").write_text("keep")
    # Inspect only the focused checkout. Going back must preserve the filter and selection.
    terminal([], [(b"Space", b"/ignored\r "), (b"i Files", b"i"), (b"cache-file", b"\x1b"),
                  (b"1 selected", b"d"), (b"Move only.", b"q")], size=(12, 60))
    terminal([], [(b"Space", b"/ignored\r"), (b"i Files", b"\x1b[<0;5;30M"),
                  (b"cache-file", b"i"), (b"i Files", b"q")])
    assert (ignored / "cache-file").read_text() == "keep"
    print("PASS: ignored files, keyboard and mouse, selection preserved")
    terminal([], [(b"Base main", b"a"), (b"D Delete 2", b"D"),
                  (b"Delete 2 worktrees", b"\r"), (b"M Move", b"q")])
    assert first.exists() and second.exists()
    terminal([], [(b"Space", b"/linked\ra"), (b"1 selected", b"d"),
                  (b"Move only. Delete needs", b"m"), (b"Move 1 worktree", b"\x1b"),
                  (b"M Move", b"q")])
    terminal([], [(b"commit age", b"a"), (b"in files", b"d"),
                  (b"Skipping 2", b"\x1b[C"), (b"Enter  Delete 2 worktrees", b"\r")])
    assert not first.exists() and not second.exists()
    assert (ignored / "cache-file").read_text() == "keep"
    assert (tree / "note").read_text() == "unfinished"
    git("show-ref", "--verify", "--quiet", "refs/heads/keep-this-branch")
    runs = json.loads(subprocess.check_output([wb, "history", "--json"], cwd=repo, env=env))
    assert any([e["state"] for e in r["entries"]] == ["Purged", "Purged"] for r in runs)
    # A long dependency list must say when the preview stops. The count stays at zero.
    deps = ignored / "node_modules"
    deps.mkdir()
    (repo / ".git/info/exclude").write_text("cache-file\nnode_modules/\n")
    for n in range(125):
        (deps / f"pkg-{n:04}").touch()
    terminal([], [(b"Space", b"/ignored\r i"), (b"first 100", b"\x1b[6~"),
                  (b"pkg-0017", b"\x1b"), (b"D Delete 0", b"q")], size=(14, 72))
    assert (deps / "pkg-0124").exists()
    print("PASS: permanent deletion, cancel, retained branches and move-only rows")
