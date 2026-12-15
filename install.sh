#!/bin/sh
# devctl installer
#
#   curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh -s -- --version v0.1.0
#   ./install.sh                 # from a clone: installs that checkout
#   ./install.sh --uninstall     # remove devctl (config and data are kept; --purge removes them)
#
# Options:
#   --version REF     tag or branch to install (default: main)
#   --prefix DIR      where the devctl command goes (default: ~/.local/bin)
#   --no-agents       don't install agent instructions / skills / hooks
#   --no-hooks        install agent instructions but no session hooks
#   --no-mcp          don't register the devctl MCP server with your agents
#   --no-daemon       don't load the background watcher (launchd)
#   --no-gitignore    don't add .devctl/ to your global gitignore
#   --uninstall [--purge]
#
# Everything it touches is listed at the end, with how to undo it.

set -eu

REPO="${DEVCTL_REPO:-pomaretta/devctl}"
REF="main"
PREFIX="${HOME}/.local/bin"
AGENTS=1 HOOKS=1 MCP=1 DAEMON=1 GITIGNORE=1 UNINSTALL=0 PURGE=0

while [ $# -gt 0 ]; do
  case "$1" in
    --version|--ref) REF="$2"; shift 2 ;;
    --prefix) PREFIX="$2"; shift 2 ;;
    --no-agents) AGENTS=0; HOOKS=0; MCP=0; shift ;;
    --no-mcp) MCP=0; shift ;;
    --no-hooks) HOOKS=0; shift ;;
    --no-daemon) DAEMON=0; shift ;;
    --no-gitignore) GITIGNORE=0; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    --purge) PURGE=1; shift ;;
    -h|--help) sed -n '2,20p' "$0" 2>/dev/null || true; exit 0 ;;
    *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
  esac
done

# ---------------------------------------------------------------- output
if [ -t 1 ]; then B="$(printf '\033[1m')"; D="$(printf '\033[2m')"; G="$(printf '\033[32m')"; Y="$(printf '\033[33m')"; R="$(printf '\033[31m')"; N="$(printf '\033[0m')"
else B=""; D=""; G=""; Y=""; R=""; N=""; fi
say()  { printf '%s\n' "$*"; }
step() { printf '%s›%s %s\n' "$B" "$N" "$*"; }
ok()   { printf '  %s✓%s %s\n' "$G" "$N" "$*"; }
warn() { printf '  %s!%s %s\n' "$Y" "$N" "$*"; }
die()  { printf '%s✗ %s%s\n' "$R" "$*" "$N" >&2; exit 1; }

XDG_CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}"
XDG_DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
SHARE="$XDG_DATA/devctl"
CONFIG="$XDG_CONFIG/devctl"
LA="$HOME/Library/LaunchAgents"
UID_="$(id -u)"

banner() {
  printf '\n  %s›%s%s●%s %sdevctl%s  %severy local service has an owner%s\n\n' "$B" "$N" "$G" "$N" "$B" "$N" "$D" "$N"
}

# ---------------------------------------------------------------- uninstall
unhook_claude() {
  settings="$HOME/.claude/settings.json"
  [ -f "$settings" ] || return 0
  python3 - "$settings" <<'PY'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
hooks = d.get("hooks", {})
for ev in list(hooks):
    groups = []
    for g in hooks[ev]:
        g["hooks"] = [h for h in g.get("hooks", []) if "devctl hook" not in h.get("command", "")]
        if g["hooks"]:
            groups.append(g)
    if groups:
        hooks[ev] = groups
    else:
        del hooks[ev]
if not hooks:
    d.pop("hooks", None)
json.dump(d, open(p, "w"), indent=2)
PY
}

strip_block() {   # remove the devctl block from an instructions file
  f="$1"
  [ -f "$f" ] || return 0
  python3 - "$f" <<'PY'
import re, sys
p = sys.argv[1]
s = open(p).read()
s2 = re.sub(r"\n?<!-- devctl:start -->.*?<!-- devctl:end -->\n?", "\n", s, flags=re.S)
if s2 != s:
    open(p, "w").write(s2.strip() + "\n" if s2.strip() else "")
PY
}

