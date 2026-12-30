<h1 align="center">🪵 Woodbin</h1>

<p align="center">
  <strong>Clean up Git worktrees and local branches. Bring them back with <code>wb undo</code>.</strong>
</p>

<p align="center">
  <a href="https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml"><img src="https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml/badge.svg" alt="Test and package"></a>
  &nbsp;·&nbsp; <a href="LICENSE">MIT</a> &nbsp;·&nbsp; macOS and Linux &nbsp;·&nbsp; 0.2.1 preview
</p>

<p align="center">
  <a href="#start-here">Install</a> &nbsp;·&nbsp;
  <a href="docs/media/woodbin.mp4">Watch the demo</a> &nbsp;·&nbsp;
  <a href="#codex-and-claude-code">Agent skills</a> &nbsp;·&nbsp;
  <a href="docs/RECOVERY.md">Recovery</a>
</p>

## Start here

You'll need Rust 1.95 or newer, Git with `--no-lazy-fetch`, and `lsof`. The installer adds `wb` and `woodbin`. Check for a name conflict with `command -v wb` first.

```sh
cargo install --locked --git https://github.com/mattenarle10/woodbin.git woodbin
wb
```

Run `wb` inside a trusted repo or point it at a folder with `wb ~/projects`.

![Woodbin moves a linked checkout, restores it, and prints the ignored note from its original folder.](docs/media/woodbin.gif)

[Try the demo in a temporary repo](docs/DEMO.md)

## Pick and review

1. Use `Tab` to switch between worktrees, branches, and missing checkouts. Press `/` to filter.
2. Click a checkbox or press `Space`. If you see a dash, check the **Reason** column to find out why the row is protected.
3. Press `Enter` to review the selection. Check the names, paths, and warnings.
4. Click the action button or press `Enter` to confirm the highlighted choice. Press `Esc` to go back. Use `q` to quit the picker.

To undo a change, run `wb undo`. Check all paths in the selected run before you confirm. A single run can include several repositories.

## What changes?

| Choice | Result |
| --- | --- |
| Keep | The item stays put. The picker shows why. |
| Move | The checkout moves into a sibling `.woodbin` folder with its ignored files. |
| Move ! | Woodbin moves the checkout with its staged changes, working files, and untracked files. You can undo the move. Purge stays blocked for that run. |
| Archive | Woodbin saves a missing checkout's registration and index in the shared Git directory. |
| Delete | Woodbin tests a backup in an empty repo before deleting the local branch. |
| Unmerged | Review one branch at a time. The default is **Back**. Press `→` to highlight **Delete unmerged**. |

**A moved checkout still uses the same disk space.** Only `wb purge RUN_ID` removes a quarantined checkout permanently. Ignored files block purge. Branch backups and archived registrations stay on disk.

## Other commands

| Command | Purpose |
| --- | --- |
| `wb scan` | Read the decisions without opening the picker. |
| `wb --quick` | List worktrees and branches without safety checks. |
| `wb --sizes` | Show logical file sizes in the picker. |
| `wb --base origin/main` | Choose a local ref for the merge check. |
| `wb --github` | Ask the signed-in GitHub CLI to check issues and pull requests. |
| `wb update` | Check GitHub for a newer stable release and get a download link. |
| `wb history` | Find run IDs and saved paths. Press `h` in the picker for history. |

`wb clean` still opens the picker. Piped output from `wb` is read-only. For scripts, use `wb scan --json` or `wb scan --markdown`. Check the exit code before using a report. JSON schema 1 includes `items` and `errors`. The optional `edits` field counts tracked changes and untracked entries. Git can group an untracked directory into one entry. A partial scan exits with code 1 and blocks cleanup. Invalid arguments exit with code 2.

## Before cleanup

- The default scan works offline. Woodbin checks the local `origin/HEAD` target, then `main` or `master`. Tracking refs can be stale. Fetch separately if you need fresh refs.
- With `--github`, Woodbin compares numbers in paths and branch names with open issue numbers. A merged pull request counts only if the repo, branch, base, and exact tip match. A failed lookup blocks cleanup.
- A workspace scan stops at each checkout and reads its registrations. Woodbin skips the empty Git marker in a tagged uv source cache. An explicit checkout includes its siblings. Other paths stay protected.
- Stop active builds and editors. Woodbin checks visible working directories for your user, but another process can change files during cleanup. Git filters can run local programs.
- Keep journals and bundles private. They can contain local paths and complete project history. See [recovery](docs/RECOVERY.md) for storage locations and interruption handling.

## Codex and Claude Code

Run `wb skills install` once to add both skills to your account. The installer uses the files bundled in the CLI and preserves existing customizations.

| Agent | Install just this skill | Run a read-only review |
| --- | --- | --- |
| [Codex](.agents/skills/woodbin/SKILL.md) | `wb skills install codex` | `$woodbin` |
| [Claude Code](.claude/skills/woodbin/SKILL.md) | `wb skills install claude` | `/woodbin` |

For a project install, run `wb skills install --project` from the project root. Both agents report what they find. You select and confirm changes in your terminal.

[Benchmarks](BENCHMARKS.md) · [Build and test](CONTRIBUTING.md) · [Roadmap](ROADMAP.md)
