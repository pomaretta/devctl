# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

The first release will be **0.1.0**. What it contains so far:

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

[Unreleased]: https://github.com/pomaretta/devctl/commits/main