mcp_json() {   # mcp_json FILE add|remove [COMMAND]: the devctl entry under "mcpServers"
  python3 - "$@" <<'PY'
import json, os, sys
p, op = sys.argv[1], sys.argv[2]
if op == "remove" and not os.path.exists(p):
    sys.exit(0)
try:
    d = json.load(open(p)) if os.path.exists(p) and os.path.getsize(p) else {}
except json.JSONDecodeError:
    print(f"  ! {p} is not valid JSON: left alone", file=sys.stderr); sys.exit(0)
srv = d.setdefault("mcpServers", {})
if op == "add":
    srv["devctl"] = {"command": sys.argv[3], "args": ["mcp"]}
else:
    srv.pop("devctl", None)
    if not srv:
        d.pop("mcpServers", None)
os.makedirs(os.path.dirname(p), exist_ok=True)
json.dump(d, open(p, "w"), indent=2)
PY
}

mcp_codex() {   # mcp_codex add|remove [COMMAND]: a marked block in ~/.codex/config.toml
  f="$HOME/.codex/config.toml"
  [ "$1" = add ] || [ -f "$f" ] || return 0
  touch "$f"
  python3 - "$f" "$@" <<'PY'
import re, sys
p, op = sys.argv[1], sys.argv[2]
s = open(p).read()
s = re.sub(r"\n?# devctl:start\n.*?# devctl:end\n?", "\n", s, flags=re.S).strip()
if op == "add":
    s = (s + "\n\n" if s else "") + f'# devctl:start\n[mcp_servers.devctl]\ncommand = "{sys.argv[3]}"\nargs = ["mcp"]\n# devctl:end'
open(p, "w").write(s + "\n" if s else "")
PY
}

mcp_claude() {   # mcp_claude add|remove [COMMAND]: user-scope server in Claude Code
  if command -v claude >/dev/null 2>&1; then
    claude mcp remove --scope user devctl >/dev/null 2>&1 || true
    [ "$1" = add ] && claude mcp add --scope user devctl -- "$2" mcp >/dev/null 2>&1 && return 0
    [ "$1" = add ] || return 0
  fi
  mcp_json "$HOME/.claude.json" "$@"
}

if [ "$UNINSTALL" = 1 ]; then
  banner
  step "Removing devctl"
  for l in local.devctl.daemon local.devctl.notify; do
    if [ -f "$LA/$l.plist" ]; then
      launchctl bootout "gui/$UID_" "$LA/$l.plist" 2>/dev/null || true
      rm -f "$LA/$l.plist"; ok "launchd agent $l removed"
    fi
  done
  docker rm -f devctl-ui >/dev/null 2>&1 || true
  rm -f "$PREFIX/devctl" && ok "removed $PREFIX/devctl"
  rm -rf "$HOME/.claude/skills/devctl" "$HOME/.claude/skills/devctl-setup"
  unhook_claude && ok "Claude Code skills and hooks removed"
  mcp_claude remove; mcp_codex remove
  for f in "$HOME/.gemini/settings.json" "$HOME/.kiro/settings/mcp.json" "$HOME/.cursor/mcp.json"; do mcp_json "$f" remove; done
  ok "MCP server unregistered (Claude Code, Codex, Gemini, Kiro, Cursor)"
  strip_block "$HOME/.codex/AGENTS.md"
  strip_block "$HOME/.gemini/GEMINI.md"
  rm -f "$HOME/.kiro/steering/devctl.md"
  ok "agent instructions removed (Codex, Gemini, Kiro)"
  rm -rf "$SHARE/agents" "$SHARE/version"
  if [ "$PURGE" = 1 ]; then
    rm -rf "$CONFIG" "$SHARE" "${XDG_STATE_HOME:-$HOME/.local/state}/devctl" "$HOME/.cache/devctl"
    ok "config, data and state removed"
  else
    say "  ${D}kept: $CONFIG (config), $SHARE (notes), ~/.local/state/devctl (state). --purge removes them.${N}"
  fi
  say "  ${D}your global gitignore keeps its .devctl/ lines; remove them by hand if you like.${N}"
  exit 0
fi

# ---------------------------------------------------------------- checks
banner
step "Checking your machine"
OS="$(uname -s)"
[ "$OS" = Darwin ] || warn "devctl is built for macOS + OrbStack; on $OS the domain features won't work yet"
command -v python3 >/dev/null 2>&1 || die "python3 is required (3.11 or newer)"
python3 -c 'import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)' \
  || die "python3 $(python3 -c 'import platform;print(platform.python_version())') is too old: devctl needs 3.11+ (brew install python)"
ok "python3 $(python3 -c 'import platform;print(platform.python_version())')"
if command -v docker >/dev/null 2>&1; then
  if docker info 2>/dev/null | grep -qi orbstack; then ok "docker (OrbStack)"
  else warn "docker found, but not OrbStack: <name>.local domains need OrbStack (https://orbstack.dev)"; fi
else
  warn "no docker: process monitoring works, services and domains need OrbStack (https://orbstack.dev)"
