# /// script
# requires-python = ">=3.11"
# dependencies = ["pyte==0.8.2", "pillow==13.0.0", "imageio-ffmpeg==0.8.2"]
# ///
"""Record the real CLI in a disposable Git repo. Run from the project root on macOS."""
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

from PIL import Image, ImageDraw, ImageFont
import imageio_ffmpeg
import pyte
from workload import isolated

BIN = Path("target/release").resolve()
MEDIA = Path("docs/media")
COLS, ROWS = 96, 17
FPS = 10
MINT, FG, DIM, BG = "#66ebc1", "#f1f5fb", "#96a8bf", "#101924"
COLORS = {"cdcd00": "#ffcc79", "ff0000": "#ff9292", "ff00ff": "#d597fc",
          "000000": "#08151b", "00ffff": "#7dd9ff", "ffff00": "#ffcc79",
          "7f7f7f": "#344154", "e5e5e5": "#c0cede", "00ff00": MINT, "green": MINT, "brightgreen": MINT, "cyan": "#7dd9ff",
          "brightcyan": "#7dd9ff", "yellow": "#ffcc79", "brightyellow": "#ffcc79",
          "black": "#08151b", "white": FG, "brightblack": "#344154",
          "brown": "#ffcc79", "red": "#ff9292"}


def font(size, bold=False):
    return ImageFont.truetype("/System/Library/Fonts/Menlo.ttc", size, index=int(bold))


MONO = [font(20, b) for b in [False, True]]
TITLE = font(27, True)
LABEL = font(20, True)
CELL = round(MONO[0].getlength("M"))


def render(screen, step, title, key, hint):
    frame = Image.new("RGB", (1280, 720), "#080f19")
    draw = ImageDraw.Draw(frame)
    draw.text((48, 54), "woodbin", MINT, font=TITLE, anchor="lm")
    draw.text((194, 54), "/", DIM, font=TITLE, anchor="lm")
    draw.text((236, 54), title, FG, font=TITLE, anchor="lm")
    draw.text((1232, 54), f"{step} / 4", DIM, font=LABEL, anchor="rm")
    draw.rounded_rectangle((36, 104, 1244, 608), 14, BG, "#263547", 2)
    lines = screen.display
    origin = (1280 - COLS * CELL) // 2
    for y in range(ROWS):
        for x, cell in screen.buffer[y].items():
            px, py = origin + x * CELL, 118 + y * 28
            if cell.bg != "default":
                draw.rectangle((px, py, px + CELL - 1, py + 27), COLORS.get(cell.bg, "#344154"))
            if cell.data.strip():
                color = COLORS.get(cell.fg, FG)
                if lines[y].startswith("$ ") or "This ignored file came back" in lines[y]:
                    color = MINT
                if cell.data in ("█", "▀", "▄"):
                    top = py + (14 if cell.data == "▄" else 0)
                    bottom = py + (13 if cell.data == "▀" else 27)
                    draw.rectangle((px, top, px + CELL - 1, bottom), color)
                else:
                    draw.text((px, py + 21), cell.data, color, font=MONO[cell.bold], anchor="ls")
    if not screen.cursor.hidden:
        x, y = origin + screen.cursor.x * CELL, 118 + screen.cursor.y * 28
        draw.rectangle((x, y+2, x+2, y+24), MINT)
    right = 82 + round(LABEL.getlength(key))
    draw.rounded_rectangle((48, 641, right, 685), 7, "#173632", "#32655b")
    draw.text((65, 662), key, MINT, font=LABEL, anchor="lm")
    draw.text((right + 24, 662), hint, FG, font=MONO[0], anchor="lm")
    return frame


def record(base, video):
    repo = base / "notes"
    repo.mkdir()
    env = isolated(base)
    env.pop("NO_COLOR", None)
    env["CLICOLOR_FORCE"] = "1"
    env.update(PATH=str(BIN) + os.pathsep + env["PATH"], TERM="xterm-256color",
               PS1="$ ", ENV="/dev/null", LANG="en_US.UTF-8")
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
    proof.write_text("This ignored file came back with the worktree.\n")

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
            stream.feed(data)
            if needle in "\n".join(screen.display):
                return

    def hold(ticks):
        image = render(screen, *caption)
        pixels = image.tobytes()
        for _ in range(ticks):
            video.send(pixels)

    def enter(text, chunk=4):
        for i in range(0, len(text), chunk):
            os.write(master, text[i:i+chunk].encode())
            wait_for(text[:i+chunk])
            hold(1)
        hold(5)
        os.write(master, b"\r")

    try:
        caption = (1, "Pick a worktree", "wb", "Open the picker in a Git repository.")
        wait_for("$ ")
        enter("wb")
        wait_for("Space select")
        assert "Locked" in "\n".join(screen.display)
        assert "Includes ignored files" in "\n".join(screen.display[3:12])
        hold(24)
        caption = (2, "Move landing with its ignored files", "Space", "Select landing. Leave search and sync alone.")
        os.write(master, b" ")
        wait_for("M Move")
        hold(25)
        os.write(master, b"m")
        wait_for("Move 1 worktree")
        caption = (2, "Check the path", "Enter", "Check the path. Press Enter to move the worktree.")
        hold(23)
        os.write(master, b"\r")
        wait_for("Run wb undo")
        assert not proof.parent.parent.exists()
        run = json.loads(subprocess.check_output([BIN / "wb", "history", "--json"], env=env, cwd=repo))[0]
        assert run["entries"][0]["state"] == "Done"
        caption = (3, "Bring it back", "wb undo", "Choose a run from history.")
        hold(14)
        enter("wb undo")
        wait_for("Enter review")
        assert run["id"] in "\n".join(screen.display)
        hold(20)
        os.write(master, b"\r")
        wait_for("Undo run")
        caption = (3, "Restore landing", "Enter", "Check both paths. Press Enter to restore.")
        hold(20)
        os.write(master, b"\r")
        wait_for("Undone")
        hold(10)
        assert proof.read_text().startswith("This ignored")
        caption = (4, "The ignored file is back", "cat", "Read the note in its original folder.")
        enter("cat ../landing/cache/note.txt")
        wait_for("This ignored file came back")
        assert (base / "search/todo.md").read_text() == "Unfinished edit\n"
        assert (base / "sync").is_dir()
        hold(32)
    finally:
        os.close(master)
        os.waitpid(pid, 0)


def main():
    MEDIA.mkdir(parents=True, exist_ok=True)
    movie = MEDIA / "woodbin.mp4"
    video = imageio_ffmpeg.write_frames(str(movie), (1280, 720), fps=FPS, codec="libx264",
                                       quality=8, output_params=["-movflags", "+faststart"])
    video.send(None)
    try:
        with tempfile.TemporaryDirectory(prefix="wb-", dir="/tmp") as tmp:
            record(Path(tmp).resolve(), video)
    finally:
        video.close()
    subprocess.run([imageio_ffmpeg.get_ffmpeg_exe(), "-loglevel", "error", "-y", "-i", str(movie),
                    "-filter_complex", "fps=10,scale=1024:-1:flags=lanczos,split[a][b];"
                    "[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=none",
                    "-loop", "0", str(MEDIA / "woodbin.gif")], check=True)


if __name__ == "__main__":
    main()
