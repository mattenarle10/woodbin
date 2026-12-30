# Move a worktree and get its ignored file back

[Watch the 19-second recording](media/woodbin.mp4) · [Animated preview](media/woodbin.gif) · [Recovery guide](RECOVERY.md)

In the recording, `landing` has one ignored file, `search` has an unfinished edit and `sync` is locked. Woodbin offers to move only `landing`. The ignored file travels with the checkout. You can read it again after undo.

## 1. Make a disposable project

Use a terminal with Git, `lsof` and [Woodbin](../README.md#start-here) installed. Run each step in the same shell. The example creates a new temporary directory. It leaves your existing repos alone.

```sh
demo=$(mktemp -d)
git init -q -b main "$demo/notes"
printf 'cache/\n' > "$demo/notes/.gitignore"
printf 'Ship notes.\n' > "$demo/notes/todo.md"
git -C "$demo/notes" add .gitignore todo.md
git -C "$demo/notes" -c user.name=Demo -c user.email=demo@example.invalid \
  -c commit.gpgsign=false commit -qm "Start the example"
for branch in landing search sync; do
  git -C "$demo/notes" worktree add -q -b "$branch" "$demo/$branch"
done
git -C "$demo/notes" worktree lock "$demo/sync"
printf 'Unfinished edit\n' > "$demo/search/todo.md"
mkdir "$demo/landing/cache"
printf 'This ignored file came back with the worktree.\n' > "$demo/landing/cache/note.txt"
```

## 2. Check the decisions

```sh
wb scan "$demo/notes"
```

| Checkout | Expected decision | Reason |
| --- | --- | --- |
| notes | Keep | Primary checkout |
| landing | Move | Integrated tip and one ignored file. Purge stays blocked. |
| search | Keep | Tracked edit |
| sync | Keep | Git lock |

If the result differs, read the reason before you continue. A shell with its working directory inside a checkout can keep it active.

## 3. Move one checkout

```sh
wb clean "$demo/notes"
```

1. Highlight `landing` and press `Space`.
2. Press `Enter`. Check that the only selected path ends in `/landing` inside the demo directory.
3. Type `apply 1` to confirm. Save the recovery ID from the terminal.

The checkout now lives under `.woodbin` beside its original location. This move frees zero bytes.

## 4. Undo the move

Run `wb undo RUN_ID` with the ID from step 3. Verify the path and type the confirmation shown by Woodbin. If you lost the ID, use `wb history` to find it.

```sh
cat "$demo/landing/cache/note.txt"
cat "$demo/search/todo.md"
git -C "$demo/notes" worktree list
```

You should see the ignored note, the unfinished edit and all four checkouts. The lock on `sync` should still be there. The demo directory remains available for inspection.

## Record a fresh demo

On macOS, run these commands in the Woodbin source directory with [uv](https://docs.astral.sh/uv/) installed.

```sh
cargo build --locked --release
uv run --script scripts/demo.py
```

The script runs the release binary in a temporary Git repo through a pseudo-terminal. It records the review, confirmation and undo. It renders the captured text with captions and pauses for readability. It replaces both files in `docs/media`. It checks the restored note and verifies that the other checkouts remain in place.
