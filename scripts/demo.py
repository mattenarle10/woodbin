# /// script
# requires-python = ">=3.11"
# dependencies = ["pyte==0.8.2", "pillow==13.0.0", "imageio-ffmpeg==0.8.2"]
# ///
"""Record the real CLI in a disposable Git repo. Run from the project root on macOS."""
import argparse
import codecs
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import tempfile
import termios
import time

from PIL import Image, ImageDraw, ImageFilter, ImageFont
import imageio_ffmpeg
import pyte
from workload import isolated

BIN = Path("target/release").resolve()
MEDIA = Path("docs/media")
COLS, ROWS = 72, 15
FPS = 10
SIZE = (1600, 960)
BG, FG, MINT = "#191b20", "#f4f4f1", "#84e1bc"
COLORS = {
    "000000": BG, "black": BG, "ffffff": FG, "white": FG,
    "7f7f7f": "#3b424c", "brightblack": "#3b424c",
    "e5e5e5": "#bac1cc", "cdcd00": "#ffcb80", "brown": "#ffcb80",
    "ffff00": "#ffcb80", "yellow": "#ffcb80", "ff0000": "#ff8887",
    "00ffff": MINT, "brightcyan": MINT, "00ff00": MINT, "brightgreen": MINT,
}
MONO = [ImageFont.truetype("/System/Library/Fonts/Menlo.ttc", 33, index=i) for i in (0, 1)]
LABEL = ImageFont.truetype("/System/Library/Fonts/Menlo.ttc", 26)
CELL = round(MONO[0].getlength("M"))


def terminal():
    canvas = Image.new("RGB", SIZE, "#b4d4c3")
    shade = Image.new("L", SIZE)
    ImageDraw.Draw(shade).rounded_rectangle((60, 78, 1540, 930), 32, 116)
    canvas.paste("#17362d", mask=shade.filter(ImageFilter.GaussianBlur(28)),
                 box=(0, 0, *SIZE))
    draw = ImageDraw.Draw(canvas)
    draw.rounded_rectangle((48, 46, 1552, 906), 26, BG, "#303634", 2)
    for x, color in zip((94, 133, 172), ("#ff605c", "#ffbd44", "#00ca4e")):
        draw.ellipse((x - 12, 80, x + 12, 104), color)
    draw.text((800, 91), "woodbin  /  notes", "#bdc5ca", font=LABEL, anchor="mm")
    draw.line((50, 136, 1550, 136), fill="#36393e", width=2)
    return canvas


CHROME = terminal()


def render(screen, key):
    frame = CHROME.copy()
    draw = ImageDraw.Draw(frame)
    if key:
        width = round(LABEL.getlength(key)) + 40
        draw.rounded_rectangle((1512 - width, 67, 1512, 115), 10, "#30363b", "#4b5458", 2)
        draw.text((1492, 90), key, FG, font=LABEL, anchor="rm")
    for row, line in enumerate(screen.display):
        y = 162 + row * 48
        for col, cell in screen.buffer[row].items():
            x = (SIZE[0] - COLS * CELL) // 2 + col * CELL
            if cell.bg != "default":
                draw.rectangle((x, y, x + CELL - 1, y + 47), COLORS.get(cell.bg, "#3b424c"))
            if not cell.data.strip():
                continue
            fg = COLORS.get(cell.fg, FG)
            if line.startswith(("❯", "Ship the landing", "  Undone")):
                fg = MINT
            if cell.data == "─":
                draw.line((x, y + 24, x + CELL, y + 24), fill="#454b51", width=2)
            else:
                draw.text((x, y + 35), cell.data, fg, font=MONO[cell.bold], anchor="ls")
    return frame


def fixture(base):
    repo = base / "notes"
    repo.mkdir()
    env = isolated(base)
    env.pop("NO_COLOR", None)
    env["CLICOLOR_FORCE"] = "1"
    env.update(PATH=str(BIN) + ":/usr/bin:/bin:/usr/sbin:/sbin", TERM="xterm-256color",
               PS1="❯ ", ENV="/dev/null", LANG="en_US.UTF-8")
    assert (BIN / "wb").is_file()

    def git(*args):
        subprocess.run(["git", *args], cwd=repo, env=env, check=True, capture_output=True)

    git("init", "-q", "-b", "main")
    (repo / ".gitignore").write_text("cache/\n")
    (repo / "todo.md").write_text("Ship notes.\n")
    git("add", ".")
    git("-c", "user.name=Demo", "-c", "user.email=demo@example.invalid", "commit", "-qm", "start")
    for name in ["landing", "search", "sync"]:
        git("worktree", "add", "-q", "-b", name, base / name)
    git("worktree", "lock", base / "sync")
    (base / "search/todo.md").write_text("Unfinished edit\n")
    proof = base / "landing/cache/note.txt"
    proof.parent.mkdir()
    proof.write_text("Ship the landing page on Friday.\n")
    git("-C", str(base / "landing"), "check-ignore", "-q", "cache/note.txt")
    return repo, env, proof


