# Roadmap

## 0.2 preview

- [x] Scan several projects offline. Export JSON or Markdown.
- [x] Pick branches and worktrees with the mouse or keyboard. Leave every item unchecked at startup.
- [x] Move checkouts with edits after a warning. Block purge for those moves and while ignored files remain.
- [x] Test branch recovery in an empty repo before deleting a ref. Review each unmerged branch separately.
- [x] Recheck the selection after confirmation. Choose a run from history and review it before undo.
- [x] Install both agent skills with `wb skills install`.

## Preview feedback

Two readers [asked about ignored files](https://www.reddit.com/r/CLI/comments/1yxfnr4/). Version 0.2.4 lists up to 100 names on demand. We tested a note in `cache/` and 10,000 ignored files in `node_modules/`. Ask testers whether the first 100 names are enough. Ignored files still block permanent deletion.

## Before 1.0

1. Repeat the [performance checks](BENCHMARKS.md) on a quiet reference machine. Run the 5,000-entry workload on a dedicated runner.
2. Complete a 30-minute soak on the exact release build for macOS and Linux. Run the crash and branch recovery exercises on both.
3. Test GitHub checks against a dedicated live repository. Include forks and renamed branches. Verify stale tracking refs and rate limits.
4. Test additional Git versions and concurrent edits by other tools. Record any case that needs manual recovery.
5. Repeat the [0.2.3 checks](https://github.com/mattenarle10/woodbin/releases/tag/v0.2.3) for each candidate. Verify release attestations and test the Homebrew install from the public tag.

## Design references

[Mole](https://github.com/tw93/Mole/discussions/1274) documents why whole-worktree cleanup needs special care. [Worktrunk](https://worktrunk.dev/step/) covers integrated branch cleanup. [AgentRinse](https://github.com/vincentkoc/agentrinse) and [Agentdisk](https://github.com/laaielichter/Agentdisk) show recovery workflows for agent workspaces.
