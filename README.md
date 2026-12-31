<p align="right"><strong>macOS</strong> · <strong>Linux</strong></p>

<h1 align="center">🪵 Woodbin</h1>

<p align="center"><strong>Find large Git worktrees, move old checkouts, and delete merged branches.</strong></p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#cleanup">Cleanup</a> ·
  <a href="docs/RECOVERY.md">Undo</a> ·
  <a href="#codex-and-claude-code">Agent skills</a> ·
  <a href="https://woodbin-site.vercel.app/">Watch the 16-second demo</a>
</p>

<p align="center">
  <a href="https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml"><img src="https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml/badge.svg" alt="Test and package"></a>
  <img src="https://img.shields.io/badge/preview-0.2.4-207a65" alt="Preview 0.2.4">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3978bf" alt="MIT license"></a>
</p>

[![Move a worktree and restore its ignored note with wb undo](docs/media/woodbin.gif)](docs/DEMO.md)

## Install

[Copy an install command](https://woodbin-site.vercel.app/#install) or use Homebrew below.

### Homebrew

```sh
brew install mattenarle10/tap/woodbin
wb scan
```

### Other ways to run Woodbin

| Method | Command |
| --- | --- |
| Run with npx | `npx github:mattenarle10/woodbin` |
| Install with Cargo | `cargo install --locked --git https://github.com/mattenarle10/woodbin.git woodbin` |

Use Rust 1.95 or newer for Cargo and npx. The first npx run builds Woodbin from source. You’ll need Git with `--no-lazy-fetch` and `lsof`.

### Codex and Claude Code

Install `wb` with Homebrew or Cargo first. To add both skills to your account, run this command.

```sh
wb skills install
```

| Agent | Install one skill | Start a review |
| --- | --- | --- |
| [Codex](.agents/skills/woodbin/SKILL.md) | `wb skills install codex` | `$woodbin` |
| [Claude Code](.claude/skills/woodbin/SKILL.md) | `wb skills install claude` | `/woodbin` |

For one project, run `wb skills install --project` from its root. Both agents report what they find. You choose what to remove in your terminal.

## Cleanup

| Command | What you get |
| --- | --- |
| `wb` | Pick worktrees and branches in the current repo. |
| `wb scan` | Read the decisions for each worktree and branch. |
| `wb ~/projects` | Review several repos at once. |
| `wb analyze` | List the ten largest measured worktrees. |
| `wb undo` | Restore moved folders, backed-up branches or archived registrations. |

### Which files did Git ignore?

A clean `git status` can hide a file you need.

Highlight a worktree with ignored files. Press `i` or click **Files** to see up to 100 names. Press `Esc` to return to your selection. Woodbin asks Git for the names only when you open the list.

For the full list, or on v0.2.3, run this command from the worktree root.

```sh
git ls-files --others --ignored --exclude-standard
```

In the [demo](docs/DEMO.md#2-check-the-decisions), you’ll see `cache/note.txt`. Even one ignored file in a build or cache folder blocks permanent deletion.

### Clean up worktrees

1. Open `wb`. Use `/` to filter by name.
2. Select rows with `Space` or select all eligible matches with `a`. Clear the selection with `x`.
3. Choose `M` to move or `D` to delete. Check the full paths in review.
4. For deletion, press `→` to choose **Delete**. Press `Enter` to confirm or `Esc` to go back.

**Move** keeps your edits and ignored files in a nearby `.woodbin` folder. The files take up the same space. Run `wb undo` to move them back.

**Delete** permanently removes the selected folders and keeps their branches. **Move 4** and **Delete 2** mean you can move all four folders or delete just two. Review the paths before you confirm. Edits, ignored files and commits outside the base branch block deletion.

**Age** shows when someone made the latest commit. Woodbin checks whether the base branch contains that commit, regardless of the branch name or age. After a squash merge, the files can match even if the original commit never reached the base. In that case the picker says **Not in base**. With `wb --github`, a matching merged PR can qualify a worktree for a move.

### Branches and missing folders

Press `Tab` to switch lists. **Delete** on the Branches tab removes a local branch after Woodbin verifies its backup. **Archive** saves Git records for a missing folder.

To select across tabs, clear the filter and press `Shift+A`. Review all changes with `Enter`. Protected rows and unmerged branches stay unchecked.

[Try a disposable repo](docs/DEMO.md) · [Recover a run](docs/RECOVERY.md)

<details>
<summary>More commands and safety checks</summary>

| Command | Purpose |
| --- | --- |
| `wb --quick` | List worktrees and branches without safety checks. |
| `wb --sizes` | Wait for folder sizes before opening the picker. |
| `wb --base origin/main` | Choose a local ref for the merge check. |
| `wb --github` | Ask the signed-in GitHub CLI to check issues and pull requests. |
| `wb update` | Check GitHub for a newer stable release and get a download link. |
| `wb history` | Find run IDs and saved paths. Press `h` in the picker for history. |

`wb clean` still opens the picker. Piped output from `wb` is read-only. For scripts, use `wb scan --json` or `wb scan --markdown`. Check the exit code before using a report. JSON schema 1 includes `items` and `errors`. An item with `pr_only: true` matched a merged PR but its tip is outside the base. The optional `edits` field counts tracked changes and untracked entries. Git can group an untracked directory into one entry. A partial scan exits with code 1 and blocks cleanup. Invalid arguments exit with code 2.

### Before cleanup

- The default scan works offline. Woodbin checks the local `origin/HEAD` target, then `main` or `master`. Tracking refs can be stale. Fetch separately if you need fresh refs.
- With `--github`, Woodbin compares numbers in paths and branch names with open issue numbers. A merged pull request counts only if the repo, branch, base, and exact tip match. A failed lookup blocks cleanup.
- A workspace scan stops at each checkout and reads its registrations. Woodbin skips the empty Git marker in a tagged uv source cache. An explicit checkout includes its siblings. Other paths stay protected.
- Stop active builds and editors. Woodbin checks visible working directories for your user, but another process can change files during cleanup. Git filters can run local programs.
- Keep journals and bundles private. They can contain local paths and complete project history. See [recovery](docs/RECOVERY.md) for storage locations and interruption handling.

</details>

[Benchmarks](BENCHMARKS.md) · [Build and test](CONTRIBUTING.md) · [Roadmap](ROADMAP.md)
