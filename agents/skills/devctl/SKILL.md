---
name: devctl
description: Run, share, configure and observe local dev services (databases, emulators like floci/localstack, queues, dev servers) per project and git worktree with devctl, so nothing collides on localhost ports and every resource has a domain naming its owner. Use before starting any service or dev server, when a port is busy, when setting up a project's local environment, when the user asks what is running or wants leftovers cleaned up, and for scheduled reporting on local dev resources.
---

# devctl

`devctl` (in `~/.local/bin`) manages the developer's local services. Use it instead
of `docker run -p`, `docker compose up` or starting servers on the host. That way
every resource is isolated per worktree, shared deliberately, and traceable to the
project that owns it.

When the devctl MCP server is connected (tools `mcp__devctl__context`, `up`, `exec`, `env`,
`register`, `note`…), prefer those tools: pass the folder you work in as `cwd`, and you get
structured results. The CLI commands below do the same thing.

## Model

- **Workspace** = any folder that runs things: a git worktree, the main checkout,
  or a plain folder without git. devctl picks the deepest of: a folder with a
  `.devctl.toml`, the git worktree, a folder already claimed with `devctl up`, or
  the current folder. **Project** = the repo name (or the folder name, or
  `project = "…"` in `.devctl.toml`), so several folders can share one project.
- Every project has an **owner** (org or user): the folder under the source root
  (`~/Documents/src/acme/api` → `acme`), else the git remote's org, or
  `owner = "…"` in the project file (`devctl project paths NAME --owner X`).
- Every workspace has a **pod** at `<workspace>.<project>.<owner>.local`, e.g.
  `feat-a.api.acme.local` (`main.<project>.<owner>.local` for a main checkout).
  Commands run with `devctl exec` live there. Domains claimed before owners existed
  (`feat-a.local`) move to the new name on the next `devctl up`.
- Every service has a **scope** and a domain that says who owns it:

  | scope | one per | domain |
  |---|---|---|
  | `worktree` (default) | worktree | `<svc>.<workspace>.<project>.<owner>.local` |
  | `project` | project, shared by its worktrees | `<svc>.<project>.<owner>.local` |
  | `global` | machine, shared by all projects | `<svc>.global.local` |
  | `external` | already running elsewhere | the given host |

- Apps find services through env vars: `DEVCTL_<SVC>=host:port`,
  `DEVCTL_<SVC>_HOST` and `DEVCTL_<SVC>_PORT`, plus templates the config defines
  (`${svc}` becomes host:port, `${svc.host}`, `${svc.port}`). Avoid `localhost`.
  Use `--localhost` on a service only when the code hardcodes localhost and the
  user doesn't want to change it.
- **Profiles** are named sets of services per project (`minimal`, `full`, `it`…).
  Each worktree picks one.
- Config lives outside the repos, so never write devctl config into the repo:
  - `~/.config/devctl/config.toml`: settings and global services
  - `~/.config/devctl/projects/<project>.toml`: the project's services, profiles, env and exec image
  - `~/.local/share/devctl/`: notes and assignments (user data, keep it)
  - `~/.local/state/devctl/`: domain claims and report history (rebuildable)
  - XDG_CONFIG_HOME / XDG_DATA_HOME / XDG_STATE_HOME are honoured; `devctl config path` shows the folders in use.
  - `<worktree>/.devctl.toml`: worktree overrides, git-excluded automatically

## Start of a task that needs services

1. `devctl context` shows the project, worktree, domain, profile and services with endpoints.
2. If the domain is not claimed yet, choose one from the worktree name and check it
   with `devctl domain check <name>` (exit 1 means taken; the output says by whom).
   Then claim it with `devctl up --domain <name>`.
3. `devctl up [--profile P]` creates or updates the pod and the active services.
   It's idempotent and recreates only what changed.
4. Run code through `devctl exec -- <cmd>` (foreground) or
   `devctl exec -d --name web -- <cmd>` (background, reachable at
   `http://<workspace>.<project>.<owner>.local:<port>`; `devctl context` prints it). For a host process, use `eval "$(devctl env)"` first.
5. When you are done with what you started: `devctl stop container:<name>` for
   background runs, and `devctl down` if the user doesn't need the worktree's
   services any more. Shared services keep running for other worktrees.

## Setting up a project (first time)

Read how the repo runs locally (compose files, README, Makefile, `.env.example`) and
translate it into devctl config. Don't edit the repo. Decide the scope per service:

- State that a branch could break, such as databases and caches → `worktree`.
- Heavy or slow-to-start emulators where shared state is fine (floci/localstack,
  Kafka) → `project`, adding `--persistent` if the user wants it always on.
- Something every project uses identically → `global`.
- Something the user already runs (an existing container) → `--external host:port`.

```bash
devctl service add postgres --image postgres:16 --port 5432 --env POSTGRES_HOST_AUTH_METHOD=trust
devctl service add floci --scope project --image floci/floci:latest --port 4566
devctl set exec_image python:3.12
devctl set env.DATABASE_URL 'postgres://postgres@${postgres}/app'
devctl set env.AWS_ENDPOINT_URL 'http://${floci}'
devctl profile add minimal --services floci
devctl profile add full --services floci,postgres --default
devctl up
```

Linux deps must not overwrite the Mac's. Give them a per-pod volume:
`devctl set volumes '["{pod}-venv:{worktree}/.venv"]'` (or `node_modules`).
Use `--to worktree` for one-off overrides, `--to global` for global services and
settings, and `--repo R` to edit another project. `devctl config show` prints the
files, and `devctl service ls` / `devctl profile ls` list what's configured.

## Setting up a project

