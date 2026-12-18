# Configuration

devctl never needs a tracked file in your repos.

| file | what it holds |
|---|---|
| `~/.config/devctl/config.toml` | your settings and global services ([example](https://github.com/pomaretta/devctl/blob/main/examples/config.toml)) |
| `<repo>/.devctl/project.toml` | one project: services, profiles, env, process rules ([example](https://github.com/pomaretta/devctl/blob/main/examples/project.toml)). Shared by every worktree of the repo. |
| `<workspace>/.devctl/workspace.toml` | overrides for one worktree or folder: domain, profile, env |
| `~/.config/devctl/projects/<repo>.toml` | project metadata (who created it, owner, domain policy, folders); the whole project config with `devctl init --central` |

`.devctl/` is in your global gitignore. The installer adds it there, and so does
`devctl init`. `devctl config path` shows which files apply in the current folder.

## Folders

| | default | override |
|---|---|---|
| config | `~/.config/devctl` | `DEVCTL_HOME`, `XDG_CONFIG_HOME` |
| data: notes, assignments, container creators | `~/.local/share/devctl` | `DEVCTL_DATA`, `XDG_DATA_HOME` |
| state: claims, history | `~/.local/state/devctl` | `DEVCTL_STATE`, `XDG_STATE_HOME` |
| logs | `~/.cache/devctl` | |

## Settings (`config.toml`)

| key | default | |
|---|---|---|
| `src_roots` | `["~/Documents/src"]` | where projects live; owners come from the folder below it |
| `ignore_commands` | `[]` | regexes of host processes to hide |
| `tool_commands` | `[]` | extra editor and agent helpers to hide |
| `on_session_end` | `"report"` | `"stop"` stops what an ended agent session left on ports |
| `orphan_min_age` | `60` | seconds before something can be a leftover |
| `ui_port` | `7777` | the dashboard's local port |
| `domain_ttl_days` | `7` | release a claimed domain unused this many days (`0`: never). Domains are also released when the folder is deleted, the worktree moves to another branch, and on `devctl down` |
| `notifications` | `false` | macOS notifications for leftovers and ended sessions. They go through `osascript`, so a click opens Script Editor; the 15-minute check also needs `install.sh --notify` |
| `[services.NAME]` | | global services |
| `[[agents]]` | | more coding agents (see [agents](agents.md)) |

## Project keys

| key | |
|---|---|
| `owner`, `project` | override the detected owner or project name |
| `domains` | `"required"` or `"optional"` (see [concepts](concepts.md#domain-policy-accept-and-ignore)) |
| `exec_image` | image for `devctl exec` (default `alpine:3`) |
| `default_profile`, `[profiles.NAME]` | named sets of services, with their own `env` |
| `env` / `[env]` | variables for the app; `${svc}`, `${svc.host}`, `${svc.port}` |
| `volumes` | for the pod; `{pod}` and `{worktree}` are expanded |
| `[services.NAME]` | `image`, `port(s)`, `scope`, `env`, `volumes`, `command`, `persistent`, `localhost`, `localhost_port`, `external`, `description` |
| `[processes.NAME]` | `match` or `launcher`, `kind` (`process` / `container`), `ports`, `localhost`, `anywhere`, `description` |

Most of these keys can be written with commands instead: `devctl service add`,
`devctl profile add`, `devctl set KEY VALUE` and `devctl register`.