def local_terminal(repo, env, play):
    pid, master = pty.fork()
    if pid == 0:
        os.chdir(repo)
        fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        os.execve("/bin/sh", ["sh", "-i"], env)

    screen = pyte.Screen(COLS, ROWS)
    stream = pyte.Stream(screen)
    decoder = codecs.getincrementaldecoder("utf-8")()

    def wait_for(needle):
        deadline = time.monotonic() + 15
        while True:
            if time.monotonic() > deadline:
                raise TimeoutError((needle, screen.display))
            if not select.select([master], [], [], 0.05)[0]:
                continue
            data = decoder.decode(os.read(master, 16384))
            for switch in ("\x1b[?1049h", "\x1b[?1049l"):
                if switch in data:
                    screen.reset()
                    data = data.split(switch)[-1]
            if not data:
                continue
            stream.feed(data)
            if needle in "\n".join(screen.display):
                return screen

    try:
        play(lambda keys: os.write(master, keys.encode()), wait_for)
    finally:
        os.close(master)
        os.waitpid(pid, 0)


def rex_terminal(repo, env, play):
    def rex(*args):
        return subprocess.check_output(["rex", *args], timeout=15).decode()

    # Only pass the fixture environment to Rex. Never copy login credentials.
    names = ("PATH", "HOME", "TERM", "LANG", "PS1", "XDG_STATE_HOME",
             "GIT_CONFIG_GLOBAL", "GIT_CONFIG_NOSYSTEM", "CLICOLOR_FORCE")
    session = json.loads(rex(
        "new", "woodbin-demo", "--json", "--shell=none", "-c", str(repo),
        "--", "/usr/bin/env", "-i", *(f"{name}={env[name]}" for name in names),
        "/bin/sh", "-i",
    ))
    block = session["initial_windows"][0]["block_ids"][0]
    target = ["-s", session["session_id"], "-b", block]

    def send(keys):
        rex("send", *target, keys)

    def wait_for(needle):
        deadline = time.monotonic() + 15
        while True:
            data = rex("capture", *target, "--trim", "--format=vt")
            screen = pyte.Screen(COLS, ROWS)
            pyte.Stream(screen).feed(data.rstrip("\r\n"))
            if needle in "\n".join(screen.display):
                return screen
            if time.monotonic() > deadline:
                raise TimeoutError((needle, screen.display))
            time.sleep(0.08)

    try:
        wait_for("❯")
        send(f"stty rows {ROWS} cols {COLS}; stty size\r")
        wait_for(f"{ROWS} {COLS}")
        send(r'printf "\033[2J\033[3J\033[H"' + "\r")
        play(send, wait_for)
    finally:
        send("\x03")
        time.sleep(0.2)
        send("exit\r")


def record(base, video, backend):
    repo, env, proof = fixture(base)

    def play(send, wait_for):
        def show(needle, ticks, key=""):
            screen = wait_for(needle)
            text = "\n".join(screen.display)
            if "/Users/" in text:
                raise ValueError("Unexpected home directory in demo")
            pixels = render(screen, key).tobytes()
            for _ in range(ticks):
                video.send(pixels)
            return text

        def type_command(command, chunk):
            for i in range(0, len(command), chunk):
                send(command[i:i + chunk])
                show("❯ " + command[:i + chunk], 5 if i + chunk >= len(command) else 1)
            send("\r")

        wait_for("❯")
        send("wb\r")
        picker = show("Space select", 18, "wb")
        assert "Locked" in picker and "Ignored files" in picker
        send(" ")
        show("M Move", 15, "Space")
        send("m")
        show("Move 1 worktree", 21, "M")
        send("\r")
        show("Run wb undo", 15, "Enter")
        assert not proof.parent.parent.exists()
        run = json.loads(subprocess.check_output(
            [BIN / "wb", "history", "--json"], env=env, cwd=repo
        ))[0]
        assert run["entries"][0]["state"] == "Done"
        type_command("wb undo", 1)
        history = show("Enter review", 12, "wb undo")
        assert run["id"] in history
        send("\r")
        show("Undo run", 16, "Enter")
        send("\r")
        show("Undone", 9, "Enter")
        type_command("cat ../landing/cache/note.txt", 4)
        show("Ship the landing page on Friday.", 31)
        assert proof.read_text() == "Ship the landing page on Friday.\n"
        assert (base / "search/todo.md").read_text() == "Unfinished edit\n"
        assert "locked" in subprocess.check_output(
            ["git", "worktree", "list", "--porcelain"], cwd=repo, env=env, text=True
        )

    backend(repo, env, play)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rex", action="store_true", help="Capture a new, isolated Rex session")
    args = parser.parse_args()
    MEDIA.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="wb-", dir="/tmp") as tmp:
        base = Path(tmp).resolve()
        movie = base / "woodbin.mp4"
        preview = base / "woodbin.gif"
        video = imageio_ffmpeg.write_frames(
            str(movie), SIZE, fps=FPS, codec="libx264", quality=9,
            output_params=["-movflags", "+faststart"],
        )
        video.send(None)
        try:
            record(base, video, rex_terminal if args.rex else local_terminal)
        finally:
            video.close()
        subprocess.run([
            imageio_ffmpeg.get_ffmpeg_exe(), "-loglevel", "error", "-i", str(movie),
            "-filter_complex", "fps=10,scale=1120:-1:flags=lanczos,split[a][b];"
            "[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=none",
            "-loop", "0", str(preview),
        ], check=True)
        for source in (movie, preview):
            (MEDIA / source.name).write_bytes(source.read_bytes())


if __name__ == "__main__":
    main()
