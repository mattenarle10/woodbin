# Move a worktree and get its ignored file back

[Watch the 16-second demo](https://woodbin-site.vercel.app/) · [MP4](media/woodbin.mp4) · [Animated preview](media/woodbin.gif) · [Recovery guide](RECOVERY.md)

The demo moves `landing` and leaves `search` with its unfinished edit. A Git lock protects `sync`. After undo, the demo prints the contents of an ignored file from `landing`.

## 1. Make a disposable project

Use a terminal with Git, `lsof`, and [Woodbin](../README.md#install) installed. Run each step in the same shell. All four checkouts live in a new temporary directory.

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
printf 'Ship the landing page on Friday.\n' > "$demo/landing/cache/note.txt"
```

## 2. Check the decisions

Compare these three commands on the same checkout.

```sh
git -C "$demo/landing" status --short
git -C "$demo/landing" status --porcelain --ignored=matching
git -C "$demo/landing" ls-files --others --ignored --exclude-standard
```

| Command | Output |
| --- | --- |
| `status --short` | No output |
| `status --porcelain --ignored=matching` | `!! cache/` |
| `ls-files --others --ignored --exclude-standard` | `cache/note.txt` |

Now check all four worktrees at once. The scan warns you about ignored files. The Git commands above show their names.

```sh
wb scan "$demo/notes"
```

| Checkout | Expected decision | Reason |
| --- | --- | --- |
| notes | Keep | Primary checkout |
| landing | Move | The tip matches `main`. The ignored note blocks Delete and purge. |
| search | Move | One tracked edit. Leave this row unchecked. |
| sync | Keep | Git lock |

If the result differs, read the reason before you continue. A shell with its working directory inside a checkout can keep it active.

## 3. Move one checkout

```sh
wb "$demo/notes"
```

Highlight `landing` and press `i`. Look for `cache/note.txt` and press `Esc` to return. Skip this check on v0.2.3.

1. Click `landing` or highlight it and press `Space`.
2. Press `M`. Check that the only selected path ends in `/landing` inside the demo directory.
3. Choose **Move 1 worktree** with `Enter`. Save the recovery ID from the terminal.

The checkout now lives under `.woodbin` beside its original location. This move frees zero bytes.

## 4. Undo the move

1. Run `wb undo` and choose the run from step 3.
2. Press `Enter` to check the original and stored paths. Press `Enter` again on **Undo run** to restore the checkout.
3. Check the files and the Git lock.

```sh
cat "$demo/landing/cache/note.txt"
cat "$demo/search/todo.md"
git -C "$demo/notes" worktree list
```

You should see the ignored note, the unfinished edit, and all four checkouts. The lock on `sync` should still be there. The demo directory remains available for inspection.

## Record a fresh demo

On macOS, run these commands in the Woodbin source directory with [uv](https://docs.astral.sh/uv/) installed.

```sh
cargo build --locked --release
uv run --script scripts/demo.py --rex
```

The recorder opens a separate Rex session in a temporary repo. It captures the terminal output and renders it in Menlo with the keys in the title bar. The video uses edited timing.

The recorder checks the ignored note, the unfinished edit, and the Git lock before it replaces the MP4 and GIF in `docs/media`. Omit `--rex` to record in a local pseudo-terminal instead.
