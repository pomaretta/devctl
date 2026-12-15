#!/bin/sh
# Smoke tests that need no docker: CLI, config, agents, installer into a temp HOME.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
# cargo/rustup keep using the real toolchain while HOME points at the temp folder
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export HOME="$T/home" XDG_CONFIG_HOME="$T/home/.config" XDG_DATA_HOME="$T/home/.local/share" XDG_STATE_HOME="$T/home/.local/state"
mkdir -p "$HOME/.claude" "$HOME/.codex" "$HOME/.gemini" "$HOME/.kiro"
pass() { printf '  ok  %s\n' "$*"; }

( cd "$ROOT" && cargo build --release --quiet ); D="$ROOT/target/release/devctl"; pass "builds"
"$D" --version | grep -q '^devctl '; pass "--version"
"$D" help >/dev/null; pass "help"
sh -n "$ROOT/install.sh"; pass "install.sh syntax"
python3 -c "import tomllib,sys;[tomllib.load(open(f,'rb')) for f in sys.argv[1:]]" "$ROOT"/examples/*.toml; pass "examples parse"

# installer, from the checkout, without launchd / gitignore changes
GIT_CONFIG_GLOBAL="$T/gitconfig" sh "$ROOT/install.sh" --no-daemon --no-gitignore --prefix "$HOME/bin" >/dev/null
[ -x "$HOME/bin/devctl" ]; pass "installed the command"
[ -f "$HOME/.claude/skills/devctl-setup/SKILL.md" ]; pass "Claude Code skills"
grep -q 'devctl hook session-start' "$HOME/.claude/settings.json"; pass "Claude Code hooks"
grep -q 'devctl:start' "$HOME/.codex/AGENTS.md"; pass "Codex instructions"
grep -q 'mcp_servers.devctl' "$HOME/.codex/config.toml"; pass "Codex MCP server"
python3 -c "import json,sys;assert json.load(open(sys.argv[1]))['mcpServers']['devctl']['args']==['mcp']" "$HOME/.gemini/settings.json"; pass "Gemini MCP server"
python3 -c "import json,sys;assert 'devctl' in json.load(open(sys.argv[1]))['mcpServers']" "$HOME/.kiro/settings/mcp.json"; pass "Kiro MCP server"
sh "$ROOT/install.sh" --no-daemon --no-gitignore --prefix "$HOME/bin" >/dev/null
[ "$(grep -c 'devctl:start' "$HOME/.codex/AGENTS.md")" = 1 ]; pass "reinstall doesn't duplicate"
[ "$(grep -c 'devctl hook session-start' "$HOME/.claude/settings.json")" = 1 ]; pass "reinstall doesn't duplicate hooks"
[ "$(grep -c 'mcp_servers.devctl' "$HOME/.codex/config.toml")" = 1 ]; pass "reinstall doesn't duplicate MCP entries"

# a project: init, service add, config
R="$HOME/Documents/src/acme/api"   # under the default src_roots
mkdir -p "$R"; git -C "$R" init -q
( cd "$R" && "$HOME/bin/devctl" init --no-global-ignore >/dev/null )
[ -f "$R/.devctl/project.toml" ]; pass "init"
[ -z "$(git -C "$R" status --porcelain)" ]; git -C "$R" check-ignore -q .devctl/project.toml; pass ".devctl/ stays untracked"
( cd "$R" && "$HOME/bin/devctl" service add postgres --image postgres:17 --port 5432 >/dev/null )
grep -q 'postgres:17' "$R/.devctl/project.toml"; pass "service add writes .devctl/"
( cd "$R" && "$HOME/bin/devctl" context --json ) | python3 -c "
import json,sys; d=json.load(sys.stdin); assert d['domain']=='main.api.acme.local', d['domain']"; pass "owner domain main.api.acme.local"

# agents (agent_from_env / is_agent_author also have unit tests: cargo test)
( cd "$R" && DEVCTL_AGENT_NAME=my-agent DEVCTL_AGENT_SESSION=abcdef123456 "$HOME/bin/devctl" project create agentmade >/dev/null )
grep -q 'created_by = "my-agent:abcdef12"' "$HOME/.config/devctl/projects/agentmade.toml"; pass "agent detection (author)"
( cd "$R" && "$HOME/bin/devctl" agent context </dev/null ) | grep -q 'devctl'; pass "agent context"

# MCP: handshake, tools, a call
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"context\",\"arguments\":{\"cwd\":\"$R\"}}}" \
  | "$HOME/bin/devctl" mcp | python3 -c "
import json,sys
r={m['id']:m for m in map(json.loads,sys.stdin)}
assert r[1]['result']['serverInfo']['name']=='devctl'
names={t['name'] for t in r[2]['result']['tools']}
assert {'context','up','exec','env','register','kill'}<=names, names
c=r[3]['result']; assert not c['isError'] and c['structuredContent']['domain']=='main.api.acme.local', c
"
pass "MCP server: handshake, tools, context"

# piped (curl | sh): downloads a release, here a local tarball laid out like the release assets
mkdir -p "$T/pkg/devctl-test"; cp "$D" "$T/pkg/devctl-test/devctl"; cp -R "$ROOT/agents" "$ROOT/examples" "$T/pkg/devctl-test/"
tar -czf "$T/src.tgz" -C "$T/pkg" devctl-test
( cd "$T" && DEVCTL_TARBALL="file://$T/src.tgz" sh -s -- --no-daemon --no-gitignore --prefix "$HOME/bin2" < "$ROOT/install.sh" >/dev/null )
"$HOME/bin2/devctl" --version >/dev/null; pass "piped install downloads"
"$HOME/bin2/devctl" help | grep -q 'update \[--check'; pass "update command listed"

sh "$ROOT/install.sh" --uninstall --prefix "$HOME/bin" >/dev/null
[ ! -e "$HOME/bin/devctl" ]
if grep -q devctl "$HOME/.claude/settings.json" || grep -q devctl:start "$HOME/.codex/AGENTS.md" || grep -q devctl "$HOME/.codex/config.toml" \
   || grep -q devctl "$HOME/.gemini/settings.json" || grep -q devctl "$HOME/.kiro/settings/mcp.json"; then echo "uninstall left traces"; exit 1; fi
pass "uninstall"
echo "all smoke tests passed"
