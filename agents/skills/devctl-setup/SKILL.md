---
name: devctl-setup
description: Set up devctl for the current repo or worktree from what the project actually needs. Reads the repo (Makefile, compose files, scripts, env examples, README, CI, what is running now) and writes an untracked .devctl/ config with services, profiles, env and rules for the processes the developer starts by hand. Use when the user asks to "set up devctl", "initialise devctl here", "configure devctl for this project/worktree", or runs /devctl-setup.
---

# devctl-setup: configure devctl for this project

The goal is that everything this project runs is **traceable and collision-free**.
Each running thing gets a domain that names its owner (`<x>.<project>.<owner>.local`),
or is at least recognised as this project's when it has to stay on localhost.
You decide the combination; devctl provides the pieces. Read the `devctl` skill as well:
it has the scopes, commands and env variables.

Rules for the whole run:
- **Never change tracked files**: no Makefile, compose file, code, `.gitignore` or README.
  All config goes in `.devctl/` (untracked) or `~/.config/devctl/`.
- **Ask before** you start containers, stop anything, or touch anything another project owns.
  Reading files and running `devctl` read commands needs no confirmation.
- Confirm the plan (step 4) before writing it.

## 1. Orient

```bash
devctl context                 # project, owner, workspace, domain
devctl init                    # creates <repo>/.devctl/project.toml (untracked, .devctl/ in the global gitignore)
```
`init` is idempotent. In a worktree, the project file lives in the **main checkout**'s
`.devctl/` and is shared by every worktree. Worktree-only changes go in
`<worktree>/.devctl/workspace.toml` (`--to worktree`).

## 2. Discover what the project runs

Read, don't guess. Look for:

| Source | What it tells you |
|---|---|
| `Makefile` / `justfile` / `Taskfile` | run targets and their modes (`make run fake`, `make run-cli`), integration targets |
| `compose*.y*ml`, `tests/compose.yaml`, `docker-compose*` | backing services, images and pinned digests, host ports, env, health checks |
| `scripts/`, `bin/`, CLIs (grep `docker run`, `CONTAINER_NAME`, `--name`, `subprocess`, `Popen`) | containers and processes the project's own tools start |
| `cmd/*/main.go`, `settings.py`, `config.*`, `.env.example`, `*.local.json` | default ports (`PORT`, `-port`), endpoint variables (`DATABASE_URL`, `AWS_ENDPOINT_URL`, `TEST_*_DSN`) |
| `package.json` scripts, `pyproject.toml`, `Procfile` | dev servers and workers |
| `.github/workflows/*` `services:` | what CI needs, usually the same as the integration stack |
| README / AGENTS.md / CLAUDE.md / docs | how the developer actually runs it |

Then check what devctl has already seen the developer run (auto-registered rules):
```bash
devctl review --project <repo>
```
Rename, describe and mark those reviewed as part of the setup.

Then look at what is running now for this project:
```bash
devctl ls ; devctl ps --project <repo> ; devctl ports ; devctl namespace --project <repo>
devctl trace :PORT             # for anything unclear: entry file, launcher, folder
```

## 3. Decide, piece by piece

For each thing the project runs, choose one treatment:

| Kind of piece | Treatment |
|---|---|
| Backing service a branch could break (DB, cache, queue) | `devctl service add NAME --image … --port …` (scope `worktree`, the default). Each worktree gets its own at `NAME.<workspace>.<project>.<owner>.local`. |
| Backing service all worktrees can share (emulators such as Floci, read-only fixtures) | `--scope project` → `NAME.<project>.<owner>.local`. Add `--persistent` if it should survive between sessions. |
| Same image used by several projects | suggest `--scope global` (ask: it affects other projects). |
| Cloud or remote dependency | `--external host:port`. |
| Integration test stack (compose) | translate it into devctl services in a profile, e.g. `integration`, using the **same image tags/digests**, and map the env the tests read (e.g. `TEST_POSTGRES_DSN = "postgres://postgres:test@${postgres}/postgres"`). Then two worktrees can run the tests at once. If the user prefers their compose, register it instead (`kind = "compose"`). |
| App server the developer starts by hand on the Mac (`make run fake`, `npm run dev`) | register a **process rule**: `devctl register :PORT NAME --launcher 'make run' --localhost --desc "…"`. If they also want it on a domain, or worktrees run it in parallel, offer `devctl exec -d --name NAME --image <toolchain image> -- <their command>` and set `exec_image`. |
| Tool that starts several processes (`make run-cli`, a TUI) | one rule with `--launcher '<the command>'`: everything under it, whatever its name or port, belongs to the project. |
| Container the project's own scripts create (`dash-floci`) | rule with `kind = "container"`, `match = "^dash-floci$"`, `localhost = true`. If the script accepts an endpoint override, mention that a devctl service could replace it later. Don't change the script. |
| Run modes (fake / dev / prod / integration / sso…) | one **profile** per mode that needs different services: `[profiles.fake] services = []`, `[profiles.integration] services = ["postgres", "mysql", "floci"]`. Set `default_profile` to the mode the developer uses most. |
| Desktop apps or tools the developer runs on purpose | not project config. Suggest `devctl accept` or `devctl ignore` to the user. |

