## devctl: local dev services on this machine

This machine runs **devctl** to keep local dev resources traceable. Every service gets a
domain that names its owner (`<service>.<workspace>.<project>.<owner>.local`) instead of an
anonymous `localhost:PORT`, and everything running belongs to a project.

If your client has the **devctl MCP server** (tools like `context`, `up`, `exec`, `env`,
`register`), prefer those tools over the CLI: they take the folder as `cwd` and return
structured results. The commands below are the CLI equivalents.

**At the start of a task in a repo**, run `devctl agent context`. It tells you the project,
workspace, domain, configured services, and anything left running.

**Starting things**
- Don't start databases, emulators or dev servers directly on localhost. Use the project's
  services: `devctl up [--profile P]`, then `devctl env` for the endpoints (`DEVCTL_<SVC>`,
  plus the project's own variables such as `DATABASE_URL`).
- To run a server in the workspace's network namespace, use
  `devctl exec -d --name NAME --desc "what it is" -- <command>`. It answers at
  `<workspace>.<project>.<owner>.local:<port>`.
- To run commands against the services: `devctl exec -- <command>`, or
  `eval "$(devctl env)"` first for a process on the Mac.
- When you're done, stop what you started: `devctl down`, or `devctl kill <PID|:PORT> --tree`.

**Setting up a project** (when the user asks to "set up devctl")
1. `devctl init`: creates `<repo>/.devctl/project.toml`, untracked and shared by every worktree.
2. Read the repo: the Makefile and its run modes, compose files, scripts that run `docker`,
   default ports, env examples and CI services. Check `devctl review --project <repo>`
   for things devctl already saw the user run.
3. Decide a treatment for each piece and show the user a plan:
   - services: `devctl service add NAME --image … --port … [--scope worktree|project|global]`
   - profiles per run mode, and env templates: `${svc}` → `host:port`
   - `[processes.NAME]` rules for what the user starts by hand: `launcher = "make run"` or
     `match = "<regex>"`, `kind = "container"` for containers their scripts create,
     `localhost = true` when it may stay on localhost.
4. Write it after the user agrees. Never change tracked files.
5. Verify: `devctl config show`, `devctl namespace --project <repo>`.

**Observing**: `devctl ls`, `devctl ps`, `devctl ports`, `devctl trace <PID|:PORT>`,
`devctl namespace`, and `devctl review` for rules devctl wrote automatically. Review those:
give each a real name and description, then run `devctl review --done PROJECT NAME`.

**Never** stop, kill or reap something you didn't start without the user's OK. Leftovers
from other sessions are reported, not removed. `devctl help` lists every command.