fi
command -v git >/dev/null 2>&1 || warn "no git: worktree detection needs it"

# ---------------------------------------------------------------- source
step "Getting devctl ($REF)"
SRC=""
HERE=""
# run as a file (./install.sh), not piped (curl | sh, where $0 is the shell)
[ -f "$0" ] && [ "$(basename "$0")" = install.sh ] && HERE="$(cd "$(dirname "$0")" && pwd)"
if [ -n "$HERE" ] && [ -f "$HERE/bin/devctl" ] && [ -d "$HERE/agents" ]; then
  SRC="$HERE"; ok "from this checkout: $SRC"
else
  TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
  URL="${DEVCTL_TARBALL:-https://codeload.github.com/$REPO/tar.gz/$REF}"
  if command -v curl >/dev/null 2>&1; then curl -fsSL "$URL" -o "$TMP/src.tgz" || die "download failed: $URL"
  elif command -v wget >/dev/null 2>&1; then wget -qO "$TMP/src.tgz" "$URL" || die "download failed: $URL"
  else die "curl or wget is required"; fi
  tar -xzf "$TMP/src.tgz" -C "$TMP"
  SRC="$(find "$TMP" -mindepth 1 -maxdepth 1 -type d | head -1)"
  [ -f "$SRC/bin/devctl" ] || die "the archive has no bin/devctl ($URL)"
  ok "downloaded $REPO@$REF"
fi

# ---------------------------------------------------------------- install
step "Installing"
mkdir -p "$PREFIX" "$SHARE" "$CONFIG/projects" "$HOME/.cache/devctl"
cp "$SRC/bin/devctl" "$PREFIX/devctl"; chmod +x "$PREFIX/devctl"
VERSION="$("$PREFIX/devctl" --version 2>/dev/null | awk '{print $NF}')"
printf '%s\n' "$VERSION" > "$SHARE/version"
ok "devctl $VERSION → $PREFIX/devctl"
rm -rf "$SHARE/agents"; cp -R "$SRC/agents" "$SHARE/agents"
ok "agent instructions → $SHARE/agents"
if [ ! -f "$CONFIG/config.toml" ]; then
  cp "$SRC/examples/config.toml" "$CONFIG/config.toml"; ok "config → $CONFIG/config.toml"
else
  ok "config kept: $CONFIG/config.toml"
fi

if [ "$GITIGNORE" = 1 ] && command -v git >/dev/null 2>&1; then
  GI="$(git config --global --get core.excludesFile 2>/dev/null || true)"
  case "$GI" in "~/"*) GI="$HOME/${GI#\~/}" ;; esac
  [ -n "$GI" ] || GI="$XDG_CONFIG/git/ignore"
  mkdir -p "$(dirname "$GI")"; touch "$GI"
  if ! grep -qx '.devctl/' "$GI"; then
    printf '# devctl: local dev config, never committed\n.devctl/\n.devctl.toml\n' >> "$GI"
    ok "global gitignore: .devctl/ added to $GI"
  else
    ok "global gitignore already ignores .devctl/ ($GI)"
  fi
fi

# ---------------------------------------------------------------- agents
BLOCK() {
  printf '<!-- devctl:start -->\n'
  cat "$SHARE/agents/AGENTS.md"
  printf '\n<!-- devctl:end -->\n'
}
add_block() {   # add or refresh the devctl block in an agent's global instructions file
  f="$1"; mkdir -p "$(dirname "$f")"; touch "$f"
  strip_block "$f"
  { [ -s "$f" ] && printf '\n'; BLOCK; } >> "$f"
}

if [ "$AGENTS" = 1 ]; then
  step "Coding agents"
  found=0
  if [ -d "$HOME/.claude" ]; then
    found=1
    mkdir -p "$HOME/.claude/skills"
    for s in devctl devctl-setup; do
      rm -rf "$HOME/.claude/skills/$s"; cp -R "$SHARE/agents/skills/$s" "$HOME/.claude/skills/$s"
    done
    ok "Claude Code: skills devctl, devctl-setup"
    if [ "$HOOKS" = 1 ]; then
      settings="$HOME/.claude/settings.json"
      [ -f "$settings" ] || echo '{}' > "$settings"
      cp "$settings" "$settings.bak-devctl"
      python3 - "$settings" "$PREFIX/devctl" <<'PY'