Ports: keep the container ports the project expects; devctl gives each owner its own
domain, so the same port never clashes. Use `--localhost` (a localhost forward) only
when something hard-codes `localhost:PORT` and can't be pointed elsewhere, and say so.
The forward is localhost **inside the pod**: that code has to run with `devctl exec`
(set `exec_image` to the project's toolchain, with cache volumes such as
`{repo}-gomod:/go/pkg/mod`). `localhost_port = N` forwards on another port than the
service's. Tests that insist on a localhost endpoint (a guard against real cloud
endpoints) are the usual case: run them in the pod, never point them at a Mac port
another project uses.

Env: put endpoint mappings in `[env]` (project) or `[profiles.X.env]`. Templates:
`${svc}` → `host:port`, `${svc.host}`, `${svc.port}`. `devctl exec` and
`eval "$(devctl env)"` inject them, so the project's code doesn't change.

## 4. Show the plan, then write it

Present a short table (piece → treatment → resulting domain or rule) and the profiles,
and wait for the user's OK. Then write it, preferring commands to hand edits:

```bash
devctl service add postgres --image postgres:17-alpine --port 5432 --env POSTGRES_PASSWORD=test --desc "…"
devctl service add floci --scope project --image floci/floci:2.6.0 --port 4566 --desc "…"
devctl register :3000 api --launcher 'make run' --localhost --desc "…"      # if it is running now
devctl set profiles.integration.services '["postgres","mysql","floci"]'
devctl set env.TEST_POSTGRES_DSN 'postgres://postgres:test@${postgres}/postgres'
```
For a rule whose process isn't running, edit `.devctl/project.toml` directly:
```toml
[processes.api]
launcher = "make run"            # what starts it; or match = "<regex on its command line>"
description = "the API (make run fake|dev|prod)"
ports = [3000, 8081]
localhost = true
```
Worktree-only changes: `--to worktree` (writes `<worktree>/.devctl/workspace.toml`).

## 5. Verify

```bash
devctl config show               # the merged result
devctl up --profile <mode>       # only with the user's OK: starts containers
devctl env                       # endpoints the app will get
devctl namespace --project <repo>   # nothing should be left "only on localhost" unexplained
devctl ps --project <repo>       # hand-run processes show their rule name and description
```
If something the developer runs is still flagged, either add a rule or explain why it
should move into the namespace.

## 6. Report

Say what you configured (services and scopes, profiles, rules, env), where it lives
(`.devctl/project.toml`, untracked), how to use it (`devctl up --profile …`,
`devctl exec -d …`, or "run `make run fake` as usual: devctl recognises it"), and what you
left alone and why.

## Worked examples

**A Go API** (`make run fake|dev|prod` builds then `exec ./dist/api`; API :3000, health :8081;
integration stack in `tests/compose.yaml`: postgres:17, mysql:8.4, floci:2.6.0, read via
`TEST_POSTGRES_DSN` / `TEST_AWS_ENDPOINT`):
- `[processes.api] launcher = "make run"`, ports 3000/8081, `localhost = true`.
- Worktree services `postgres`, `mysql`, `floci` with the compose images and digests, in
  profile `integration`; env `TEST_POSTGRES_DSN = "…@${postgres}/…"`.
- The tests only accept an AWS endpoint on localhost, so: floci `localhost = true`,
  `localhost_port = 4568` (the compose port), `TEST_AWS_ENDPOINT = "http://localhost:4568"`,
  `exec_image = "golang:<go.mod toolchain>"` with module and build cache volumes. Each
  worktree then runs `devctl exec -- make integration` against its own stack, in parallel.
- Profile `fake`: no services (generated data).

**A Python dashboard** (`make run-cli` → `uv run python scripts/local/devcli run`, which
starts several processes and the `dash-floci` container on 4566):
- `[processes.devcli] launcher = "devcli run"`, `localhost = true`: everything the TUI starts.
- `[processes.floci] kind = "container"`, `match = "^dash-floci$"`, ports [4566], `localhost = true`.
