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
    terminal(["clean"], [(b"Space", b" \r"), (b"Type apply 1", b"\r")], code=1)
    terminal([], [(b"Space", b"\x03")])
    terminal([], [(b"Space", b"/"), (b"filter", b"missing\r"), (b"No matches", b"q")])
    terminal([], [(b"wb", (30, 120)), (b"Space", b"q")], size=(9, 36))
    # SGR mouse coordinates start at one. Select and cancel via the first row.
    terminal(["."], [(b"Space", b"\x1b[<0;9;5M\x1b[<0;9;5m"), (b"[x]", b"\r"),
                     (b"Type apply 1", b"\r")], code=1)
    terminal([], [(b"Worktrees", b"\x1b[<0;18;2M\x1b[<0;18;2m"), (b"checked out", b"q")])
    terminal(["undo"], [(b"No previous runs", b"q")])
    assert tree.is_dir() and not (root / "state").exists()
    terminal(["clean"], [(b"Space", b" \r"), (b"Type apply 1", b"apply 1\r")])
    assert not tree.exists()
    run = json.loads(subprocess.check_output([wb, "history", "--json"], cwd=repo, env=env))[0]
    terminal(["undo"], [(b"to review", b"\r"), (b"Type undo", b"\r")], code=1)
    assert not tree.exists()
    terminal(["undo", run["id"]], [(b"Type undo", ("undo " + run["id"] + "\r").encode())])
    assert tree.is_dir()
    terminal(["."], [(b"Space", b" \r"), (b"Type apply 1", b"apply 1\r")])
    assert not tree.exists()
    terminal(["undo"], [(b"to review", b"\r"), (b"Type undo", b"undo\r")])
    assert tree.is_dir()
    print("PASS: keyboard, mouse, filter, resize, cancellation, move, undo picker and explicit ID")