To configure a repo or worktree from scratch, or redo its config, use the
**devctl-setup** skill. In short: `devctl init` creates `<repo>/.devctl/project.toml`
(untracked; `.devctl/` is in the global gitignore), shared by every worktree; worktree
overrides go in `<worktree>/.devctl/workspace.toml` (`--to worktree`).
Processes the developer starts by hand are recognised through `[processes.NAME]` rules:
`devctl register <PID|:PORT|container> NAME [--launcher 'make run'] [--localhost]`.

## Automatic registration (the user just runs things)

The user doesn't register anything. `devctl daemon` (a launchd agent) watches the Mac:
- When a project process listens on a port and no rule covers it, devctl writes a
  `[processes.*]` rule named after its launcher (`make run fake` → `make-run`), marked
  `auto = true, reviewed = false`, `localhost = true`.
- When a container is created, it records the `docker` command and what launched it, so the
  container belongs to that project (and gets a container rule).

Your part is to **curate**. When the session-start note or `devctl review` lists pending rules
for the project you're in, offer to review them. For each one: give it a real name and
description (read the Makefile or script that launches it), decide `localhost = true` or
moving it into the namespace, fix `ports`, then mark it done:
`devctl review --done PROJECT NAME`. Edit the rule in the file `devctl review` shows.

## Describing things (do this)

Everything can carry a short description that survives restarts and shows in
`ls`, `ps`, `ports`, `top`, `trace`, the dashboard and `report`:

- `devctl exec -d --name api --desc "FastAPI dev server for the bookings refactor" -- …`
- `devctl service add floci … --desc "AWS emulator for S3/SQS integration tests"`
- `devctl note <PID|:PORT|ID> "what it is for"` for anything already running.
  When you identify an unknown process or container (with `trace`), record what
  you found so the next session doesn't have to work it out again.
- `devctl notes` lists all notes (● running now, ○ not running).

## Keep things in their namespace

The goal: everything a project runs answers on its own domain, not on bare localhost.
`devctl namespace [--project P]` lists what is only on localhost, with a fix for each
(usually: run it with `devctl exec -d` in the workspace, or move a compose service into
`devctl service add`). Prefer fixing over leaving it.

- Projects record who created them. Ones you (an agent) create get domain policy
  `required`. Ones the user creates by hand default to `optional`: their Mac processes
  may use localhost, and that is not a problem. Don't change the policy unless the user asks
  (`devctl project paths NAME --domains required|optional`).
- When the user says something flagged is intentional (a tool they keep running, e.g.
  Ollama, or something they set up with you), run `devctl accept <PID|:PORT|ID>`: it goes
  into the `setup` project and is never reported as a leftover again.
- Desktop apps (`*.app`) listening on localhost aren't project resources; suggest
  `devctl ignore 'App\.app'` to the user rather than running it yourself.
- The dashboard is at http://devctl.local (`devctl ui`); its Projects tab shows the same.

## Process tools

- `devctl ports [PORT]`: who listens on which port, on the Mac and in containers.
- `devctl top [--sort mem] [--once]`: CPU and memory of every dev resource.
- `devctl pgrep PATTERN -l`: find resources by command, project, note or port.
- `devctl pkill PATTERN`: a dry run; add `--yes` only after the user confirms.
- `devctl tree [PID|:PORT|--project P]`: process trees.
- `devctl ps --sort mem|cpu|age -l`: Mac processes, with full commands when `-l` is given.

## Observing and cleaning up

- `devctl ls [--project P] [--json]` lists everything running, each item with an
  owner and a status: `active`, `idle` (a shared service nobody uses),
  `orphan` (a leftover: its folder was deleted, or the agent session that
  started it has ended) or `unknown` (no owner recorded).
- `devctl ps [--project P]` lists processes running on the Mac itself (not in
  containers) that belong to a project: owner (project/worktree from the folder),
  ports, entry file, memory, and who started them (a terminal, a running or ended
  agent session, or nothing, i.e. detached). Agents' own MCP helpers are hidden.
- `devctl trace <PID|:PORT>` shows the command, entry file, folder and git branch,
  ports, open project files, parents and children. A port held by a container
  resolves to that container, with its `devctl stop` ID. Use it when a port is
  busy or the user asks "what is this?".
- `devctl kill <PID|:PORT> --tree` stops a host process and its children (SIGTERM,
  then `--force` for SIGKILL). Only use it after the user confirms, unless you
  started the process yourself in this session.
- `devctl project ls` and `devctl global ls` show shared services and which pods use them.
- `devctl domains` lists every domain and its owner.
- `devctl ui` opens the dashboard for the user.
- Never stop resources from other work unasked. Show them to the user and let them
  choose; after they confirm, run `devctl stop <ID>`. `devctl reap` without
  `--yes` is only a dry run.

## Scheduled reporting

A scheduled reporting agent runs:

```bash
devctl report --json --history 50
```

The command is read-only. It prints one JSON snapshot (`schema: 1`):

- `summary`: counts, container memory and CPU, Docker disk
- `resources`: like `ls`, plus `mem_bytes`, `cpu_pct` and `image`
- `projects`: shared services, worktrees, memory
- `domains`: claims, with `stale` for deleted folders
- `drift`: services no longer in the config, stale claims, worktrees with no pod
  for more than 7 days, images that could become one global service
- `disk`
- `trends`: `orphan_runs` and `first_seen_orphan` per leftover, memory change per project
- `history`: the last N compact history lines

Each run appends one line to `~/.local/state/devctl/history.jsonl` (the last 2000
are kept); `--no-history` skips that. The agent does the interpreting: what grew,
what has been a leftover for many runs, and what to suggest stopping. It never
stops anything itself. Plain `devctl report` prints a short summary for humans.
