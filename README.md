<p align="right"><strong>macOS</strong> · <strong>Linux</strong></p>

<h1 align="center">🪵 Woodbin</h1>

<p align="center"><strong>Find large Git worktrees, move old checkouts, and delete merged branches.</strong></p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#cleanup">Cleanup</a> ·
  <a href="docs/RECOVERY.md">Undo</a> ·
  <a href="#codex-and-claude-code">Agent skills</a> ·
  <a href="docs/media/woodbin.mp4">Watch the demo</a>
</p>

<p align="center">
  <a href="https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml"><img src="https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml/badge.svg" alt="Test and package"></a>
  <img src="https://img.shields.io/badge/preview-0.2.2-207a65" alt="Preview 0.2.2">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3978bf" alt="MIT license"></a>
</p>

[![Move a worktree and restore its ignored note with wb undo](docs/media/woodbin.gif)](docs/DEMO.md)

## Install

```sh
cargo install --locked --git https://github.com/mattenarle10/woodbin.git woodbin
```

You’ll need Rust 1.95 or newer, Git with `--no-lazy-fetch`, and `lsof`. The installer adds `wb` and `woodbin`.

## Cleanup

| Command | What you get |
| --- | --- |
| `wb` | Pick worktrees and branches in the current repo. |
| `wb ~/projects` | Review several repos at once. |
| `wb analyze` | List the ten largest measured worktrees. |
| `wb undo` | Restore a previous selection. |

1. Press `Tab` to switch lists. Use `/` to filter.
2. Click a checkbox or press `Space`. Use `a` for the current list or `Shift+A` for all tabs. Use `x` to clear the selection.
3. Press `Enter` to review. Check the paths, then press `Enter` again to confirm. Press `Esc` to go back.

Bulk selection skips protected rows and unmerged branches. Review unmerged branches one at a time. With a filter active, `a` selects only matches. Clear the filter before using `Shift+A`.

**Move** keeps the entire worktree in a nearby `.woodbin` folder, including your edits and ignored files. **Delete** removes a local branch after Woodbin verifies its backup. **Archive** saves the Git records for a missing folder.

**Moving files frees no disk space.** `wb analyze` reports file sizes. Only `wb purge RUN_ID` permanently deletes eligible moved worktrees. Woodbin blocks this if ignored files remain or you moved the worktree with edits.

[Try a disposable repo](docs/DEMO.md) · [Recover a run](docs/RECOVERY.md)

<details>
<summary>More commands and safety checks</summary>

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

### Before cleanup

- The default scan works offline. Woodbin checks the local `origin/HEAD` target, then `main` or `master`. Tracking refs can be stale. Fetch separately if you need fresh refs.
- With `--github`, Woodbin compares numbers in paths and branch names with open issue numbers. A merged pull request counts only if the repo, branch, base, and exact tip match. A failed lookup blocks cleanup.
- A workspace scan stops at each checkout and reads its registrations. Woodbin skips the empty Git marker in a tagged uv source cache. An explicit checkout includes its siblings. Other paths stay protected.
- Stop active builds and editors. Woodbin checks visible working directories for your user, but another process can change files during cleanup. Git filters can run local programs.
- Keep journals and bundles private. They can contain local paths and complete project history. See [recovery](docs/RECOVERY.md) for storage locations and interruption handling.

</details>

## Codex and Claude Code

Run `wb skills install` once to add both skills to your account. The installer uses the files bundled in the CLI and preserves existing customizations.

| Agent | Install just this skill | Run a read-only review |
| --- | --- | --- |
| [Codex](.agents/skills/woodbin/SKILL.md) | `wb skills install codex` | `$woodbin` |
| [Claude Code](.claude/skills/woodbin/SKILL.md) | `wb skills install claude` | `/woodbin` |

For a project install, run `wb skills install --project` from the project root. Both agents report what they find. You select and confirm changes in your terminal.

[Benchmarks](BENCHMARKS.md) · [Build and test](CONTRIBUTING.md) · [Roadmap](ROADMAP.md)
