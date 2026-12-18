# Commands

`devctl help` describes every command. This page groups them by what you want to do.
`TARGET` is an ID from `devctl ls`, a PID, a `:PORT` or a container name.

## Where am I, what's running

| command | |
|---|---|
| `context [--json]` | this worktree: domain, profile, services, endpoints |
| `ls [--all] [--orphans] [--project P] [--json]` | everything running on the machine, leftovers flagged |
| `ui [--port N] [--no-open] [--no-domain]` | open the dashboard at `http://devctl.local` (and `127.0.0.1:PORT`); the daemon serves it, or this does until Ctrl-C when no daemon runs |
| `watch [-n S]` | live `ls` in the terminal |
| `logs NAME [-f] [--tail N]` | logs of a service or background run |
| `ps [--all] [--project P] [--sort project\|mem\|cpu\|age] [-l] [--orphans] [--json]` | project processes on the Mac itself (not in containers): owner, ports, entry, memory |
| `top [--sort cpu\|mem] [-n S] [--limit N] [--once]` | live CPU and memory of every dev resource |
| `ports [PORT] [--all] [--json]` | who listens on which port (Mac and containers) |
| `pgrep PATTERN [-l] [--project P] [--kind process\|container]` | find resources by command, project, note or port |
| `pkill PATTERN [--yes] [--force] [--project P] [--kind …]` | stop what `pgrep` matches (dry run without `--yes`) |
| `tree [PID\|:PORT] [--project P]` | process trees, like `pstree` |
| `trace PID\|:PORT [--json]` | who is this: command, entry file, folder, branch, ports, open project files, parents, children |
| `kill PID\|:PORT... [--tree] [--force]` | SIGTERM (children first with `--tree`), SIGKILL after 5 s with `--force` |
| `domains [--json] [--prune]` | every domain, its owner and when it is released; `--prune` releases unused ones now |
| `report [--json] [--history N] [--no-history]` | a snapshot for reporting agents: resources, projects, domains, drift, disk, trends |

## Run things in the current worktree

| command | |
|---|---|
| `up [--profile P] [--domain D]` | create or update the pod and the active services |
| `exec [-d] [--name N] [--desc TEXT] [--image I] -- CMD...` | run `CMD` in the pod at `<workspace>.<project>.<owner>.local`, with `DEVCTL_<SVC>=host:port` and your env templates |
| `env [--json\|--dotenv]` | the same env, for the host shell: `eval "$(devctl env)"` |
| `down [--keep-domain]` | remove the pod and the worktree's services (shared ones stay) and release its domain |

## Set up a repo

| command | |
|---|---|
| `init [--central] [--no-global-ignore]` | create `<repo>/.devctl/project.toml` (untracked), shared by all worktrees |
| `daemon [--interval S] [--once] [--no-ui]` | the background watcher (a launchd agent): records who creates containers, writes rules for new project processes, releases unused domains and serves the dashboard |
| `review [--project P] [--json]` | automatically written rules waiting for review |
| `review --done PROJECT NAME` | mark a rule as reviewed |
| `register TARGET [NAME] [--localhost] [--desc T] [--match RE] [--launcher RE] [--project P] [--anywhere]` | remember something you start by hand as `[processes.NAME]`, recognised every time it runs |

## Projects

| command | |
|---|---|
| `project create NAME [--path DIR]... [--desc T] [--domains required\|optional] [--owner O]` | a project; processes and folders under `DIR` belong to it |
| `project paths NAME --path DIR \| --remove-path DIR` | change a project's folders |
| `project delete NAME --force` | remove its config |
| `ignore [REGEX] [--remove]` | hide host processes (such as desktop apps) from every view |
| `namespace [--project P] [--all] [--json] [--strict]` | which resources answer on their domain and which only on localhost; `--strict` exits 1 |
| `accept TARGET [--project setup] [--clear]` | you run this on purpose: never a leftover, localhost is fine |
| `assign TARGET PROJECT [--workspace W] [--create]` | attach a process or container to a project (`--clear` to undo) |

## Shared services

```text
devctl project ls|up|down|rm [SVC...] [--repo R] [--force] [--all]
devctl global  ls|up|down|rm [SVC...] [--force]
```

## Configure

These write to the config files ([configuration](configuration.md)). Choose where with
`--to project|worktree|global` and `--repo R`.

| command | |
|---|---|
| `service add NAME --image I [--scope worktree\|project\|global] [--port N]... [--env K=V]... [--volume V]... [--command C] [--persistent] [--localhost]` | add a service |
| `service add NAME --external HOST:PORT` | point at a service running elsewhere |
| `service rm NAME...` / `service ls [--json]` | remove or list services |
| `profile add NAME --services a,b [--env K=V]... [--exec-image I] [--default]` | a named set of services |
| `profile use NAME\|none` / `profile rm NAME` / `profile ls` | switch, remove or list profiles |
| `set KEY VALUE` / `unset KEY` | e.g. `set exec_image node:22`, `set env.DATABASE_URL 'postgres://u@${postgres}/app'` |
| `config [show\|path\|projects] [--json] [--repo R]` | show the config and which files apply |
| `domain [check NAME \| set NAME \| release]` | pick the workspace's domain |

## Describe things

Notes show up in `ls`, `ps`, `ports`, `top`, `ui` and `report`.

| command | |
|---|---|
| `note TARGET "what it is for"` | describe a resource |
| `note TARGET [--clear]` | show or remove the note |
| `notes [--json] [--prune [--yes]]` | all notes; prune those whose target is gone |

Services take `--desc TEXT` in `service add`, and background runs in `exec -d`.

## Clean up

| command | |
|---|---|
| `stop ID...` | stop resources by their ID from `ls` |
| `reap [--idle] [--yes]` | stop leftovers (dry run without `--yes`) |

## Integration

| command | |
|---|---|
| `mcp` | MCP server over stdio: devctl as tools for any coding agent |
| `hook session-start\|session-end` | agent session hooks |
| `agent context` | what an agent should know here (for agents without hooks) |
| `notify` | a notification when leftovers exist (launchd, with `install.sh --notify`; needs `notifications = true`) |
| `update [--check] [--version vX.Y.Z]` | move to the latest release |