import json, sys
p, exe = sys.argv[1], sys.argv[2]
d = json.load(open(p))
hooks = d.setdefault("hooks", {})
for event, arg in (("SessionStart", "session-start"), ("SessionEnd", "session-end")):
    cmd = f"{exe} hook {arg}"
    groups = hooks.setdefault(event, [])
    for g in groups:
        g["hooks"] = [h for h in g.get("hooks", []) if "devctl hook" not in h.get("command", "")]
    groups[:] = [g for g in groups if g.get("hooks")]
    groups.append({"hooks": [{"type": "command", "command": cmd, "timeout": 20}]})
json.dump(d, open(p, "w"), indent=2)
PY
      ok "Claude Code: session hooks (backup: $settings.bak-devctl)"
    fi
  fi
  if [ -d "$HOME/.codex" ]; then found=1; add_block "$HOME/.codex/AGENTS.md"; ok "Codex: ~/.codex/AGENTS.md"; fi
  if [ -d "$HOME/.gemini" ]; then found=1; add_block "$HOME/.gemini/GEMINI.md"; ok "Gemini CLI: ~/.gemini/GEMINI.md"; fi
  if [ -d "$HOME/.kiro" ]; then
    found=1; mkdir -p "$HOME/.kiro/steering"
    { printf -- '---\ninclusion: always\n---\n\n'; cat "$SHARE/agents/AGENTS.md"; } > "$HOME/.kiro/steering/devctl.md"
    ok "Kiro: ~/.kiro/steering/devctl.md"
  fi
  if [ "$MCP" = 1 ]; then
    reg=""
    [ -d "$HOME/.claude" ] && { mcp_claude add "$PREFIX/devctl"; reg="$reg Claude-Code"; }
    [ -d "$HOME/.codex" ] && { mcp_codex add "$PREFIX/devctl"; reg="$reg Codex"; }
    [ -d "$HOME/.gemini" ] && { mcp_json "$HOME/.gemini/settings.json" add "$PREFIX/devctl"; reg="$reg Gemini"; }
    [ -d "$HOME/.kiro" ] && { mcp_json "$HOME/.kiro/settings/mcp.json" add "$PREFIX/devctl"; reg="$reg Kiro"; }
    [ -d "$HOME/.cursor" ] && { found=1; mcp_json "$HOME/.cursor/mcp.json" add "$PREFIX/devctl"; reg="$reg Cursor"; }
    [ -n "$reg" ] && ok "MCP server \`devctl mcp\` registered:$(printf '%s' "$reg" | sed 's/ /, /g; s/^, / /; s/-/ /g')"
  fi
  [ "$found" = 1 ] || warn "no known agent found"
  say "  ${D}any other agent: add the MCP server \`$PREFIX/devctl mcp\`, or point it at $SHARE/agents/AGENTS.md${N}"
fi

# ---------------------------------------------------------------- launchd
if [ "$OS" = Darwin ] && [ "$DAEMON" = 1 ]; then
  step "Background agents (launchd)"
  mkdir -p "$LA"
  PATHS="$PREFIX:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
  plist() {   # label, args xml, schedule xml
    cat > "$LA/$1.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$1</string>
  <key>ProgramArguments</key><array><string>$PREFIX/devctl</string>$2</array>
  <key>EnvironmentVariables</key><dict><key>PATH</key><string>$PATHS</string></dict>
  $3
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Background</string>
  <key>StandardOutPath</key><string>$HOME/.cache/devctl/$1.log</string>
  <key>StandardErrorPath</key><string>$HOME/.cache/devctl/$1.log</string>
</dict></plist>
EOF
    launchctl bootout "gui/$UID_" "$LA/$1.plist" 2>/dev/null || true
    launchctl bootstrap "gui/$UID_" "$LA/$1.plist"
  }
  plist local.devctl.daemon "<string>daemon</string>" "<key>KeepAlive</key><true/>"
  ok "watcher: records who starts containers and processes (local.devctl.daemon)"
  plist local.devctl.notify "<string>notify</string>" "<key>StartInterval</key><integer>900</integer>"
  ok "leftover check every 15 min, with a notification (local.devctl.notify)"
fi

# ---------------------------------------------------------------- done
case ":$PATH:" in *":$PREFIX:"*) ;; *) warn "$PREFIX is not on your PATH: add  export PATH=\"$PREFIX:\$PATH\"  to your shell profile" ;; esac
say ""
say "${G}${B}devctl $VERSION is installed.${N}"
say ""
say "  devctl ui            dashboard at http://devctl.local"
say "  devctl ls            what's running and who owns it"
say "  devctl help          every command"
say ""
say "  In a repo, ask your coding agent to ${B}set up devctl for this project${N}."
say "  Remove it: curl -fsSL https://raw.githubusercontent.com/$REPO/main/install.sh | sh -s -- --uninstall"
