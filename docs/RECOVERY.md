# Recover a Woodbin run

Run `wb undo` to choose a run. Press `Enter` to review the changes. Check every path before you choose **Undo run**. One run can span several repos.

If you already have the ID, use `wb undo RUN_ID` and type the full confirmation. Use `wb purge RUN_ID` to permanently remove eligible worktrees from an earlier move.

## Which data can I recover?

| Action | What remains | What undo does |
| --- | --- | --- |
| Move | A registered checkout under a sibling `.woodbin` folder | Moves it back if the original path is free |
| Archive | The registration and index under the shared Git directory | Restores the registration. Missing working files stay missing. |
| Delete branch | A verified Git bundle for the selected branches in that repo | Restores the original tip under the original name if free |
| Delete worktree or purge | The journal, branch backups, and archived registrations | Skips permanently removed checkouts |

**Never purge a checkout you still need.** Undo cannot bring its files back after a successful purge. Ignored files block purge. If you moved a checkout with edits, Woodbin blocks purge for that run even if you later clean the checkout. Restore it first. Moved files still take up disk space.

## Why does purge say `ignored files remain`?

1. Run `wb history` and find the stored path for that move.
2. Run `git -C "/path/to/stored/worktree" ls-files --others --ignored --exclude-standard` with that path. Keep the output private.
3. If you need a file or are unsure, use `wb undo` to restore the checkout. Even a build folder can contain a local note.

## If cleanup stops halfway

1. Stop builds and other cleanup sessions. Leave every copy in place.
2. Run `wb history`. Use `wb history --json` for exact states and saved object IDs. Keep this output private.
3. In the affected repo, compare `git worktree list --porcelain` and `git branch --list` with the journal. Check the original and stored paths.
4. If the paths and tips agree, run `wb undo RUN_ID`. Review the entire run before you confirm. Woodbin tries entries in reverse order.
5. Check history again. If a path or branch now belongs to different work, preserve both versions and resolve the conflict separately.

| Journal state | Meaning |
| --- | --- |
| Planned | Woodbin recorded the selection. It has not started the change. |
| Pending | Check Git to see whether the operation finished. |
| Done | The change completed. |
| UndoPending or PurgePending | Recovery or removal may have stopped midway. |
| Undone or Purged | Woodbin restored the item or permanently removed the checkout. |

The private state directory is `$XDG_STATE_HOME/woodbin` or `~/.local/state/woodbin`. Keep `run.json`, `state-N.json`, and bundle files together. Version 0.2 reads 0.1 journals. Older builds cannot read the newer state files. Avoid hand-editing them. If Woodbin cannot reconcile an entry, preserve the directory before investigating.

## Inspect a branch backup independently

Run these commands inside the original repo. Substitute the bundle path from history. The first two commands inspect the backup.

```sh
git bundle verify /path/to/backup.bundle
git bundle list-heads /path/to/backup.bundle
```

To recover `topic` under a different name, choose an unused name first. This example aborts if the destination already exists or Git cannot read the local refs.

```sh
git fetch --no-tags /path/to/backup.bundle refs/heads/topic &&
  git branch recovered-topic FETCH_HEAD
```

Compare `git rev-parse recovered-topic` with the journal's original object ID. The bundle preserves commit history. It cannot reconstruct uncommitted files or the original reflog.

[Back to Woodbin](../README.md)
