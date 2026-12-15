# Coding agents

devctl works with any coding agent. Agents use it in four ways.

## 1. Recognising agent sessions

devctl needs to know which agent session started a process, so it can tell when that
process becomes a leftover. It identifies agents in two ways:

- **By process.** Built-in names: `claude`, `codex`, `gemini`, `kiro`, `cursor-agent`,
  `opencode`, `aider`, `goose`, `amp`. A process with one of these agents among its
  ancestors belongs to that agent's session. devctl remembers this after the agent exits,
  which is how leftovers are detected.
- **By environment.** An agent that exports its PID or session id to the commands it runs
  is matched exactly. Claude Code does this with `CLAUDE_PID` and `CLAUDE_CODE_SESSION_ID`.
  Any other agent, or a wrapper script, can set:

  ```sh
  export DEVCTL_AGENT_NAME=my-agent DEVCTL_AGENT_PID=$$ DEVCTL_AGENT_SESSION=abc123
  ```

To add an agent, put this in `~/.config/devctl/config.toml`:

```toml
[[agents]]
name = "my-agent"
process = "(^|/)my-agent$"       # regex on the executable
pid_env = "MY_AGENT_PID"         # optional
session_env = "MY_AGENT_SESSION" # optional
```

devctl records who created each project, for example `codex:1a2b3c4d`, or `user` for you.
Set `DEVCTL_AUTHOR` to override it.

## 2. MCP server

`devctl mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server over
stdio. Any MCP-capable agent can use devctl as tools, with structured results, instead of
running the CLI and parsing its output.

| tools | |
|---|---|
| `context`, `agent_context`, `env`, `config` | where am I: project, workspace, domain, services, endpoints |
| `list`, `processes`, `ports`, `trace`, `namespace`, `report` | what is running, who owns it, what is misconfigured |
| `up`, `exec`, `logs` | start services and run commands or servers in the workspace |
| `init`, `service_add`, `register`, `note`, `review`, `review_done` | set up a project, describe things, curate rules |
| `down`, `stop`, `kill` | marked destructive: clients ask before running them |

Every tool takes a `cwd`, the folder the agent works in, and runs the same code as the CLI.

The installer registers the server with every agent it finds:

| agent | where |
|---|---|
| Claude Code | `claude mcp add --scope user devctl -- ~/.local/bin/devctl mcp` |
| Codex | `[mcp_servers.devctl]` in `~/.codex/config.toml` |
| Gemini CLI | `mcpServers.devctl` in `~/.gemini/settings.json` |
| Kiro | `mcpServers.devctl` in `~/.kiro/settings/mcp.json` |
| Cursor | `mcpServers.devctl` in `~/.cursor/mcp.json` |

For any other agent, add a stdio server with command `~/.local/bin/devctl` and arguments
`["mcp"]`. Skip the registration with `--no-mcp`.

## 3. Instructions

[`agents/AGENTS.md`](https://github.com/pomaretta/devctl/blob/main/agents/AGENTS.md) tells an agent how to use devctl: start
services through it instead of on localhost, set up projects, and review automatically
written rules. The installer puts it where each agent it finds reads it:

| agent | where |
|---|---|
| Claude Code | skills `devctl` and `devctl-setup` in `~/.claude/skills/` |
| Codex | a block in `~/.codex/AGENTS.md` |
| Gemini CLI | a block in `~/.gemini/GEMINI.md` |
| Kiro | `~/.kiro/steering/devctl.md` |
| others | `~/.local/share/devctl/agents/AGENTS.md`: point the agent at it, or add it to a repo's agent instructions |

## 4. Session context

`devctl agent context` prints what an agent should know in the current folder: the
project, workspace, domain, services, and what other sessions left running. Agents with
session hooks get this automatically:

- Claude Code: the installer adds `devctl hook session-start` and `devctl hook session-end`
  to `~/.claude/settings.json`;
- any agent with hooks: run the same two commands. `session-start` prints the context;
  `session-end` reports, or stops (`on_session_end = "stop"`), what the session left
  listening on ports.

## Setting up a project

In a repo, ask the agent to **"set up devctl for this project"**. It follows the
`devctl-setup` steps:
1. read how the project runs (Makefile, compose files, scripts, env examples, CI);
2. check what devctl has already seen the user run;
3. propose services, profiles, env and process rules;
4. write them to `.devctl/` once you agree, then verify them.
