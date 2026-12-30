# Roadmap

## 0.2 preview

- [x] Scan several projects offline. Export JSON or Markdown.
- [x] Review local branches and worktrees with the keyboard. Leave every item unchecked at startup.
- [x] Quarantine clean checkouts. Block purge while ignored files remain.
- [x] Test branch recovery in an empty repo before deleting a ref. Review each unmerged branch separately.
- [x] Recheck the selection after confirmation. Recover interrupted operations from a private journal.
- [x] Run the same CLI from Codex and Claude Code.

## Before 1.0

1. Repeat the [performance checks](BENCHMARKS.md) on a quiet reference machine. Run the 5,000-entry workload on a dedicated runner.
2. Complete a 30-minute soak on the exact release build for macOS and Linux. Run the crash and branch recovery exercises on both.
3. Test GitHub checks against a dedicated live repository. Include forks and renamed branches. Verify stale tracking refs and rate limits.
4. Test additional Git versions and concurrent edits by other tools. Record any case that needs manual recovery.
5. Verify release attestations. Test installation from a public tag with Homebrew.

## Design references

[Mole](https://github.com/tw93/Mole/discussions/1274) documents why whole-worktree cleanup needs special care. [Worktrunk](https://worktrunk.dev/step/) covers integrated branch cleanup. [AgentRinse](https://github.com/vincentkoc/agentrinse) and [Agentdisk](https://github.com/laaielichter/Agentdisk) show recovery workflows for agent workspaces.
