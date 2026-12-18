# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.1] - 2026-12-18

### Fixed
- The daemon no longer records itself as the creator of containers it only saw being
  created. Its own `docker events --filter event=create` looked like a `docker create` and
  won ties against the real command. Only the docker subcommand counts now (`run`,
  `create`, `compose up` …), devctl's own processes are skipped, and a container whose
  creator can't be found stays unrecorded instead of guessed.

## [0.2.0] - 2026-12-18

### Changed
- Domains are temporary. A claimed domain is released when its folder is deleted, when the
  worktree moves to another branch (worktrees an agent reuses), after `domain_ttl_days`
  (default 7) with nothing running, and on `devctl down` (`--keep-domain` keeps it). The
  daemon does this on every pass; `devctl domains` shows when each is released and
  `devctl domains --prune` does it now.
- The background daemon serves the dashboard, so `http://devctl.local` answers from login
  with no extra process (`devctl daemon --no-ui` turns it off). `devctl ui` opens it, or
  serves it itself when no daemon is running. The installer removes the separate
  `local.devctl.ui` agent an earlier build added.
- A new dashboard, in the launch site's colours (navy and green, light and dark): one page
  with what needs attention, what is running grouped by project with its domain, the
  domains and when they are released, and a project list. Details open in a side panel.
  Editing projects moved to the CLI (`devctl project …`, `devctl assign`).
- `devctl ui` waits for Docker/OrbStack to create the `devctl.local` proxy instead of giving
  up when Docker is not up yet, and takes over a proxy whose dashboard is gone.
- macOS notifications are off by default (`notifications = false`): they went through
  `osascript`, so clicking one opened Script Editor. The 15-minute `local.devctl.notify`
  agent is installed only with `install.sh --notify`, and its text points to
  `devctl ls --orphans` instead of the dashboard.
- `devctl update` restarts the daemon (which now serves the dashboard).

### Fixed
- A `devctl-ui` proxy left behind by a dashboard that was killed is now a leftover in
  `ls`, `report` and `notify` (it was hidden, and `devctl.local` answered with an empty reply).

## [0.1.0] - 2026-12-15

### Rust
- devctl is now a native Rust binary (was a Python script): faster startup and scans,
  no Python needed. Same commands, output, config files and docker labels; containers
  created by the Python version are reused.
- Releases: tagging `vX.Y.Z` builds macOS (arm64, x86_64) and Linux (x86_64, arm64, static
  musl) binaries and publishes them with checksums on GitHub Releases.
- `install.sh` installs the latest release (or `--version vX.Y.Z`); from a clone it builds
  the checkout with cargo. It no longer needs Python.
- `devctl update` moves to the latest release (`--check` to only look, `--version` to pick
  one), refreshing skills and agent instructions and restarting the background watcher.

The first release.

### Isolation and sharing
- Workspaces: git worktrees, main checkouts and plain folders, each with a pod (an
  OrbStack network namespace) at `<workspace>.<project>.<owner>.local`.
- Owner-aware domains: the owner comes from the folder under your source root, else the
  git remote's org, else `owner = "…"`.
- Services scoped to a worktree, a project or the whole machine, with profiles, env
  templates (`${svc}`, `${svc.host}`, `${svc.port}`) and an optional localhost forward inside
  the pod (`localhost_port` to use another port).
- `devctl exec` and `devctl exec -d` run commands and servers inside the workspace's namespace.
- Domain claims with collision checks; `*.global.local` and `devctl.local` are reserved.

### Configuration
- An untracked `.devctl/` per repo (shared by its worktrees) and per workspace;
  `devctl init`; `.devctl/` added to the global gitignore.
- Central metadata in `~/.config/devctl` and XDG folders for config, data and state.

### Traceability
- One view of containers (devctl pods, shared services, compose stacks, plain containers)
  and Mac processes, with project, workspace, owner, launcher, ports, memory and CPU.
- Leftover detection: the agent session ended, the folder was deleted, or the process was
  detached.
- Process rules (`[processes.NAME]` with `match`, `launcher` or `kind = "container"`)
  recognise things you start by hand.
- A background watcher (`devctl daemon`) records who creates each container and writes
  rules for new project processes automatically, for an agent to review (`devctl review`).
- Notes, assignments, `accept` (a Setup project for things you run on purpose) and `ignore`.
- A namespace check (`devctl namespace`) and per-project domain policies.
- Process tools: `ps`, `ports`, `top`, `pgrep`, `pkill`, `tree`, `trace`, `kill`.

### Agents
- Agent-agnostic session detection: Claude Code, Codex, Gemini CLI, Kiro, Cursor's agent,
  opencode, aider, goose and amp, plus `DEVCTL_AGENT_*` for any other agent.
- `devctl mcp`: an MCP server over stdio with 22 tools (context, list, trace, up, exec, env,
  register, note, namespace, review…; stop, kill and down marked destructive), registered by
  the installer with Claude Code, Codex, Gemini CLI, Kiro and Cursor.
- `devctl agent context`; session hooks (`devctl hook session-start|session-end`).
- Skills `devctl` and `devctl-setup` (set up a project from what it needs), and generic
  `AGENTS.md` instructions.

### Interfaces
- Dashboard at `http://devctl.local` with tabs for Overview, Projects, Leftovers,
  Containers, Mac processes, Domains and Help.
- `devctl report --json` with history and trends, for scheduled agents; macOS
  notifications.
- `install.sh`: `curl | sh` install, upgrade and uninstall.

[Unreleased]: https://github.com/pomaretta/devctl/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/pomaretta/devctl/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/pomaretta/devctl/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/pomaretta/devctl/releases/tag/v0.1.0
