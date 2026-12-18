<p align="center">
  <img src="assets/logo.svg" alt="devctl" width="392">
</p>

<p align="center">
  <b>Every local service has an owner.</b><br>
  Isolate, share and trace the dev services, containers and processes on your Mac, per project, worktree and folder, whether you started them or a coding agent did.
</p>

<p align="center">
  <a href="https://pomaretta.github.io/devctl/">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="docs/configuration.md">Configuration</a> ·
  <a href="docs/agents.md">Coding agents</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

---

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh
```

It installs the latest [release](https://github.com/pomaretta/devctl/releases): a single
native binary (macOS arm64 / x86_64, Linux x86_64 / arm64), checksum-verified.

Requirements: **macOS** and **[OrbStack](https://orbstack.dev)** for containers and
`.local` domains. Without OrbStack, process monitoring still works. Nothing else: no
Python, no runtime.

The installer:
- puts `devctl` in `~/.local/bin` and a starter config in `~/.config/devctl/`;
- adds `.devctl/` to your global gitignore;
- for each coding agent it finds (Claude Code, Codex, Gemini CLI, Kiro, Cursor), registers
  the devctl MCP server and installs instructions (Claude Code also gets skills and session
  hooks);
- loads two launchd agents: a watcher that records who starts what, and a leftover check
  every 15 minutes.

Every change is listed at the end. Options: `--version vX.Y.Z`, `--no-agents`,
`--no-mcp`, `--no-hooks`, `--no-daemon`, `--no-gitignore`, `--prefix DIR`.

To update later:

```sh
devctl update            # to the latest release (also refreshes skills and agent instructions)
devctl update --check    # only tell whether there is a newer one
```

From a clone, `./install.sh` builds that checkout with `cargo` and installs it.

To uninstall (add `--purge` to also remove config and data):

```sh
curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh -s -- --uninstall
```

## Why

You work on several projects, branches and worktrees at once, often with coding agents
starting things for you. Soon `localhost:3000` is taken and nobody knows by what, two
branches fight over the same Postgres, and a dev server from yesterday's session is still
running.

**devctl** gives every service a domain that names its owner, and keeps track of
everything that runs:

```
feat-a.api.acme.local            the feat-a worktree of acme/api
postgres.feat-a.api.acme.local   its own Postgres (another worktree has another)
floci.api.acme.local             an AWS emulator shared by all its worktrees
devctl.local                     the dashboard
```

- **Isolation without port juggling.** Each worktree or folder gets its own network
  namespace and domain, so two branches can both run `:8000` and `:5432`.
- **Sharing on purpose.** A service is private to a worktree, shared by a project, or
  global, and you choose which.
- **Traceability.** Every container and Mac process shows its project, workspace, owner,
  launcher and ports. Leftovers whose session ended or whose folder is gone are flagged.
- **Agent-agnostic.** It works with Claude Code, Codex, Gemini CLI, Kiro, Cursor's agent,
  aider and others, through an MCP server (`devctl mcp`), instructions and session hooks. An agent sets up a project for you, and devctl recognises the things you
  start by hand (`make run fake`, `npm run dev`) without you registering anything.
- **Invisible to the repo.** Config lives in an untracked `.devctl/` folder (ignored
  globally) or in `~/.config/devctl`. Nothing to commit, nothing for teammates to notice.
- **A dashboard** at `http://devctl.local`, kept running at login by launchd, and
  `devctl report --json` for scheduled agents. macOS notifications for leftovers are opt-in.

## Quick start

```sh
cd ~/src/acme/api                  # any repo, worktree or folder
devctl init                        # .devctl/project.toml, untracked
devctl service add postgres --image postgres:17 --port 5432 --env POSTGRES_PASSWORD=dev
devctl up                          # its own Postgres at postgres.main.api.acme.local
devctl exec -d --name web --image node:22 -- npm run dev   # a dev server at main.api.acme.local:3000
devctl ls                          # everything running, and who owns it
devctl ui                          # the dashboard
```

Or let an agent do it. In the repo, ask: **"set up devctl for this project"**. It reads the
Makefile, compose files, scripts and env examples, proposes services, profiles and process
rules, and writes them after you agree.

## How it works

| Piece | What it is |
|---|---|
| **Workspace** | A git worktree, a main checkout or a plain folder: whatever folder runs things. |
| **Project** | The repo, named by its folder (or `project = "…"`). Its **owner** is the folder above it under your source root (`acme/`, `your-name/`) or the git remote's org. |
| **Pod** | A workspace's network namespace, an OrbStack container. Its services and `devctl exec` runs share it. Domain: `<workspace>.<project>.<owner>.local`. |
| **Service** | A container with a scope: `worktree` (private), `project` (shared by worktrees) or `global` (shared by projects). It reaches the app through env vars (`DEVCTL_POSTGRES=host:port`, or your own `DATABASE_URL = "…${postgres}…"`). |
| **Process rule** | `[processes.api] launcher = "make run"`: recognises something you start by hand, whatever its PID, and attributes everything under it. devctl writes these automatically and an agent reviews them. |
| **Status** | `active` (its owner is alive), `idle` (a shared service nobody uses), `leftover` (its session ended or its folder is gone), `unknown` (no owner). `accept` marks things you run on purpose. |

More: [concepts](docs/concepts.md), [configuration](docs/configuration.md),
[coding agents](docs/agents.md).

## Commands

```text
devctl context | ls | ps | ports | top | tree | trace :3000 | namespace | report --json
devctl init | service add | profile | set | register | review | up | exec | env | down
devctl stop | kill | reap | accept | ignore | assign | note | project | domain | ui
```
`devctl help` describes every command.

## Status

Pre-release: the first version will be **0.1.0**. Until then, things may change without
notice. See the [changelog](CHANGELOG.md).

## License

[MIT](LICENSE)
