# Recover a Woodbin run

Use `wb history` to find the run ID. Match the repo, original path and storage path before you act. A single run can cover several repositories.

## Which data can I recover?

| Action | What remains | What undo does |
| --- | --- | --- |
| Move | A registered checkout under a sibling `.woodbin` folder | Moves it back if the original path is free |
| Archive | The registration and index under the shared Git directory | Restores the registration. Missing working files stay missing. |
| Delete or Unmerged | A verified Git bundle for the selected branches in that repo | Restores the original tip under the original name if free |
| Purge | The journal, branch backups and archived registrations | Skips permanently removed checkouts |

**Never purge a checkout you still need.** Undo cannot bring its files back after a successful purge. Ignored files block purge. Quarantine alone frees no space.

## A cleanup stopped halfway

1. Stop builds and other cleanup sessions. Leave every copy in place.
2. Run `wb history`. Use `wb history --json` for exact states and saved object IDs. Keep this output private.
3. In the affected repo, compare `git worktree list --porcelain` and `git branch --list` with the journal. Check the original and stored paths.
4. If the paths and tips agree, run `wb undo RUN_ID`. Review the entire run before you confirm. Woodbin tries entries in reverse order.
5. Check history again. If a path or branch now belongs to different work, preserve both versions and resolve the conflict separately.

| Journal state | Meaning |
| --- | --- |
| Planned | Woodbin recorded the selection. It has not started the change. |
| Pending | Cleanup may have stopped on either side of the Git operation. |
| Done | The change completed. |
| UndoPending or PurgePending | Recovery or removal may have stopped midway. |
| Undone or Purged | The entry has reached its final state. |

The private state directory is `$XDG_STATE_HOME/woodbin` or `~/.local/state/woodbin`. Keep `run.json`, `state-N.json` and bundle files together. Avoid hand-editing them. If Woodbin cannot reconcile an entry, preserve the directory before investigating.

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
