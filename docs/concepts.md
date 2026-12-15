# Concepts

## Workspaces, projects, owners

A **workspace** is any folder that runs things: a git worktree, a repo's main checkout, or
a plain folder. A **project** is the repo the workspace belongs to (its folder name, or
`project = "…"`). The **owner** tells apart same-named projects of different people or
companies:

1. `owner = "…"` in the project's or the workspace's config;
2. the folder directly under your source root: `~/src/Acme/api` → `acme`;
3. the org of the git remote `origin`.

If none of these gives an owner, the owner level is left out of the domain.

## Domains

```
<workspace>.<project>.<owner>.local              the workspace's pod
<service>.<workspace>.<project>.<owner>.local    a service private to the workspace
<service>.<project>.<owner>.local                a service shared by the project
<service>.global.local                           a service shared by every project
devctl.local                                     the dashboard
```

The main checkout's workspace is `main`. Domains come from
[OrbStack](https://orbstack.dev) container domains, so they resolve only on your Mac.
Chrome needs the **Local Network** permission (System Settings → Privacy & Security) to
open them.

## Pods and services

A workspace's **pod** is a small container that owns a network namespace. Its services
join that namespace, and so does anything you run with `devctl exec`. Two worktrees can
therefore both listen on `:3000` and `:5432`.

A **service** has a scope:

| scope | one per | domain |
|---|---|---|
| `worktree` (default) | workspace | `<svc>.<ws>.<project>.<owner>.local` |
| `project` | project | `<svc>.<project>.<owner>.local` |
| `global` | machine | `<svc>.global.local` |

The app finds its services through env vars: `DEVCTL_<SVC>=host:port`, plus templates you
define, such as `DATABASE_URL = "postgres://u@${postgres}/db"`. Set `localhost = true` to
also forward a service to localhost inside the pod, for code that hardcodes it, and
`localhost_port` to forward it on another port (for example tests that expect a
service on `localhost:4568`). Run such code with `devctl exec`.

## Everything else that runs

devctl also tracks what it didn't start: containers (compose stacks and plain containers)
and processes on the Mac in your source folders, the ones coding agents started, and dev
runtimes listening on ports. Each one gets:

- **project / workspace**: from its folder, devctl labels, compose labels, bind mounts,
  a process rule, or a manual `assign`;
- **status**:
  - `active`: its owner is alive;
  - `idle`: a shared service nobody is using;
  - `leftover`: the agent session ended, the folder was deleted, or it was detached from
    its terminal;
  - `unknown`: no owner could be found;
- **net scope**:
  - `namespaced`: reachable on its domain;
  - `outside`: only on localhost;
  - `host`: on localhost, which is allowed for it.

## Process rules and automatic registration

You run things your own way (`make run fake`, `npm run dev`, a script that runs
`docker run`). A **process rule** recognises them every time, whatever their PID:

```toml
[processes.api]
launcher = "make run"          # anything started under `make run` in this project
ports = [3000, 8081]
localhost = true
```

The **daemon** (`devctl daemon`, a launchd agent) writes these rules for you:
- it records which command created each container;
- when a process in a project folder has no rule, it writes one from the process's
  launcher, marked `auto`.

An agent reviews these rules later: `devctl review`, rename and describe the rule, then
`devctl review --done PROJECT NAME`.

## Domain policy, accept and ignore

A project that an agent created defaults to `domains = "required"`: anything in it that
answers only on localhost is flagged by `devctl namespace`. A project you created by hand
defaults to `"optional"`.

- `devctl accept TARGET` files something you run on purpose under the **setup** project:
  it is never a leftover, and localhost is fine.
- `devctl ignore REGEX` hides processes, such as desktop apps, from every view.
