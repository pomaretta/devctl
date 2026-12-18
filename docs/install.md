# Install

```sh
curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh
```

It installs the latest [release](https://github.com/pomaretta/devctl/releases): a single
native binary (macOS arm64 / x86_64, Linux x86_64 / arm64), checksum-verified.

## Requirements

- **macOS**;
- **[OrbStack](https://orbstack.dev)** for containers and `.local` domains. Without
  OrbStack, process monitoring still works.

Nothing else: no Python, no runtime.

## What the installer does

- puts `devctl` in `~/.local/bin` and a starter config in `~/.config/devctl/`;
- adds `.devctl/` to your global gitignore;
- for each coding agent it finds (Claude Code, Codex, Gemini CLI, Kiro, Cursor), registers
  the devctl MCP server and installs instructions (Claude Code also gets skills and session
  hooks). See [coding agents](agents.md);
- loads a launchd agent, the background daemon: it records who starts what, releases
  domains nobody uses, and serves the dashboard, so `http://devctl.local` answers from
  login. With `--notify`, a second agent checks for leftovers every 15 minutes and sends a
  macOS notification (needs `notifications = true`, see [configuration](configuration.md)).

Every change is listed at the end.

| option | |
|---|---|
| `--version vX.Y.Z` | install a specific release |
| `--prefix DIR` | install somewhere other than `~/.local` |
| `--no-agents` | skip agent instructions and skills |
| `--no-mcp` | skip registering the MCP server |
| `--no-hooks` | skip agent session hooks |
| `--no-daemon` | skip the launchd agents |
| `--notify` | also load the 15-minute leftover notification check |
| `--no-gitignore` | leave your global gitignore alone |

Pass options after `sh -s --`:

```sh
curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh -s -- --no-daemon
```

From a clone, `./install.sh` builds that checkout with `cargo` and installs it.

## Update

```sh
devctl update            # to the latest release (also refreshes skills and agent instructions)
devctl update --check    # only tell whether there is a newer one
```

## Uninstall

Add `--purge` to also remove config and data:

```sh
curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh -s -- --uninstall
```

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

::: tip Let an agent do it
In the repo, ask your coding agent: **"set up devctl for this project"**. It reads the
Makefile, compose files, scripts and env examples, proposes services, profiles and process
rules, and writes them after you agree.
:::

Your domains then look like this:

```
feat-a.api.acme.local            the feat-a worktree of acme/api
postgres.feat-a.api.acme.local   its own Postgres (another worktree has another)
floci.api.acme.local             an AWS emulator shared by all its worktrees
devctl.local                     the dashboard
```

Next: [concepts](concepts.md) explains workspaces, pods, services and scopes.
