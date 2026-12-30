# Woodbin

A Rust CLI for Git worktree and local branch cleanup on macOS and Linux. Move a checkout aside with `wb clean`. Get it back with `wb undo`.

[![Woodbin tests](https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml/badge.svg)](https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml) · [MIT](LICENSE) · [Recovery](docs/RECOVERY.md) · [Benchmarks](BENCHMARKS.md)

![Woodbin moves a worktree containing an ignored file, leaves two protected checkouts alone and restores the file with undo.](docs/media/woodbin.gif)

[Watch the 19-second video](docs/media/woodbin.mp4) · [Try it in a disposable repo](docs/DEMO.md)

**0.2 preview.** Use `wb` or `woodbin`. Start with an offline scan. Test recovery in a disposable repo before relying on it for real work.

## Start here

You need Rust 1.95 or later to build, a recent Git with `--no-lazy-fetch`, and `lsof` for active checkout checks. Use trusted local repositories on macOS or Linux.

```sh
cargo install --locked --git https://github.com/mattenarle10/woodbin.git woodbin
wb scan --quick .
wb scan .
```

Run the two scans inside a trusted Git repo. For a local build, run `cargo build --release --locked`. The executable is `./target/release/wb`. Check for an existing `wb` command before you install.

| Command | Result |
| --- | --- |
| `wb` | Interactive review in a terminal, read-only scan when piped |
| `wb scan --quick` | Inventory without cleanup decisions |
| `wb scan --json ~/work ~/personal` | Full local checks and a versioned report |
| `wb scan --markdown --sizes` | Logical file sizes in bytes |
| `wb clean --base origin/main` | Review against an explicit local ref |
| `wb clean --github` | Include open issues and PRs through the authenticated GitHub CLI |
| `wb history --json` | Recovery records and storage paths |
| `wb undo RUN_ID` | Restore available items in reverse order |
| `wb purge RUN_ID` | Permanently remove eligible quarantined checkouts |

## Read a report

Use `wb scan --json` in scripts. A complete scan exits with code 0. Check `schema_version` (currently 1) and `errors` before using `items`. Code 1 means the command failed or some checks did not finish. A partial report can include valid results from other folders. Code 2 indicates a command-line error.

On a terminal, the first paths appear while checks run. Wait for the decisions before selecting anything. An incomplete scan blocks the entire cleanup. With `--quick`, even a complete inventory has no cleanup decisions.

### What the scanner checks

For 32 or more linked registrations, quick inventory reads ordinary Git pointer files in parallel. An unfamiliar layout, lock or missing checkout sends the whole list back to Git. Cleanup always uses Git's worktree list.

For small [version 2 indexes](https://git-scm.com/docs/gitformat-index) with ordinary entries, the preview can check flags without starting another process. Git still checks working files. Woodbin repeats the index check through Git before a change.

A child command can return up to 64 MiB of output. The time limit is 15 seconds for `lsof`, 60 seconds for normal Git and GitHub calls, and 15 minutes for bundle and recovery operations.

## Review a cleanup

1. Open `wb clean` in a repo or pass one or more project folders.
2. Switch views with `Tab`. You can filter with `/`, move with `j` or `k`, and open history with `h`.
3. Select each item with `Space`. All boxes start empty.
4. Review the exact paths and tips with `Enter`. Type the displayed confirmation to apply. Press `q` in the list to quit.

| Decision | Meaning |
| --- | --- |
| Keep | Protected, busy, or missing evidence |
| Inventory | No safety checks yet |
| Move | Move a clean checkout after verifying integration |
| Archive | Preserve one missing checkout's registration and index |
| Delete | Back up a local branch, test recovery, then remove its ref |
| Unmerged | Review one unmerged branch with a separate confirmation |

## What stays on disk

**Quarantine frees zero bytes.** A moved worktree still holds its branch and files. Its private folder sits under `.woodbin` beside the original checkout. Ignored files travel with it and block permanent removal. Size estimates include logical file lengths. They cannot predict physical savings from shared blocks or hard links.

You can find each archived registration under `woodbin/` in the shared Git directory. Only selected entries go into the archive. A missing path can still have staged files.

The state directory is `$XDG_STATE_HOME/woodbin`, or `~/.local/state/woodbin` by default. Each private run directory contains a journal and one self-contained bundle per repository with selected branches. Woodbin restores the bundle into an empty repo and checks every tip before branch deletion. Your branch configuration stays in place. Bundles preserve commit history. They omit the original reflog.

Journals contain private paths. Bundles can contain the entire history of a project. You still have the branch backups and registration archives after a purge.

## Boundaries

- The default base is the local `origin/HEAD` target, then local `main` or `master`. Remote-tracking refs can be stale. Woodbin does not fetch from remotes.
- A workspace scan stops at each checkout and follows Git's registration list. An explicit checkout also includes its parent folder for sibling worktrees. Paths outside the selected area stay protected.
- The optional `--github` check uses `gh` to read issue and PR metadata. Woodbin compares numbers in paths and branch names with open issue numbers. A merged PR needs a matching repo, branch, base, and exact tip. A failed lookup blocks cleanup.
- Woodbin checks visible working directories for the current user. Stop active builds, editors, and agents before cleanup. Another process can change files between a check and a Git command.
- Git filters can run local programs. Only inspect repositories you trust. Unknown Git state, hidden index flags, submodules, and unsupported paths can prevent cleanup.

## Recovery

[Recover an interrupted run or inspect a branch bundle](docs/RECOVERY.md)

Woodbin writes the plan to `run.json` and saves each transition in `state-N.json`. Keep these files together. Use `wb history` for current status. Version 0.2 can read 0.1 journals. Older builds cannot read the new transitions.

1. Run `wb history` to locate the run ID and storage paths.
2. Run `wb undo RUN_ID`. Woodbin refuses to overwrite an occupied path or branch.
3. After an interruption, check the pending entry against `git worktree list --porcelain` and the stored path. If the paths disagree, preserve both copies for manual review.

You can recover a branch independently with `git bundle verify /path/to/backup.bundle` and `git fetch /path/to/backup.bundle refs/heads/topic:refs/heads/recovered-topic`. Choose an unused destination branch.

## Claude Code and Codex

[Codex](.agents/skills/woodbin/SKILL.md) · [Claude Code](.claude/skills/woodbin/SKILL.md)

To use one in another project, copy its `woodbin` folder into that project's matching skills directory. Invoke `$woodbin` in Codex or `/woodbin` in Claude Code. You keep control of terminal confirmations.

[Benchmarks](BENCHMARKS.md) · [Roadmap](ROADMAP.md) · [Contributing](CONTRIBUTING.md) · [MIT license](LICENSE)
